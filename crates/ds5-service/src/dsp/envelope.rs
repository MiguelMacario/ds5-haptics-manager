//! From raw samples to a 0..1 level.
//!
//! [`Envelope`] answers "how much energy is there now"; [`AutoGain`]
//! answers "how much is that *for this game*". Games differ by orders of
//! magnitude in level, so no fixed threshold works across them.
//!
//! Ported from the Python app (`core/dsp/envelope.py`), where every
//! constant was measured; `tests/dsp_vectors.rs` compares both.

use std::f64::consts::PI;

/// Low-pass before measuring energy: touch is about the low end.
const LOWPASS_HZ: f64 = 250.0;
/// Instant attack, slow release (per block).
const RELEASE: f64 = 0.06;

// Auto-gain steps, per block (~93.75 blocks/s).
const FLOOR_UP: f64 = 0.002;
const FLOOR_DOWN: f64 = 0.05;
const CEIL_UP: f64 = 0.35;
const CEIL_DOWN: f64 = 0.0015;
/// Below this ceiling/floor ratio there are no dynamics, only background;
/// above [`GOOD_RATIO`] the normalisation is fully trusted. A ratio, not an
/// absolute range: a quiet game has all its dynamics below any threshold
/// that would suit a loud one.
const MIN_RATIO: f64 = 1.4;
const GOOD_RATIO: f64 = 2.5;
/// Digital silence, which a ratio alone cannot see.
pub const SILENCE: f64 = 1e-4;
/// Blocks *with signal* before the normalisation counts as calibrated.
const WARMUP: u32 = 120;

/// `alpha` of a one-pole low-pass.
pub fn one_pole_alpha(cutoff_hz: f64, rate: f64) -> f64 {
    let dt = 1.0 / rate;
    let rc = 1.0 / (2.0 * PI * cutoff_hz.max(1.0));
    dt / (rc + dt)
}

/// Block energy, smoothed with a fast attack and a slow release.
#[derive(Debug, Clone)]
pub struct Envelope {
    alpha: f64,
    low: f64,
    pub value: f64,
    pub rms: f64,
    /// RMS **without** the low-pass. Right for detection: filtered at
    /// 250 Hz, a 3 kHz crack is invisible to the transient detector.
    pub rms_wide: f64,
    pub peak: f64,
}

impl Envelope {
    pub fn new(rate: f64) -> Envelope {
        Envelope { alpha: one_pole_alpha(LOWPASS_HZ, rate), low: 0.0, value: 0.0, rms: 0.0, rms_wide: 0.0, peak: 0.0 }
    }

    pub fn feed(&mut self, mono: &[f32]) -> f64 {
        if mono.is_empty() {
            return self.value;
        }
        let (mut sum, mut wide, mut peak) = (0.0, 0.0, 0.0f64);
        for &x in mono {
            let x = x as f64;
            wide += x * x;
            self.low += self.alpha * (x - self.low);
            sum += self.low * self.low;
            peak = peak.max(self.low.abs());
        }
        let n = mono.len() as f64;
        self.rms = (sum / n).sqrt();
        self.rms_wide = (wide / n).sqrt();
        self.peak = peak;
        if self.rms > self.value {
            self.value = self.rms;
        } else {
            self.value += RELEASE * (self.rms - self.value);
        }
        self.value
    }
}

/// Normalises to 0..1 by following the game's own floor and ceiling.
///
/// Two outputs for two questions: `value` is **salience**, how much a sound
/// stands out from this game's recent background (a constant sound *is* the
/// background and fades to zero); `absolute` is the level against the
/// ceiling, which keeps following a constant engine or rain.
#[derive(Debug, Clone, Default)]
pub struct AutoGain {
    pub floor: f64,
    pub ceiling: f64,
    pub value: f64,
    pub absolute: f64,
    pub confidence: f64,
    pub calibrated: bool,
    blocks: u32,
}

impl AutoGain {
    pub fn feed(&mut self, level: f64) -> f64 {
        // The floor rises slowly (a loud scene is not "this game's
        // silence") and falls fast; the ceiling does the opposite.
        self.floor += if level < self.floor { FLOOR_DOWN } else { FLOOR_UP } * (level - self.floor);
        self.ceiling += if level > self.ceiling { CEIL_UP } else { CEIL_DOWN } * (level - self.ceiling);
        self.ceiling = self.ceiling.max(self.floor);

        if self.ceiling > SILENCE {
            self.blocks = self.blocks.saturating_add(1);
            self.calibrated |= self.blocks >= WARMUP;
        }
        self.absolute = if self.ceiling <= SILENCE { 0.0 } else { (level / self.ceiling).clamp(0.0, 1.0) };

        let range = self.ceiling - self.floor;
        self.confidence = if self.ceiling <= SILENCE || range <= 0.0 {
            0.0
        } else {
            ((self.ceiling / self.floor.max(SILENCE) - MIN_RATIO) / (GOOD_RATIO - MIN_RATIO)).clamp(0.0, 1.0)
        };
        self.value = if self.confidence <= 0.0 { 0.0 } else { ((level - self.floor) / range).clamp(0.0, 1.0) * self.confidence };
        self.value
    }
}
