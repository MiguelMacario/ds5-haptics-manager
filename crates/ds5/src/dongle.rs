//! DS5Dongle (Raspberry Pi Pico 2 W bridge) configuration protocol.
//!
//! Feature reports (firmware `src/cmd.cpp`):
//! - `0xF7` read config: report id + packed struct (no `config_version`);
//! - `0xF8` firmware version, ASCII, NUL-terminated;
//! - `0xF9` RSSI (i8 dBm) + flags (bit7 valid, bit0 mic streaming,
//!   bit1 speaker driven, bit2 the motors can be left on);
//! - `0xF6` command: `01` + struct = write to RAM, `02` = save to flash,
//!   `03` = reconnect USB.
//!
//! Three struct layouts exist, told apart by the size the dongle returns
//! (largest first: 30 also passes a ">= 26" test, which is how v0.7.2 used
//! to be misread). v3 (30 bytes, firmware v0.7.2) is **not** an extension
//! of v1/v2: `speaker_volume` became a byte 0..=127, `headset_volume` and
//! `speaker_gain` were inserted after it, and `disable_inactive_disconnect`
//! is gone (`inactive_time = 0` means never). The firmware copies whatever
//! prefix it receives over its struct, so writing with the wrong layout
//! scrambles the dongle: every value is clamped against the layout it is
//! going to, and writing without a prior read is refused.

use std::collections::BTreeMap;
use std::io;
use std::path::PathBuf;

use crate::discovery;
use crate::hidraw::HidRaw;

pub const REPORT_READ_CONFIG: u8 = 0xF7;
pub const REPORT_FIRMWARE: u8 = 0xF8;
pub const REPORT_RSSI: u8 = 0xF9;
pub const REPORT_COMMAND: u8 = 0xF6;
pub const CMD_WRITE: u8 = 0x01;
pub const CMD_SAVE: u8 = 0x02;
pub const CMD_RECONNECT: u8 = 0x03;

