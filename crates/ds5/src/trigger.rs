//! Adaptive-trigger effects.
//!
//! The mode byte and the 10-byte payload were derived from what
//! `dualsensectl` writes to hidraw and checked byte by byte against it
//! (see the Python project's `tools/verify_trigger.py`); the tests below
//! freeze those captures. Common grammar:
//!
//! - bytes 0-1: little-endian 16-bit mask of active positions (0..=9);
//! - bytes 2-5: 3-bit strengths, one per position, LSB first (modes with a
//!   strength per position), or packed 3-bit fields in byte 2 (the rest).
//!
//! [`TriggerEffect::from_args`] applies the ranges `dualsensectl` 0.7.0
//! accepts, so anything built from user or game input is always encodable.

pub const POSITIONS: usize = 10;
pub const PAYLOAD: usize = 10;
/// Mode byte plus payload, as laid out in the output report.
pub const BLOCK: usize = 11;

/// Which trigger.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Side {
    Left,
    Right,
}

impl Side {
    /// `l2`/`left` and `r2`/`right`, case-insensitive.
    pub fn parse(text: &str) -> Option<Side> {
        match text.to_ascii_lowercase().as_str() {
            "l2" | "left" => Some(Side::Left),
            "r2" | "right" => Some(Side::Right),
            _ => None,
        }
    }
}

/// A trigger effect with parameters already inside the firmware's ranges.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TriggerEffect {
    Off,
    /// Constant resistance from `position` to the end of travel.
    Feedback { position: u8, strength: u8 },
    /// Resists between `start` and `end`, then gives way.
    Weapon { start: u8, end: u8, strength: u8 },
    /// Tension along the travel that snaps at the end.
    Bow { start: u8, end: u8, strength: u8, snap: u8 },
    /// Two alternating beats.
    Galloping { start: u8, end: u8, foot1: u8, foot2: u8, frequency: u8 },
    /// Rhythmic vibration with two strengths.
    Machine { start: u8, end: u8, strength_a: u8, strength_b: u8, frequency: u8, period: u8 },
    /// Vibration from `position` to the end of travel.
    Vibration { position: u8, amplitude: u8, frequency: u8 },
    /// One strength (0..=8, 0 = inactive) per position.
    FeedbackRaw { strengths: [u8; POSITIONS] },
    /// One amplitude (0..=8, 0 = inactive) per position, plus frequency.
    VibrationRaw { amplitudes: [u8; POSITIONS], frequency: u8 },
}

fn clamp(value: Option<i64>, low: i64, high: i64, default: i64) -> u8 {
    value.unwrap_or(default).clamp(low, high) as u8
}

impl TriggerEffect {
    /// Builds an effect from a mode name and loose integer parameters,
    /// clamping each to the range `dualsensectl` 0.7.0 accepts. Missing
    /// parameters take the same defaults the Python app used. `None` only
    /// for an unknown mode.
    pub fn from_args(mode: &str, params: &[i64]) -> Option<TriggerEffect> {
        let get = |i: usize| params.get(i).copied();
        let effect = match mode.to_ascii_lowercase().as_str() {
            "off" | "normal" | "none" => TriggerEffect::Off,
            "feedback" => TriggerEffect::Feedback {
                position: clamp(get(0), 0, 9, 0),
                strength: clamp(get(1), 1, 8, 8),
            },
            "weapon" => {
                let start = clamp(get(0), 2, 7, 2);
                let end = clamp(get(1), start as i64 + 1, 8, 6.max(start as i64 + 1));
                TriggerEffect::Weapon { start, end, strength: clamp(get(2), 1, 8, 8) }
            }
            "bow" => {
                let start = clamp(get(0), 1, 7, 1);
                let end = clamp(get(1), start as i64 + 1, 8, 4.max(start as i64 + 1));
                TriggerEffect::Bow {
                    start,
                    end,
                    strength: clamp(get(2), 1, 8, 8),
                    snap: clamp(get(3), 1, 8, 8),
                }
            }
            "galloping" => {
                let start = clamp(get(0), 0, 8, 0);
                let end = clamp(get(1), start as i64 + 1, 9, 9);
                let foot1 = clamp(get(2), 0, 6, 1);
                let foot2 = clamp(get(3), foot1 as i64 + 1, 7, 5.max(foot1 as i64 + 1));
                TriggerEffect::Galloping { start, end, foot1, foot2, frequency: clamp(get(4), 1, 7, 5) }
            }
            "machine" => {
                let start = clamp(get(0), 1, 8, 1);
                let end = clamp(get(1), start as i64 + 1, 9, 9);
                TriggerEffect::Machine {
                    start,
                    end,
                    strength_a: clamp(get(2), 0, 7, 7),
                    strength_b: clamp(get(3), 0, 7, 7),
                    frequency: clamp(get(4), 1, 255, 40),
                    period: clamp(get(5), 0, 255, 0),
                }
            }
            "vibration" => TriggerEffect::Vibration {
                position: clamp(get(0), 0, 9, 0),
                amplitude: clamp(get(1), 1, 8, 8),
                frequency: clamp(get(2), 1, 255, 40),
            },
            "feedback-raw" => {
                let mut strengths = [0u8; POSITIONS];
                for (i, s) in strengths.iter_mut().enumerate() {
                    *s = clamp(get(i), 0, 8, 0);
                }
                TriggerEffect::FeedbackRaw { strengths }
            }
            "vibration-raw" => {
                let mut amplitudes = [0u8; POSITIONS];
                for (i, a) in amplitudes.iter_mut().enumerate() {
                    *a = clamp(get(i), 0, 8, 0);
                }
                TriggerEffect::VibrationRaw { amplitudes, frequency: clamp(get(10), 1, 255, 40) }
            }
            _ => return None,
        };
        Some(effect)
    }

