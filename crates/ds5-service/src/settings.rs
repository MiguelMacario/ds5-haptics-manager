//! `~/.config/ds5_haptics_settings.json`: same keys, defaults and
//! validation as the Python app.
//!
//! A hand-edited file must never crash the app or send garbage to the
//! controller: every field falls back to its default on its own.
//!
//! `DS5_UDP_HOST`/`DS5_UDP_PORT` override the bridge endpoint for one run
//! and are **never saved** -- the Python app once persisted a one-off
//! `DS5_UDP_PORT=6979` and DSX (which sends to 6969) stopped working. Here
//! the overrides live outside the struct that gets written.

use std::path::{Path, PathBuf};

use ds5::presets;
use serde_json::{json, Map, Value};

use crate::paths;
use crate::profiles::quarantine;

pub const VIRTUAL_MODES: [&str; 3] = ["none", "xbox360", "ds4"];
pub const AUDIO_TARGETS: [&str; 3] = ["l2", "r2", "both"];
pub const AUDIO_MODES: [&str; 2] = ["impact", "continuous"];
pub const AUDIO_ROLES: [&str; 2] = ["speaker", "haptics"];

#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    pub udp_host: String,
    pub udp_port: u16,
    pub dongle_sink_id: Option<i64>,
    pub audio_role: String,
    pub lightbar_color: [u8; 3],
    /// 0..=100 (scaled to 0..=255 when sent).
    pub lightbar_brightness: u8,
    pub lightbar_enabled: bool,
    pub player_leds_enabled: bool,
    /// Preset ids the user picked for L2 and R2.
    pub left_trigger: String,
    pub right_trigger: String,
    /// The analysis runs. Derived: see [`Settings::settle_analysis`].
    pub audio_dsp_enabled: bool,
    /// Turned on by the user for its own sake, in Diagnóstico.
    pub audio_dsp_manual: bool,
    pub audio_triggers_enabled: bool,
    pub audio_triggers_target: String,
    pub audio_triggers_mode: String,
    pub audio_triggers_sensitivity: u8,
    pub audio_triggers_intensity: u8,
    pub audio_bands_enabled: bool,
    pub auto_haptic_gain_enabled: bool,
    /// The sound vibrates a pad on the computer's Bluetooth.
    pub bt_haptics_enabled: bool,
    /// 0..=200.
    pub bt_haptics_strength: u8,
    pub haptic_anchor_loudness: Option<f64>,
    pub haptic_anchor_gain: Option<f64>,
    pub haptic_user_gain: Option<f64>,
    pub haptic_last_written: Option<f64>,
    pub haptic_user_cutoff: Option<f64>,
    pub haptic_last_cutoff: Option<f64>,
    pub notify_connect: bool,
    pub notify_disconnect: bool,
    pub notify_battery_on_connect: bool,
    /// Low, about to end, charged.
    pub notify_battery: bool,
    pub notify_sound: bool,
    pub virtual_mode: String,
    pub hide_global: bool,
    /// Glass look: the desktop shows through the window, blurred.
    pub window_blur: bool,
    /// The animation when the app opens.
    pub opening: bool,
    /// A game's profile comes and goes with the game.
    pub auto_profiles: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            udp_host: "127.0.0.1".into(),
            udp_port: 6969,
            dongle_sink_id: None,
            // AUX2/AUX3: the pair the DS5Dongle loopback feeds. "speaker"
            // (AUX0/1) sent isolated audio to the pad's own speaker.
            audio_role: "haptics".into(),
            lightbar_color: [89, 180, 250],
            lightbar_brightness: 100,
            lightbar_enabled: true,
            player_leds_enabled: true,
            left_trigger: presets::DEFAULT.into(),
            right_trigger: presets::DEFAULT.into(),
            audio_dsp_enabled: false,
            audio_dsp_manual: false,
            audio_triggers_enabled: false,
            audio_triggers_target: "both".into(),
            audio_triggers_mode: "impact".into(),
            audio_triggers_sensitivity: 50,
            audio_triggers_intensity: 80,
            audio_bands_enabled: false,
            auto_haptic_gain_enabled: false,
            bt_haptics_enabled: false,
            bt_haptics_strength: 100,
            haptic_anchor_loudness: None,
            haptic_anchor_gain: None,
            haptic_user_gain: None,
            haptic_last_written: None,
            haptic_user_cutoff: None,
            haptic_last_cutoff: None,
            notify_connect: true,
            notify_disconnect: true,
            notify_battery_on_connect: true,
            notify_battery: true,
            notify_sound: true,
            virtual_mode: "none".into(),
            hide_global: false,
            window_blur: true,
            opening: true,
            auto_profiles: true,
        }
    }
}

