//! Runs a virtual controller (Xbox 360 or DualShock 4) fed by the DualSense.
//!
//! - The pad exists only while the DualSense sends live input: a stuck
//!   button on a virtual pad is worse than no controller. It comes back
//!   when input resumes.
//! - A marker `$XDG_RUNTIME_DIR/ds5-haptics-manager/virtual-pad` holding
//!   `"<mode> <pid>"` tells `ds5-profile` a replacement pad is live, so it
//!   may hide the DualSense from the game.
//! - `SDL_GAMECONTROLLER_IGNORE_DEVICES` with the DualSense and the
//!   DualSense Edge goes into the systemd user session while a mode is on, so games started from the
//!   desktop see only the virtual pad.
//! - DS4 mode forwards the game's rumble and lightbar to the DualSense
//!   (deduplicated: games send rumble (0,0) every frame), and says when
//!   that is over, so the user's own light comes back and the motors stop.

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use ds5::device::InputReader;
use ds5::InputState;
use ds5::virtual_pad::{Ds4Output, DualShock4, Xbox360Pad};

/// The DualSense and the DualSense Edge.
pub const DUALSENSE_SDL_ID: &str = "0x054c/0x0ce6,0x054c/0x0df2";
pub const SDL_IGNORE_VAR: &str = "SDL_GAMECONTROLLER_IGNORE_DEVICES";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    #[default]
    None,
    Xbox360,
    Ds4,
}

impl Mode {
    pub fn parse(text: &str) -> Mode {
        match text {
            "xbox360" => Mode::Xbox360,
            "ds4" => Mode::Ds4,
            _ => Mode::None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Mode::None => "none",
            Mode::Xbox360 => "xbox360",
            Mode::Ds4 => "ds4",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Mode::None => "Nativo (DualSense)",
            Mode::Xbox360 => "Xbox 360",
            Mode::Ds4 => "PS4 (DualShock 4)",
        }
    }
}

/// Why a mode cannot run here, if it cannot.
pub fn unavailable(mode: Mode, assets: &std::path::Path) -> Option<String> {
    match mode {
        Mode::None => None,
        Mode::Xbox360 if !Xbox360Pad::available() => {
            Some("/dev/uinput não é gravável (sudo modprobe uinput, e a regra de acesso do sistema)".into())
        }
        Mode::Ds4 if !DualShock4::available() => Some("/dev/uhid não é gravável — instale a regra: ./install.sh --uhid".into()),
        Mode::Ds4 if !assets.join("ds4/report_descriptor.bin").is_file() => Some("descriptor do DS4 ausente nos assets".into()),
        _ => None,
    }
}

pub fn marker_path() -> PathBuf {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/tmp"));
    runtime.join("ds5-haptics-manager/virtual-pad")
}

fn session_env(set: bool) {
    let mut cmd = Command::new("systemctl");
    cmd.arg("--user");
    if set {
        cmd.args(["set-environment", &format!("{SDL_IGNORE_VAR}={DUALSENSE_SDL_ID}")]);
    } else {
        cmd.args(["unset-environment", SDL_IGNORE_VAR]);
    }
    let _ = cmd.status();
}

#[derive(Debug, Clone, Default)]
pub struct Status {
    pub running: bool,
    pub error: Option<String>,
}

enum Pad {
    Xbox(Xbox360Pad),
    Ds4(DualShock4),
}

/// What the DS4 pad asks of the real controller.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Forward {
    Game(Ds4Output),
    /// The pad is gone, and with it whatever it had set.
    Over,
}

type ForwardFn = dyn Fn(Forward) + Send + Sync;

/// The colours the kernel gives a new DS4, by player number. Nobody chose
/// them: they must not replace the user's colour.
const KERNEL_COLORS: [(u8, u8, u8); 4] = [(0, 0, 0x40), (0x40, 0, 0), (0, 0x40, 0), (0x20, 0, 0x20)];

