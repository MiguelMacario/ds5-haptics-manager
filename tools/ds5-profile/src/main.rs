//! `ds5-profile`: apply a profile around a command -- for Steam.
//!
//! In a game's launch options:
//!
//!     ds5-profile "Resident Evil 4" -- %command%
//!
//! Asks the running app to apply the profile, runs the game, and asks for
//! `restore` when the game exits -- also on Ctrl+C or SIGTERM. Without
//! `-- command` it only switches the profile.
//!
//! It talks to the app over the same local UDP port as the DSX bridge
//! instead of driving the controller itself: two processes writing to the
//! device at once is how you get a half-applied profile.

use std::net::UdpSocket;
use std::process::{Command, ExitCode};
use std::sync::atomic::{AtomicI32, Ordering};

use ds5_service::profiles::ProfileStore;
use ds5_service::settings::SettingsStore;

const USAGE: &str = "\
uso: ds5-profile [NOME] [--restore | --list] [--no-restore] [--no-hide] [-- COMANDO...]

  ds5-profile \"Resident Evil 4\" -- %command%   aplica, roda o jogo e restaura no fim
  ds5-profile \"Resident Evil 4\"                só troca o perfil
  ds5-profile --restore                         volta aos ajustes padrão
  ds5-profile --list                            perfis salvos";

/// The DualSense as SDL names it, and the variable that hides it.
/// The DualSense and the DualSense Edge.
const DUALSENSE_SDL_IDS: [&str; 2] = ["0x054c/0x0ce6", "0x054c/0x0df2"];
const SDL_IGNORE_VAR: &str = "SDL_GAMECONTROLLER_IGNORE_DEVICES";

static SIGNAL: AtomicI32 = AtomicI32::new(0);

extern "C" fn on_signal(signal: libc::c_int) {
    SIGNAL.store(signal, Ordering::Relaxed);
}

fn send(message: &str) -> bool {
    let (host, port) = SettingsStore::open().udp_endpoint();
    match UdpSocket::bind(("127.0.0.1", 0)).and_then(|s| s.send_to(message.as_bytes(), (host.as_str(), port))) {
        Ok(_) => true,
        Err(e) => {
            eprintln!("ds5-profile: não consegui falar com o app ({e})");
            false
        }
    }
}

/// Is there a replacement pad right now? Hiding the DualSense from the game
/// without one leaves the game with no controller at all.
fn hide_wanted() -> bool {
    // The app's virtual pad: a marker "<mode> <pid>" with a live pid.
    let runtime = std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/tmp".into());
    let marker = std::path::Path::new(&runtime).join("ds5-haptics-manager/virtual-pad");
    if let Ok(text) = std::fs::read_to_string(marker) {
        let mut parts = text.split_whitespace();
        let mode = parts.next().unwrap_or("none");
        let pid = parts.next().and_then(|p| p.parse::<i32>().ok());
        // SAFETY: kill(pid, 0) only checks that the process exists.
        if mode != "none" && pid.is_some_and(|p| unsafe { libc::kill(p, 0) } == 0) {
            return true;
        }
    }
    // controller-manager's gate.
    std::path::Path::new("/run/controller-manager/gated").exists()
}

/// The SDL ignore list with the DualSense in it, keeping what was there.
fn ignoring_dualsense(list: &str) -> String {
    let mut ids: Vec<&str> = list.split(',').filter(|d| !d.is_empty()).collect();
    for id in DUALSENSE_SDL_IDS {
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    ids.join(",")
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (ours, command) = match args.iter().position(|a| a == "--") {
        Some(i) => (&args[..i], args[i + 1..].to_vec()),
        None => (&args[..], Vec::new()),
    };
    let flag = |f: &str| ours.iter().any(|a| a == f);
    if flag("-h") || flag("--help") {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    if flag("--list") {
        let store = ProfileStore::open();
        if let Some(e) = &store.load_error {
            eprintln!("ds5-profile: {e}");
        }
        for name in store.names() {
            println!("{name}");
        }
        return ExitCode::SUCCESS;
    }
    if flag("--restore") {
        return if send("restore") { ExitCode::SUCCESS } else { ExitCode::FAILURE };
    }
    let name = ours.iter().filter(|a| !a.starts_with("--")).cloned().collect::<Vec<_>>().join(" ");
    if !name.is_empty() {
        send(&format!("profile {name}"));
    }
    if command.is_empty() {
        return if name.is_empty() {
            eprintln!("{USAGE}");
            ExitCode::from(2)
        } else {
            ExitCode::SUCCESS
        };
    }

    // A handler (not SIG_IGN, which the game would inherit across exec)
    // keeps us alive to send `restore` when the game is interrupted.
    // SAFETY: installing a handler that only stores to an atomic.
    unsafe {
        libc::signal(libc::SIGINT, on_signal as *const () as libc::sighandler_t);
        libc::signal(libc::SIGTERM, on_signal as *const () as libc::sighandler_t);
    }
    let mut child = Command::new(&command[0]);
    child.args(&command[1..]);
    if !flag("--no-hide") && hide_wanted() {
        child.env(SDL_IGNORE_VAR, ignoring_dualsense(&std::env::var(SDL_IGNORE_VAR).unwrap_or_default()));
    }
    let status = child.status();
    if !flag("--no-restore") {
        send("restore");
    }
    if SIGNAL.load(Ordering::Relaxed) != 0 {
        return ExitCode::from(130);
    }
    match status {
        Ok(s) => ExitCode::from(s.code().unwrap_or(1).clamp(0, 255) as u8),
        Err(e) => {
            eprintln!("ds5-profile: não consegui rodar {}: {e}", command[0]);
            ExitCode::from(127)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ignore_list_keeps_what_was_there() {
        assert_eq!(ignoring_dualsense(""), "0x054c/0x0ce6,0x054c/0x0df2");
        assert_eq!(ignoring_dualsense("0x1/0x2,0x054c/0x0ce6"), "0x1/0x2,0x054c/0x0ce6,0x054c/0x0df2");
    }
}
