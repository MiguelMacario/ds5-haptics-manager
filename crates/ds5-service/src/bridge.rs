//! The DSX UDP bridge: a receiver thread turns datagrams into a *desired*
//! state per channel, and an applier thread writes only what changed, at
//! most once every 40 ms per channel, always converging on the newest value.
//! With nothing to write it sleeps until a packet changes something.
//!
//! Games send 40-70 packets/s, mostly the same values; writing each one
//! would load the controller's radio link for nothing. Unlike the Python
//! bridge (which forked `dualsensectl` per command, ~16 ms each), every
//! channel goes straight through HID.
//!
//! Ownership: a trigger is "driven" by the bridge while a desired command
//! exists for it -- not "while it wrote recently": the applier
//! deduplicates, so a game that sets a trigger once and leaves it would
//! otherwise lose it to the audio engine after 500 ms.

use std::collections::{HashMap, HashSet, VecDeque};
use std::net::UdpSocket;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use ds5::{Output, PlayerLeds, Side};

use crate::dsx::{self, Command};

const MIN_INTERVAL: Duration = Duration::from_millis(40);
const RETRIES: u8 = 3;
/// While a game holds something, how often to see whether the pad came back
/// and lost it: nothing tells the bridge.
const LOOK_AT_PAD: Duration = Duration::from_millis(250);

/// What the bridge acts on. Implemented by the service.
pub trait Target: Send + Sync + 'static {
    /// Writes `output` if `wanted` still says so once the controller is
    /// ours: while the write waited, the user's own effects may have been
    /// put back, and a late one would stay on top of them. Returns whether
    /// it was written.
    fn send(&self, output: &Output, wanted: &dyn Fn() -> bool) -> Result<bool, String>;
    /// Bumped when the controller reconnects: the applied cache is
    /// invalid then (a pad that reconnected has no effects).
    fn generation(&self) -> u64;
    /// `profile <name>` / `restore` from `ds5-profile`, and DSX's reset.
    fn command(&self, command: &Command) -> bool;
    fn event(&self, message: String);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Channel {
    Left,
    Right,
    Lightbar,
    Rumble,
    PlayerLeds,
}

#[derive(Debug, Clone, PartialEq)]
struct Desired {
    output: Output,
    label: String,
}

#[derive(Default)]
struct State {
    desired: HashMap<Channel, Desired>,
    applied: HashMap<Channel, Output>,
    last_write: HashMap<Channel, Instant>,
    failures: HashMap<Channel, u8>,
    generation: u64,
    unmapped_seen: HashSet<i64>,
    arrivals: VecDeque<Instant>,
    /// Something for the applier to look at. Set under the lock, so that it
    /// is never missed between a look and going to sleep.
    changed: bool,
}

impl State {
    fn let_go(&mut self) {
        self.desired.clear();
        self.applied.clear();
    }

    /// How long the applier may sleep; `None` = until something changes.
    fn rest(&self, now: Instant) -> Option<Duration> {
        if self.desired.is_empty() {
            return None;
        }
        // Held back for being too soon, or to be tried again.
        let waiting = self.desired.iter().filter(|(channel, d)| self.applied.get(channel) != Some(&d.output));
        let due = |channel| self.last_write.get(channel).map_or(Duration::ZERO, |t| MIN_INTERVAL.saturating_sub(now.duration_since(*t)));
        Some(waiting.map(|(channel, _)| due(channel)).min().unwrap_or(LOOK_AT_PAD))
    }
}

/// Counters for the UI.
#[derive(Debug, Clone, Default)]
pub struct Stats {
    pub running: bool,
    pub host: String,
    pub port: u16,
    pub packets: u64,
    pub applied: u64,
    pub dropped: u64,
    /// Packets in the last second.
    pub rate: usize,
    /// Label of what the bridge holds for each trigger.
    pub left: Option<String>,
    pub right: Option<String>,
    pub error: Option<String>,
}