fn boolean(v: Option<&Value>, default: bool) -> bool {
    match v {
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().map(|x| x != 0.0).unwrap_or(default),
        Some(Value::Null) => false,
        Some(Value::String(s)) => !s.is_empty(),
        Some(_) => true,
        None => default,
    }
}

fn integer(v: Option<&Value>) -> Option<i64> {
    match v? {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().filter(|f| f.is_finite()).map(|f| f as i64)),
        Value::String(s) => s.trim().parse().ok(),
        Value::Bool(b) => Some(*b as i64),
        _ => None,
    }
}

fn percent(v: Option<&Value>, default: u8) -> u8 {
    integer(v).map(|x| x.clamp(0, 100) as u8).unwrap_or(default)
}

fn choice(v: Option<&Value>, allowed: &[&str], default: &str) -> String {
    match v.and_then(Value::as_str) {
        Some(s) if allowed.contains(&s) => s.to_string(),
        _ => default.to_string(),
    }
}

/// A preset this version does not know falls back to the default.
fn preset(v: Option<&Value>) -> String {
    v.and_then(Value::as_str).filter(|id| presets::get(id).is_some()).unwrap_or(presets::DEFAULT).to_string()
}

fn optional_f64(v: Option<&Value>) -> Option<f64> {
    v.and_then(Value::as_f64).filter(|f| f.is_finite())
}

impl Settings {
    /// The user's own switch. Off also turns off what depends on it.
    pub fn set_analysis(&mut self, on: bool) {
        self.audio_dsp_manual = on;
        if !on {
            self.audio_triggers_enabled = false;
            self.auto_haptic_gain_enabled = false;
        }
    }

    /// The analysis runs while something uses it, or the user asked for it.
    /// Call after changing any of these. Returns whether it changed.
    pub fn settle_analysis(&mut self) -> bool {
        // The gain only acts on the speaker pair.
        let gain = self.auto_haptic_gain_enabled && self.audio_role == "speaker";
        let on = self.audio_dsp_manual || self.audio_triggers_enabled || gain;
        std::mem::replace(&mut self.audio_dsp_enabled, on) != on
    }

    /// Validates a parsed settings object field by field.
    pub fn from_value(value: &Value) -> Settings {
        let d = Settings::default();
        let empty = Map::new();
        let m = value.as_object().unwrap_or(&empty);
        let get = |k: &str| m.get(k);
        let color = match get("lightbar_color") {
            Some(Value::Array(a)) if a.len() == 3 => {
                let mut c = [0u8; 3];
                let mut ok = true;
                for (slot, v) in c.iter_mut().zip(a) {
                    match integer(Some(v)) {
                        Some(x) => *slot = x.clamp(0, 255) as u8,
                        None => ok = false,
                    }
                }
                if ok { c } else { d.lightbar_color }
            }
            _ => d.lightbar_color,
        };
        let port = integer(get("udp_port")).filter(|p| (1..=65535).contains(p)).map(|p| p as u16);
        Settings {
            udp_host: get("udp_host").and_then(Value::as_str).unwrap_or(&d.udp_host).to_string(),
            udp_port: port.unwrap_or(d.udp_port),
            dongle_sink_id: integer(get("dongle_sink_id")),
            audio_role: choice(get("audio_role"), &AUDIO_ROLES, &d.audio_role),
            lightbar_color: color,
            lightbar_brightness: percent(get("lightbar_brightness"), d.lightbar_brightness),
            lightbar_enabled: boolean(get("lightbar_enabled"), d.lightbar_enabled),
            player_leds_enabled: boolean(get("player_leds_enabled"), d.player_leds_enabled),
            left_trigger: preset(get("left_trigger")),
            right_trigger: preset(get("right_trigger")),
            audio_dsp_enabled: boolean(get("audio_dsp_enabled"), d.audio_dsp_enabled),
            audio_dsp_manual: boolean(get("audio_dsp_manual"), d.audio_dsp_manual),
            audio_triggers_enabled: boolean(get("audio_triggers_enabled"), d.audio_triggers_enabled),
            audio_triggers_target: choice(get("audio_triggers_target"), &AUDIO_TARGETS, &d.audio_triggers_target),
            audio_triggers_mode: choice(get("audio_triggers_mode"), &AUDIO_MODES, &d.audio_triggers_mode),
            audio_triggers_sensitivity: percent(get("audio_triggers_sensitivity"), d.audio_triggers_sensitivity),
            audio_triggers_intensity: percent(get("audio_triggers_intensity"), d.audio_triggers_intensity),
            audio_bands_enabled: boolean(get("audio_bands_enabled"), d.audio_bands_enabled),
            auto_haptic_gain_enabled: boolean(get("auto_haptic_gain_enabled"), d.auto_haptic_gain_enabled),
            bt_haptics_enabled: boolean(get("bt_haptics_enabled"), d.bt_haptics_enabled),
            bt_haptics_strength: integer(get("bt_haptics_strength")).map_or(d.bt_haptics_strength, |x| x.clamp(0, 200) as u8),
            haptic_anchor_loudness: optional_f64(get("haptic_anchor_loudness")),
            haptic_anchor_gain: optional_f64(get("haptic_anchor_gain")),
            haptic_user_gain: optional_f64(get("haptic_user_gain")),
            haptic_last_written: optional_f64(get("haptic_last_written")),
            haptic_user_cutoff: optional_f64(get("haptic_user_cutoff")),
            haptic_last_cutoff: optional_f64(get("haptic_last_cutoff")),
            notify_connect: boolean(get("notify_connect"), d.notify_connect),
            notify_disconnect: boolean(get("notify_disconnect"), d.notify_disconnect),
            notify_battery_on_connect: boolean(get("notify_battery_on_connect"), d.notify_battery_on_connect),
            notify_battery: boolean(get("notify_battery"), d.notify_battery),
            notify_sound: boolean(get("notify_sound"), d.notify_sound),
            virtual_mode: choice(get("virtual_mode"), &VIRTUAL_MODES, &d.virtual_mode),
            hide_global: boolean(get("hide_global"), d.hide_global),
            window_blur: boolean(get("window_blur"), d.window_blur),
            opening: boolean(get("opening"), d.opening),
            auto_profiles: boolean(get("auto_profiles"), d.auto_profiles),
        }
    }

