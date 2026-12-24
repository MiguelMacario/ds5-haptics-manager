//! The opening: the logo comes up, its bars shake and send waves out, and it
//! all dissolves into the page. Like the desktop's own at login, and short.

use std::f32::consts::{PI, TAU};
use std::time::{Duration, Instant};

use iced::alignment::{Horizontal, Vertical};
use iced::widget::canvas::{self, Frame, Geometry, Path, Stroke};
use iced::{mouse, Color, Point, Rectangle, Renderer, Theme, Vector};

use crate::motion::{draw_ring, part, settle, smooth, tremor};
use crate::style;

/// When it starts to dissolve, and when it is over, in seconds.
const LEAVE: f32 = 1.55;
const END: f32 = 1.90;
/// When the bars shake; each time a wave leaves.
const SHAKES: [f32; 2] = [0.50, 0.95];
/// A longer gap between frames (fonts and shaders are loading) counts as
/// this much: the start would be lost in it.
const LONGEST: Duration = Duration::from_millis(40);

#[derive(Debug, Default)]
pub struct Splash {
    at: f32,
    last: Option<Instant>,
}

impl Splash {
    /// Moves on to `now`. Returns whether it goes on.
    pub fn step(&mut self, now: Instant) -> bool {
        // The clock starts at the first frame, not when the window was asked for.
        let passed = self.last.map_or(Duration::ZERO, |t| now.saturating_duration_since(t)).min(LONGEST);
        self.last = Some(now);
        self.at += passed.as_secs_f32();
        self.at < END
    }

    pub fn skip(&mut self) {
        self.at = self.at.max(LEAVE);
    }

    /// The page is already seen through it.
    pub fn leaving(&self) -> bool {
        self.at >= LEAVE
    }

    /// How solid it still is, 1 to 0.
    pub fn solid(&self) -> f32 {
        1.0 - smooth(part(self.at, LEAVE, END))
    }

    pub fn picture(&self, text: Color, accent: Color) -> Picture {
        Picture { at: self.at, solid: self.solid(), text, accent }
    }
}

/// How much taller the bars are at `at`: a short tremor after each shake.
fn taller(at: f32) -> f32 {
    0.16 * SHAKES.iter().map(|s| tremor(at - s)).sum::<f32>()
}

pub struct Picture {
    at: f32,
    solid: f32,
    text: Color,
    accent: Color,
}

/// Side of the logo's tile. The drawing of the logo is 256 wide.
const TILE: f32 = 128.0;
/// How far a wave goes: the name is just out of its reach.
const REACH: f32 = 142.0;
const LOGO: Color = Color::from_rgb(0x5A as f32 / 255.0, 0x2F as f32 / 255.0, 0xE0 as f32 / 255.0);

/// The "D" of the logo (`assets/icons/.../ds5-haptics-manager.svg`), around
/// the middle of its 256 x 256 drawing.
fn letter() -> Path {
    // Three arcs: a corner, the belly and the other corner.
    let turn = 111.04_f32.atan2(-14.61);
    let arcs = [((116.0, 36.79), 20.0, PI, TAU - turn), ((128.0, 128.0), 112.0, -turn, turn), ((116.0, 219.21), 20.0, turn, PI)];
    Path::new(|p| {
        let mut first = true;
        for ((x, y), radius, from, to) in arcs {
            for i in 0..=48 {
                let angle = from + (to - from) * i as f32 / 48.0;
                let point = Point::new(x + radius * angle.cos() - 128.0, y + radius * angle.sin() - 128.0);
                if first { p.move_to(point) } else { p.line_to(point) }
                first = false;
            }
        }
        p.close();
    })
}

/// A bar of the logo, `tall` times its height.
fn bar(x: f32, width: f32, height: f32, tall: f32) -> Path {
    let height = (height * tall).max(width);
    Path::rounded_rectangle(Point::new(x - 128.0, -height / 2.0), iced::Size::new(width, height), (width / 2.0).into())
}