/// Picks what is worth forwarding out of what one virtual DS4 receives.
#[derive(Default)]
struct Relay {
    last: Ds4Output,
    /// A game chose a colour: from here on every colour is its own.
    colored: bool,
}

impl Relay {
    fn pick(&mut self, out: Ds4Output) -> Option<Ds4Output> {
        self.colored |= out.lightbar.is_some_and(|c| !KERNEL_COLORS.contains(&c));
        let rumble = out.rumble.filter(|r| self.last.rumble != Some(*r));
        let lightbar = out.lightbar.filter(|c| self.colored && self.last.lightbar != Some(*c));
        if rumble.is_none() && lightbar.is_none() {
            return None;
        }
        self.last.rumble = rumble.or(self.last.rumble);
        self.last.lightbar = lightbar.or(self.last.lightbar);
        Some(Ds4Output { rumble, lightbar })
    }

    /// Ready for the next pad. Whether this one left anything behind.
    fn finish(&mut self) -> bool {
        let used = std::mem::take(self).last;
        used.rumble.is_some() || used.lightbar.is_some()
    }
}

pub struct Virtual {
    mode: Mode,
    stop: Arc<AtomicBool>,
    status: Arc<Mutex<Status>>,
    /// Until then it stays, even with no live input.
    hold: Arc<Mutex<Option<Instant>>>,
    thread: Option<JoinHandle<()>>,
}

/// How long the virtual pad waits for the real one to be plugged again.
const HOLD: Duration = Duration::from_secs(6);

impl Virtual {
    /// Starts `mode` (does nothing for `None`). `forward` receives the
    /// DS4 game's rumble/lightbar, on the pad's own thread.
    pub fn start(mode: Mode, assets: PathBuf, forward: Arc<ForwardFn>) -> Virtual {
        let stop = Arc::new(AtomicBool::new(false));
        let status = Arc::new(Mutex::new(Status::default()));
        let hold = Arc::new(Mutex::new(None));
        let thread = (mode != Mode::None).then(|| {
            session_env(true);
            let (stop, status, hold) = (stop.clone(), status.clone(), hold.clone());
            thread::Builder::new()
                .name("ds5-virtual".into())
                .spawn(move || run(mode, &assets, &stop, &status, &hold, &*forward))
                .expect("spawn ds5-virtual")
        });
        Virtual { mode, stop, status, hold, thread }
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn status(&self) -> Status {
        self.status.lock().map(|s| s.clone()).unwrap_or_default()
    }

    /// The real pad is about to go for a moment: this one must not go with
    /// it, or the game would be left with none. Its buttons are let go.
    pub fn hold(&self) {
        if let Ok(mut hold) = self.hold.lock() {
            *hold = Some(Instant::now() + HOLD);
        }
    }

    pub fn stop(mut self) {
        self.shutdown();
    }

    fn shutdown(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
            session_env(false);
        }
        let _ = std::fs::remove_file(marker_path());
    }
}

