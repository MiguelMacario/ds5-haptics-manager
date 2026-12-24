//! What moves in the window besides the opening and the audio bars: short
//! movements that show what just changed, and nothing while nothing does.
//!
//! The state of the app never waits for one: what is shown is already true,
//! and a new change takes over from wherever the last one is.

use std::f32::consts::{PI, TAU};
use std::time::{Duration, Instant};

use iced::widget::canvas::{self, path::Arc, Frame, Geometry, LineCap, Path, Stroke};
use iced::{mouse, Color, Point, Rectangle, Renderer, Size, Theme};

/// How long each takes, in seconds. Leaving is quicker than arriving.
const PAD_ON: f32 = 0.45;
const PAD_OFF: f32 = 0.60;
const WAVES: f32 = 1.55;
const PAGE: f32 = 0.22;
const TOAST_IN: f32 = 0.22;
const TOAST_OUT: f32 = 0.15;
const PULSE: f32 = 1.30;
/// One fill of the battery that charges.
const FILL: f32 = 2.2;
/// A longer gap between frames counts as this much, or a slow one would eat
/// a whole movement.
const LONGEST: Duration = Duration::from_millis(40);

/// How far `at` is from `from` to `to`, 0 to 1.
pub fn part(at: f32, from: f32, to: f32) -> f32 {
    ((at - from) / (to - from)).clamp(0.0, 1.0)
}

/// Starts quickly and settles.
pub fn settle(x: f32) -> f32 {
    1.0 - (1.0 - x).powi(3)
}

pub fn smooth(x: f32) -> f32 {
    x * x * (3.0 - 2.0 * x)
}

/// How far something shakes, -1 to 1, `since` seconds after it was struck.
pub fn tremor(since: f32) -> f32 {
    if since < 0.0 { 0.0 } else { (since * TAU * 9.0).sin() * (-since * 7.0).exp() }
}

/// Something that is there or not, and the way between.
#[derive(Debug, Default, Clone, Copy)]
struct Level {
    now: f32,
    there: bool,
}

impl Level {
    fn moving(self) -> bool {
        self.now != self.there as u8 as f32
    }

    fn step(&mut self, passed: f32, arrive: f32, leave: f32) {
        self.now = if self.there { (self.now + passed / arrive).min(1.0) } else { (self.now - passed / leave).max(0.0) };
    }
}

#[derive(Debug, Default)]
pub struct Motion {
    /// The desktop asks for less motion: everything goes straight to its end.
    pub still: bool,
    last: Option<Instant>,
    pad: Level,
    toast: Level,
    /// Seconds since each began.
    waves: Option<f32>,
    page: Option<f32>,
    pulse: Option<(String, Color, f32)>,
    /// Goes round while something is awaited.
    ring: Option<f32>,
    /// The battery that charges, and when it last moved. It goes with the
    /// frames that its page already has, and asks for none.
    charge: Option<(f32, Instant)>,
}

impl Motion {
    /// The controller came or went. `seen`: its picture is on screen.
    pub fn pad(&mut self, there: bool, seen: bool) {
        let came = there && !self.pad.there;
        self.pad.there = there;
        if !seen || self.still {
            self.pad.now = there as u8 as f32;
            self.waves = None;
        } else if came {
            self.waves = Some(0.0);
        } else if !there {
            self.waves = None;
        }
    }

    pub fn page(&mut self) {
        self.page = (!self.still).then_some(0.0);
    }

    pub fn toast(&mut self, there: bool) {
        self.toast.there = there;
        if self.still {
            self.toast.now = there as u8 as f32;
        }
    }

    pub fn pulse(&mut self, name: &str, color: Color) {
        self.pulse = (!self.still).then(|| (name.into(), color, 0.0));
    }

    pub fn ring(&mut self, on: bool) {
        self.ring = (on && !self.still).then(|| self.ring.unwrap_or(0.0));
    }

    /// To the end of everything: nobody is looking.
    pub fn jump(&mut self) {
        self.charge = None;
        self.pad.now = self.pad.there as u8 as f32;
        self.toast.now = self.toast.there as u8 as f32;
        (self.waves, self.page, self.pulse, self.ring, self.last) = (None, None, None, None, None);
    }

