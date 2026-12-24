//! Per-game profiles in `~/.config/ds5_haptics_rules.json`:
//! `{ "<game name>": profile }`, each deep-merged over [`default_profile`].
//!
//! The file is hand-editable, so its shape is not trusted: a file that is
//! not an object (the V1 app wrote a list) or not JSON at all is copied to
//! `<file>.bak-<epoch>` -- once, not on every start -- and the app runs with
//! no profiles instead of overwriting the user's data.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use ds5::dongle::Config;
use ds5::presets;
use serde_json::{json, Map, Value};

use crate::paths;
use crate::settings::{Settings, AUDIO_MODES, AUDIO_TARGETS};
use crate::virtual_mode::Mode;

/// Keys older versions wrote that mean nothing now.
const DEAD_KEYS: [&str; 1] = ["haptics"];

pub fn default_profile() -> Value {
    json!({
        "lightbar": {"enabled": true, "color": [89, 180, 250], "brightness": 100},
        "triggers": {"L2": "off", "R2": "off"},
        "udp": true,
        "dongle": {"enabled": false, "settings": {}},
    })
}

/// A lightbar choice: colour, brightness (0..=100) and whether it is on.
pub type Light = ([u8; 3], u8, bool);

/// The triggers that react to sound, as in [`Settings`].
#[derive(Debug, Clone, PartialEq)]
pub struct AudioTriggers {
    pub enabled: bool,
    pub target: String,
    pub mode: String,
    pub sensitivity: u8,
    pub intensity: u8,
    pub bands: bool,
}

impl AudioTriggers {
    pub fn of(s: &Settings) -> AudioTriggers {
        AudioTriggers {
            enabled: s.audio_triggers_enabled,
            target: s.audio_triggers_target.clone(),
            mode: s.audio_triggers_mode.clone(),
            sensitivity: s.audio_triggers_sensitivity,
            intensity: s.audio_triggers_intensity,
            bands: s.audio_bands_enabled,
        }
    }

    pub fn put_on(&self, s: &mut Settings) {
        s.audio_triggers_enabled = self.enabled;
        s.audio_triggers_target = self.target.clone();
        s.audio_triggers_mode = self.mode.clone();
        s.audio_triggers_sensitivity = self.sensitivity;
        s.audio_triggers_intensity = self.intensity;
        s.audio_bands_enabled = self.bands;
    }
}

/// What a profile changes. `None` leaves what the user has: older files do
/// not say everything.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Profile {
    pub light: Option<Light>,
    /// Preset ids of L2 and R2.
    pub triggers: Option<(String, String)>,
    pub player_leds: Option<bool>,
    pub audio: Option<AudioTriggers>,
    pub virtual_mode: Option<Mode>,
    pub dongle: Option<Config>,
    /// The game talks to the DSX bridge.
    pub udp: bool,
}

impl Profile {
    /// From the file, which people edit: what is missing or invalid comes
    /// from the user's settings, or is left out.
    pub fn from_value(v: &Value, settings: &Settings) -> Profile {
        let light = v["lightbar"].is_object().then(|| {
            let l = &v["lightbar"];
            let color = l["color"]
                .as_array()
                .filter(|a| a.len() == 3)
                .map(|a| [0, 1, 2].map(|i| a[i].as_u64().unwrap_or(0).min(255) as u8))
                .unwrap_or(settings.lightbar_color);
            let brightness = l["brightness"].as_u64().map(|b| b.min(100) as u8).unwrap_or(settings.lightbar_brightness);
            (color, brightness, l["enabled"].as_bool().unwrap_or(true))
        });
        let triggers = v["triggers"].is_object().then(|| {
            let preset = |key: &str| v["triggers"][key].as_str().filter(|id| presets::get(id).is_some()).unwrap_or(presets::DEFAULT).to_string();
            (preset("L2"), preset("R2"))
        });
        let audio = v["audio_triggers"].is_object().then(|| {
            let (a, own) = (&v["audio_triggers"], AudioTriggers::of(settings));
            let choice = |key: &str, allowed: &[&str], own: String| a[key].as_str().filter(|c| allowed.contains(c)).map_or(own, str::to_string);
            let percent = |key: &str, own: u8| a[key].as_u64().map_or(own, |n| n.min(100) as u8);
            AudioTriggers {
                enabled: a["enabled"].as_bool().unwrap_or(false),
                target: choice("target", &AUDIO_TARGETS, own.target),
                mode: choice("mode", &AUDIO_MODES, own.mode),
                sensitivity: percent("sensitivity", own.sensitivity),
                intensity: percent("intensity", own.intensity),
                bands: a["bands"].as_bool().unwrap_or(own.bands),
            }
        });
        let dongle = v.get("dongle").filter(|d| d["enabled"].as_bool() == Some(true)).and_then(|d| {
            Some(d["settings"].as_object()?.iter().filter_map(|(k, v)| v.as_f64().map(|f| (k.clone(), f))).collect())
        });
        Profile {
            light,
            triggers,
            player_leds: v["player_leds"]["enabled"].as_bool(),
            audio,
            virtual_mode: v["virtual_mode"].as_str().map(Mode::parse),
            dongle,
            udp: v["udp"].as_bool() == Some(true),
        }
    }

