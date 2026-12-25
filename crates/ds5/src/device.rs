//! A handle to "the" controller: finds the node, writes reports in the
//! right format for its bus, and re-discovers it after a reconnect.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::discovery::{self, Bus, Node};
use crate::hidraw::{self, HidRaw, NodeState};
use crate::input::{self, InputState};
use crate::output::{Motors, Output};
use crate::{Error, Result};

/// How long to wait before looking for the node again after a failure.
const REDISCOVER_EVERY: Duration = Duration::from_secs(2);

const FIRMWARE_INFO: u8 = 0x20;
/// Version 2.21, as in `hid-playstation`.
const MODERN_RUMBLE: u16 = 0x0215;

pub struct DualSense {
    node: Option<Node>,
    raw: Option<HidRaw>,
    /// Bumped every time a (new) node is opened: callers re-apply effects
    /// they cached, since a reconnected pad starts from scratch.
    generation: u64,
    lights_released_for: u64,
    bt_sequence: u8,
    /// The motors that are on, by our own hand.
    rumble: Option<(u8, u8)>,
    /// The newer way to vibrate; `None` until the pad was asked.
    modern: Option<bool>,
    /// Reports leave the motors of other programs on.
    keep: bool,
    /// The last one did, and so the sound does not vibrate.
    kept: bool,
    last_attempt: Option<Instant>,
    /// The node to use when there is more than one.
    preferred: Option<PathBuf>,
}

/// Every node, the ones with a live pad first. A dongle stays plugged in
/// with its pad away: taking the first node sent everything to it while the
/// pad was on the cable.
fn live_first() -> Vec<Node> {
    let mut nodes = discovery::nodes();
    if nodes.len() > 1 {
        nodes.sort_by_cached_key(|n| hidraw::probe(&n.path, Duration::from_millis(80)) != NodeState::Flowing);
    }
    nodes
}

impl Default for DualSense {
    fn default() -> Self {
        Self::new()
    }
}

impl DualSense {
    pub fn new() -> DualSense {
        DualSense { node: None, raw: None, generation: 0, lights_released_for: 0, bt_sequence: 0, rumble: None, modern: None, keep: false, kept: false, last_attempt: None, preferred: None }
    }

    /// Already on `node`, open as `raw`: nothing is searched for.
    pub fn attached(node: Node, raw: HidRaw) -> DualSense {
        DualSense { node: Some(node), raw: Some(raw), generation: 1, ..DualSense::new() }
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn node(&self) -> Option<&Node> {
        self.node.as_ref()
    }

    /// Moves to `path`, the node the pad is on now. Nothing happens if it
    /// is already the one in use.
    pub fn follow(&mut self, path: &Path) {
        if self.node.as_ref().is_some_and(|n| n.path != path) {
            self.drop_node();
        }
        if self.preferred.as_deref() != Some(path) {
            self.preferred = Some(path.to_path_buf());
            self.last_attempt = None;
        }
    }

    /// The node was made again by the kernel: it is looked for on the next
    /// report.
    pub fn reopen(&mut self) {
        self.drop_node();
        self.last_attempt = None;
    }

    /// Opens the first writable DualSense node (rate-limited after failures).
    fn ensure_open(&mut self) -> Result<()> {
        if self.raw.is_some() {
            return Ok(());
        }
        if let Some(last) = self.last_attempt {
            if last.elapsed() < REDISCOVER_EVERY {
                return Err(Error::NotFound);
            }
        }
        self.last_attempt = Some(Instant::now());
        let mut blocked = None;
        let mut nodes = discovery::nodes();
        match &self.preferred {
            Some(path) if nodes.iter().any(|n| n.path == *path) => nodes.sort_by_key(|n| n.path != *path),
            _ => nodes = live_first(),
        }
        for node in nodes {
            match HidRaw::open(&node.path, true, true) {
                Ok(raw) => {
                    self.raw = Some(raw);
                    self.node = Some(node);
                    self.generation += 1;
                    self.last_attempt = None;
                    return Ok(());
                }
                Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
                    blocked = Some(node.path.display().to_string());
                }
                Err(_) => {}
            }
        }
        Err(blocked.map(Error::Blocked).unwrap_or(Error::NotFound))
    }

    fn drop_node(&mut self) {
        self.raw = None;
        self.node = None;
        // A pad that comes back is still, and may be another one.
        self.rumble = None;
        self.modern = None;
        self.keep = false;
        self.kept = false;
    }

