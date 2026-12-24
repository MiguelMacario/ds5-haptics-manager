//! The live DualSense drawing: SVG layers from `assets/controller/` (all
//! with the same 1117x892 viewBox, so they stack exactly) plus a canvas for
//! the sticks and the touchpad fingers.

use std::path::{Path, PathBuf};

use ds5::input::{Button, InputState, TOUCH_RANGE};
use iced::widget::canvas::{self, Frame, Geometry, Path as CanvasPath, Stroke};
use iced::widget::{stack, svg, Canvas};
use iced::{mouse, Color, Element, Length, Point, Rectangle, Renderer, Theme};

const VIEW: (f32, f32) = (1117.0, 892.0);
const STICK_RADIUS: f32 = 86.0;
const STICK_LEFT: (f32, f32) = (351.764, 528.548);
const STICK_RIGHT: (f32, f32) = (763.456, 528.548);
/// x, y, width, height of the touchpad in the drawing.
const TOUCHPAD: (f32, f32, f32, f32) = (340.0, 160.0, 430.0, 235.0);

fn part(dir: &Path, name: &str) -> PathBuf {
    dir.join("parts").join(format!("{name}.svg"))
}

fn layer<'a, M: 'a>(file: PathBuf, opacity: f32) -> Element<'a, M> {
    svg(svg::Handle::from_path(file))
        .width(Length::Fill)
        .height(Length::Fill)
        .opacity(opacity)
        .into()
}

/// `dir` is `assets/controller`.
pub fn view<'a, M: 'a>(dir: &Path, state: Option<&InputState>, accent: Color) -> Element<'a, M> {
    let mut layers: Vec<Element<'a, M>> = vec![layer(dir.join("dualsense-body.svg"), 1.0)];
    if let Some(s) = state {
        let buttons = [
            (Button::Cross, "cross"), (Button::Circle, "circle"), (Button::Square, "square"),
            (Button::Triangle, "triangle"), (Button::L1, "l1"), (Button::R1, "r1"),
            (Button::Create, "create"), (Button::Options, "options"), (Button::Ps, "ps"),
            (Button::Mute, "mute"), (Button::Touchpad, "touchpad"), (Button::Up, "dpad-up"),
            (Button::Down, "dpad-down"), (Button::Left, "dpad-left"), (Button::Right, "dpad-right"),
            (Button::L3, "l3-border"), (Button::R3, "r3-border"),
        ];
        for (button, name) in buttons {
            if s.is_pressed(button) {
                layers.push(layer(part(dir, name), 0.9));
            }
        }
        for (value, name) in [(s.left_trigger, "l2"), (s.right_trigger, "r2")] {
            if value > 0 {
                layers.push(layer(part(dir, name), value as f32 / 255.0));
            }
        }
    }
    layers.push(
        Canvas::new(Overlay {
            left: state.map(|s| s.left_stick).unwrap_or_default(),
            right: state.map(|s| s.right_stick).unwrap_or_default(),
            l3: state.is_some_and(|s| s.is_pressed(Button::L3)),
            r3: state.is_some_and(|s| s.is_pressed(Button::R3)),
            touches: state.map(|s| s.touches.clone()).unwrap_or_default(),
            accent,
            live: state.is_some(),
        })
        .width(Length::Fill)
        .height(Length::Fill)
        .into(),
    );
    stack(layers).width(Length::Fill).height(Length::Fill).into()
}

struct Overlay {
    left: (f32, f32),
    right: (f32, f32),
    l3: bool,
    r3: bool,
    touches: Vec<(u16, u16)>,
    accent: Color,
    live: bool,
}

impl<M> canvas::Program<M> for Overlay {
    type State = ();

    fn draw(&self, _: &(), renderer: &Renderer, _: &Theme, bounds: Rectangle, _: mouse::Cursor) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        if !self.live {
            return vec![frame.into_geometry()];
        }
        // Same "contain" fit as the SVG layers underneath.
        let scale = (bounds.width / VIEW.0).min(bounds.height / VIEW.1);
        let ox = (bounds.width - VIEW.0 * scale) / 2.0;
        let oy = (bounds.height - VIEW.1 * scale) / 2.0;
        let at = |x: f32, y: f32| Point::new(ox + x * scale, oy + y * scale);

        let knob = STICK_RADIUS * 0.46;
        let travel = STICK_RADIUS - knob;
        for ((cx, cy), (dx, dy), pressed) in [(STICK_LEFT, self.left, self.l3), (STICK_RIGHT, self.right, self.r3)] {
            let centre = at(cx + dx * travel, cy + dy * travel);
            let circle = CanvasPath::circle(centre, knob * scale);
            let fill = Color { a: if pressed { 0.95 } else { 0.7 }, ..self.accent };
            frame.fill(&circle, fill);
            frame.stroke(&circle, Stroke::default().with_width(2.0).with_color(Color::WHITE));
        }
        let (tx, ty, tw, th) = TOUCHPAD;
        for &(x, y) in &self.touches {
            let p = at(tx + x as f32 / TOUCH_RANGE.0 as f32 * tw, ty + y as f32 / TOUCH_RANGE.1 as f32 * th);
            frame.fill(&CanvasPath::circle(p, 20.0 * scale), Color { a: 0.85, ..self.accent });
        }
        vec![frame.into_geometry()]
    }
}
