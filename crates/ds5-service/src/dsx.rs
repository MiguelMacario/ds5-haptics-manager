//! Decoding DSX (and legacy) UDP packets into commands. Pure: no socket,
//! no controller -- the bridge in [`crate::bridge`] does the I/O.
//!
//! Three formats arrive on the same port:
//! 1. DSX JSON: `{"instructions": [{"type": n, "parameters": [...]}]}`
//!    (field names in either case);
//! 2. text: `trigger <l2|r2> <mode> [ints]`, `lightbar r g b`, and the
//!    control commands `profile <name>` / `restore` sent by `ds5-profile`;
//! 3. the original binary V1: `[side, mode, p...]`.

use ds5::{Side, TriggerEffect};
use serde_json::Value;

const TRIGGER_UPDATE: i64 = 1;
const RGB_UPDATE: i64 = 2;
const PLAYER_LED: i64 = 3;
const TRIGGER_THRESHOLD: i64 = 4;
/// DSX's microphone LED (one parameter). Clients of the first version of
/// this app send a rumble under the same number (two parameters).
const MIC_LED_OR_RUMBLE: i64 = 5;
const PLAYER_LED_NEW: i64 = 6;
const RESET_TO_USER: i64 = 7;

#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    Trigger { side: Side, effect: TriggerEffect, label: String },
    /// Colour already scaled by the DSX brightness, if any.
    Lightbar { rgb: (u8, u8, u8), label: String },
    /// `(left/heavy, right/light)` as DSX sends them.
    Rumble { left: u8, right: u8 },
    PlayerLeds(u8),
    Profile(String),
    Restore,
    /// The game lets go of everything it set.
    Reset,
    /// A DSX trigger mode with no equivalent: reported once per mode,
    /// never silently dropped.
    Unmapped { side: Side, mode: i64, label: String },
}

pub fn mode_name(mode: i64) -> String {
    let name = match mode {
        0 => "NORMAL", 1 => "GAMECUBE", 2 => "VERYSOFT", 3 => "SOFT", 4 => "HARD",
        5 => "VERYHARD", 6 => "HARDEST", 7 => "RIGID", 8 => "VIBRATE", 9 => "CHOPPY",
        10 => "MEDIUM", 11 => "VIBRATEPULSE", 12 => "CUSTOM", 13 => "RESISTANCE",
        14 => "BOW", 15 => "GALLOPING", 16 => "SEMIAUTOGUN", 17 => "AUTOGUN", 18 => "MACHINE",
        _ => return format!("MODE{mode}"),
    };
    name.to_string()
}

/// Clients that serialize enum names instead of integers.
fn mode_by_name(name: &str) -> Option<i64> {
    let key = name.trim().to_lowercase().replace(' ', "");
    let lookup = |k: &str| -> Option<i64> {
        Some(match k {
            "off" | "normal" => 0,
            "gamecube" => 1,
            "verysoft" => 2,
            "soft" => 3,
            "hard" => 4,
            "veryhard" => 5,
            "hardest" => 6,
            "rigid" => 7,
            "vibratetrigger" | "vibrate" | "vibration" => 8,
            "choppy" => 9,
            "medium" => 10,
            "vibratetriggerpulse" => 11,
            "customtriggervalue" | "custom" => 12,
            "resistance" | "feedback" => 13,
            "bow" => 14,
            "galloping" => 15,
            "semiautomaticgun" | "weapon" => 16,
            "automaticgun" => 17,
            "machine" => 18,
            "slope_feedback" => 4,
            "multiple_position_feedback" => 5,
            "multiple_position_vibration" => 6,
            _ => return None,
        })
    };
    lookup(&key).or_else(|| lookup(key.rsplit('.').next().unwrap_or(&key)))
}

