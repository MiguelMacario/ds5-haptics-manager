//! Turning the hiding of the DualSense on and off (see [`ds5::hide`]).
//!
//! Hiding without a replacement leaves the game with no controller at all,
//! so every rule here leans towards showing: [`decide`] only starts hiding
//! with a virtual pad already running, and shows as soon as any reason to
//! hide is gone.

use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use ds5::hide as pad;

/// Enough for the helper's own udev waits; `pkexec` may also ask for a
/// password when the session is not the active one.
const TIMEOUT: Duration = Duration::from_secs(30);

/// What the UI shows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HideInfo {
    /// The user's switch.
    pub enabled: bool,
    pub installed: bool,
    /// Hiding is in force right now.
    pub armed: bool,
    pub error: Option<String>,
}

/// The inputs of the decision, so it can be tested without a system.
#[derive(Debug, Clone, Copy, Default)]
pub struct Situation {
    pub wanted: bool,
    /// A virtual mode is selected.
    pub mode_on: bool,
    /// The virtual pad exists right now.
    pub pad_running: bool,
    /// The virtual pad could not be created.
    pub pad_failed: bool,
    pub armed: bool,
    /// The last attempt to hide failed: wait for the user to try again.
    pub gave_up: bool,
}

/// `Some(true)` = hide now, `Some(false)` = show now, `None` = leave it.
pub fn decide(s: Situation) -> Option<bool> {
    if s.armed {
        // The virtual pad goes away while the DualSense sleeps and comes
        // back with it. Showing in between would hand the game the real
        // pad on every reconnect.
        return (!s.wanted || !s.mode_on || s.pad_failed).then_some(false);
    }
    (s.wanted && s.mode_on && s.pad_running && !s.gave_up).then_some(true)
}

pub fn set_hidden(hidden: bool) -> Result<(), String> {
    run("pkexec", pad::HELPER, if hidden { "hide" } else { "show" })
}

fn run(pkexec: &str, helper: &str, verb: &str) -> Result<(), String> {
    let mut child = Command::new(pkexec)
        .args([helper, verb])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("pkexec: {e}"))?;
    let deadline = Instant::now() + TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("o ajudante não respondeu a tempo".into());
            }
        }
    };
    if status.success() {
        return Ok(());
    }
    let mut detail = String::new();
    if let Some(mut pipe) = child.stderr.take() {
        let _ = std::io::Read::read_to_string(&mut pipe, &mut detail);
    }
    Err(match (status.code(), detail.trim()) {
        (Some(126), _) => "autorização negada".into(),
        (Some(127), "") => format!("{helper} não encontrado"),
        (_, "") => "erro sem detalhe".into(),
        (_, text) => text.to_string(),
    })
}

/// Other programs of this user that still hold the pad after the hiding.
pub fn holders() -> Vec<String> {
    pad::holders(&pad::pad_nodes(), &[std::process::id()])
}

#[cfg(test)]
mod tests {
    use super::*;

    const READY: Situation = Situation { wanted: true, mode_on: true, pad_running: true, pad_failed: false, armed: false, gave_up: false };

    #[test]
    fn it_only_hides_with_a_virtual_pad_running() {
        assert_eq!(decide(READY), Some(true));
        assert_eq!(decide(Situation { pad_running: false, ..READY }), None);
        assert_eq!(decide(Situation { mode_on: false, pad_running: false, ..READY }), None);
        assert_eq!(decide(Situation { wanted: false, ..READY }), None);
    }

    #[test]
    fn it_shows_when_any_reason_is_gone() {
        let hidden = Situation { armed: true, ..READY };
        assert_eq!(decide(hidden), None);
        assert_eq!(decide(Situation { wanted: false, ..hidden }), Some(false));
        assert_eq!(decide(Situation { mode_on: false, ..hidden }), Some(false));
        assert_eq!(decide(Situation { pad_running: false, pad_failed: true, ..hidden }), Some(false));
    }

    #[test]
    fn a_sleeping_pad_does_not_flap() {
        assert_eq!(decide(Situation { armed: true, pad_running: false, ..READY }), None);
    }

    #[test]
    fn a_failure_is_not_retried_in_a_loop() {
        assert_eq!(decide(Situation { gave_up: true, ..READY }), None);
        // But showing is always attempted.
        assert_eq!(decide(Situation { gave_up: true, armed: true, wanted: false, ..READY }), Some(false));
    }

    #[test]
    fn helper_failures_are_explained() {
        assert!(run("/nao/existe/pkexec", "x", "hide").unwrap_err().contains("pkexec"));
        assert_eq!(run("false", "x", "hide").unwrap_err(), "erro sem detalhe");
        assert!(run("true", "x", "hide").is_ok());
    }
}