    pub fn to_value(&self) -> Value {
        let mut v = json!({ "udp": self.udp });
        if let Some((color, brightness, enabled)) = self.light {
            v["lightbar"] = json!({"enabled": enabled, "color": color, "brightness": brightness});
        }
        if let Some((l2, r2)) = &self.triggers {
            v["triggers"] = json!({"L2": l2, "R2": r2});
        }
        if let Some(on) = self.player_leds {
            v["player_leds"] = json!({ "enabled": on });
        }
        if let Some(a) = &self.audio {
            v["audio_triggers"] = json!({
                "enabled": a.enabled, "target": a.target, "mode": a.mode,
                "sensitivity": a.sensitivity, "intensity": a.intensity, "bands": a.bands,
            });
        }
        if let Some(mode) = self.virtual_mode {
            v["virtual_mode"] = mode.as_str().into();
        }
        if let Some(config) = &self.dongle {
            v["dongle"] = json!({"enabled": true, "settings": config});
        }
        v
    }
}

pub struct ProfileStore {
    path: PathBuf,
    profiles: BTreeMap<String, Map<String, Value>>,
    /// Shown to the user when the file could not be used.
    pub load_error: Option<String>,
}

impl ProfileStore {
    pub fn open() -> ProfileStore {
        ProfileStore::at(paths::profiles_file())
    }

    pub fn at(path: PathBuf) -> ProfileStore {
        let mut store = ProfileStore { path, profiles: BTreeMap::new(), load_error: None };
        store.load();
        store
    }

