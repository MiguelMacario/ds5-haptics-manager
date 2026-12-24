//! The dongle's settings in files: what the user exports, and the copies the
//! app keeps by itself (same format as the Python app's).
//!
//! The dongle forgets everything when a new firmware is written to it (see
//! "Vibração do próprio jogo" in the docs). So a copy is kept whenever the settings
//! change, and settings that went back to the factory's are noticed.

use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use ds5::dongle::{self, Config, Layout};
use serde_json::{json, Value};

use crate::paths;

/// The app sets this one by itself (`Service::align_dongle_with_role`): it
/// does not tell the user's settings from the factory's.
pub const AUTO_HAPTICS: &str = "auto_haptics_enable";

/// What the settings in the dongle are, next to the newest copy.
#[derive(Debug, PartialEq)]
pub enum Found {
    /// Nothing to do.
    Known,
    /// Worth a copy.
    New,
    /// Back to the factory's, and the copy has others.
    Lost(PathBuf),
}

/// The dongle stores whole numbers and one `f32` in steps of 0.01.
pub fn same_value(a: f64, b: f64) -> bool {
    (a - b).abs() < 0.004
}

fn same(a: &Config, b: &Config, but: Option<&str>) -> bool {
    a.iter().filter(|(key, _)| Some(key.as_str()) != but).all(|(key, v)| b.get(key).is_some_and(|w| same_value(*v, *w)))
}

pub fn judge(dir: &Path, layout: Layout, now: &Config) -> Found {
    let factory = layout.defaults();
    let newest = newest(dir).and_then(|path| Some((import(&std::fs::read_to_string(&path).ok()?, layout, now).ok()?.0, path)));
    match newest {
        None => Found::New,
        Some((copy, _)) if same(now, &copy, None) => Found::Known,
        Some((copy, path)) if same(now, &factory, Some(AUTO_HAPTICS)) && !same(&copy, &factory, Some(AUTO_HAPTICS)) => Found::Lost(path),
        Some(_) => Found::New,
    }
}

/// Keeps a copy, unless the newest one is the same, and only the newest
/// [`paths::DONGLE_BACKUP_KEEP`].
pub fn keep(dir: &Path, layout: Layout, config: &Config, firmware: Option<&str>) -> io::Result<()> {
    if judge(dir, layout, config) == Found::Known {
        return Ok(());
    }
    std::fs::create_dir_all(dir)?;
    let stamp = paths::stamp();
    // Two in the same second must not be one.
    let free = (1..).map(|n| dir.join(if n == 1 { format!("dongle-{stamp}.json") } else { format!("dongle-{stamp}-{n}.json") })).find(|p| !p.exists());
    write(&free.expect("endless"), layout, config, firmware)?;
    for old in files(dir, "dongle-").into_iter().skip(paths::DONGLE_BACKUP_KEEP) {
        let _ = std::fs::remove_file(old);
    }
    Ok(())
}

fn newest(dir: &Path) -> Option<PathBuf> {
    files(dir, "dongle-").into_iter().next()
}

/// The `.json` files of `dir` whose name starts with `prefix`, newest first.
pub fn files(dir: &Path, prefix: &str) -> Vec<PathBuf> {
    let mut found: Vec<(SystemTime, PathBuf)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with(prefix) && n.ends_with(".json")))
        .map(|p| (modified(&p), p))
        .collect();
    found.sort_by(|a, b| b.cmp(a));
    found.into_iter().map(|(_, p)| p).collect()
}

pub fn modified(path: &Path) -> SystemTime {
    std::fs::metadata(path).and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH)
}

/// When a copy was made: `"24/12/2026 às 16:00"`.
pub fn when(path: &Path) -> Option<String> {
    let payload: Value = serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
    let s = payload["saved_at"].as_str().filter(|s| s.len() == 15 && s.is_ascii())?;
    Some(format!("{}/{}/{} às {}:{}", &s[6..8], &s[4..6], &s[..4], &s[9..11], &s[11..13]))
}

pub fn write(path: &Path, layout: Layout, config: &Config, firmware: Option<&str>) -> io::Result<()> {
    let payload = json!({
        "version": 1,
        "app": "ds5-haptics-manager",
        "saved_at": paths::stamp(),
        "model": "DualSense",
        "firmware": firmware,
        "layout": layout.size(),
        "config": config,
    });
    paths::write_atomic(path, &serde_json::to_string_pretty(&payload)?)
}