    /// Sends `output` in the format of the node's bus (USB/dongle: 0x02,
    /// Bluetooth: 0x31 with CRC). The first write of each connection also
    /// releases the LEDs from the wireless firmware, in its own report.
    ///
    /// Our motors that are on are repeated in every report until they are told
    /// to stop: one that does not mention them stops them (measured on the
    /// cable and on the DS5Dongle; SDL repeats them too). Those of other
    /// programs are not known here: see [`DualSense::keep_motors`].
    pub fn send(&mut self, output: &Output) -> Result<()> {
        self.ensure_open()?;
        if self.lights_released_for != self.generation {
            let release = Output { reset_lights: true, ..Default::default() };
            self.write(&release)?;
            self.lights_released_for = self.generation;
        }
        let output = Output { rumble: output.rumble.or(self.rumble), ..output.clone() };
        self.write(&output)?;
        self.kept = self.keep && output.rumble.is_none();
        self.rumble = output.rumble.filter(|motors| *motors != (0, 0));
        Ok(())
    }

    /// Whether commands leave alone the vibration that a game asked for by
    /// itself. On the cable that keeps the sound from vibrating: turn it on
    /// only while no sound goes to the actuators, and off as soon as one
    /// does, which gives them back.
    pub fn keep_motors(&mut self, keep: bool) {
        self.keep = keep;
        if !keep && std::mem::take(&mut self.kept) && self.raw.is_some() {
            let _ = self.write(&Output::default());
        }
    }

    /// Whether this pad vibrates the newer way. Asked once per connection.
    fn modern(&mut self) -> bool {
        if let Some(known) = self.modern {
            return known;
        }
        let edge = self.node.as_ref().is_some_and(Node::is_edge);
        let version = || {
            let info = self.raw.as_ref()?.get_feature(FIRMWARE_INFO, 64).ok()?;
            Some(u16::from_le_bytes([*info.get(44)?, *info.get(45)?]))
        };
        let modern = edge || version().is_some_and(|v| v >= MODERN_RUMBLE);
        self.modern = Some(modern);
        modern
    }

    fn write(&mut self, output: &Output) -> Result<()> {
        let vibrates = output.rumble.is_some_and(|motors| motors != (0, 0));
        let motors = Motors { modern: vibrates && self.modern(), keep: self.keep };
        let bus = self.node.as_ref().map(|n| n.bus).unwrap_or(Bus::Usb);
        let raw = self.raw.as_mut().ok_or(Error::NotFound)?;
        let result = match bus {
            Bus::Bluetooth => {
                self.bt_sequence = (self.bt_sequence + 1) & 0x0F;
                raw.write_report(&output.bt_report_with(self.bt_sequence, motors))
            }
            _ => raw.write_report(&output.usb_report_with(motors)),
        };
        if let Err(e) = result {
            self.drop_node();
            return Err(Error::Io(e));
        }
        Ok(())
    }

    /// Is a controller really there (reports flowing, or hidden from us)?
    pub fn present() -> bool {
        discovery::nodes()
            .iter()
            .any(|n| hidraw::probe(&n.path, Duration::from_millis(80)).present())
    }

    /// State of every DualSense node, for diagnostics.
    pub fn probe_all() -> Vec<(Node, NodeState)> {
        discovery::nodes()
            .into_iter()
            .map(|n| {
                let state = hidraw::probe(&n.path, Duration::from_millis(80));
                (n, state)
            })
            .collect()
    }
}

/// Reads input reports on its own thread and keeps only the latest state
/// (the pad sends ~650 per second; nobody needs the backlog).
pub struct InputReader {
    latest: Arc<Mutex<Option<InputState>>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl InputReader {
    pub fn start() -> InputReader {
        let latest = Arc::new(Mutex::new(None));
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let (latest, stop) = (latest.clone(), stop.clone());
            thread::Builder::new()
                .name("ds5-input".into())
                .spawn(move || read_loop(&latest, &stop))
                .expect("spawn ds5-input")
        };
        InputReader { latest, stop, thread: Some(thread) }
    }

    /// The most recent state, or `None` when no controller is sending.
    pub fn latest(&self) -> Option<InputState> {
        self.latest.lock().ok()?.clone()
    }
}

impl Drop for InputReader {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            // It may be waiting for a controller.
            thread.thread().unpark();
            let _ = thread.join();
        }
    }
}

/// How long to wait before looking for a controller again. Cut short when
/// the reader is dropped.
const LOOK_AGAIN: Duration = Duration::from_secs(1);
/// For a while after losing it: it may only have been plugged again.
const LOOK_SOON: Duration = Duration::from_millis(100);
const SOON: Duration = Duration::from_secs(4);