    pub fn moving(&self) -> bool {
        self.pad.moving() || self.toast.moving() || self.waves.is_some() || self.page.is_some() || self.pulse.is_some() || self.ring.is_some()
    }

    pub fn step(&mut self, now: Instant) {
        // The first step after a rest has nothing to measure from.
        let passed = self.last.map_or(Duration::ZERO, |t| now.saturating_duration_since(t)).min(LONGEST).as_secs_f32();
        self.last = Some(now);
        self.pad.step(passed, PAD_ON, PAD_OFF);
        self.toast.step(passed, TOAST_IN, TOAST_OUT);
        for (run, length) in [(&mut self.waves, WAVES), (&mut self.page, PAGE)] {
            *run = run.map(|at| at + passed).filter(|at| *at < length);
        }
        self.pulse = self.pulse.take().map(|(name, color, at)| (name, color, at + passed)).filter(|(.., at)| *at < PULSE);
        self.ring = self.ring.map(|at| at + passed);
        if !self.moving() {
            self.last = None;
        }
    }

    /// How present the controller is, 0 to 1.
    pub fn pad_there(&self) -> f32 {
        smooth(self.pad.now)
    }

    /// How far the picture of the controller is shaken aside, -1 to 1.
    pub fn pad_shake(&self) -> f32 {
        self.waves.map_or(0.0, |at| SHAKES.iter().map(|s| tremor(at - s)).sum())
    }

    pub fn waves(&self, color: Color) -> Option<Waves> {
        self.waves.map(|at| Waves { at, color })
    }

    /// How much of the new page is still covered, and how far below its
    /// place it is, both 1 to 0.
    pub fn page_to_go(&self) -> f32 {
        self.page.map_or(0.0, |at| 1.0 - settle(at / PAGE))
    }

    /// How present the message at the foot is. `None`: gone.
    pub fn toast_there(&self) -> Option<f32> {
        (self.toast.there || self.toast.now > 0.0).then(|| if self.toast.there { settle(self.toast.now) } else { smooth(self.toast.now) })
    }

    pub fn toast_gone(&self) -> bool {
        !self.toast.there && self.toast.now <= 0.0
    }

    /// The glow of a game's card: up at once, and slowly out.
    pub fn glow(&self, name: &str) -> Option<(Color, f32)> {
        let (_, color, at) = self.pulse.as_ref().filter(|(n, ..)| n == name)?;
        Some((*color, smooth(part(*at, 0.0, 0.18)) * (1.0 - smooth(part(*at, 0.30, PULSE)))))
    }

    pub fn charge(&mut self, on: bool, now: Instant) {
        self.charge = (on && !self.still).then(|| match self.charge {
            Some((at, last)) => ((at + now.saturating_duration_since(last).as_secs_f32() / FILL).fract(), now),
            None => (0.0, now),
        });
    }

    /// Of a battery at `level` that charges: up to where it is filled now,
    /// and how solid that part is. The level itself always stays.
    pub fn filled(&self, level: f32) -> Option<(f32, f32)> {
        let (at, _) = self.charge?;
        Some((level + (1.0 - level) * smooth(part(at, 0.0, 0.70)), 1.0 - smooth(part(at, 0.75, 1.0))))
    }

    pub fn ring_at(&self) -> f32 {
        self.ring.unwrap_or(0.0)
    }
}

/// When the controller shakes; each time a wave leaves.
const SHAKES: [f32; 2] = [0.10, 0.55];

/// The waves around the picture of the controller, in its shape.
pub struct Waves {
    at: f32,
    color: Color,
}

impl<M> canvas::Program<M> for Waves {
    type State = ();

    fn draw(&self, _: &(), renderer: &Renderer, _: &Theme, bounds: Rectangle, _: mouse::Cursor) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let middle = Point::new(bounds.width / 2.0, bounds.height / 2.0);
        for start in SHAKES {
            let x = part(self.at, start, start + 1.0);
            if x > 0.0 && x < 1.0 {
                // From just inside the picture's edge to the end of its room.
                let grown = 0.66 + 0.33 * settle(x);
                let size = Size::new(bounds.width * grown, bounds.height * grown);
                let corner = Point::new(middle.x - size.width / 2.0, middle.y - size.height / 2.0);
                let wave = Path::rounded_rectangle(corner, size, (size.height * 0.42).into());
                frame.stroke(&wave, Stroke::default().with_width(2.0 - x).with_color(Color { a: 0.55 * (1.0 - x), ..self.color }));
            }
        }
        vec![frame.into_geometry()]
    }
}

