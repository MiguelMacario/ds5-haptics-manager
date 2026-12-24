//! The audio bars, moving smoothly between one reading and the next.
//!
//! Readings come every 66 ms, which shows as jumps. Each bar walks to its
//! newest reading instead: up quickly, so a hit is seen when it is heard,
//! and down a little slower, so it can be read without trailing behind. The
//! numbers beside the bars are the
//! readings themselves.

use std::time::{Duration, Instant};

/// Time to cover about two thirds of the way.
const RISE: f64 = 0.030;
const FALL: f64 = 0.070;
/// Less than a pixel on the widest bar.
const CLOSE: f64 = 0.001;
/// A longer gap (a busy PC, a page just opened) counts as this much.
const LONGEST: Duration = Duration::from_millis(50);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bar {
    L2,
    R2,
    Intensity,
    Level,
}

#[derive(Debug, Default)]
pub struct Meters {
    shown: [f64; 4],
    target: [f64; 4],
    last: Option<Instant>,
}

impl Meters {
    /// New readings, in the order of [`Bar`].
    pub fn aim(&mut self, target: [f64; 4]) {
        self.target = target.map(|v| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 });
    }

    /// Straight to the readings: nobody is looking, or asked for less motion.
    pub fn jump(&mut self) {
        self.shown = self.target;
        self.last = None;
    }

    pub fn moving(&self) -> bool {
        self.shown != self.target
    }

    pub fn step(&mut self, now: Instant) {
        // The first step after a rest has nothing to measure from.
        let passed = self.last.map_or(Duration::from_millis(16), |t| now.saturating_duration_since(t)).min(LONGEST).as_secs_f64();
        self.last = Some(now);
        for (shown, target) in self.shown.iter_mut().zip(self.target) {
            let pace = if target > *shown { RISE } else { FALL };
            *shown += (target - *shown) * (1.0 - (-passed / pace).exp());
            if (target - *shown).abs() < CLOSE {
                *shown = target;
            }
        }
        if !self.moving() {
            self.last = None;
        }
    }

    pub fn shown(&self, bar: Bar) -> f64 {
        self.shown[bar as usize]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(m: &mut Meters, start: Instant, ms: u64, every: u64) {
        (0..=ms / every).for_each(|i| m.step(start + Duration::from_millis(i * every)));
    }

    #[test]
    fn a_bar_rises_faster_than_it_falls_and_never_overshoots() {
        let now = Instant::now();
        let mut m = Meters::default();
        m.aim([1.0, 0.0, 0.0, 0.0]);
        run(&mut m, now, 64, 16);
        let up = m.shown(Bar::L2);
        assert!(up > 0.85 && up <= 1.0, "a hit shows by the next reading: {up}");
        assert_eq!(m.shown(Bar::R2), 0.0);
        m.jump();
        m.aim([0.0; 4]);
        run(&mut m, now + Duration::from_secs(1), 64, 16);
        let down = m.shown(Bar::L2);
        assert!(down > 0.2 && down < 0.5, "{down}");
    }

    #[test]
    fn it_arrives_and_stops() {
        let mut m = Meters::default();
        m.aim([0.3, 1.0, 0.0, 0.5]);
        assert!(m.moving());
        run(&mut m, Instant::now(), 1500, 16);
        assert!(!m.moving(), "or the window would be redrawn forever");
        assert_eq!(m.shown(Bar::Level), 0.5);
    }

    #[test]
    fn the_pace_does_not_depend_on_the_frame_rate() {
        let now = Instant::now();
        let at = |every: u64| {
            let mut m = Meters::default();
            m.aim([1.0; 4]);
            m.jump();
            m.aim([0.0; 4]);
            m.last = Some(now);
            (1..=96 / every).for_each(|i| m.step(now + Duration::from_millis(i * every)));
            m.shown(Bar::L2)
        };
        assert!((at(8) - at(32)).abs() < 1e-9);
    }

    #[test]
    fn bad_readings_stay_inside_the_bar() {
        let mut m = Meters::default();
        m.aim([f64::NAN, 3.0, -1.0, f64::INFINITY]);
        m.jump();
        assert_eq!(m.shown, [0.0, 1.0, 0.0, 0.0]);
    }
}