    /// (Re)reads the file. Profiles may have been created by the CLI or the
    /// Python app since the last read. A file that cannot be used leaves the
    /// profiles already in memory alone.
    ///
    /// Returns whether the file may be written over: what it holds is in
    /// memory now, or was copied aside.
    pub fn load(&mut self) -> bool {
        self.load_error = None;
        let text = match std::fs::read_to_string(&self.path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                self.profiles.clear();
                return true;
            }
            Err(e) => {
                self.load_error = Some(format!("Arquivo de perfis ilegível: {e}"));
                return quarantine(&self.path).is_some();
            }
        };
        match serde_json::from_str::<Value>(&text) {
            Ok(Value::Object(data)) => {
                self.profiles.clear();
                for (name, profile) in data {
                    if let Value::Object(mut profile) = profile {
                        for key in DEAD_KEYS {
                            profile.remove(key);
                        }
                        self.profiles.insert(name, profile);
                    }
                }
                true
            }
            Ok(other) => {
                let backup = quarantine(&self.path);
                self.load_error = Some(format!(
                    "O arquivo de perfis estava num formato antigo ({}). Uma cópia foi guardada em {}.",
                    kind(&other),
                    backup.as_deref().map(|p| p.display().to_string()).unwrap_or_else(|| "lugar nenhum".into())
                ));
                backup.is_some()
            }
            Err(e) => {
                self.load_error = Some(format!("Arquivo de perfis ilegível: {e}"));
                quarantine(&self.path).is_some()
            }
        }
    }

    /// Before a change: the file as it is now, so that saving never erases
    /// a profile another program wrote meanwhile.
    fn refresh(&mut self) -> std::io::Result<()> {
        if self.load() {
            return Ok(());
        }
        Err(std::io::Error::other("o arquivo de perfis não pôde ser lido nem copiado; nada foi mudado"))
    }

    fn save(&self) -> std::io::Result<()> {
        let data: Map<String, Value> =
            self.profiles.iter().map(|(k, v)| (k.clone(), Value::Object(v.clone()))).collect();
        paths::write_atomic(&self.path, &serde_json::to_string_pretty(&Value::Object(data))?)
    }

    /// The saved profile merged over the default (default if none).
    pub fn get(&self, name: &str) -> Value {
        let mut profile = default_profile();
        if let Some(saved) = self.profiles.get(name) {
            deep_merge(&mut profile, &Value::Object(saved.clone()));
        }
        profile
    }

    pub fn contains(&self, name: &str) -> bool {
        self.profiles.contains_key(name)
    }

    pub fn set(&mut self, name: &str, profile: Value) -> std::io::Result<()> {
        self.refresh()?;
        let mut profile = match profile {
            Value::Object(m) => m,
            _ => Map::new(),
        };
        for key in DEAD_KEYS {
            profile.remove(key);
        }
        self.profiles.insert(name.to_string(), profile);
        self.save()
    }

    pub fn delete(&mut self, name: &str) -> std::io::Result<()> {
        self.refresh()?;
        if self.profiles.remove(name).is_some() {
            self.save()?;
        }
        Ok(())
    }

    pub fn names(&self) -> Vec<String> {
        self.profiles.keys().cloned().collect()
    }
}

fn kind(v: &Value) -> &'static str {
    match v {
        Value::Array(_) => "lista",
        Value::String(_) => "texto",
        Value::Number(_) => "número",
        Value::Bool(_) => "booleano",
        Value::Null => "nulo",
        Value::Object(_) => "objeto",
    }
}

/// Copies an unusable file aside, unless an identical copy already exists.
pub(crate) fn quarantine(path: &Path) -> Option<PathBuf> {
    let content = std::fs::read(path).ok()?;
    let dir = path.parent()?;
    let prefix = format!("{}.bak-", path.file_name()?.to_string_lossy());
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            if entry.file_name().to_string_lossy().starts_with(&prefix)
                && std::fs::read(entry.path()).ok().as_deref() == Some(&content[..])
            {
                return Some(entry.path());
            }
        }
    }
    let epoch = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let backup = dir.join(format!("{prefix}{epoch}"));
    std::fs::write(&backup, &content).ok()?;
    Some(backup)
}