    /// The mode name `dualsensectl` uses.
    pub fn mode_name(&self) -> &'static str {
        match self {
            TriggerEffect::Off => "off",
            TriggerEffect::Feedback { .. } => "feedback",
            TriggerEffect::Weapon { .. } => "weapon",
            TriggerEffect::Bow { .. } => "bow",
            TriggerEffect::Galloping { .. } => "galloping",
            TriggerEffect::Machine { .. } => "machine",
            TriggerEffect::Vibration { .. } => "vibration",
            TriggerEffect::FeedbackRaw { .. } => "feedback-raw",
            TriggerEffect::VibrationRaw { .. } => "vibration-raw",
        }
    }

    /// `(mode byte, payload)` as the controller expects them.
    pub fn encode(&self) -> (u8, [u8; PAYLOAD]) {
        let mut p = [0u8; PAYLOAD];
        match *self {
            TriggerEffect::Off => (0x05, p),
            TriggerEffect::Feedback { position, strength } => {
                let mut strengths = [0u8; POSITIONS];
                for s in strengths.iter_mut().skip(position as usize) {
                    *s = strength;
                }
                (0x21, per_position(&strengths, None))
            }
            TriggerEffect::FeedbackRaw { strengths } => (0x21, per_position(&strengths, None)),
            TriggerEffect::Vibration { position, amplitude, frequency } => {
                let mut amplitudes = [0u8; POSITIONS];
                for a in amplitudes.iter_mut().skip(position as usize) {
                    *a = amplitude;
                }
                (0x26, per_position(&amplitudes, Some(frequency)))
            }
            TriggerEffect::VibrationRaw { amplitudes, frequency } => {
                (0x26, per_position(&amplitudes, Some(frequency)))
            }
            TriggerEffect::Weapon { start, end, strength } => {
                set_mask(&mut p, mask(&[start, end]));
                p[2] = strength.wrapping_sub(1) & 0x07;
                (0x25, p)
            }
            TriggerEffect::Bow { start, end, strength, snap } => {
                set_mask(&mut p, mask(&[start, end]));
                p[2] = (strength.wrapping_sub(1) & 0x07) | ((snap.wrapping_sub(1) & 0x07) << 3);
                (0x22, p)
            }
            TriggerEffect::Galloping { start, end, foot1, foot2, frequency } => {
                set_mask(&mut p, mask(&[start, end]));
                p[2] = (foot2 & 0x07) | ((foot1 & 0x07) << 3);
                p[3] = frequency;
                (0x23, p)
            }
            TriggerEffect::Machine { start, end, strength_a, strength_b, frequency, period } => {
                set_mask(&mut p, mask(&[start, end]));
                p[2] = (strength_a & 0x07) | ((strength_b & 0x07) << 3);
                p[3] = frequency;
                p[4] = period;
                (0x27, p)
            }
        }
    }

    /// The 11-byte block (mode + payload) that goes into the output report.
    pub fn block(&self) -> [u8; BLOCK] {
        let (mode, payload) = self.encode();
        let mut block = [0u8; BLOCK];
        block[0] = mode;
        block[1..].copy_from_slice(&payload);
        block
    }
}

fn mask(positions: &[u8]) -> u16 {
    positions
        .iter()
        .filter(|&&p| (p as usize) < POSITIONS)
        .fold(0u16, |m, &p| m | (1 << p))
}

fn set_mask(payload: &mut [u8; PAYLOAD], mask: u16) {
    payload[0..2].copy_from_slice(&mask.to_le_bytes());
}

