//! Reading the audio that goes to the controller, and acting on it.
//!
//! `capture` takes blocks from PipeWire, [`Analyzer`] turns each one into a
//! [`Reading`], and two consumers may act on it: `triggers` (adaptive
//! triggers) and `haptics` (the dongle's auto-haptics gain). `engine` owns
//! the threads. With neither consumer on, nothing is written anywhere.

pub mod bands;
pub mod capture;
pub mod engine;
pub mod envelope;
pub mod haptics;
pub mod transient;
pub mod triggers;

use bands::BandBank;
use envelope::{AutoGain, Envelope, SILENCE};
use transient::{Transient, REFRACTORY};

pub const RATE: u32 = 48_000;
pub const BLOCK: usize = 512;
pub const BLOCK_SECONDS: f64 = BLOCK as f64 / RATE as f64;

/// What is known about the sound after one block.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Reading {
    /// 0..1: how much the sound stands out from this game's background.
    pub level: f64,
    /// 0..1: the level against this game's ceiling.
    pub absolute: f64,
    pub rms: f64,
    pub rms_wide: f64,
    pub peak: f64,
    /// Strength of the event that happened in this block, else 0.
    pub transient: f64,
    pub events: u64,
    /// The sound of the last event is still there.
    pub sustained: bool,
    pub duration: f64,
    pub floor: f64,
    pub ceiling: f64,
    pub confidence: f64,
    pub calibrated: bool,
    pub baseline: f64,
    /// -1 (bass) to +1 (treble).
    pub tilt: f64,
    pub low: f64,
    pub mid: f64,
    pub high: f64,
}

impl Reading {
    /// Ceiling over floor: the dynamics the normalisation has to work with.
    pub fn ratio(&self) -> f64 {
        self.ceiling / self.floor.max(SILENCE)
    }
}

/// The whole analysis of a mono signal, with no threads and no clock.
pub struct Analyzer {
    envelope: Envelope,
    gain: AutoGain,
    transient: Transient,
    bands: BandBank,
}

impl Default for Analyzer {
    fn default() -> Self {
        let rate = RATE as f64;
        Analyzer {
            envelope: Envelope::new(rate),
            gain: AutoGain::default(),
            transient: Transient::new(rate, BLOCK, REFRACTORY),
            bands: BandBank::new(rate),
        }
    }
}

impl Analyzer {
    /// Audio was skipped before the next block.
    pub fn discontinuity(&mut self) {
        self.transient.discontinuity();
    }

    pub fn feed(&mut self, mono: &[f32]) -> Reading {
        let envelope = self.envelope.feed(mono);
        let level = self.gain.feed(envelope);
        // The wide-band RMS, not the envelope: its slow release hides an
        // onset on top of the previous tail, and 250 Hz hides a sharp crack.
        let transient = self.transient.feed(self.envelope.rms_wide, level);
        self.bands.feed(mono);
        let (low, mid, high) = self.bands.groups();
        Reading {
            level,
            absolute: self.gain.absolute,
            rms: self.envelope.rms,
            rms_wide: self.envelope.rms_wide,
            peak: self.envelope.peak,
            transient,
            events: self.transient.events,
            sustained: self.transient.sustained,
            duration: self.transient.duration(),
            floor: self.gain.floor,
            ceiling: self.gain.ceiling,
            confidence: self.gain.confidence,
            calibrated: self.gain.calibrated,
            baseline: self.transient.baseline,
            tilt: self.bands.tilt(),
            low,
            mid,
            high,
        }
    }
}