/// DSX trigger mode -> `(effect mode, params, label)`.
///
/// Two DSX dialects share the low numbers: the older one (1 FEEDBACK,
/// 2 WEAPON, 3 VIBRATION, 4 SLOPE_FEEDBACK, 5/6 MULTIPLE_POSITION_*) and
/// the current enum where 2-6 are fixed presets without parameters. A
/// preset arrives empty or zero-filled, which is how they are told apart.
pub fn map_mode(mode: i64, p: &[i64]) -> Option<(&'static str, Vec<i64>, String)> {
    let parametrized = p.iter().any(|&v| v != 0);
    let label = mode_name(mode);
    let take = |n: usize| p[..n.min(p.len())].to_vec();
    let out = |m: &'static str, params: Vec<i64>, l: &str| Some((m, params, l.to_string()));
    match mode {
        0 => out("off", vec![], "OFF"),
        1 if p.len() >= 2 && parametrized => out("feedback", take(2), "FEEDBACK"),
        1 => out("feedback", vec![4, 8], &label),
        2 if p.len() >= 3 && parametrized => out("weapon", take(3), "WEAPON"),
        2 => out("feedback", vec![0, 2], &label),
        3 if p.len() >= 3 && parametrized => out("vibration", take(3), "VIBRATION"),
        3 => out("feedback", vec![0, 3], &label),
        4 if p.len() >= 2 && parametrized => out("feedback", take(2), "SLOPE"),
        4 => out("feedback", vec![0, 5], &label),
        5 if p.len() >= 10 && parametrized => out("feedback-raw", take(10), "MULTIFEEDBACK"),
        5 if p.len() >= 2 && parametrized => out("feedback", take(2), "MULTIFEEDBACK"),
        5 => out("feedback", vec![0, 7], &label),
        6 if p.len() >= 11 && parametrized => out("vibration-raw", take(11), "MULTIVIBRATION"),
        6 if p.len() >= 3 && parametrized => out("vibration", take(3), "MULTIVIBRATION"),
        6 => out("feedback", vec![0, 8], &label),
        7 => out("feedback", vec![0, 8], &label),
        8 if p.len() >= 3 && parametrized => out("vibration", take(3), &label),
        8 => out("vibration", vec![0, p.first().copied().unwrap_or(8), 40], &label),
        9 => out("machine", vec![1, 9, 3, 7, 5, 0], &label),
        10 => out("feedback", vec![0, 5], &label),
        11 if p.len() >= 3 && parametrized => out("vibration", take(3), &label),
        11 => out("vibration", vec![0, 6, 10], &label),
        12 => {
            // CustomTriggerValue: p[0] selects the custom sub-mode.
            let sub = p.first().copied().unwrap_or(0);
            let rest = p.get(1..).unwrap_or_default();
            let some = |n: usize, default: &[i64]| {
                let r = &rest[..n.min(rest.len())];
                if r.iter().any(|&v| v != 0) { r.to_vec() } else { default.to_vec() }
            };
            match sub {
                0 => out("off", vec![], "CUSTOM_OFF"),
                1..=4 => out("feedback", some(2, &[0, 8]), &format!("CUSTOM_RIGID{sub}")),
                5..=8 => out("weapon", some(3, &[2, 6, 8]), &format!("CUSTOM_PULSE{sub}")),
                _ => out("vibration", some(3, &[0, 6, 40]), &format!("CUSTOM{sub}")),
            }
        }
        13 => out("feedback", if p.len() >= 2 { take(2) } else { vec![0, 8] }, &label),
        14 => out("bow", if p.len() >= 4 { take(4) } else { vec![1, 6, 8, 8] }, &label),
        15 => out("galloping", if p.len() >= 5 { take(5) } else { vec![0, 9, 1, 5, 5] }, &label),
        16 => out("weapon", if p.len() >= 3 { take(3) } else { vec![2, 6, 8] }, &label),
        17 => {
            // AutomaticGun: [start, strength, frequency] -> machine.
            if p.len() >= 6 {
                return out("machine", take(6), &label);
            }
            let start = p.first().copied().unwrap_or(1);
            let strength = p.get(1).copied().unwrap_or(7);
            let freq = p.get(2).copied().unwrap_or(40);
            out("machine", vec![start, start.saturating_add(2), strength, strength, freq, 0], &label)
        }
        18 => out("machine", if p.len() >= 6 { take(6) } else { vec![1, 9, 7, 7, 40, 0] }, &label),
        _ => None,
    }
}

fn as_int(v: &Value) -> Option<i64> {
    match v {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().filter(|f| f.is_finite()).map(|f| f as i64)),
        Value::String(s) => s.trim().parse::<i64>().ok().or_else(|| s.trim().parse::<f64>().ok().map(|f| f as i64)),
        Value::Bool(b) => Some(*b as i64),
        _ => None,
    }
}