/// The ring of the opening: a faint track, and a piece that goes round and
/// breathes. `at` in seconds.
pub fn draw_ring(frame: &mut Frame, center: Point, radius: f32, at: f32, track: Color, piece: Color) {
    let stroke = |color| Stroke::default().with_width(radius * 0.21).with_line_cap(LineCap::Round).with_color(color);
    frame.stroke(&Path::circle(center, radius), stroke(track));
    let head = at * TAU * 1.1 - PI / 2.0;
    let long = PI * (0.75 + 0.35 * (at * TAU * 0.6).sin());
    let arc = Path::new(|p| p.arc(Arc { center, radius, start_angle: (head - long).into(), end_angle: head.into() }));
    frame.stroke(&arc, stroke(piece));
}

pub struct Ring {
    pub at: f32,
    pub track: Color,
    pub piece: Color,
}

impl<M> canvas::Program<M> for Ring {
    type State = ();

    fn draw(&self, _: &(), renderer: &Renderer, _: &Theme, bounds: Rectangle, _: mouse::Cursor) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let middle = Point::new(bounds.width / 2.0, bounds.height / 2.0);
        draw_ring(&mut frame, middle, bounds.height * 0.40, self.at, self.track, self.piece);
        vec![frame.into_geometry()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Frames until it is at rest.
    fn frames(m: &mut Motion) -> usize {
        let start = Instant::now();
        (0..1000).take_while(|i| { let on = m.moving(); m.step(start + Duration::from_millis(16 * i)); on }).count()
    }

    #[test]
    fn everything_comes_to_rest() {
        let mut m = Motion::default();
        assert!(!m.moving(), "nothing to draw at first");
        m.pad(true, true);
        m.page();
        m.toast(true);
        m.pulse("Hades", Color::WHITE);
        assert!(m.glow("Hades").is_some() && m.glow("Outro").is_none());
        assert!((90..110).contains(&frames(&mut m)));
        assert_eq!((m.pad_there(), m.page_to_go(), m.toast_there(), m.pad_shake()), (1.0, 0.0, Some(1.0), 0.0));
        m.toast(false);
        assert!(!m.toast_gone(), "it still has to leave");
        frames(&mut m);
        assert!(m.toast_gone());
    }

    #[test]
    fn a_change_of_mind_goes_on_from_where_it_is() {
        let (mut m, start) = (Motion::default(), Instant::now());
        m.toast(true);
        for i in 0..5 {
            m.step(start + Duration::from_millis(16 * i));
        }
        let half = m.toast.now;
        assert!(half > 0.0 && half < 1.0);
        m.toast(false);
        assert_eq!(m.toast.now, half);
    }

    #[test]
    fn with_less_motion_everything_is_already_there() {
        let mut m = Motion { still: true, ..Motion::default() };
        m.pad(true, true);
        m.page();
        m.toast(true);
        m.pulse("Hades", Color::WHITE);
        m.ring(true);
        assert!(!m.moving());
        assert_eq!((m.pad_there(), m.toast_there()), (1.0, Some(1.0)));
    }

    #[test]
    fn the_battery_fills_over_and_over_and_asks_for_no_frames() {
        let (mut m, start) = (Motion::default(), Instant::now());
        let at = |s: f32| start + Duration::from_secs_f32(s);
        m.charge(true, at(0.0));
        m.charge(true, at(1.1));
        let (to, solid) = m.filled(0.4).unwrap();
        assert!(to > 0.4 && to < 1.0 && solid == 1.0 && !m.moving());
        m.charge(true, at(2.75));
        assert!(m.filled(0.4).unwrap().0 < to, "from the level again");
        m.charge(false, at(3.0));
        assert_eq!(m.filled(0.4), None);
    }

    #[test]
    fn what_nobody_sees_does_not_move() {
        let mut m = Motion::default();
        m.pad(true, false);
        assert!(!m.moving() && m.pad_there() == 1.0);
        m.pad(true, true);
        assert!(!m.moving(), "it was already there");
    }
}