impl Drop for Virtual {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn set_status(status: &Mutex<Status>, running: bool, error: Option<String>) {
    if let Ok(mut s) = status.lock() {
        s.running = running;
        s.error = error;
    }
}

fn write_marker(mode: Mode, on: bool) {
    let path = marker_path();
    if on {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(&path, format!("{} {}", mode.as_str(), std::process::id()));
    } else {
        let _ = std::fs::remove_file(&path);
    }
}

fn run(mode: Mode, assets: &std::path::Path, stop: &AtomicBool, status: &Mutex<Status>, hold: &Mutex<Option<Instant>>, forward: &ForwardFn) {
    let reader = InputReader::start();
    let descriptor = std::fs::read(assets.join("ds4/report_descriptor.bin")).unwrap_or_default();
    let mut pad: Option<Pad> = None;
    let mut last_input = Instant::now() - Duration::from_secs(10);
    let mut retry_at = Instant::now();
    let mut relay = Relay::default();
    while !stop.load(Ordering::Relaxed) {
        match reader.latest() {
            Some(state) => {
                last_input = Instant::now();
                if pad.is_none() && Instant::now() >= retry_at {
                    let created = match mode {
                        Mode::Xbox360 => Xbox360Pad::create().map(Pad::Xbox),
                        Mode::Ds4 => DualShock4::create(&descriptor).map(Pad::Ds4),
                        Mode::None => return,
                    };
                    match created {
                        Ok(p) => {
                            pad = Some(p);
                            write_marker(mode, true);
                            set_status(status, true, None);
                        }
                        Err(e) => {
                            set_status(status, false, Some(format!("Não foi possível criar o controle virtual: {e}")));
                            retry_at = Instant::now() + Duration::from_secs(2);
                        }
                    }
                }
                let failed = match pad.as_mut() {
                    Some(Pad::Xbox(p)) => p.publish(&state).is_err(),
                    Some(Pad::Ds4(p)) => {
                        let failed = p.publish(&state).is_err();
                        for out in p.take_output() {
                            if let Some(out) = relay.pick(out) {
                                forward(Forward::Game(out));
                            }
                        }
                        failed
                    }
                    None => false,
                };
                if failed {
                    pad = None;
                    write_marker(mode, false);
                    set_status(status, false, Some("O controle virtual parou de aceitar eventos; recriando".into()));
                    retry_at = Instant::now() + Duration::from_secs(1);
                }
            }
            None => {
                // No live input: no virtual pad (no stuck buttons).
                let held = hold.lock().is_ok_and(|h| h.is_some_and(|until| Instant::now() < until));
                if held {
                    let still = InputState::default();
                    let _ = match pad.as_mut() {
                        Some(Pad::Xbox(p)) => p.publish(&still),
                        Some(Pad::Ds4(p)) => p.publish(&still),
                        None => Ok(()),
                    };
                } else if pad.is_some() && last_input.elapsed() > Duration::from_millis(500) {
                    pad = None;
                    write_marker(mode, false);
                    set_status(status, false, None);
                }
            }
        }
        if pad.is_none() && relay.finish() {
            forward(Forward::Over);
        }
        thread::sleep(Duration::from_millis(2));
    }
    drop(pad);
    write_marker(mode, false);
    if relay.finish() {
        forward(Forward::Over);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modes_round_trip() {
        for m in [Mode::None, Mode::Xbox360, Mode::Ds4] {
            assert_eq!(Mode::parse(m.as_str()), m);
        }
        assert_eq!(Mode::parse("ps9"), Mode::None);
    }

    #[test]
    fn the_colour_the_kernel_starts_with_is_not_forwarded() {
        let light = |c| Ds4Output { lightbar: Some(c), rumble: None };
        let mut relay = Relay::default();
        // The rumble in the same report still goes.
        let first = Ds4Output { rumble: Some((0, 0)), ..light((0, 0, 0x40)) };
        assert_eq!(relay.pick(first), Some(Ds4Output { rumble: Some((0, 0)), lightbar: None }));
        assert_eq!(relay.pick(light((9, 8, 7))), Some(light((9, 8, 7))));
        assert_eq!(relay.pick(light((9, 8, 7))), None, "repeated");
        // Chosen by the game now, even if it is the same blue.
        assert_eq!(relay.pick(light((0, 0, 0x40))), Some(light((0, 0, 0x40))));
    }

    #[test]
    fn a_new_pad_starts_over() {
        let mut relay = Relay::default();
        assert!(!relay.finish(), "nothing to undo");
        let rumble = Ds4Output { rumble: Some((10, 200)), lightbar: None };
        assert!(relay.pick(rumble).is_some());
        assert!(relay.finish());
        assert!(!relay.finish(), "once");
        assert!(relay.pick(rumble).is_some(), "not taken for a repeat");
    }

    #[test]
    fn native_is_always_available() {
        assert!(unavailable(Mode::None, std::path::Path::new("/nao/existe")).is_none());
    }
}