    pub fn to_value(&self) -> Value {
        json!({
            "udp_host": self.udp_host,
            "udp_port": self.udp_port,
            "dongle_sink_id": self.dongle_sink_id,
            "audio_role": self.audio_role,
            "lightbar_color": self.lightbar_color,
            "lightbar_brightness": self.lightbar_brightness,
            "lightbar_enabled": self.lightbar_enabled,
            "player_leds_enabled": self.player_leds_enabled,
            "left_trigger": self.left_trigger,
            "right_trigger": self.right_trigger,
            "audio_dsp_enabled": self.audio_dsp_enabled,
            "audio_dsp_manual": self.audio_dsp_manual,
            "audio_triggers_enabled": self.audio_triggers_enabled,
            "audio_triggers_target": self.audio_triggers_target,
            "audio_triggers_mode": self.audio_triggers_mode,
            "audio_triggers_sensitivity": self.audio_triggers_sensitivity,
            "audio_triggers_intensity": self.audio_triggers_intensity,
            "audio_bands_enabled": self.audio_bands_enabled,
            "auto_haptic_gain_enabled": self.auto_haptic_gain_enabled,
            "bt_haptics_enabled": self.bt_haptics_enabled,
            "bt_haptics_strength": self.bt_haptics_strength,
            "haptic_anchor_loudness": self.haptic_anchor_loudness,
            "haptic_anchor_gain": self.haptic_anchor_gain,
            "haptic_user_gain": self.haptic_user_gain,
            "haptic_last_written": self.haptic_last_written,
            "haptic_user_cutoff": self.haptic_user_cutoff,
            "haptic_last_cutoff": self.haptic_last_cutoff,
            "notify_connect": self.notify_connect,
            "notify_disconnect": self.notify_disconnect,
            "notify_battery_on_connect": self.notify_battery_on_connect,
            "notify_battery": self.notify_battery,
            "notify_sound": self.notify_sound,
            "virtual_mode": self.virtual_mode,
            "hide_global": self.hide_global,
            "window_blur": self.window_blur,
            "opening": self.opening,
            "auto_profiles": self.auto_profiles,
        })
    }
}

/// The settings file plus the one-run environment overrides.
pub struct SettingsStore {
    path: PathBuf,
    current: Settings,
    env_host: Option<String>,
    env_port: Option<u16>,
}

impl SettingsStore {
    pub fn open() -> SettingsStore {
        SettingsStore::at(paths::settings_file())
    }

    pub fn at(path: PathBuf) -> SettingsStore {
        let current = load(&path);
        let env_host = std::env::var("DS5_UDP_HOST").ok().filter(|h| !h.is_empty());
        let env_port = std::env::var("DS5_UDP_PORT").ok().and_then(|p| p.parse().ok()).filter(|p| *p > 0);
        SettingsStore { path, current, env_host, env_port }
    }