/// Positions with a non-zero value are active; each stores `value - 1` in
/// 3 bits. Vibration also carries its frequency in byte 8.
fn per_position(values: &[u8; POSITIONS], frequency: Option<u8>) -> [u8; PAYLOAD] {
    let mut p = [0u8; PAYLOAD];
    let mut m = 0u16;
    let mut packed = 0u32;
    for (i, &v) in values.iter().enumerate() {
        if v > 0 {
            m |= 1 << i;
            packed |= ((v - 1) as u32 & 0x07) << (3 * i);
        }
    }
    set_mask(&mut p, m);
    p[2..6].copy_from_slice(&packed.to_le_bytes());
    if let Some(f) = frequency {
        p[8] = f;
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(effect: &TriggerEffect) -> (u8, String) {
        let (mode, payload) = effect.encode();
        let text = payload.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(" ");
        (mode, text)
    }

    fn check(mode: &str, params: &[i64], expected_mode: u8, expected: &str) {
        let effect = TriggerEffect::from_args(mode, params).expect(mode);
        assert_eq!(hex(&effect), (expected_mode, expected.to_string()), "{mode} {params:?}");
    }

    // Captured from the real dualsensectl (Python tests/unit/test_trigger_ranges.py).
    #[test]
    fn off() {
        check("off", &[], 0x05, "00 00 00 00 00 00 00 00 00 00");
    }

    #[test]
    fn feedback_packs_a_strength_per_position() {
        check("feedback", &[2, 6], 0x21, "fc 03 40 db b6 2d 00 00 00 00");
        check("feedback", &[0, 1], 0x21, "ff 03 00 00 00 00 00 00 00 00");
        check("feedback", &[0, 8], 0x21, "ff 03 ff ff ff 3f 00 00 00 00");
        check("feedback", &[9, 8], 0x21, "00 02 00 00 00 38 00 00 00 00");
    }

    #[test]
    fn weapon_is_two_positions_and_a_force() {
        check("weapon", &[2, 6, 8], 0x25, "44 00 07 00 00 00 00 00 00 00");
        check("weapon", &[2, 8, 1], 0x25, "04 01 00 00 00 00 00 00 00 00");
        check("weapon", &[7, 8, 8], 0x25, "80 01 07 00 00 00 00 00 00 00");
    }

    #[test]
    fn bow_packs_force_and_snap_in_one_byte() {
        check("bow", &[1, 5, 1, 1], 0x22, "22 00 00 00 00 00 00 00 00 00");
        check("bow", &[1, 5, 8, 8], 0x22, "22 00 3f 00 00 00 00 00 00 00");
        check("bow", &[1, 5, 1, 8], 0x22, "22 00 38 00 00 00 00 00 00 00");
    }

    #[test]
    fn galloping_packs_both_feet() {
        check("galloping", &[0, 9, 2, 5, 4], 0x23, "01 02 15 04 00 00 00 00 00 00");
        check("galloping", &[0, 9, 0, 1, 4], 0x23, "01 02 01 04 00 00 00 00 00 00");
    }

    #[test]
    fn machine_carries_frequency_and_period() {
        check("machine", &[1, 9, 7, 7, 40, 0], 0x27, "02 02 3f 28 00 00 00 00 00 00");
        check("machine", &[1, 9, 0, 7, 40, 0], 0x27, "02 02 38 28 00 00 00 00 00 00");
    }

    #[test]
    fn vibration_has_the_frequency_at_the_end() {
        check("vibration", &[0, 1, 40], 0x26, "ff 03 00 00 00 00 00 00 28 00");
        check("vibration", &[3, 8, 255], 0x26, "f8 03 00 fe ff 3f 00 00 ff 00");
    }

    #[test]
    fn raw_feedback_matches_the_shorthand() {
        let raw = TriggerEffect::from_args("feedback-raw", &[0, 0, 6, 6, 6, 6, 6, 6, 6, 6]).unwrap();
        let short = TriggerEffect::from_args("feedback", &[2, 6]).unwrap();
        assert_eq!(raw.encode(), short.encode());
    }

    #[test]
    fn unknown_mode_is_none() {
        assert!(TriggerEffect::from_args("bogus", &[1, 2]).is_none());
    }

    #[test]
    fn out_of_range_values_are_clamped() {
        assert_eq!(
            TriggerEffect::from_args("weapon", &[0, 99, 50]).unwrap(),
            TriggerEffect::Weapon { start: 2, end: 8, strength: 8 }
        );
        assert_eq!(
            TriggerEffect::from_args("galloping", &[5, 2, 6, 1, 0]).unwrap(),
            TriggerEffect::Galloping { start: 5, end: 6, foot1: 6, foot2: 7, frequency: 1 }
        );
    }

    #[test]
    fn missing_parameters_take_defaults() {
        assert_eq!(
            TriggerEffect::from_args("feedback", &[]).unwrap(),
            TriggerEffect::Feedback { position: 0, strength: 8 }
        );
    }
}