pub struct Bridge {
    state: Arc<Mutex<State>>,
    /// Wakes the applier; goes with `State::changed`.
    wake: Arc<Condvar>,
    stop: Arc<AtomicBool>,
    packets: Arc<AtomicU64>,
    applied: Arc<AtomicU64>,
    dropped: Arc<AtomicU64>,
    threads: Vec<JoinHandle<()>>,
    host: String,
    port: u16,
}

fn lock(state: &Mutex<State>) -> std::sync::MutexGuard<'_, State> {
    state.lock().unwrap_or_else(|p| p.into_inner())
}

impl Bridge {
    /// Binds and starts both threads.
    pub fn start(host: &str, port: u16, target: Arc<dyn Target>) -> std::io::Result<Bridge> {
        let socket = UdpSocket::bind((host, port))?;
        socket.set_read_timeout(Some(Duration::from_millis(500)))?;
        let state = Arc::new(Mutex::new(State { generation: target.generation(), ..Default::default() }));
        let wake = Arc::new(Condvar::new());
        let stop = Arc::new(AtomicBool::new(false));
        let (packets, applied, dropped) = (Arc::new(AtomicU64::new(0)), Arc::new(AtomicU64::new(0)), Arc::new(AtomicU64::new(0)));
        let debug = std::env::var("DS5_UDP_DEBUG").map(|v| !matches!(v.as_str(), "" | "0" | "false")).unwrap_or(false);

        let receiver = {
            let (state, wake, stop, packets, dropped, target) = (state.clone(), wake.clone(), stop.clone(), packets.clone(), dropped.clone(), target.clone());
            thread::Builder::new().name("ds5-udp".into()).spawn(move || {
                let mut buffer = [0u8; 65536];
                while !stop.load(Ordering::Relaxed) {
                    let Ok((n, from)) = socket.recv_from(&mut buffer) else { continue };
                    // Only this machine may drive the controller.
                    if !from.ip().is_loopback() {
                        dropped.fetch_add(1, Ordering::Relaxed);
                        continue;
                    }
                    packets.fetch_add(1, Ordering::Relaxed);
                    let data = &buffer[..n];
                    if debug {
                        target.event(format!("UDP bruto: {}", String::from_utf8_lossy(&data[..n.min(300)])));
                    }
                    let commands = dsx::decode(data);
                    if commands.is_empty() {
                        dropped.fetch_add(1, Ordering::Relaxed);
                    }
                    for command in commands {
                        receive(&state, &*target, command);
                    }
                    wake.notify_one();
                }
            })?
        };
        let applier = {
            let (state, wake, stop, applied, target) = (state.clone(), wake.clone(), stop.clone(), applied.clone(), target.clone());
            thread::Builder::new().name("ds5-udp-apply".into()).spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    apply_pending(&state, &*target, &applied);
                    let held = lock(&state);
                    let asleep = |s: &mut State| !s.changed;
                    let mut held = match held.rest(Instant::now()) {
                        Some(time) => wake.wait_timeout_while(held, time, asleep).unwrap_or_else(|p| p.into_inner()).0,
                        None => wake.wait_while(held, asleep).unwrap_or_else(|p| p.into_inner()),
                    };
                    held.changed = false;
                }
            })?
        };
        Ok(Bridge { state, wake, stop, packets, applied, dropped, threads: vec![receiver, applier], host: host.into(), port })
    }

    /// Whether the bridge currently holds a command for this trigger.
    pub fn driving(&self, side: Side) -> bool {
        let channel = if side == Side::Left { Channel::Left } else { Channel::Right };
        lock(&self.state).desired.contains_key(&channel)
    }

    /// Whether a game holds anything at all.
    pub fn holding(&self) -> bool {
        !lock(&self.state).desired.is_empty()
    }

    /// Forget what was applied (a profile or the user changed the
    /// controller): the next desired value is written again.
    pub fn invalidate(&self) {
        {
            let mut s = lock(&self.state);
            s.applied.clear();
            s.changed = true;
        }
        self.wake.notify_one();
    }

    /// Drops everything the bridge holds (the game ended): the triggers
    /// and lightbar go back to whoever sets them next.
    pub fn clear(&self) {
        lock(&self.state).let_go();
    }

    pub fn stats(&self) -> Stats {
        let mut s = lock(&self.state);
        let now = Instant::now();
        while s.arrivals.front().is_some_and(|t| now.duration_since(*t) > Duration::from_secs(1)) {
            s.arrivals.pop_front();
        }
        Stats {
            running: true,
            host: self.host.clone(),
            port: self.port,
            packets: self.packets.load(Ordering::Relaxed),
            applied: self.applied.load(Ordering::Relaxed),
            dropped: self.dropped.load(Ordering::Relaxed),
            rate: s.arrivals.len(),
            left: s.desired.get(&Channel::Left).map(|d| d.label.clone()),
            right: s.desired.get(&Channel::Right).map(|d| d.label.clone()),
            error: None,
        }
    }

    /// Stops both threads and drops every desired state, which hands the
    /// triggers back to whoever had them.
    pub fn stop(mut self) {
        self.halt();
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
    }

    /// Tells both threads to end; the applier may be asleep.
    fn halt(&self) {
        self.stop.store(true, Ordering::Relaxed);
        lock(&self.state).changed = true;
        self.wake.notify_one();
    }
}