/// A file over `current`. Values saved under another layout are translated,
/// so a field is never read with the wrong meaning. What the file does not
/// say stays as it is; the note says so.
pub fn import(text: &str, layout: Layout, current: &Config) -> Result<(Config, Option<String>), String> {
    let payload: Value = serde_json::from_str(text).map_err(|e| format!("Arquivo inválido: {e}"))?;
    let config = payload.get("config").and_then(Value::as_object).ok_or("O arquivo não parece uma configuração de dongle")?;
    let mut values: Config = config.iter().filter_map(|(k, v)| v.as_f64().or(v.as_bool().map(|b| b as u8 as f64)).map(|f| (k.clone(), f))).collect();
    let saved_layout = payload.get("layout").and_then(Value::as_u64).and_then(|n| Layout::for_body(n as usize));
    // Files without a layout: guess the old format from its marker field.
    let from = saved_layout.unwrap_or(if values.contains_key("disable_inactive_disconnect") { Layout::V2 } else { layout });
    if from != layout {
        values = dongle::translate(&values, layout);
    }
    let known = layout.field_names();
    values.retain(|k, _| known.contains(&k.as_str()));
    if values.is_empty() {
        return Err("O arquivo não tem nenhum campo conhecido".into());
    }
    let mut merged = current.clone();
    merged.extend(values);
    let note = (from != layout).then(|| format!("O arquivo era de outro firmware ({} bytes); campos que mudaram de sentido ficaram como estavam.", from.size()));
    Ok((dongle::clamp(&merged, layout), note))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(changes: &[(&str, f64)]) -> Config {
        let mut c = Layout::V3.defaults();
        c.extend(changes.iter().map(|(k, v)| (k.to_string(), *v)));
        c
    }

    fn dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ds5-copies-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn settings_lost_to_a_new_firmware_are_noticed() {
        let dir = dir("lost");
        let (mine, factory) = (with(&[("haptics_gain", 1.4), (AUTO_HAPTICS, 1.0)]), Layout::V3.defaults());
        assert_eq!(judge(&dir, Layout::V3, &mine), Found::New, "the first time");
        keep(&dir, Layout::V3, &mine, Some("v0.7.2")).unwrap();
        assert_eq!(judge(&dir, Layout::V3, &mine), Found::Known);
        assert!(matches!(judge(&dir, Layout::V3, &factory), Found::Lost(_)));
        // The app itself sets this one, before or after.
        assert!(matches!(judge(&dir, Layout::V3, &with(&[(AUTO_HAPTICS, 1.0)])), Found::Lost(_)));
        assert_eq!(judge(&dir, Layout::V3, &with(&[("haptics_gain", 1.2)])), Found::New, "changed, not lost");
        // Once the user wants the factory's, they are theirs.
        keep(&dir, Layout::V3, &factory, None).unwrap();
        assert_eq!(judge(&dir, Layout::V3, &factory), Found::Known);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn nobody_loses_what_was_the_factorys_already() {
        let dir = dir("factory");
        keep(&dir, Layout::V3, &with(&[(AUTO_HAPTICS, 1.0)]), None).unwrap();
        assert_eq!(judge(&dir, Layout::V3, &Layout::V3.defaults()), Found::New);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn copies_of_the_same_second_stay_apart_and_the_oldest_go() {
        let dir = dir("many");
        for gain in 0..15 {
            keep(&dir, Layout::V3, &with(&[("auto_haptics_gain", gain as f64)]), None).unwrap();
            keep(&dir, Layout::V3, &with(&[("auto_haptics_gain", gain as f64)]), None).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(12)); // their order is the clock's
        }
        let kept = files(&dir, "dongle-");
        assert_eq!(kept.len(), paths::DONGLE_BACKUP_KEEP);
        let gain = |p: &PathBuf| import(&std::fs::read_to_string(p).unwrap(), Layout::V3, &Config::new()).unwrap().0["auto_haptics_gain"];
        assert_eq!((gain(&kept[0]), gain(&kept[9])), (14.0, 5.0));
        assert!(when(&kept[0]).unwrap().contains(" às "));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn importing_leaves_what_the_file_cannot_say_as_it_is() {
        let current = with(&[("speaker_volume", 77.0), ("headset_volume", 66.0), ("trigger_reduce", 4.0)]);
        let mut old = Layout::V2.defaults();
        old.insert("haptics_gain".into(), 1.6);
        let file = json!({"layout": Layout::V2.size(), "config": old}).to_string();
        let (config, note) = import(&file, Layout::V3, &current).unwrap();
        assert_eq!((config["speaker_volume"], config["headset_volume"], config["trigger_reduce"], config["haptics_gain"]), (77.0, 66.0, 4.0, 1.6));
        assert!(note.is_some());
        assert!(import(r#"{"config": {"nada": 1}, "layout": 1}"#, Layout::V3, &current).is_err());
    }
}