/// Changing these needs a USB reconnect for the firmware to re-enumerate.
pub const NEEDS_RECONNECT: [&str; 2] = ["polling_rate_mode", "controller_mode"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Layout {
    /// 23 bytes, up to `battery_color_enable`.
    V1,
    /// 26 bytes: v1 + wake and the two auto-haptics mute flags.
    V2,
    /// 30 bytes: firmware v0.7.2 (upstream v0.7.2-hotfix).
    V3,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    F32,
    U8,
    U16,
}

impl Kind {
    fn size(self) -> usize {
        match self {
            Kind::F32 => 4,
            Kind::U8 => 1,
            Kind::U16 => 2,
        }
    }
}

const FIELDS_V1: &[(&str, Kind)] = &[
    ("haptics_gain", Kind::F32), ("speaker_volume", Kind::F32),
    ("inactive_time", Kind::U8), ("disable_inactive_disconnect", Kind::U8),
    ("disable_pico_led", Kind::U8), ("polling_rate_mode", Kind::U8),
    ("audio_buffer_length", Kind::U8), ("controller_mode", Kind::U8),
    ("auto_haptics_enable", Kind::U8), ("auto_haptics_gain", Kind::U8),
    ("auto_haptics_lowpass_hz", Kind::U16), ("enable_poweroff_shortcut", Kind::U8),
    ("enable_touchpad", Kind::U8), ("poweroff_button", Kind::U8),
    ("touchpad_button", Kind::U8), ("battery_color_enable", Kind::U8),
];
const FIELDS_V2_EXTRA: &[(&str, Kind)] = &[
    ("wake_enable", Kind::U8), ("auto_haptics_mute_replace", Kind::U8),
    ("auto_haptics_mute_mix", Kind::U8),
];
const FIELDS_V3: &[(&str, Kind)] = &[
    ("haptics_gain", Kind::F32), ("speaker_volume", Kind::U8), ("headset_volume", Kind::U8),
    ("speaker_gain", Kind::U8), ("inactive_time", Kind::U8), ("disable_pico_led", Kind::U8),
    ("polling_rate_mode", Kind::U8), ("audio_buffer_length", Kind::U8),
    ("controller_mode", Kind::U8), ("auto_haptics_enable", Kind::U8),
    ("auto_haptics_gain", Kind::U8), ("auto_haptics_lowpass_hz", Kind::U16),
    ("enable_poweroff_shortcut", Kind::U8), ("enable_touchpad", Kind::U8),
    ("poweroff_button", Kind::U8), ("touchpad_button", Kind::U8),
    ("battery_color_enable", Kind::U8), ("wake_enable", Kind::U8),
    ("auto_haptics_mute_replace", Kind::U8), ("auto_haptics_mute_mix", Kind::U8),
    ("enable_usb_sn", Kind::U8), ("ps_shortcut_enabled", Kind::U8), ("disable_mic", Kind::U8),
    ("disable_speaker", Kind::U8), ("enable_wake", Kind::U8), ("trigger_reduce", Kind::U8),
];

const BOOLEANS: &[&str] = &[
    "disable_inactive_disconnect", "disable_pico_led", "enable_poweroff_shortcut",
    "enable_touchpad", "battery_color_enable", "wake_enable", "auto_haptics_mute_replace",
    "auto_haptics_mute_mix", "enable_usb_sn", "ps_shortcut_enabled", "disable_mic",
    "disable_speaker", "enable_wake",
];

const DEFAULTS_V1V2: &[(&str, f64)] = &[
    ("haptics_gain", 1.0), ("speaker_volume", -100.0), ("inactive_time", 30.0),
    ("disable_inactive_disconnect", 0.0), ("disable_pico_led", 0.0), ("polling_rate_mode", 0.0),
    ("audio_buffer_length", 64.0), ("controller_mode", 2.0), ("auto_haptics_enable", 2.0),
    ("auto_haptics_gain", 100.0), ("auto_haptics_lowpass_hz", 80.0),
    ("enable_poweroff_shortcut", 1.0), ("enable_touchpad", 1.0), ("poweroff_button", 3.0),
    ("touchpad_button", 2.0), ("battery_color_enable", 1.0), ("wake_enable", 0.0),
    ("auto_haptics_mute_replace", 1.0), ("auto_haptics_mute_mix", 0.0),
];
/// What firmware v0.7.2 itself falls back to (`config_valid()`).
const DEFAULTS_V3: &[(&str, f64)] = &[
    ("haptics_gain", 1.0), ("speaker_volume", 100.0), ("headset_volume", 100.0),
    ("speaker_gain", 2.0), ("inactive_time", 30.0), ("disable_pico_led", 0.0),
    ("polling_rate_mode", 1.0), ("audio_buffer_length", 32.0), ("controller_mode", 2.0),
    ("auto_haptics_enable", 2.0), ("auto_haptics_gain", 100.0), ("auto_haptics_lowpass_hz", 80.0),
    ("enable_poweroff_shortcut", 1.0), ("enable_touchpad", 1.0), ("poweroff_button", 3.0),
    ("touchpad_button", 2.0), ("battery_color_enable", 1.0), ("wake_enable", 0.0),
    ("auto_haptics_mute_replace", 0.0), ("auto_haptics_mute_mix", 0.0), ("enable_usb_sn", 0.0),
    ("ps_shortcut_enabled", 0.0), ("disable_mic", 0.0), ("disable_speaker", 0.0),
    ("enable_wake", 0.0), ("trigger_reduce", 0.0),
];

const LIMITS_COMMON: &[(&str, f64, f64)] = &[
    ("haptics_gain", 1.0, 2.0), ("audio_buffer_length", 16.0, 128.0),
    ("polling_rate_mode", 0.0, 2.0), ("controller_mode", 0.0, 2.0),
    ("auto_haptics_enable", 0.0, 2.0), ("auto_haptics_gain", 0.0, 200.0),
    ("auto_haptics_lowpass_hz", 20.0, 400.0), ("poweroff_button", 0.0, 8.0),
    ("touchpad_button", 0.0, 8.0),
];
const LIMITS_V1V2: &[(&str, f64, f64)] = &[("speaker_volume", -100.0, 0.0), ("inactive_time", 5.0, 60.0)];
const LIMITS_V3: &[(&str, f64, f64)] = &[
    ("speaker_volume", 0.0, 127.0), ("headset_volume", 0.0, 127.0), ("speaker_gain", 0.0, 7.0),
    ("inactive_time", 0.0, 60.0), ("trigger_reduce", 0.0, 10.0),
];

/// A dongle configuration: field name -> value (booleans as 0/1).
pub type Config = BTreeMap<String, f64>;

impl Layout {
    pub const ALL: [Layout; 3] = [Layout::V3, Layout::V2, Layout::V1];

    fn fields(self) -> Vec<(&'static str, Kind)> {
        match self {
            Layout::V1 => FIELDS_V1.to_vec(),
            Layout::V2 => FIELDS_V1.iter().chain(FIELDS_V2_EXTRA).copied().collect(),
            Layout::V3 => FIELDS_V3.to_vec(),
        }
    }

    /// Bytes on the wire (without the report id).
    pub fn size(self) -> usize {
        self.fields().iter().map(|(_, k)| k.size()).sum()
    }

    pub fn field_names(self) -> Vec<&'static str> {
        self.fields().into_iter().map(|(n, _)| n).collect()
    }

    /// The largest layout that fits a body of `len` bytes.
    pub fn for_body(len: usize) -> Option<Layout> {
        Layout::ALL.into_iter().find(|l| len >= l.size())
    }

    pub fn defaults(self) -> Config {
        let table = if self == Layout::V3 { DEFAULTS_V3 } else { DEFAULTS_V1V2 };
        let names = self.field_names();
        table
            .iter()
            .filter(|(n, _)| names.contains(n))
            .map(|&(n, v)| (n.to_string(), v))
            .collect()
    }

    pub fn limits(self, field: &str) -> Option<(f64, f64)> {
        let specific = if self == Layout::V3 { LIMITS_V3 } else { LIMITS_V1V2 };
        specific
            .iter()
            .chain(LIMITS_COMMON)
            .find(|(n, _, _)| *n == field)
            .map(|&(_, lo, hi)| (lo, hi))
    }
}

