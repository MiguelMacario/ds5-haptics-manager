//! Where things live. The same files as the Python app, so both can run
//! against the same configuration while the Rust version catches up.

use std::path::PathBuf;

pub fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/tmp"))
}

pub fn config_dir() -> PathBuf {
    home().join(".config")
}

pub fn settings_file() -> PathBuf {
    config_dir().join("ds5_haptics_settings.json")
}

pub fn profiles_file() -> PathBuf {
    config_dir().join("ds5_haptics_rules.json")
}

/// The user's SteamGridDB key.
pub fn grid_key_file() -> PathBuf {
    config_dir().join("ds5_haptics_steamgriddb.key")
}

/// Covers that can be downloaded again.
pub fn covers_dir() -> PathBuf {
    home().join(".cache/ds5-haptics-manager/covers")
}

pub fn log_file() -> PathBuf {
    config_dir().join("ds5_haptics_manager.log")
}

pub fn dongle_backup_dir() -> PathBuf {
    config_dir().join("ds5_dongle_backups")
}

pub const DONGLE_BACKUP_KEEP: usize = 10;

/// Writes `contents` to `path` atomically (temp file + rename).
pub fn write_atomic(path: &std::path::Path, contents: &str) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    std::fs::write(&tmp, contents)?;
    std::fs::rename(&tmp, path)
}

/// `HH:MM:SS` in local time.
pub fn clock() -> String {
    let (h, m, s) = local_hms();
    format!("{h:02}:{m:02}:{s:02}")
}

/// `YYYYmmdd-HHMMSS` in local time, for file names.
pub fn stamp() -> String {
    let t = local_tm();
    format!(
        "{:04}{:02}{:02}-{:02}{:02}{:02}",
        t.tm_year + 1900, t.tm_mon + 1, t.tm_mday, t.tm_hour, t.tm_min, t.tm_sec
    )
}

fn local_tm() -> libc::tm {
    // SAFETY: time() and localtime_r() with valid pointers; tm is plain data.
    unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&now, &mut tm);
        tm
    }
}

fn local_hms() -> (i32, i32, i32) {
    let t = local_tm();
    (t.tm_hour, t.tm_min, t.tm_sec)
}