pub fn deep_merge(base: &mut Value, extra: &Value) {
    match (base, extra) {
        (Value::Object(base), Value::Object(extra)) => {
            for (key, value) in extra {
                match base.get_mut(key) {
                    Some(slot) if slot.is_object() && value.is_object() => deep_merge(slot, value),
                    _ => {
                        base.insert(key.clone(), value.clone());
                    }
                }
            }
        }
        (base, extra) => *base = extra.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ds5-profiles-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("rules.json")
    }

    #[test]
    fn a_profile_keeps_everything_it_is_given() {
        let settings = Settings::default();
        let profile = Profile {
            light: Some(([1, 2, 3], 40, false)),
            triggers: Some(("hard".into(), "off".into())),
            player_leds: Some(false),
            audio: Some(AudioTriggers { enabled: true, target: "r2".into(), mode: "continuous".into(), sensitivity: 10, intensity: 90, bands: true }),
            virtual_mode: Some(Mode::Ds4),
            dongle: Some([("haptics_gain".to_string(), 1.5)].into()),
            udp: true,
        };
        assert_eq!(Profile::from_value(&profile.to_value(), &settings), profile);
    }

    #[test]
    fn what_a_file_does_not_say_or_says_wrong_changes_nothing() {
        let s = Settings { audio_triggers_sensitivity: 33, ..Default::default() };
        let of = |v: Value| Profile::from_value(&v, &s);
        assert_eq!(of(json!({"lightbar": 3, "triggers": [], "player_leds": "x", "dongle": {"enabled": false}})), Profile::default());
        let p = of(json!({
            "lightbar": {"color": [1, 2, 300], "brightness": 250}, "triggers": {"L2": "hard", "R2": "nao-existe"},
            "audio_triggers": {"enabled": true, "target": "l9", "intensity": 900},
        }));
        assert_eq!(p.light, Some(([1, 2, 255], 100, true)));
        assert_eq!(p.triggers, Some(("hard".into(), "off".into())));
        let a = p.audio.unwrap();
        assert_eq!((a.target.as_str(), a.sensitivity, a.intensity), ("both", 33, 100));
    }

    #[test]
    fn saved_profiles_merge_over_the_default() {
        let mut store = ProfileStore::at(temp("merge"));
        store.set("Jogo", json!({"triggers": {"R2": "weapon"}, "haptics": {"x": 1}})).unwrap();
        let p = store.get("Jogo");
        assert_eq!(p["triggers"]["R2"], "weapon");
        assert_eq!(p["triggers"]["L2"], "off");
        assert_eq!(p["lightbar"]["brightness"], 100);
        assert!(p.get("haptics").is_none());
        assert_eq!(ProfileStore::at(store.path.clone()).names(), vec!["Jogo".to_string()]);
    }

    #[test]
    fn unknown_games_get_the_default() {
        let store = ProfileStore::at(temp("default"));
        assert_eq!(store.get("Nenhum"), default_profile());
    }

    #[test]
    fn a_list_file_is_quarantined_once() {
        let path = temp("list");
        std::fs::write(&path, "[1, 2, 3]").unwrap();
        let store = ProfileStore::at(path.clone());
        assert!(store.names().is_empty());
        assert!(store.load_error.as_deref().unwrap().contains("lista"));
        let _again = ProfileStore::at(path.clone());
        let backups = std::fs::read_dir(path.parent().unwrap())
            .unwrap()
            .filter(|e| e.as_ref().unwrap().file_name().to_string_lossy().contains(".bak-"))
            .count();
        assert_eq!(backups, 1);
    }

    #[test]
    fn a_change_keeps_what_another_program_wrote() {
        let path = temp("others");
        let mut app = ProfileStore::at(path.clone());
        app.set("A", json!({})).unwrap();
        ProfileStore::at(path.clone()).set("Do Python", json!({})).unwrap();
        app.set("B", json!({})).unwrap();
        assert_eq!(ProfileStore::at(path.clone()).names(), ["A", "B", "Do Python"]);
        ProfileStore::at(path.clone()).set("Outro", json!({})).unwrap();
        app.delete("A").unwrap();
        assert_eq!(ProfileStore::at(path).names(), ["B", "Do Python", "Outro"]);
    }

    #[test]
    fn a_file_that_broke_meanwhile_does_not_take_the_profiles_along() {
        let path = temp("broke");
        let mut app = ProfileStore::at(path.clone());
        app.set("A", json!({})).unwrap();
        std::fs::write(&path, "{ quebrado").unwrap();
        app.set("B", json!({})).unwrap();
        assert_eq!(ProfileStore::at(path.clone()).names(), ["A", "B"]);
        let kept = std::fs::read_dir(path.parent().unwrap()).unwrap().flatten().find(|e| e.file_name().to_string_lossy().contains(".bak-")).unwrap();
        assert_eq!(std::fs::read_to_string(kept.path()).unwrap(), "{ quebrado");
    }

    #[test]
    fn delete_removes_and_saves() {
        let mut store = ProfileStore::at(temp("delete"));
        store.set("A", json!({})).unwrap();
        store.delete("A").unwrap();
        assert!(ProfileStore::at(store.path.clone()).names().is_empty());
    }

    #[test]
    fn non_object_entries_are_skipped() {
        let path = temp("entries");
        std::fs::write(&path, r#"{"Bom": {"udp": false}, "Ruim": 3}"#).unwrap();
        let store = ProfileStore::at(path);
        assert_eq!(store.names(), vec!["Bom".to_string()]);
        assert_eq!(store.get("Bom")["udp"], false);
    }
}