pub fn is_boolean(field: &str) -> bool {
    BOOLEANS.contains(&field)
}

/// Coerces every known field into what the firmware accepts for `layout`.
/// Unknown fields are dropped.
pub fn clamp(config: &Config, layout: Layout) -> Config {
    let defaults = layout.defaults();
    layout
        .fields()
        .into_iter()
        .map(|(name, kind)| {
            let raw = config.get(name).copied().filter(|v| v.is_finite()).unwrap_or(defaults[name]);
            let value = if is_boolean(name) {
                if raw != 0.0 { 1.0 } else { 0.0 }
            } else {
                let (lo, hi) = layout.limits(name).unwrap_or((0.0, 255.0));
                let v = raw.clamp(lo, hi);
                if kind == Kind::F32 { v } else { v.round() }
            };
            (name.to_string(), value)
        })
        .collect()
}

pub fn unpack(body: &[u8], layout: Layout) -> Option<Config> {
    if body.len() < layout.size() {
        return None;
    }
    let mut config = Config::new();
    let mut at = 0;
    for (name, kind) in layout.fields() {
        let value = match kind {
            Kind::F32 => f32::from_le_bytes(body[at..at + 4].try_into().ok()?) as f64,
            Kind::U8 => body[at] as f64,
            Kind::U16 => u16::from_le_bytes([body[at], body[at + 1]]) as f64,
        };
        config.insert(name.to_string(), value);
        at += kind.size();
    }
    Some(config)
}