    pub fn get(&self) -> &Settings {
        &self.current
    }

    /// Where the DSX bridge should listen: the file's value unless the
    /// environment overrides it for this run.
    pub fn udp_endpoint(&self) -> (String, u16) {
        (
            self.env_host.clone().unwrap_or_else(|| self.current.udp_host.clone()),
            self.env_port.unwrap_or(self.current.udp_port),
        )
    }

    /// Changes settings and writes the file. Merges against what is on
    /// disk now, so a key another program changed meanwhile survives. With
    /// the file gone or unusable (kept aside as `.bak-<epoch>`), against
    /// what this app already had, never against the defaults.
    pub fn update(&mut self, change: impl FnOnce(&mut Settings)) -> std::io::Result<()> {
        let before = self.current.clone();
        let mut next = before.clone();
        change(&mut next);
        let on_disk = match read(&self.path) {
            OnDisk::Settings(s) => *s,
            OnDisk::Missing => before.clone(),
            OnDisk::Unusable => {
                if quarantine(&self.path).is_none() {
                    return Err(std::io::Error::other("o arquivo de ajustes não pôde ser lido nem copiado; nada foi mudado"));
                }
                before.clone()
            }
        };
        let mut merged = on_disk.to_value();
        let (b, n) = (before.to_value(), next.to_value());
        if let (Some(merged), Some(b), Some(n)) = (merged.as_object_mut(), b.as_object(), n.as_object()) {
            for (key, value) in n {
                if b.get(key) != Some(value) {
                    merged.insert(key.clone(), value.clone());
                }
            }
        }
        let final_settings = Settings::from_value(&merged);
        paths::write_atomic(&self.path, &serde_json::to_string_pretty(&final_settings.to_value())?)?;
        self.current = final_settings;
        Ok(())
    }

    /// Re-reads the file (another program may have changed it).
    pub fn reload(&mut self) {
        if let OnDisk::Settings(s) = read(&self.path) {
            self.current = *s;
        }
    }
}

enum OnDisk {
    Settings(Box<Settings>),
    Missing,
    /// There, but not readable as settings.
    Unusable,
}

