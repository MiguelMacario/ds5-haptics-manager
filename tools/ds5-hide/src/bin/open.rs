//! `ds5-open <hidrawN> <ro|rw> <block|nonblock>`: opens a **hidden** node of
//! the DualSense and passes the descriptor back over the socket on stdin.
//!
//! Installed setgid to the hiding group. The app does not run setgid
//! itself: that would hand the group to everything it starts.
//!
//! It takes a device name, never a path, and only hands over what the
//! hiding put in its group -- checked on the open descriptor, so swapping
//! the file between the check and the use changes nothing.

use std::fs::OpenOptions;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt};
use std::process::ExitCode;

fn is_hidraw_name(name: &str) -> bool {
    name.strip_prefix("hidraw").is_some_and(|n| (1..=4).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_digit()))
}

fn run(args: &[String]) -> Result<(), String> {
    let [name, mode, blocking] = args else {
        return Err("uso: ds5-open <hidrawN> <ro|rw> <block|nonblock>".into());
    };
    if !is_hidraw_name(name) || !matches!(mode.as_str(), "ro" | "rw") || !matches!(blocking.as_str(), "block" | "nonblock") {
        return Err("argumentos inválidos".into());
    }
    // SAFETY: both calls only read this process's credentials.
    let (real, group) = unsafe { (libc::getgid(), libc::getegid()) };
    if real == group {
        return Err("não está instalado setgid — rode ./install.sh --hide".into());
    }
    let mut flags = libc::O_NOFOLLOW | libc::O_NOCTTY;
    if blocking == "nonblock" {
        flags |= libc::O_NONBLOCK;
    }
    let file = OpenOptions::new()
        .read(true)
        .write(mode == "rw")
        .custom_flags(flags)
        .open(format!("/dev/{name}"))
        .map_err(|e| format!("/dev/{name}: {e}"))?;
    let meta = file.metadata().map_err(|e| e.to_string())?;
    if !meta.file_type().is_char_device() || meta.gid() != group {
        return Err(format!("/dev/{name} não é um nó escondido"));
    }
    ds5::hide::send_fd(libc::STDIN_FILENO, file.as_raw_fd()).map_err(|e| format!("socket: {e}"))
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("ds5-open: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_hidraw_names_are_accepted() {
        for good in ["hidraw0", "hidraw12"] {
            assert!(is_hidraw_name(good));
        }
        for bad in ["hidraw", "hidraw1/../sda", "../hidraw1", "/dev/hidraw1", "sda", "hidraw12345", "hidraw1 "] {
            assert!(!is_hidraw_name(bad), "{bad}");
        }
    }

    #[test]
    fn without_setgid_it_refuses() {
        let args = ["hidraw0", "ro", "block"].map(String::from);
        assert!(run(&args).unwrap_err().contains("setgid"));
    }
}