impl<M> canvas::Program<M> for Picture {
    type State = ();

    fn draw(&self, _: &(), renderer: &Renderer, _: &Theme, bounds: Rectangle, _: mouse::Cursor) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let at = self.at;
        let faded = |color: Color, alpha: f32| Color { a: color.a * alpha * self.solid, ..color };
        let middle = Point::new(bounds.width / 2.0, bounds.height / 2.0 - 84.0);

        for start in SHAKES {
            let x = part(at, start, start + 0.95);
            if x > 0.0 && x < 1.0 {
                let wave = Path::circle(middle, TILE * 0.60 + (REACH - TILE * 0.60) * settle(x));
                frame.stroke(&wave, Stroke::default().with_width(2.0 - x).with_color(faded(self.accent, 0.45 * (1.0 - x))));
            }
        }

        let arrive = settle(part(at, 0.0, 0.50));
        let size = (0.78 + 0.22 * arrive) * (1.0 + 0.07 * (1.0 - self.solid));
        let white = |from: f32| faded(Color::WHITE, part(at, from, from + 0.22));
        frame.with_save(|frame| {
            frame.translate(Vector::new(middle.x, middle.y));
            frame.scale(size * TILE / 240.0);
            let tile = Path::rounded_rectangle(Point::new(-120.0, -120.0), iced::Size::new(240.0, 240.0), 56.0.into());
            frame.fill(&tile, faded(LOGO, arrive));
            // From the drawing: its middle and its size inside the tile.
            frame.translate(Vector::new(-3.4, 0.0));
            frame.scale(0.7_f32);
            frame.fill(&letter(), white(0.14));
            // The bars grow out of the letter, the near one first.
            let grown = |from: f32| 0.25 + 0.75 * settle(part(at, from, from + 0.32)) + taller(at);
            frame.fill(&bar(48.0, 32.0, 183.82, grown(0.24)), white(0.24));
            frame.fill(&bar(16.0, 16.0, 83.14, grown(0.34) + taller(at)), white(0.34));
        });

        let below = smooth(part(at, 0.30, 0.60));
        frame.fill_text(canvas::Text {
            content: "DS5 Haptics Manager".into(),
            position: Point::new(middle.x, middle.y + REACH + 30.0),
            color: faded(self.text, below),
            size: 20.0.into(),
            font: style::SEMIBOLD,
            horizontal_alignment: Horizontal::Center,
            vertical_alignment: Vertical::Center,
            ..canvas::Text::default()
        });
        let ring = Point::new(middle.x, middle.y + REACH + 80.0);
        draw_ring(&mut frame, ring, 12.0, at, faded(self.text, 0.10 * below), faded(self.accent, below));

        vec![frame.into_geometry()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_lasts_less_than_two_seconds_of_frames() {
        let (mut s, start) = (Splash::default(), Instant::now());
        // The window took its time to show: that is not part of it.
        assert!(s.step(start + Duration::from_secs(5)));
        assert_eq!(s.at, 0.0);
        let frames = (1..).take_while(|i| s.step(start + Duration::from_secs(5) + Duration::from_millis(16 * i))).count();
        assert!((110..125).contains(&frames), "{frames}");
        assert_eq!(s.solid(), 0.0);
    }

    #[test]
    fn a_slow_frame_does_not_eat_it() {
        let (mut s, start) = (Splash::default(), Instant::now());
        s.step(start);
        s.step(start + Duration::from_secs(1));
        assert!(s.at <= 0.05 && !s.leaving());
    }

    #[test]
    fn a_click_goes_straight_to_the_end() {
        let mut s = Splash::default();
        s.skip();
        assert!(s.leaving() && s.solid() == 1.0, "it still dissolves");
        s.at = 1.8;
        s.skip();
        assert_eq!(s.at, 1.8, "never back");
    }
}