/// Packs a config for `layout`, clamping first and filling gaps with defaults.
pub fn pack(config: &Config, layout: Layout) -> Vec<u8> {
    let config = clamp(config, layout);
    let mut out = Vec::with_capacity(layout.size());
    for (name, kind) in layout.fields() {
        let v = config[name];
        match kind {
            Kind::F32 => out.extend_from_slice(&(v as f32).to_le_bytes()),
            Kind::U8 => out.push(v as u8),
            Kind::U16 => out.extend_from_slice(&(v as u16).to_le_bytes()),
        }
    }
    out
}

/// Keeps only what a firmware with `target` layout understands.
///
/// Settings saved under v1/v2 carry `speaker_volume` in dB (-100..=0); v3
/// reads the same name as a byte 0..=127, so it is dropped instead of being
/// clamped to 0 (which mutes the pad). The old "never disconnect" switch maps
/// onto `inactive_time = 0`. The same mismatch is avoided the other way round.
pub fn translate(settings: &Config, target: Layout) -> Config {
    let known = target.field_names();
    let mut out: Config = settings
        .iter()
        .filter(|(k, _)| known.contains(&k.as_str()))
        .map(|(k, v)| (k.clone(), *v))
        .collect();
    let old_format = settings.contains_key("disable_inactive_disconnect");
    let new_format = settings.contains_key("headset_volume");
    if target == Layout::V3 && old_format {
        out.remove("speaker_volume");
        if settings.get("disable_inactive_disconnect").copied().unwrap_or(0.0) != 0.0 {
            out.insert("inactive_time".into(), 0.0);
        }
    } else if target != Layout::V3 && new_format {
        out.remove("speaker_volume");
    }
    out
}

/// Fields whose change requires a USB reconnect.
pub fn needs_reconnect(old: &Config, new: &Config) -> bool {
    NEEDS_RECONNECT.iter().any(|k| old.get(*k) != new.get(*k))
}

/// A combination the device does not sustain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conflict {
    pub keys: [&'static str; 2],
    pub title: &'static str,
    pub text: &'static str,
}

/// Measured on this dongle with a clean 60 s tone: at 1000 Hz polling the
/// vibration cuts out once per second; at 250 Hz, never. Both share the
/// radio link to the controller. 500 Hz was not measured, so it is not
/// flagged.
pub fn conflicts(config: &Config) -> Vec<Conflict> {
    let polling = config.get("polling_rate_mode").copied();
    let auto = config.get("auto_haptics_enable").copied();
    if polling == Some(2.0) && auto != Some(0.0) {
        vec![Conflict {
            keys: ["polling_rate_mode", "auto_haptics_enable"],
            title: "1000 leituras por segundo atrapalham a vibração pelo som",
            text: "As duas coisas usam o mesmo rádio até o controle. Medido neste dongle: a 1000 Hz a \
                   vibração corta uma vez por segundo; a 250 Hz, nenhuma. Se ela para e volta, \
                   baixe as leituras por segundo.",
        }]
    } else {
        Vec::new()
    }
}

/// Link status from report 0xF9.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LinkStatus {
    /// dBm; 0 means "nothing to measure" (pad on the cable / not linked).
    pub rssi: i8,
    /// `None` on firmware that does not send the flags byte.
    pub mic_streaming: Option<bool>,
    pub speaker_driven: Option<bool>,
    /// A report can leave the motors on, as with the pad itself
    /// (`Motors::keep`). Not in the firmware's official version.
    pub keeps_motors: bool,
}

/// An open dongle. Only the dongle answers 0xF7, which is how it is told
/// apart from a real DualSense with the same vendor/product id.
pub struct Dongle {
    raw: HidRaw,
    pub path: PathBuf,
    layout: Option<Layout>,
}

