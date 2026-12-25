//! Turns the audio analysis into adaptive trigger effects.
//!
//! The rules that come with writing to the controller:
//! - **DSX goes first.** When a game drives a trigger through the bridge,
//!   this engine stays quiet on that side and forgets what it had applied.
//! - **The user's preset is the rest state.** Between events and when
//!   turned off, a trigger goes back to the chosen preset, not to neutral.
//! - **At most one write per [`MIN_INTERVAL`] per trigger**: they share the
//!   dongle's radio with the haptics waveform.
//!
//! Ported from `core/dsp/triggers.py`.

use std::time::{Duration, Instant};

use ds5::{Side, TriggerEffect};

use super::Reading;

pub const MIN_INTERVAL: Duration = Duration::from_millis(40);
/// How long an impact is held. Under ~80 ms the firmware does not finish
/// the transition before being told to let go.
const IMPACT_HOLD: Duration = Duration::from_millis(100);
// Where the energy is shapes the pulse: bass lasts longer and starts
// earlier in the travel, treble is short and dry.
const TILT: f64 = 0.25;
const HOLD_BASS: Duration = Duration::from_millis(180);
const HOLD_TREBLE: Duration = Duration::from_millis(70);
/// A sound that goes on keeps the trigger firm, up to this.
const HOLD_MAX: Duration = Duration::from_millis(300);
/// How long the effect outlives the end of the sound when extended.
const SUSTAIN_TAIL: Duration = Duration::from_millis(80);
/// A smaller change in strength is not felt.
const MIN_DELTA: f64 = 0.06;
/// Time constant of the Continuous level. Rain and engines are broadband
/// noise whose level trembles on every block; unsmoothed, the trigger
/// shook in the hand at ~22 writes per second with a constant sound.
const CONTINUOUS_SMOOTH: f64 = 0.25;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Reacts to events.
    Impact,
    /// Follows the intensity.
    Continuous,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Config {
    pub left: bool,
    pub right: bool,
    pub mode: Mode,
    /// 0..1. The higher, the lower the threshold.
    pub sensitivity: f64,
    /// 0..1. Scales the effect.
    pub intensity: f64,
    /// Let the spectral tilt shape each pulse.
    pub shape_by_bands: bool,
}

impl Config {
    fn drives(&self, side: Side) -> bool {
        if side == Side::Left { self.left } else { self.right }
    }

