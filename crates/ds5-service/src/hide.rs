//! Turning the hiding of the DualSense on and off (see [`ds5::hide`]).
//!
//! Hiding without a replacement leaves the game with no controller at all,
//! so every rule here leans towards showing: [`decide`] only starts hiding
//! with a virtual pad already running, and shows as soon as any reason to
//! hide is gone.

use std::path::{Path, PathBuf};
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

/// Other programs of this user holding one of the pad's nodes open. Hiding
/// does not close what is already open: they must be restarted.
pub fn holders() -> Vec<String> {
    let nodes: Vec<PathBuf> = pad::pad_nodes().into_iter().map(|n| n.dev).collect();
    holders_in(Path::new("/proc"), &nodes, std::process::id())
}

fn holders_in(proc: &Path, nodes: &[PathBuf], me: u32) -> Vec<String> {
    let mut names = Vec::new();
    for entry in std::fs::read_dir(proc).into_iter().flatten().flatten() {
        let Some(pid) = entry.file_name().to_string_lossy().parse::<u32>().ok().filter(|p| *p != me) else { continue };
        // Other users' processes are unreadable; they are not games.
        let Ok(fds) = std::fs::read_dir(entry.path().join("fd")) else { continue };
        if fds.flatten().any(|fd| std::fs::read_link(fd.path()).is_ok_and(|target| nodes.contains(&target))) {
            let name = std::fs::read_to_string(entry.path().join("comm")).unwrap_or_default().trim().to_string();
            names.push(if name.is_empty() { pid.to_string() } else { name });
        }
    }
    names.sort();
    names.dedup();
    names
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

    #[test]
    fn the_programs_holding_the_pad_are_named() {
        let root = std::env::temp_dir().join(format!("ds5-holders-{}", std::process::id()));
        let node = PathBuf::from("/dev/hidraw8");
        for (pid, name, target) in [(10, "steam", "/dev/hidraw8"), (11, "bash", "/dev/null"), (12, "ds5-app", "/dev/hidraw8")] {
            let dir = root.join(pid.to_string());
            std::fs::create_dir_all(dir.join("fd")).unwrap();
            std::fs::write(dir.join("comm"), format!("{name}\n")).unwrap();
            std::os::unix::fs::symlink(target, dir.join("fd/3")).unwrap();
        }
        assert_eq!(holders_in(&root, &[node], 12), ["steam"]);
        std::fs::remove_dir_all(&root).ok();
    }
}
