//! "Did something just happen?", not "how loud is it?".
//!
//! An event needs two things at once: enough sound (above the baseline
//! times [`RISE_RATIO`]) and a **rise** (above the previous block times
//! [`ONSET_STEP`]). A decay never rises however long it lasts, while a shot
//! over the tail of the previous one does: that is what tells one long
//! explosion from a burst. A refractory window covers the rest of the beat.
//!
//! Ported from `core/dsp/transient.py`; see there for the measurements.

use super::envelope::SILENCE;

const RISE_RATIO: f64 = 2.2;
/// The baseline rises slowly, or it would absorb the beat before the test.
const BASELINE_UP: f64 = 0.012;
const BASELINE_DOWN: f64 = 0.05;
/// Seconds after an event in which no other is counted.
pub const REFRACTORY: f64 = 0.120;
/// Centre of the plateau that counted every reference scene right.
const ONSET_STEP: f64 = 1.5;
/// A 512-frame block holds less than one cycle of a low note, so its RMS
/// trembles with the phase; this smooths that and still separates onsets
/// 80 ms apart.
const FAST_ALPHA: f64 = 0.35;
/// Blocks with signal before the baseline is trusted.
const WARMUP: u32 = 60;

#[derive(Debug, Clone)]
pub struct Transient {
    block_seconds: f64,
    refractory: f64,
    pub baseline: f64,
    fast: f64,
    previous: f64,
    pub events: u64,
    /// Loud blocks inside the refractory window: the beat lasting.
    pub suppressed: u64,
    armed: bool,
    cooldown: f64,
    blocks: u32,
    discontinuous: bool,
    /// The sound of the last event is still there.
    pub sustained: bool,
    event_blocks: u32,
    last_duration: f64,
}

impl Transient {
    pub fn new(rate: f64, block: usize, refractory: f64) -> Transient {
        Transient {
            block_seconds: block as f64 / rate,
            refractory,
            baseline: 0.0,
            fast: 0.0,
            previous: 0.0,
            events: 0,
            suppressed: 0,
            armed: true,
            cooldown: 0.0,
            blocks: 0,
            discontinuous: false,
            sustained: false,
            event_blocks: 0,
            last_duration: 0.0,
        }
    }

    /// The capture skipped audio. The next block is compared with one from
    /// before the gap, and landing on a louder stretch would look like an
    /// onset: that one block does not count.
    pub fn discontinuity(&mut self) {
        self.discontinuous = true;
    }

    /// Seconds the current event has lasted, or the last one did.
    pub fn duration(&self) -> f64 {
        if self.sustained { self.event_blocks as f64 * self.block_seconds } else { self.last_duration }
    }

    /// One block's RMS. Returns the event's strength (its `salience`) in
    /// the block where it happens, 0 in every other.
    pub fn feed(&mut self, rms: f64, salience: f64) -> f64 {
        if rms > self.fast {
            self.fast = rms;
        } else {
            self.fast += FAST_ALPHA * (rms - self.fast);
        }
        let level = self.fast;
        let base = self.baseline;
        let previous = std::mem::replace(&mut self.previous, level);

        // Frozen during an event: learning from it would teach the detector
        // that a burst is normal, and it went deaf halfway through one.
        if self.armed {
            self.baseline += if level > base { BASELINE_UP } else { BASELINE_DOWN } * (level - base);
        }
        if level > SILENCE {
            self.blocks = self.blocks.saturating_add(1);
        }
        if self.sustained {
            if level > self.baseline * RISE_RATIO && level > SILENCE {
                self.event_blocks += 1;
            } else {
                self.sustained = false;
                self.last_duration = self.event_blocks as f64 * self.block_seconds;
            }
        }
        if self.cooldown > 0.0 {
            self.cooldown -= self.block_seconds;
            if level > base * RISE_RATIO && level > SILENCE {
                self.suppressed += 1;
            }
            self.armed = false;
            return 0.0;
        }
        self.armed = true;
        if std::mem::take(&mut self.discontinuous) {
            return 0.0;
        }
        // Sound coming out of absolute silence is audio starting, not a beat.
        if self.blocks < WARMUP || level <= SILENCE || base <= SILENCE {
            return 0.0;
        }
        if level / base < RISE_RATIO || level < previous * ONSET_STEP {
            return 0.0;
        }
        self.events += 1;
        self.armed = false;
        self.cooldown = self.refractory;
        self.sustained = true;
        self.event_blocks = 1;
        salience.clamp(0.0, 1.0)
    }
}