fn byte(v: i64) -> u8 {
    v.clamp(0, 255) as u8
}

/// Decodes one datagram. An empty vector means "nothing usable".
pub fn decode(data: &[u8]) -> Vec<Command> {
    // Some clients pad the datagram with NUL bytes.
    let trimmed: &[u8] = {
        let start = data.iter().position(|&b| b != 0 && !b.is_ascii_whitespace()).unwrap_or(data.len());
        let end = data.iter().rposition(|&b| b != 0 && !b.is_ascii_whitespace()).map(|i| i + 1).unwrap_or(start);
        &data[start..end.max(start)]
    };
    if matches!(trimmed.first(), Some(b'{') | Some(b'[')) {
        return match serde_json::from_slice::<Value>(trimmed) {
            Ok(payload) => decode_json(&payload),
            Err(_) => Vec::new(),
        };
    }
    let text = String::from_utf8_lossy(trimmed);
    let mut parts = text.split_whitespace();
    if let Some(head) = parts.next() {
        match head.to_lowercase().as_str() {
            "trigger" => return text_trigger(&parts.collect::<Vec<_>>()).into_iter().collect(),
            "lightbar" => return text_lightbar(&parts.collect::<Vec<_>>()).into_iter().collect(),
            "profile" => {
                let name = text.trim()[head.len()..].trim().to_string();
                return if name.is_empty() { vec![] } else { vec![Command::Profile(name)] };
            }
            "restore" => return vec![Command::Restore],
            _ => {}
        }
    }
    // The original binary V1 format.
    if data.len() >= 5 {
        let side = if data[0] == 0 { Side::Left } else { Side::Right };
        let found = match data[1] {
            0 => Some(("off", vec![], "OFF")),
            1 => Some(("feedback", vec![data[2] as i64, data[3] as i64], "FEEDBACK")),
            2 => Some(("weapon", vec![data[2] as i64, data[3] as i64, data[4] as i64], "WEAPON")),
            _ => None,
        };
        if let Some((mode, params, label)) = found {
            if let Some(effect) = TriggerEffect::from_args(mode, &params) {
                return vec![Command::Trigger { side, effect, label: label.into() }];
            }
        }
    }
    Vec::new()
}

fn decode_json(payload: &Value) -> Vec<Command> {
    let Some(obj) = payload.as_object() else { return vec![] };
    let Some(instructions) = obj
        .get("instructions")
        .filter(|v| v.is_array())
        .or_else(|| obj.get("Instructions"))
        .and_then(Value::as_array)
    else {
        return vec![];
    };
    let mut out = Vec::new();
    for instruction in instructions {
        let Some(i) = instruction.as_object() else { continue };
        let Some(kind) = i.get("type").or_else(|| i.get("Type")).and_then(as_int) else { continue };
        let empty = Vec::new();
        let params = i.get("parameters").or_else(|| i.get("Parameters")).and_then(Value::as_array).unwrap_or(&empty);
        // Only controller index 0 (or none) is ours.
        let ours = params.first().map(|c| as_int(c).unwrap_or(0) == 0).unwrap_or(true);
        if !ours {
            continue;
        }
        match kind {
            TRIGGER_UPDATE => out.extend(dsx_trigger(params)),
            RGB_UPDATE => {
                let v: Vec<Option<i64>> = params.iter().skip(1).take(4).map(as_int).collect();
                if v.len() >= 3 && v[..3].iter().all(Option::is_some) {
                    let (r, g, b) = (byte(v[0].unwrap()), byte(v[1].unwrap()), byte(v[2].unwrap()));
                    let mut label = format!("RGB [{r}, {g}, {b}]");
                    let rgb = match v.get(3).copied().flatten() {
                        Some(brightness) => {
                            label.push_str(&format!(" brilho={}", byte(brightness)));
                            ds5::output::scale_color((r, g, b), byte(brightness))
                        }
                        None => (r, g, b),
                    };
                    out.push(Command::Lightbar { rgb, label });
                }
            }
            PLAYER_LED if params.len() >= 2 => {
                out.push(Command::PlayerLeds(as_int(&params[1]).unwrap_or(0).clamp(0, 5) as u8));
            }
            // The enum starts at "One = 0", and 5 is "AllOff".
            PLAYER_LED_NEW if params.len() >= 2 => {
                if let Some(n @ 0..=5) = as_int(&params[1]) {
                    out.push(Command::PlayerLeds(if n == 5 { 0 } else { n as u8 + 1 }));
                }
            }
            RESET_TO_USER => out.push(Command::Reset),
            MIC_LED_OR_RUMBLE if params.len() >= 3 => out.push(Command::Rumble {
                left: byte(as_int(&params[1]).unwrap_or(0)),
                right: byte(as_int(&params[2]).unwrap_or(0)),
            }),
            TRIGGER_THRESHOLD => {} // not exposed by the controller
            _ => {}
        }
    }
    out
}