impl Drop for Bridge {
    fn drop(&mut self) {
        self.halt();
    }
}

fn receive(state: &Mutex<State>, target: &dyn Target, command: Command) {
    let now = Instant::now();
    let desired = |output: Output, label: String| Desired { output, label };
    let (channel, wanted) = match command.clone() {
        Command::Trigger { side, effect, label } => match side {
            Side::Left => (Channel::Left, desired(Output { left_trigger: Some(effect), ..Default::default() }, label)),
            Side::Right => (Channel::Right, desired(Output { right_trigger: Some(effect), ..Default::default() }, label)),
        },
        Command::Lightbar { rgb, label } => (Channel::Lightbar, desired(Output { lightbar: Some(rgb), ..Default::default() }, label)),
        // The HID report takes (right/light, left/heavy).
        Command::Rumble { left, right } => (
            Channel::Rumble,
            desired(Output { rumble: Some((right, left)), ..Default::default() }, format!("rumble {left}/{right}")),
        ),
        Command::PlayerLeds(n) => (
            Channel::PlayerLeds,
            desired(Output { player_leds: Some(PlayerLeds::Player(n)), ..Default::default() }, format!("player LED {n}")),
        ),
        Command::Unmapped { side, mode, label } => {
            let first = lock(state).unmapped_seen.insert(mode);
            if first {
                let side = if side == Side::Left { "L2" } else { "R2" };
                target.event(format!("UDP: modo DSX {mode} ({label}) não tem equivalente — gatilho {side} ignorado"));
            }
            return;
        }
        Command::Reset => {
            lock(state).let_go();
            target.command(&command);
            return;
        }
        Command::Profile(_) | Command::Restore => {
            target.command(&command);
            return;
        }
    };
    let mut s = lock(state);
    s.arrivals.push_back(now);
    if s.arrivals.len() > 2000 {
        s.arrivals.pop_front();
    }
    // Games repeat themselves dozens of times a second: not worth waking for.
    s.changed |= s.desired.get(&channel).is_none_or(|d| d.output != wanted.output);
    s.desired.insert(channel, wanted);
}