fn read(path: &Path) -> OnDisk {
    match std::fs::read_to_string(path) {
        Ok(text) => match serde_json::from_str::<Value>(&text) {
            Ok(value) if value.is_object() => OnDisk::Settings(Box::new(Settings::from_value(&value))),
            _ => OnDisk::Unusable,
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => OnDisk::Missing,
        Err(_) => OnDisk::Unusable,
    }
}

fn load(path: &Path) -> Settings {
    match read(path) {
        OnDisk::Settings(s) => *s,
        _ => Settings::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ds5-settings-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("settings.json")
    }

    #[test]
    fn a_missing_file_gives_defaults() {
        let store = SettingsStore::at(temp("missing"));
        assert_eq!(store.get(), &Settings::default());
    }

    #[test]
    fn nonsense_values_fall_back_field_by_field() {
        let v = json!({
            "lightbar_color": [999, "x", 3], "lightbar_brightness": 400,
            "virtual_mode": "ps9", "udp_port": 70000, "audio_triggers_mode": "continuous",
            "notify_sound": 0, "audio_triggers_sensitivity": "77"
        });
        let s = Settings::from_value(&v);
        assert_eq!(s.lightbar_color, [89, 180, 250]);
        assert_eq!(s.lightbar_brightness, 100);
        assert_eq!(s.virtual_mode, "none");
        assert_eq!(s.udp_port, 6969);
        assert_eq!(s.audio_triggers_mode, "continuous");
        assert!(!s.notify_sound);
        assert_eq!(s.audio_triggers_sensitivity, 77);
    }

    #[test]
    fn a_corrupt_file_gives_defaults() {
        let path = temp("corrupt");
        std::fs::write(&path, "{ não é json").unwrap();
        assert_eq!(SettingsStore::at(path).get(), &Settings::default());
    }

    #[test]
    fn update_writes_and_round_trips() {
        let path = temp("update");
        let mut store = SettingsStore::at(path.clone());
        store.update(|s| s.lightbar_color = [1, 2, 3]).unwrap();
        assert_eq!(SettingsStore::at(path).get().lightbar_color, [1, 2, 3]);
    }

    #[test]
    fn update_keeps_what_another_program_changed() {
        let path = temp("merge");
        let mut store = SettingsStore::at(path.clone());
        store.update(|s| s.lightbar_brightness = 40).unwrap();
        // The Python app changes the port meanwhile.
        let mut other = serde_json::from_str::<Value>(&std::fs::read_to_string(&path).unwrap()).unwrap();
        other["udp_port"] = json!(7000);
        std::fs::write(&path, other.to_string()).unwrap();
        store.update(|s| s.player_leds_enabled = false).unwrap();
        let reread = SettingsStore::at(path).get().clone();
        assert_eq!((reread.udp_port, reread.lightbar_brightness, reread.player_leds_enabled), (7000, 40, false));
    }

    #[test]
    fn a_file_that_broke_or_vanished_does_not_reset_the_rest() {
        let path = temp("broke");
        let mut store = SettingsStore::at(path.clone());
        store.update(|s| { s.lightbar_color = [1, 2, 3]; s.udp_port = 7000; }).unwrap();
        for broken in [Some("{ quebrado"), Some("[1, 2]"), None] {
            match broken {
                Some(text) => std::fs::write(&path, text).unwrap(),
                None => std::fs::remove_file(&path).unwrap(),
            }
            store.update(|s| s.notify_sound = !s.notify_sound).unwrap();
            let saved = SettingsStore::at(path.clone()).get().clone();
            assert_eq!((saved.lightbar_color, saved.udp_port), ([1, 2, 3], 7000), "{broken:?}");
            assert_eq!(&saved, store.get());
        }
        // The broken ones can still be looked at.
        let kept = std::fs::read_dir(path.parent().unwrap()).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().contains(".bak-")).count();
        assert!(kept >= 1);
    }

    #[test]
    fn environment_overrides_are_never_saved() {
        let path = temp("env");
        let mut store = SettingsStore::at(path.clone());
        store.env_port = Some(6979);
        assert_eq!(store.udp_endpoint().1, 6979);
        store.update(|s| s.lightbar_brightness = 10).unwrap();
        assert_eq!(SettingsStore::at(path).get().udp_port, 6969);
    }

    #[test]
    fn python_written_files_are_read() {
        let v: Value = serde_json::from_str(r#"{"udp_host":"127.0.0.1","udp_port":6969,"dongle_sink_id":null,
            "audio_role":"haptics","lightbar_color":[10,20,30],"lightbar_brightness":55,"unknown":1}"#).unwrap();
        let s = Settings::from_value(&v);
        assert_eq!((s.audio_role.as_str(), s.lightbar_color, s.lightbar_brightness), ("haptics", [10, 20, 30], 55));
    }

    #[test]
    fn the_trigger_presets_survive_and_unknown_ones_fall_back() {
        let s = Settings { left_trigger: "hard".into(), right_trigger: "weapon".into(), ..Default::default() };
        let back = Settings::from_value(&s.to_value());
        assert_eq!((back.left_trigger.as_str(), back.right_trigger.as_str()), ("hard", "weapon"));
        let odd = Settings::from_value(&json!({"left_trigger": "de-outra-versao", "right_trigger": 7}));
        assert_eq!((odd.left_trigger.as_str(), odd.right_trigger.as_str()), ("off", "off"));
    }

    #[test]
    fn the_analysis_stops_with_the_last_thing_that_uses_it() {
        let mut s = Settings { audio_role: "speaker".into(), audio_triggers_enabled: true, auto_haptic_gain_enabled: true, ..Default::default() };
        assert!(s.settle_analysis() && s.audio_dsp_enabled);
        s.audio_triggers_enabled = false;
        assert!(!s.settle_analysis(), "the gain still uses it");
        // On the actuators' pair the gain does nothing.
        s.audio_role = "haptics".into();
        assert!(s.settle_analysis() && !s.audio_dsp_enabled);
    }

    #[test]
    fn an_analysis_the_user_turned_on_stays() {
        let mut s = Settings::default();
        s.set_analysis(true);
        s.audio_triggers_enabled = true;
        s.settle_analysis();
        s.audio_triggers_enabled = false;
        s.settle_analysis();
        assert!(s.audio_dsp_enabled);
        s.audio_triggers_enabled = true;
        s.set_analysis(false);
        s.settle_analysis();
        assert!(!s.audio_dsp_enabled && !s.audio_triggers_enabled);
    }

    #[test]
    fn one_left_on_by_the_previous_version_is_turned_off() {
        let mut s = Settings::from_value(&json!({"audio_dsp_enabled": true, "audio_triggers_enabled": false}));
        assert!(s.settle_analysis() && !s.audio_dsp_enabled);
    }
}