    /// Minimum strength that counts. Never zero: the trigger would fire on
    /// background changes and never let go.
    pub fn threshold(&self) -> f64 {
        0.55 - 0.50 * self.sensitivity.clamp(0.0, 1.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Written,
    /// DSX owns this trigger.
    Yielded,
    Failed,
}

pub trait Pad {
    /// `None` puts the user's preset back. Must not write over DSX.
    fn write(&self, side: Side, effect: Option<TriggerEffect>) -> Outcome;
    fn yielding(&self, side: Side) -> bool;
    /// Changes whenever the trigger state was changed by someone else (the
    /// pad reconnected, the user picked a preset).
    fn generation(&self) -> u64;
}

#[derive(Debug, Clone, Copy)]
struct Event {
    strength: f64,
    tilt: Option<f64>,
    started: Instant,
    release_at: Instant,
}

#[derive(Debug, Clone, Default)]
struct Trigger {
    /// Strength on the pad now; 0 = the user's preset.
    applied: f64,
    last_write: Option<Instant>,
    event: Option<Event>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Status {
    pub left: f64,
    pub right: f64,
    pub writes: u64,
    pub left_yielded: bool,
    pub right_yielded: bool,
    pub failing: bool,
}

#[derive(Default)]
pub struct TriggerEngine {
    left: Trigger,
    right: Trigger,
    smooth: Option<(f64, Instant)>,
    generation: Option<u64>,
    pub status: Status,
}

fn hold_for(tilt: Option<f64>) -> Duration {
    match tilt {
        Some(t) if t <= -TILT => HOLD_BASS,
        Some(t) if t >= TILT => HOLD_TREBLE,
        _ => IMPACT_HOLD,
    }
}

/// Starts far along the travel: from rest it would be a locked trigger, not
/// one that reacts.
fn effect(strength: f64, tilt: Option<f64>) -> TriggerEffect {
    let force = ((strength * 8.0).round() as i64).clamp(1, 8);
    let position = match tilt {
        Some(t) if t <= -TILT => 5,
        Some(t) if t >= TILT => 7,
        _ => 6,
    };
    TriggerEffect::from_args("feedback", &[position, force]).unwrap_or(TriggerEffect::Off)
}

impl TriggerEngine {
    /// One reading. Also called with a silent one while no audio arrives,
    /// so a trigger never stays firm because the sound stopped coming.
    pub fn feed(&mut self, reading: &Reading, config: &Config, pad: &(impl Pad + ?Sized), now: Instant) {
        let generation = pad.generation();
        if self.generation.replace(generation).is_some_and(|g| g != generation) {
            // Whoever changed it left the user's preset there.
            self.left.applied = 0.0;
            self.right.applied = 0.0;
        }
        self.smooth(reading, config, now);
        let writes = self.status.writes;
        for side in [Side::Left, Side::Right] {
            let smooth = self.smooth.map(|s| s.0);
            let trigger = if side == Side::Left { &mut self.left } else { &mut self.right };
            let yielded = config.drives(side) && pad.yielding(side);
            if yielded {
                *trigger = Trigger { last_write: trigger.last_write, ..Default::default() };
            }
            *(if side == Side::Left { &mut self.status.left_yielded } else { &mut self.status.right_yielded }) = yielded;
            if yielded {
                continue;
            }
            // A side that is no longer a target is released here.
            let wanted = if !config.drives(side) {
                trigger.event = None;
                0.0
            } else if config.mode == Mode::Continuous {
                trigger.event = None;
                continuous(smooth.unwrap_or(0.0), config)
            } else {
                impact(trigger, reading, config, now)
            };
            let tilt = trigger.event.and_then(|e| e.tilt);
            if let Some(outcome) = write(trigger, side, wanted, tilt, pad, now) {
                self.status.failing = outcome == Outcome::Failed;
                self.status.writes += (outcome == Outcome::Written) as u64;
            }
        }
        if self.status.writes != writes {
            // Our own write may have reopened the node, which counts as a
            // change; it is not someone else's.
            self.generation = Some(pad.generation());
        }
        (self.status.left, self.status.right) = (self.left.applied, self.right.applied);
    }

    fn smooth(&mut self, reading: &Reading, config: &Config, now: Instant) {
        if config.mode != Mode::Continuous {
            self.smooth = None;
            return;
        }
        // Stepped by the clock: if the capture stalls, the time that went
        // by still counts. Once per reading, not once per side.
        self.smooth = Some(match self.smooth {
            None => (reading.absolute, now),
            Some((level, at)) => {
                let step = now.saturating_duration_since(at).as_secs_f64();
                (level + (1.0 - (-step / CONTINUOUS_SMOOTH).exp()) * (reading.absolute - level), now)
            }
        });
    }

    /// Gives back the triggers this engine had taken, and only those.
    pub fn release(&mut self, pad: &(impl Pad + ?Sized)) {
        let stale = self.generation.is_some_and(|g| g != pad.generation());
        for side in [Side::Left, Side::Right] {
            let trigger = if side == Side::Left { &self.left } else { &self.right };
            if trigger.applied != 0.0 && !stale && !pad.yielding(side) {
                // Once more if it fails: nobody comes back to fix it later.
                if pad.write(side, None) == Outcome::Failed {
                    pad.write(side, None);
                }
            }
        }
        *self = TriggerEngine::default();
    }
}

/// Follows the level against the game's ceiling. Salience would fade: an
/// engine *is* the background.
fn continuous(level: f64, config: &Config) -> f64 {
    let threshold = config.threshold() * 0.5;
    if level <= threshold {
        return 0.0;
    }
    ((level - threshold) / (1.0 - threshold)).min(1.0) * config.intensity
}

fn impact(trigger: &mut Trigger, reading: &Reading, config: &Config, now: Instant) -> f64 {
    if reading.transient >= config.threshold() {
        let tilt = config.shape_by_bands.then_some(reading.tilt);
        trigger.event = Some(Event {
            strength: (reading.transient * config.intensity).min(1.0),
            tilt,
            started: now,
            release_at: now + hold_for(tilt),
        });
    }
    let Some(event) = trigger.event.as_mut() else { return 0.0 };
    if reading.sustained {
        event.release_at = event.release_at.max((now + SUSTAIN_TAIL).min(event.started + HOLD_MAX));
    }
    if now < event.release_at {
        // Kept even when the write has to wait for MIN_INTERVAL, so an
        // event right after a release is late, not lost.
        return event.strength;
    }
    trigger.event = None;
    0.0
}

fn write(trigger: &mut Trigger, side: Side, wanted: f64, tilt: Option<f64>, pad: &(impl Pad + ?Sized), now: Instant) -> Option<Outcome> {
    let releasing = wanted <= 0.0 && trigger.applied != 0.0;
    if (wanted - trigger.applied).abs() < MIN_DELTA && !releasing {
        return None;
    }
    if trigger.last_write.is_some_and(|t| now.saturating_duration_since(t) < MIN_INTERVAL) {
        return None;
    }
    trigger.last_write = Some(now);
    let outcome = pad.write(side, (wanted > 0.0).then(|| effect(wanted, tilt)));
    match outcome {
        Outcome::Written => trigger.applied = wanted.max(0.0),
        Outcome::Yielded => trigger.applied = 0.0,
        // Not marked as applied: the pad may be away.
        Outcome::Failed => {}
    }
    Some(outcome)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    #[derive(Default)]
    struct Fake {
        writes: RefCell<Vec<(Side, Option<TriggerEffect>)>>,
        dsx: Cell<Option<Side>>,
        generation: Cell<u64>,
        broken: Cell<bool>,
    }

    impl Pad for Fake {
        fn write(&self, side: Side, effect: Option<TriggerEffect>) -> Outcome {
            if self.broken.get() {
                return Outcome::Failed;
            }
            self.writes.borrow_mut().push((side, effect));
            Outcome::Written
        }
        fn yielding(&self, side: Side) -> bool {
            self.dsx.get() == Some(side)
        }
        fn generation(&self) -> u64 {
            self.generation.get()
        }
    }

    impl Fake {
        fn take(&self) -> Vec<(Side, Option<TriggerEffect>)> {
            self.writes.take()
        }
    }

    const CONFIG: Config = Config { left: true, right: true, mode: Mode::Impact, sensitivity: 0.5, intensity: 1.0, shape_by_bands: false };
    const RIGHT: Config = Config { left: false, ..CONFIG };

    fn hit(strength: f64) -> Reading {
        Reading { transient: strength, ..Default::default() }
    }

    fn feedback(position: i64, force: i64) -> Option<TriggerEffect> {
        TriggerEffect::from_args("feedback", &[position, force])
    }

    struct Clock(Instant);
    impl Clock {
        fn after(&self, ms: u64) -> Instant {
            self.0 + Duration::from_millis(ms)
        }
    }

    fn setup() -> (TriggerEngine, Fake, Clock) {
        (TriggerEngine::default(), Fake::default(), Clock(Instant::now()))
    }

    #[test]
    fn an_impact_is_applied_and_then_the_preset_comes_back() {
        let (mut e, pad, t) = setup();
        e.feed(&hit(1.0), &RIGHT, &pad, t.after(0));
        assert_eq!(pad.take(), [(Side::Right, feedback(6, 8))]);
        e.feed(&hit(0.0), &RIGHT, &pad, t.after(50));
        assert!(pad.take().is_empty());
        e.feed(&hit(0.0), &RIGHT, &pad, t.after(101));
        // `None` is the user's preset, never a neutral trigger.
        assert_eq!(pad.take(), [(Side::Right, None)]);
        e.feed(&hit(0.0), &RIGHT, &pad, t.after(200));
        assert!(pad.take().is_empty());
    }

    #[test]
    fn dsx_owns_only_the_trigger_it_drives() {
        let (mut e, pad, t) = setup();
        pad.dsx.set(Some(Side::Right));
        e.feed(&hit(1.0), &CONFIG, &pad, t.after(0));
        assert_eq!(pad.take().iter().map(|w| w.0).collect::<Vec<_>>(), [Side::Left]);
        assert!(e.status.right_yielded && !e.status.left_yielded);
    }

    #[test]
    fn taken_over_by_dsx_nothing_is_written_back() {
        let (mut e, pad, t) = setup();
        e.feed(&hit(1.0), &RIGHT, &pad, t.after(0));
        pad.take();
        pad.dsx.set(Some(Side::Right));
        e.feed(&hit(0.0), &RIGHT, &pad, t.after(200));
        e.release(&pad);
        assert!(pad.take().is_empty());
    }

    #[test]
    fn weak_events_do_not_pass_and_sensitivity_lowers_the_bar() {
        let (mut e, pad, t) = setup();
        e.feed(&hit(0.2), &RIGHT, &pad, t.after(0));
        assert!(pad.take().is_empty());
        e.feed(&hit(0.2), &Config { sensitivity: 1.0, ..RIGHT }, &pad, t.after(50));
        assert_eq!(pad.take().len(), 1);
        assert!((Config { sensitivity: 1.0, ..CONFIG }).threshold() > 0.0);
    }

    #[test]
    fn intensity_scales_the_force() {
        let (mut e, pad, t) = setup();
        e.feed(&hit(1.0), &Config { intensity: 0.5, ..RIGHT }, &pad, t.after(0));
        assert_eq!(pad.take(), [(Side::Right, feedback(6, 4))]);
    }

    #[test]
    fn the_tilt_shapes_the_pulse() {
        let shaped = Config { shape_by_bands: true, ..RIGHT };
        for (tilt, position, hold) in [(-0.6, 5, 180), (0.0, 6, 100), (0.6, 7, 70)] {
            let (mut e, pad, t) = setup();
            e.feed(&Reading { tilt, ..hit(1.0) }, &shaped, &pad, t.after(0));
            assert_eq!(pad.take(), [(Side::Right, feedback(position, 8))]);
            e.feed(&hit(0.0), &shaped, &pad, t.after(hold - 1));
            assert!(pad.take().is_empty(), "{tilt}");
            e.feed(&hit(0.0), &shaped, &pad, t.after(hold));
            assert_eq!(pad.take().len(), 1, "{tilt}");
        }
    }

    #[test]
    fn a_lasting_sound_extends_the_effect_up_to_the_limit() {
        let (mut e, pad, t) = setup();
        let lasting = Reading { sustained: true, ..Default::default() };
        e.feed(&Reading { sustained: true, ..hit(1.0) }, &RIGHT, &pad, t.after(0));
        pad.take();
        for ms in (10..300).step_by(10) {
            e.feed(&lasting, &RIGHT, &pad, t.after(ms));
        }
        assert!(pad.take().is_empty());
        e.feed(&lasting, &RIGHT, &pad, t.after(300));
        assert_eq!(pad.take(), [(Side::Right, None)]);
    }

    #[test]
    fn an_event_right_after_a_release_is_not_lost() {
        let (mut e, pad, t) = setup();
        e.feed(&hit(1.0), &RIGHT, &pad, t.after(0));
        e.feed(&hit(0.0), &RIGHT, &pad, t.after(100));
        e.feed(&hit(1.0), &RIGHT, &pad, t.after(120));
        assert_eq!(pad.take().len(), 2, "too soon after the release");
        e.feed(&hit(0.0), &RIGHT, &pad, t.after(141));
        assert_eq!(pad.take(), [(Side::Right, feedback(6, 8))]);
    }

    #[test]
    fn constant_noise_does_not_shake_the_trigger() {
        let (mut e, pad, t) = setup();
        let config = Config { mode: Mode::Continuous, ..RIGHT };
        let mut seed = 1u32;
        for block in 0..8000u64 {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let noise = (seed >> 16) as f64 / 65535.0;
            let reading = Reading { absolute: 0.65 + 0.25 * noise, ..Default::default() };
            e.feed(&reading, &config, &pad, t.0 + Duration::from_micros(block * 10_667));
        }
        assert!((1..=6).contains(&pad.take().len()));
    }

    #[test]
    fn continuous_writes_are_rate_limited() {
        let (mut e, pad, t) = setup();
        let config = Config { mode: Mode::Continuous, ..RIGHT };
        for ms in (0..1000).step_by(10) {
            let reading = Reading { absolute: ms as f64 / 1000.0, ..Default::default() };
            e.feed(&reading, &config, &pad, t.after(ms));
        }
        assert!(pad.take().len() <= 25);
    }

    #[test]
    fn continuous_lets_go_when_the_audio_stops() {
        let (mut e, pad, t) = setup();
        let config = Config { mode: Mode::Continuous, ..RIGHT };
        e.feed(&Reading { absolute: 1.0, ..Default::default() }, &config, &pad, t.after(0));
        for ms in (50..1500).step_by(50) {
            e.feed(&Reading::default(), &config, &pad, t.after(ms));
        }
        assert_eq!(pad.take().last(), Some(&(Side::Right, None)));
    }

    #[test]
    fn a_failed_write_is_tried_again() {
        let (mut e, pad, t) = setup();
        pad.broken.set(true);
        e.feed(&hit(1.0), &RIGHT, &pad, t.after(0));
        assert!(e.status.failing);
        pad.broken.set(false);
        e.feed(&hit(0.0), &RIGHT, &pad, t.after(45));
        assert_eq!(pad.take(), [(Side::Right, feedback(6, 8))]);
        assert!(!e.status.failing);
    }

    #[test]
    fn release_gives_back_only_what_was_taken() {
        let (mut e, pad, t) = setup();
        e.feed(&hit(1.0), &RIGHT, &pad, t.after(0));
        pad.take();
        e.release(&pad);
        assert_eq!(pad.take(), [(Side::Right, None)]);
        e.release(&pad);
        assert!(pad.take().is_empty());
    }

    #[test]
    fn a_side_dropped_from_the_target_is_released() {
        let (mut e, pad, t) = setup();
        e.feed(&hit(1.0), &CONFIG, &pad, t.after(0));
        pad.take();
        e.feed(&hit(0.0), &RIGHT, &pad, t.after(50));
        assert_eq!(pad.take(), [(Side::Left, None)]);
    }

    #[test]
    fn a_reconnected_pad_has_no_effect_to_release() {
        let (mut e, pad, t) = setup();
        e.feed(&hit(1.0), &RIGHT, &pad, t.after(0));
        pad.take();
        pad.generation.set(1);
        e.feed(&hit(0.0), &RIGHT, &pad, t.after(150));
        assert!(pad.take().is_empty());
    }
}