fn apply_pending(state: &Mutex<State>, target: &dyn Target, applied: &AtomicU64) {
    let generation = target.generation();
    let mut work = Vec::new();
    {
        let mut s = lock(state);
        if s.generation != generation {
            // The controller reconnected: re-send everything we hold.
            s.generation = generation;
            s.applied.clear();
        }
        let now = Instant::now();
        let channels: Vec<Channel> = s.desired.keys().copied().collect();
        for channel in channels {
            let d = s.desired[&channel].clone();
            if s.applied.get(&channel) == Some(&d.output) {
                continue;
            }
            if s.last_write.get(&channel).is_some_and(|t| now.duration_since(*t) < MIN_INTERVAL) {
                continue;
            }
            // Marked before writing, so a slow write never re-sends.
            s.applied.insert(channel, d.output.clone());
            s.last_write.insert(channel, now);
            work.push((channel, d));
        }
    }
    for (channel, d) in work {
        let wanted = || lock(state).desired.get(&channel).is_some_and(|now| now.output == d.output);
        match target.send(&d.output, &wanted) {
            // Never written, so not to be taken for a repeat later.
            Ok(false) => {
                lock(state).applied.remove(&channel);
            }
            Ok(true) => {
                applied.fetch_add(1, Ordering::Relaxed);
                lock(state).failures.remove(&channel);
            }
            Err(_) => {
                let mut s = lock(state);
                let tries = s.failures.entry(channel).or_insert(0);
                *tries += 1;
                if *tries <= RETRIES {
                    s.applied.remove(&channel);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    #[derive(Default)]
    struct Fake {
        sent: Mutex<Vec<Output>>,
        generation: AtomicU64,
        /// Times the bridge woke up to look at the controller.
        looks: AtomicUsize,
        commands: AtomicUsize,
        events: Mutex<Vec<String>>,
        fail: AtomicBool,
        /// Happens while a write waits for its turn on the controller.
        meanwhile: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    }

    impl Target for Fake {
        fn send(&self, output: &Output, wanted: &dyn Fn() -> bool) -> Result<bool, String> {
            if self.fail.load(Ordering::Relaxed) {
                return Err("sem controle".into());
            }
            if let Some(happen) = self.meanwhile.lock().unwrap().take() {
                happen();
            }
            if !wanted() {
                return Ok(false);
            }
            self.sent.lock().unwrap().push(output.clone());
            Ok(true)
        }
        fn generation(&self) -> u64 {
            self.looks.fetch_add(1, Ordering::Relaxed);
            self.generation.load(Ordering::Relaxed)
        }
        fn command(&self, _: &Command) -> bool {
            self.commands.fetch_add(1, Ordering::Relaxed);
            true
        }
        fn event(&self, message: String) {
            self.events.lock().unwrap().push(message);
        }
    }

    fn feed(state: &Mutex<State>, fake: &Fake, packet: &[u8]) {
        for c in dsx::decode(packet) {
            receive(state, fake, c);
        }
    }

    #[test]
    fn identical_packets_are_written_once() {
        let (state, fake, applied) = (Mutex::new(State::default()), Fake::default(), AtomicU64::new(0));
        for _ in 0..50 {
            feed(&state, &fake, b"trigger r2 weapon 2 6 8");
            apply_pending(&state, &fake, &applied);
        }
        assert_eq!(fake.sent.lock().unwrap().len(), 1);
    }

    #[test]
    fn the_newest_value_wins_after_the_interval() {
        let (state, fake, applied) = (Mutex::new(State::default()), Fake::default(), AtomicU64::new(0));
        feed(&state, &fake, b"lightbar 1 0 0");
        apply_pending(&state, &fake, &applied);
        feed(&state, &fake, b"lightbar 2 0 0");
        feed(&state, &fake, b"lightbar 3 0 0");
        apply_pending(&state, &fake, &applied); // too soon
        assert_eq!(fake.sent.lock().unwrap().len(), 1);
        thread::sleep(MIN_INTERVAL + Duration::from_millis(5));
        apply_pending(&state, &fake, &applied);
        let sent = fake.sent.lock().unwrap();
        assert_eq!(sent.len(), 2);
        assert_eq!(sent[1].lightbar, Some((3, 0, 0)));
    }

    #[test]
    fn a_reconnect_resends_what_is_held() {
        let (state, fake, applied) = (Mutex::new(State::default()), Fake::default(), AtomicU64::new(0));
        feed(&state, &fake, b"trigger l2 feedback 3 6");
        apply_pending(&state, &fake, &applied);
        fake.generation.store(1, Ordering::Relaxed);
        thread::sleep(MIN_INTERVAL + Duration::from_millis(5));
        apply_pending(&state, &fake, &applied);
        assert_eq!(fake.sent.lock().unwrap().len(), 2);
    }

    #[test]
    fn failures_are_retried_three_times() {
        let (state, fake, applied) = (Mutex::new(State::default()), Fake::default(), AtomicU64::new(0));
        fake.fail.store(true, Ordering::Relaxed);
        feed(&state, &fake, b"lightbar 9 9 9");
        for _ in 0..6 {
            apply_pending(&state, &fake, &applied);
            thread::sleep(MIN_INTERVAL + Duration::from_millis(2));
        }
        assert_eq!(lock(&state).failures[&Channel::Lightbar], RETRIES + 1);
    }

    #[test]
    fn rumble_swaps_to_the_hid_order() {
        let (state, fake, applied) = (Mutex::new(State::default()), Fake::default(), AtomicU64::new(0));
        feed(&state, &fake, br#"{"instructions":[{"type":5,"parameters":[0,200,10]}]}"#);
        apply_pending(&state, &fake, &applied);
        assert_eq!(fake.sent.lock().unwrap()[0].rumble, Some((10, 200)));
    }

    #[test]
    fn control_commands_and_unmapped_modes() {
        let (state, fake) = (Mutex::new(State::default()), Fake::default());
        feed(&state, &fake, b"profile Jogo");
        feed(&state, &fake, b"restore");
        assert_eq!(fake.commands.load(Ordering::Relaxed), 2);
        for _ in 0..3 {
            feed(&state, &fake, br#"{"instructions":[{"type":1,"parameters":[0,2,42]}]}"#);
        }
        assert_eq!(fake.events.lock().unwrap().len(), 1, "one event per unmapped mode");
    }

    #[test]
    fn a_reset_lets_go_of_everything() {
        let (state, fake, applied) = (Mutex::new(State::default()), Fake::default(), AtomicU64::new(0));
        feed(&state, &fake, b"trigger r2 weapon 2 6 8");
        feed(&state, &fake, br#"{"instructions":[{"type":7,"parameters":[0]}]}"#);
        apply_pending(&state, &fake, &applied);
        assert!(fake.sent.lock().unwrap().is_empty() && lock(&state).desired.is_empty());
        assert_eq!(fake.commands.load(Ordering::Relaxed), 1);
        // The same effect again is written again.
        feed(&state, &fake, b"trigger r2 weapon 2 6 8");
        apply_pending(&state, &fake, &applied);
        assert_eq!(fake.sent.lock().unwrap().len(), 1);
    }

    #[test]
    fn what_was_let_go_is_not_written_late() {
        let (state, fake, applied) = (Arc::new(Mutex::new(State::default())), Fake::default(), AtomicU64::new(0));
        feed(&state, &fake, b"trigger r2 weapon 2 6 8");
        let held = state.clone();
        // The game ended, and the user's trigger was put back.
        *fake.meanwhile.lock().unwrap() = Some(Box::new(move || lock(&held).let_go()));
        apply_pending(&state, &fake, &applied);
        assert!(fake.sent.lock().unwrap().is_empty());
        assert_eq!(applied.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn a_value_that_was_skipped_is_not_taken_for_written() {
        let (state, fake, applied) = (Arc::new(Mutex::new(State::default())), Fake::default(), AtomicU64::new(0));
        feed(&state, &fake, b"lightbar 1 0 0");
        let held = state.clone();
        *fake.meanwhile.lock().unwrap() = Some(Box::new(move || feed(&held, &Fake::default(), b"lightbar 2 0 0")));
        apply_pending(&state, &fake, &applied);
        // Back to the first colour before the second was ever written.
        feed(&state, &fake, b"lightbar 1 0 0");
        thread::sleep(MIN_INTERVAL + Duration::from_millis(5));
        apply_pending(&state, &fake, &applied);
        let sent: Vec<_> = fake.sent.lock().unwrap().iter().map(|o| o.lightbar).collect();
        assert_eq!(sent, [Some((1, 0, 0))]);
    }

    /// A running bridge, and a game to talk to it.
    fn running() -> (Bridge, Arc<Fake>, impl Fn(&[u8])) {
        let fake = Arc::new(Fake::default());
        let port = UdpSocket::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let bridge = Bridge::start("127.0.0.1", port, fake.clone()).unwrap();
        let game = UdpSocket::bind("127.0.0.1:0").unwrap();
        (bridge, fake, move |packet: &[u8]| {
            game.send_to(packet, ("127.0.0.1", port)).unwrap();
        })
    }

    fn wait_for(what: impl Fn() -> bool) -> bool {
        let deadline = Instant::now() + Duration::from_secs(2);
        while !what() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(2));
        }
        what()
    }

    #[test]
    fn it_sleeps_while_there_is_nothing_to_do() {
        let (bridge, fake, send) = running();
        thread::sleep(Duration::from_millis(500));
        let idle = fake.looks.load(Ordering::Relaxed);
        assert!(idle <= 3, "{idle} looks with no game");
        send(b"trigger r2 weapon 2 6 8");
        assert!(wait_for(|| fake.sent.lock().unwrap().len() == 1));
        let before = fake.looks.load(Ordering::Relaxed);
        // The game repeats itself, as they do.
        for _ in 0..25 {
            send(b"trigger r2 weapon 2 6 8");
            thread::sleep(Duration::from_millis(20));
        }
        let holding = fake.looks.load(Ordering::Relaxed) - before;
        assert!(holding <= 6, "{holding} looks while a trigger is held");
        assert_eq!(fake.sent.lock().unwrap().len(), 1);
        bridge.stop();
    }

    #[test]
    fn asleep_it_still_notices_what_matters() {
        let (bridge, fake, send) = running();
        let sent = |n| wait_for(|| fake.sent.lock().unwrap().len() >= n);
        send(b"trigger l2 feedback 3 6");
        assert!(sent(1));
        // Another hand changed the controller.
        bridge.invalidate();
        assert!(sent(2), "written again after invalidate");
        // The pad reconnected, and nobody says so.
        fake.generation.store(1, Ordering::Relaxed);
        assert!(sent(3), "written again after a reconnection");
        // Too soon after the last one to be written at once.
        send(b"lightbar 1 0 0");
        send(b"lightbar 2 0 0");
        send(b"lightbar 3 0 0");
        assert!(wait_for(|| fake.sent.lock().unwrap().last().unwrap().lightbar == Some((3, 0, 0))), "the newest value wins");
        let now = Instant::now();
        bridge.stop();
        assert!(now.elapsed() < Duration::from_millis(900));
    }

    #[test]
    fn a_real_socket_round_trip() {
        let fake = Arc::new(Fake::default());
        let port = {
            let probe = UdpSocket::bind("127.0.0.1:0").unwrap();
            probe.local_addr().unwrap().port()
        };
        let bridge = Bridge::start("127.0.0.1", port, fake.clone()).unwrap();
        let client = UdpSocket::bind("127.0.0.1:0").unwrap();
        client.send_to(b"trigger r2 weapon 2 6 8", ("127.0.0.1", port)).unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        while fake.sent.lock().unwrap().is_empty() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        assert!(bridge.driving(Side::Right));
        assert!(!bridge.driving(Side::Left));
        let stats = bridge.stats();
        assert_eq!((stats.packets, stats.right.as_deref()), (1, Some("WEAPON")));
        bridge.stop();
        assert_eq!(fake.sent.lock().unwrap().len(), 1);
    }
}