fn read_loop(latest: &Mutex<Option<InputState>>, stop: &AtomicBool) {
    let mut buffer = [0u8; 128];
    let mut lost: Option<Instant> = None;
    while !stop.load(Ordering::Relaxed) {
        // (Re)open: the dongle re-enumerates by itself now and then.
        let Some((mut raw, path)) = live_first()
            .into_iter()
            .find_map(|n| Some((HidRaw::open(&n.path, false, true).ok()?, n.path)))
        else {
            *latest.lock().unwrap() = None;
            thread::park_timeout(if lost.is_some_and(|l| l.elapsed() < SOON) { LOOK_SOON } else { LOOK_AGAIN });
            continue;
        };
        // Live means "reports that change": the DS5Dongle v0.7.2 repeats the
        // last frame forever once the pad is off (see `hidraw::probe`).
        let mut last_change = Instant::now();
        let mut previous: Vec<u8> = Vec::new();
        let mut last_look = Instant::now();
        while !stop.load(Ordering::Relaxed) {
            // Quiet here: the pad may have moved from the dongle to the
            // cable, or the other way round.
            if last_change.elapsed() > Duration::from_millis(500) && last_look.elapsed() > Duration::from_secs(1) {
                last_look = Instant::now();
                let nodes = discovery::nodes();
                if nodes.iter().any(|n| n.path != path && hidraw::probe(&n.path, Duration::from_millis(80)) == NodeState::Flowing) {
                    *latest.lock().unwrap() = None;
                    break;
                }
            }
            match raw.read_report(&mut buffer) {
                Ok(Some(n)) if n > 0 => {
                    let report = &buffer[..n];
                    if report != previous.as_slice() {
                        previous.clear();
                        previous.extend_from_slice(report);
                        last_change = Instant::now();
                        if let Some(state) = input::parse(report) {
                            *latest.lock().unwrap() = Some(state);
                        }
                    } else if last_change.elapsed() > Duration::from_millis(500) {
                        *latest.lock().unwrap() = None;
                    }
                }
                Ok(_) => {
                    if last_change.elapsed() > Duration::from_millis(500) {
                        // The node is there but the pad left (dongle).
                        *latest.lock().unwrap() = None;
                    }
                    let _ = raw.wait_readable(Duration::from_millis(50));
                }
                Err(_) => {
                    *latest.lock().unwrap() = None;
                    lost = Some(Instant::now());
                    thread::park_timeout(LOOK_SOON);
                    break;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::output::{PlayerLeds, USB_REPORT_SIZE};

    /// What a pad receives, one report after the other. The first one, which
    /// releases the LEDs, is left out.
    fn received(name: &str, outputs: &[Output]) -> Vec<Vec<u8>> {
        received_while(name, |pad| outputs.iter().for_each(|output| pad.send(output).unwrap()))
    }

    fn received_while(name: &str, act: impl FnOnce(&mut DualSense)) -> Vec<Vec<u8>> {
        let path = std::env::temp_dir().join(format!("ds5-device-{}-{name}", std::process::id()));
        let node = Node { path: path.clone(), bus: Bus::Usb, product: crate::DS5_PID, name: String::new(), phys: String::new(), uniq: String::new() };
        let mut pad = DualSense::attached(node, std::fs::File::create(&path).unwrap().into());
        act(&mut pad);
        let bytes = std::fs::read(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        bytes.chunks(USB_REPORT_SIZE).skip(1).map(<[u8]>::to_vec).collect()
    }

    #[test]
    fn another_command_does_not_cut_the_vibration() {
        let rumble = |r, l| Output { rumble: Some((r, l)), ..Default::default() };
        let leds = Output { player_leds: Some(PlayerLeds::Player(1)), ..Default::default() };
        let r = received("rumble", &[leds.clone(), rumble(10, 200), leds.clone(), rumble(0, 0), leds.clone()]);
        let alone = leds.usb_report().to_vec();
        assert_eq!(r[0], alone, "nothing vibrates yet");
        assert_eq!(r[2], Output { rumble: Some((10, 200)), ..leds.clone() }.usb_report().to_vec(), "still vibrating");
        assert_eq!(r[4], alone, "it was stopped");
    }

    #[test]
    fn the_motors_of_a_game_are_left_on_only_when_asked() {
        let leds = Output { player_leds: Some(PlayerLeds::Player(1)), ..Default::default() };
        let r = received_while("keep", |pad| {
            pad.keep_motors(false); // nothing to give back
            pad.send(&leds).unwrap();
            pad.keep_motors(true);
            pad.send(&leds).unwrap();
            pad.keep_motors(true);
            pad.keep_motors(false);
            pad.keep_motors(false);
        });
        let keep = Motors { modern: false, keep: true };
        let expected = [leds.usb_report(), leds.usb_report_with(keep), Output::default().usb_report()];
        assert!(r == expected.map(|e| e.to_vec()), "{r:?}");
    }
}