fn dsx_trigger(params: &[Value]) -> Option<Command> {
    // [controllerIndex, trigger (1 = L2, 2 = R2), mode, ...modeParams]
    if params.len() < 3 {
        return None;
    }
    let side = match as_int(&params[1])? {
        1 => Side::Left,
        2 => Side::Right,
        _ => return None,
    };
    let mode = match &params[2] {
        Value::String(s) => mode_by_name(s)?,
        other => as_int(other)?,
    };
    let extra: Vec<i64> = params[3..].iter().filter_map(as_int).collect();
    match map_mode(mode, &extra) {
        Some((m, p, label)) => {
            let effect = TriggerEffect::from_args(m, &p)?;
            Some(Command::Trigger { side, effect, label })
        }
        None => Some(Command::Unmapped { side, mode, label: mode_name(mode) }),
    }
}

fn text_trigger(args: &[&str]) -> Option<Command> {
    let side = Side::parse(args.first()?)?;
    let mode = args.get(1)?.to_lowercase();
    let nums: Vec<i64> = args[2..].iter().map(|a| a.parse().ok()).collect::<Option<_>>()?;
    let effect = TriggerEffect::from_args(&mode, &nums)?;
    Some(Command::Trigger { side, effect, label: mode.to_uppercase() })
}

fn text_lightbar(args: &[&str]) -> Option<Command> {
    if args.len() != 3 {
        return None;
    }
    let v: Vec<i64> = args.iter().map(|a| a.parse().ok()).collect::<Option<_>>()?;
    let rgb = (byte(v[0]), byte(v[1]), byte(v[2]));
    Some(Command::Lightbar { rgb, label: format!("lightbar {:?}", [rgb.0, rgb.1, rgb.2]) })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(data: &[u8]) -> Command {
        let mut c = decode(data);
        assert_eq!(c.len(), 1, "{:?}", String::from_utf8_lossy(data));
        c.remove(0)
    }

    #[test]
    fn dsx_json_trigger_rgb_led_and_rumble() {
        let packet = br#"{"instructions":[
            {"type":1,"parameters":[0,2,16,2,6,8]},
            {"type":2,"parameters":[0,255,0,0]},
            {"type":3,"parameters":[0,2]},
            {"type":5,"parameters":[0,200,10]},
            {"type":4,"parameters":[0,1,100]}]}"#;
        let c = decode(packet);
        assert_eq!(c.len(), 4);
        assert_eq!(c[0], Command::Trigger { side: Side::Right, effect: TriggerEffect::Weapon { start: 2, end: 6, strength: 8 }, label: "SEMIAUTOGUN".into() });
        assert!(matches!(c[1], Command::Lightbar { rgb: (255, 0, 0), .. }));
        assert_eq!(c[2], Command::PlayerLeds(2));
        assert_eq!(c[3], Command::Rumble { left: 200, right: 10 });
    }

    #[test]
    fn the_instructions_of_the_current_dsx() {
        assert_eq!(one(br#"{"instructions":[{"type":7,"parameters":[0]}]}"#), Command::Reset);
        let leds = |n: i64| decode(format!(r#"{{"instructions":[{{"type":6,"parameters":[0,{n}]}}]}}"#).as_bytes());
        assert_eq!((leds(0), leds(4), leds(5)), (vec![Command::PlayerLeds(1)], vec![Command::PlayerLeds(5)], vec![Command::PlayerLeds(0)]));
        assert!(leds(6).is_empty() && leds(-1).is_empty());
        // The microphone LED is not a rumble.
        assert!(decode(br#"{"instructions":[{"type":5,"parameters":[0,2]}]}"#).is_empty());
    }

    #[test]
    fn huge_parameters_do_not_overflow() {
        assert!(matches!(one(br#"{"instructions":[{"type":1,"parameters":[0,2,17,9223372036854775807,1,1]}]}"#), Command::Trigger { .. }));
    }

    #[test]
    fn capitalised_fields_and_enum_names() {
        let c = one(br#"{"Instructions":[{"Type":1,"Parameters":[0,1,"TriggerMode.Bow",1,4,8,8]}]}"#);
        assert_eq!(c, Command::Trigger { side: Side::Left, effect: TriggerEffect::Bow { start: 1, end: 4, strength: 8, snap: 8 }, label: "BOW".into() });
    }

    #[test]
    fn other_controllers_are_ignored() {
        assert!(decode(br#"{"instructions":[{"type":2,"parameters":[1,255,0,0]}]}"#).is_empty());
    }

    #[test]
    fn rgb_brightness_scales_the_colour() {
        assert!(matches!(one(br#"{"instructions":[{"type":2,"parameters":[0,255,0,0,32]}]}"#),
            Command::Lightbar { rgb: (32, 0, 0), .. }));
    }

    #[test]
    fn the_two_dialects_are_told_apart_by_parameters() {
        // Old dialect: mode 2 with parameters is WEAPON.
        assert_eq!(map_mode(2, &[2, 6, 8]).unwrap().0, "weapon");
        // New dialect: mode 2 zero-filled is the VerySoft preset.
        assert_eq!(map_mode(2, &[0, 0, 0]).unwrap(), ("feedback", vec![0, 2], "VERYSOFT".into()));
        assert_eq!(map_mode(5, &[1, 2, 3, 4, 5, 6, 7, 8, 8, 8]).unwrap().0, "feedback-raw");
        assert_eq!(map_mode(6, &[]).unwrap().1, vec![0, 8]);
    }

    #[test]
    fn custom_and_autogun() {
        assert_eq!(map_mode(12, &[0]).unwrap().0, "off");
        assert_eq!(map_mode(12, &[3, 0, 0]).unwrap(), ("feedback", vec![0, 8], "CUSTOM_RIGID3".into()));
        assert_eq!(map_mode(12, &[6, 2, 5, 7]).unwrap(), ("weapon", vec![2, 5, 7], "CUSTOM_PULSE6".into()));
        assert_eq!(map_mode(17, &[2, 6, 30]).unwrap().1, vec![2, 4, 6, 6, 30, 0]);
        assert!(map_mode(99, &[]).is_none());
    }

    #[test]
    fn unmapped_modes_are_reported_not_dropped() {
        assert_eq!(one(br#"{"instructions":[{"type":1,"parameters":[0,1,42]}]}"#),
            Command::Unmapped { side: Side::Left, mode: 42, label: "MODE42".into() });
    }

    #[test]
    fn text_commands() {
        assert!(matches!(one(b"trigger r2 weapon 2 6 8"), Command::Trigger { side: Side::Right, .. }));
        assert!(matches!(one(b"lightbar 1 2 3"), Command::Lightbar { rgb: (1, 2, 3), .. }));
        assert_eq!(one(b"profile Resident Evil 4"), Command::Profile("Resident Evil 4".into()));
        assert_eq!(one(b"restore"), Command::Restore);
        assert!(decode(b"trigger r2 bogus 1").is_empty());
        assert!(decode(b"lightbar 1 2").is_empty());
    }

    #[test]
    fn nul_padding_is_ignored() {
        assert_eq!(one(b"\0\0restore\0\0\0"), Command::Restore);
    }

    #[test]
    fn binary_v1() {
        assert_eq!(one(&[1, 2, 2, 6, 8]), Command::Trigger { side: Side::Right, effect: TriggerEffect::Weapon { start: 2, end: 6, strength: 8 }, label: "WEAPON".into() });
        assert_eq!(one(&[0, 0, 0, 0, 0]), Command::Trigger { side: Side::Left, effect: TriggerEffect::Off, label: "OFF".into() });
    }

    #[test]
    fn garbage_is_nothing() {
        assert!(decode(b"{ not json").is_empty());
        assert!(decode(b"[1,2,3]").is_empty());
        assert!(decode(b"").is_empty());
        assert!(decode(b"hello").is_empty());
    }
}