impl Dongle {
    /// Probes every DualSense node for 0xF7.
    pub fn open() -> io::Result<Dongle> {
        let mut last = io::Error::new(io::ErrorKind::NotFound, "nenhum dongle respondeu ao relatório 0xF7");
        for node in discovery::nodes() {
            match HidRaw::open(&node.path, true, true) {
                Ok(raw) => match raw.get_feature(REPORT_READ_CONFIG, 64) {
                    Ok(_) => return Ok(Dongle { raw, path: node.path, layout: None }),
                    Err(e) => last = e,
                },
                Err(e) => last = e,
            }
        }
        Err(last)
    }

    /// The layout seen on the last read.
    pub fn layout(&self) -> Option<Layout> {
        self.layout
    }

    pub fn read_config(&mut self) -> io::Result<(Layout, Config)> {
        let raw = self.raw.get_feature(REPORT_READ_CONFIG, 64)?;
        let body = raw.get(1..).unwrap_or_default();
        let layout = Layout::for_body(body.len()).ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidData, format!("resposta curta do dongle: {} bytes", body.len()))
        })?;
        let config = unpack(body, layout).expect("size checked");
        self.layout = Some(layout);
        Ok((layout, clamp(&config, layout)))
    }

    pub fn firmware(&self) -> Option<String> {
        let raw = self.raw.get_feature(REPORT_FIRMWARE, 32).ok()?;
        let text = raw.get(1..)?;
        let end = text.iter().position(|&b| b == 0).unwrap_or(text.len());
        let s = String::from_utf8_lossy(&text[..end]).trim().to_string();
        (!s.is_empty()).then_some(s)
    }

    pub fn link(&self) -> Option<LinkStatus> {
        let raw = self.raw.get_feature(REPORT_RSSI, 3).ok()?;
        let rssi = *raw.get(1)? as i8;
        let flags = raw.get(2).copied().filter(|f| f & 0x80 != 0);
        Some(LinkStatus {
            rssi,
            mic_streaming: flags.map(|f| f & 0x01 != 0),
            speaker_driven: flags.map(|f| f & 0x02 != 0),
            keeps_motors: flags.is_some_and(|f| f & 0x04 != 0),
        })
    }

    /// Writes `config` in the layout read before (refused without a read).
    /// `persist` saves to flash; `reconnect` re-enumerates the USB device.
    pub fn write_config(&self, config: &Config, persist: bool, reconnect: bool) -> io::Result<()> {
        let layout = self.layout.ok_or_else(|| {
            io::Error::other("leia a configuração antes de gravar: o formato depende do firmware")
        })?;
        let mut payload = vec![REPORT_COMMAND, CMD_WRITE];
        payload.extend(pack(config, layout));
        self.raw.send_feature(&payload)?;
        if persist {
            self.raw.send_feature(&[REPORT_COMMAND, CMD_SAVE])?;
        }
        if reconnect {
            self.raw.send_feature(&[REPORT_COMMAND, CMD_RECONNECT])?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_sizes_match_the_firmware() {
        assert_eq!((Layout::V1.size(), Layout::V2.size(), Layout::V3.size()), (23, 26, 30));
    }

    #[test]
    fn the_largest_fitting_layout_wins() {
        assert_eq!(Layout::for_body(30), Some(Layout::V3));
        assert_eq!(Layout::for_body(31), Some(Layout::V3));
        assert_eq!(Layout::for_body(26), Some(Layout::V2));
        assert_eq!(Layout::for_body(23), Some(Layout::V1));
        assert_eq!(Layout::for_body(10), None);
    }

    #[test]
    fn defaults_cover_every_field() {
        for layout in Layout::ALL {
            let mut d: Vec<_> = layout.defaults().into_keys().collect();
            let mut f: Vec<_> = layout.field_names().into_iter().map(String::from).collect();
            d.sort();
            f.sort();
            assert_eq!(d, f, "{layout:?}");
        }
    }

    /// The bytes this user's dongle (v0.7.2-fix) returned after setting
    /// mode 1, gain 100, volumes 100.
    fn real_v3_body() -> Vec<u8> {
        let mut b = Vec::new();
        b.extend_from_slice(&2.0f32.to_le_bytes());
        b.extend_from_slice(&[100, 100, 0, 0, 0, 1, 32, 2, 1, 100]);
        b.extend_from_slice(&80u16.to_le_bytes());
        b.extend_from_slice(&[1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        b
    }

    #[test]
    fn a_v3_body_round_trips() {
        let body = real_v3_body();
        let config = unpack(&body, Layout::V3).unwrap();
        assert_eq!(config["auto_haptics_enable"], 1.0);
        assert_eq!(config["speaker_volume"], 100.0);
        assert_eq!(config["headset_volume"], 100.0);
        assert_eq!(config["auto_haptics_lowpass_hz"], 80.0);
        assert_eq!(pack(&config, Layout::V3), body);
    }

    #[test]
    fn v3_speaker_volume_is_not_clamped_as_decibels() {
        let mut c = Layout::V3.defaults();
        c.insert("speaker_volume".into(), 100.0);
        assert_eq!(pack(&c, Layout::V3)[4], 100);
    }

    #[test]
    fn inactive_time_zero_means_never_only_on_v3() {
        let c = Config::from([("inactive_time".to_string(), 0.0)]);
        assert_eq!(clamp(&c, Layout::V3)["inactive_time"], 0.0);
        assert_eq!(clamp(&c, Layout::V2)["inactive_time"], 5.0);
    }

    #[test]
    fn hostile_values_are_clamped() {
        let c = Config::from([
            ("haptics_gain".to_string(), 9.0),
            ("auto_haptics_gain".to_string(), -5.0),
            ("wake_enable".to_string(), 7.0),
            ("audio_buffer_length".to_string(), f64::NAN),
        ]);
        let out = clamp(&c, Layout::V2);
        assert_eq!(out["haptics_gain"], 2.0);
        assert_eq!(out["auto_haptics_gain"], 0.0);
        assert_eq!(out["wake_enable"], 1.0);
        assert_eq!(out["audio_buffer_length"], 64.0);
    }

    #[test]
    fn an_old_profile_does_not_mute_v3() {
        let mut old = Layout::V2.defaults();
        old.insert("speaker_volume".into(), -20.0);
        old.insert("disable_inactive_disconnect".into(), 1.0);
        old.insert("auto_haptics_gain".into(), 150.0);
        let out = translate(&old, Layout::V3);
        assert!(!out.contains_key("speaker_volume"));
        assert!(!out.contains_key("disable_inactive_disconnect"));
        assert_eq!(out["inactive_time"], 0.0);
        assert_eq!(out["auto_haptics_gain"], 150.0);
    }

    #[test]
    fn new_settings_do_not_leak_into_old_firmware() {
        let out = translate(&Layout::V3.defaults(), Layout::V2);
        for k in ["speaker_volume", "headset_volume", "trigger_reduce"] {
            assert!(!out.contains_key(k), "{k}");
        }
    }

    #[test]
    fn reconnect_only_for_polling_and_controller_mode() {
        let a = Layout::V3.defaults();
        let mut b = a.clone();
        b.insert("auto_haptics_gain".into(), 150.0);
        assert!(!needs_reconnect(&a, &b));
        b.insert("polling_rate_mode".into(), 2.0);
        assert!(needs_reconnect(&a, &b));
    }

    #[test]
    fn thousand_hertz_with_auto_haptics_warns() {
        let mut c = Layout::V3.defaults();
        c.insert("polling_rate_mode".into(), 2.0);
        c.insert("auto_haptics_enable".into(), 1.0);
        assert_eq!(conflicts(&c).len(), 1);
        c.insert("auto_haptics_enable".into(), 0.0);
        assert!(conflicts(&c).is_empty());
        c.insert("polling_rate_mode".into(), 0.0);
        c.insert("auto_haptics_enable".into(), 2.0);
        assert!(conflicts(&c).is_empty());
    }
}
