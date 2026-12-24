//! Widgets that glide to where they should be, which iced's do not: the
//! switch, the mark of a segmented choice, and controls that open.
//!
//! Each keeps its own place and asks for frames only while it moves; the app
//! knows nothing of it. The value is the new one from the start.

use std::time::{Duration, Instant};

use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer::{self, Quad};
use iced::advanced::widget::{tree, Operation, Tree};
use iced::advanced::{overlay, Clipboard, Renderer as _, Shell, Widget};
use iced::window::{self, RedrawRequest};
use iced::{border, event, mouse, touch, Color, Element, Event, Length, Rectangle, Renderer, Size, Theme, Vector};

use crate::motion::{settle, smooth};
use crate::style::Tokens;

/// How long each takes, in seconds.
const SWITCH: f32 = 0.16;
const MARK: f32 = 0.20;
const REVEAL: f32 = 0.22;
/// A slow frame counts as this much, or it would eat the movement.
const LONGEST: Duration = Duration::from_millis(40);

fn mid(a: f32, b: f32, at: f32) -> f32 {
    a + (b - a) * at
}

/// Time that passes only while something moves.
#[derive(Default)]
struct Clock(Option<Instant>);

impl Clock {
    fn passed(&mut self, now: Instant) -> f32 {
        let since = self.0.replace(now).map_or(Duration::ZERO, |t| now.saturating_duration_since(t));
        since.min(LONGEST).as_secs_f32()
    }
}

fn frame(event: &Event) -> Option<Instant> {
    match event {
        Event::Window(window::Event::RedrawRequested(now)) => Some(*now),
        _ => None,
    }
}

fn pressed(event: &Event) -> bool {
    matches!(event, Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) | Event::Touch(touch::Event::FingerPressed { .. }))
}

// ---- the switch ------------------------------------------------------------

pub struct Switch<'a, Message> {
    pub on: bool,
    /// Not usable here, and looks so.
    pub faded: bool,
    pub still: bool,
    pub tokens: Tokens,
    /// `None`: a click does nothing.
    pub to: Option<Box<dyn Fn(bool) -> Message + 'a>>,
}

struct Knob {
    /// 0 off, 1 on.
    at: f32,
    clock: Clock,
}

impl Knob {
    /// Whether it still has to go on.
    fn step(&mut self, on: bool, still: bool, now: Instant) -> bool {
        let end = on as u8 as f32;
        if self.at == end || still {
            (self.at, self.clock) = (end, Clock::default());
            return false;
        }
        let step = self.clock.passed(now) / SWITCH;
        self.at = if on { (self.at + step).min(1.0) } else { (self.at - step).max(0.0) };
        true
    }
}

const HEIGHT: f32 = 22.0;

impl<Message> Widget<Message, Theme, Renderer> for Switch<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Knob>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Knob { at: self.on as u8 as f32, clock: Clock::default() })
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Shrink, Length::Shrink)
    }

    fn layout(&self, _: &mut Tree, _: &Renderer, _: &layout::Limits) -> layout::Node {
        // Ends where its track does: in line with the other controls.
        layout::Node::new(Size::new(2.0 * HEIGHT - 1.0, HEIGHT))
    }

    fn on_event(&mut self, tree: &mut Tree, event: Event, layout: Layout<'_>, cursor: mouse::Cursor, _: &Renderer, _: &mut dyn Clipboard, shell: &mut Shell<'_, Message>, _: &Rectangle) -> event::Status {
        if let Some(now) = frame(&event) {
            if tree.state.downcast_mut::<Knob>().step(self.on, self.still, now) {
                shell.request_redraw(RedrawRequest::NextFrame);
            }
        }
        match &self.to {
            Some(to) if pressed(&event) && cursor.is_over(layout.bounds()) => {
                shell.publish(to(!self.on));
                event::Status::Captured
            }
            _ => event::Status::Ignored,
        }
    }

    fn mouse_interaction(&self, _: &Tree, layout: Layout<'_>, cursor: mouse::Cursor, _: &Rectangle, _: &Renderer) -> mouse::Interaction {
        match (cursor.is_over(layout.bounds()), &self.to) {
            (false, _) => mouse::Interaction::default(),
            (_, Some(_)) => mouse::Interaction::Pointer,
            _ => mouse::Interaction::NotAllowed,
        }
    }

    fn draw(&self, tree: &Tree, renderer: &mut Renderer, _: &Theme, _: &renderer::Style, layout: Layout<'_>, cursor: mouse::Cursor, _: &Rectangle) {
        let at = smooth(tree.state.downcast_ref::<Knob>().at);
        let (track, knob) = self.tokens.switch(at, self.faded, self.to.is_some() && cursor.is_over(layout.bounds()));
        // The proportions of iced's own.
        let (bounds, gap) = (layout.bounds(), HEIGHT * 0.05);
        let radius = HEIGHT * 13.0 / 32.0;
        let mut round = |x: f32, inset: f32, width: f32, color: Color| {
            let bounds = Rectangle { x: bounds.x + x, y: bounds.y + inset, width, height: HEIGHT - 2.0 * inset };
            renderer.fill_quad(Quad { bounds, border: border::rounded(radius), ..Quad::default() }, color);
        };
        round(gap, gap, 2.0 * HEIGHT - 2.0 * gap, track);
        let side = HEIGHT - 4.0 * gap;
        round(mid(2.0 * gap, 2.0 * HEIGHT - 2.0 * gap - side, at), 2.0 * gap, side, knob);
    }
}

impl<'a, Message: 'a> From<Switch<'a, Message>> for Element<'a, Message> {
    fn from(switch: Switch<'a, Message>) -> Self {
        Element::new(switch)
    }
}

// ---- the mark of a choice --------------------------------------------------

/// A row of buttons with a mark behind the `active` one.
pub struct Marked<'a, Message> {
    pub row: Element<'a, Message>,
    pub active: Option<usize>,
    pub still: bool,
    pub color: Color,
    pub radius: f32,
}

struct Mark {
    active: Option<usize>,
    from: Rectangle,
    at: f32,
    clock: Clock,
}

/// The place of a child, from the corner of the row.
fn place(layout: Layout<'_>, child: Option<usize>) -> Option<Rectangle> {
    let corner = layout.position();
    layout.children().nth(child?).map(|c| c.bounds() - Vector::new(corner.x, corner.y))
}

impl Mark {
    fn now(&self, layout: Layout<'_>) -> Option<Rectangle> {
        let to = place(layout, self.active)?;
        let at = settle(self.at);
        let go = |a, b| mid(a, b, at);
        Some(Rectangle { x: go(self.from.x, to.x), y: go(self.from.y, to.y), width: go(self.from.width, to.width), height: go(self.from.height, to.height) })
    }

    fn step(&mut self, active: Option<usize>, still: bool, layout: Layout<'_>, now: Instant) -> bool {
        if self.active != active {
            // From wherever it is, also in the middle of the way.
            let from = self.now(layout);
            self.active = active;
            self.at = if from.is_some() { 0.0 } else { 1.0 };
            self.from = from.unwrap_or_default();
            self.clock = Clock::default();
        }
        if still {
            self.at = 1.0;
        }
        if self.at >= 1.0 {
            return false;
        }
        self.at = (self.at + self.clock.passed(now) / MARK).min(1.0);
        true
    }
}

impl<Message> Widget<Message, Theme, Renderer> for Marked<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Mark>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Mark { active: self.active, from: Rectangle::default(), at: 1.0, clock: Clock::default() })
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.row)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.row));
    }

    fn size(&self) -> Size<Length> {
        self.row.as_widget().size()
    }

    fn layout(&self, tree: &mut Tree, renderer: &Renderer, limits: &layout::Limits) -> layout::Node {
        self.row.as_widget().layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(&self, tree: &mut Tree, layout: Layout<'_>, renderer: &Renderer, operation: &mut dyn Operation) {
        self.row.as_widget().operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn on_event(&mut self, tree: &mut Tree, event: Event, layout: Layout<'_>, cursor: mouse::Cursor, renderer: &Renderer, clipboard: &mut dyn Clipboard, shell: &mut Shell<'_, Message>, viewport: &Rectangle) -> event::Status {
        if let Some(now) = frame(&event) {
            if tree.state.downcast_mut::<Mark>().step(self.active, self.still, layout, now) {
                shell.request_redraw(RedrawRequest::NextFrame);
            }
        }
        self.row.as_widget_mut().on_event(&mut tree.children[0], event, layout, cursor, renderer, clipboard, shell, viewport)
    }

    fn mouse_interaction(&self, tree: &Tree, layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle, renderer: &Renderer) -> mouse::Interaction {
        self.row.as_widget().mouse_interaction(&tree.children[0], layout, cursor, viewport, renderer)
    }

    fn draw(&self, tree: &Tree, renderer: &mut Renderer, theme: &Theme, style: &renderer::Style, layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle) {
        if let Some(mark) = tree.state.downcast_ref::<Mark>().now(layout) {
            let bounds = mark + Vector::new(layout.position().x, layout.position().y);
            renderer.fill_quad(Quad { bounds, border: border::rounded(self.radius), ..Quad::default() }, self.color);
        }
        self.row.as_widget().draw(&tree.children[0], renderer, theme, style, layout, cursor, viewport);
    }
}

impl<'a, Message: 'a> From<Marked<'a, Message>> for Element<'a, Message> {
    fn from(marked: Marked<'a, Message>) -> Self {
        Element::new(marked)
    }
}

// ---- controls that open ----------------------------------------------------

/// Opens downwards when it appears. With another `key`, it goes from the
/// height it had to the one of the new content.
pub struct Reveal<'a, Message> {
    pub content: Element<'a, Message>,
    pub key: usize,
    pub still: bool,
}

struct Opening {
    key: usize,
    from: f32,
    /// The height at the last layout.
    shown: f32,
    at: f32,
    clock: Clock,
}

impl<Message> Reveal<'_, Message> {
    fn inside(&self, tree: &Tree, bounds: Rectangle, cursor: mouse::Cursor) -> mouse::Cursor {
        // What is not open yet is not there to be clicked.
        if tree.state.downcast_ref::<Opening>().at < 1.0 && !cursor.is_over(bounds) { mouse::Cursor::Unavailable } else { cursor }
    }
}

impl<Message> Widget<Message, Theme, Renderer> for Reveal<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Opening>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Opening { key: self.key, from: 0.0, shown: 0.0, at: self.still as u8 as f32, clock: Clock::default() })
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        let s = tree.state.downcast_mut::<Opening>();
        if s.key != self.key {
            *s = Opening { key: self.key, from: s.shown, shown: s.shown, at: self.still as u8 as f32, clock: Clock::default() };
        }
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        Size::new(self.content.as_widget().size().width, Length::Shrink)
    }

    fn layout(&self, tree: &mut Tree, renderer: &Renderer, limits: &layout::Limits) -> layout::Node {
        let content = self.content.as_widget().layout(&mut tree.children[0], renderer, limits);
        let s = tree.state.downcast_mut::<Opening>();
        s.shown = mid(s.from, content.size().height, settle(s.at));
        layout::Node::with_children(Size::new(content.size().width, s.shown), vec![content])
    }

    fn operate(&self, tree: &mut Tree, layout: Layout<'_>, renderer: &Renderer, operation: &mut dyn Operation) {
        if let Some(inner) = layout.children().next() {
            self.content.as_widget().operate(&mut tree.children[0], inner, renderer, operation);
        }
    }

    fn on_event(&mut self, tree: &mut Tree, event: Event, layout: Layout<'_>, cursor: mouse::Cursor, renderer: &Renderer, clipboard: &mut dyn Clipboard, shell: &mut Shell<'_, Message>, viewport: &Rectangle) -> event::Status {
        if let Some(now) = frame(&event) {
            let s = tree.state.downcast_mut::<Opening>();
            if s.at < 1.0 {
                s.at = (s.at + s.clock.passed(now) / REVEAL).min(1.0);
                shell.invalidate_layout();
                shell.request_redraw(RedrawRequest::NextFrame);
            }
        }
        let cursor = self.inside(tree, layout.bounds(), cursor);
        let Some(inner) = layout.children().next() else { return event::Status::Ignored };
        self.content.as_widget_mut().on_event(&mut tree.children[0], event, inner, cursor, renderer, clipboard, shell, viewport)
    }

    fn mouse_interaction(&self, tree: &Tree, layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle, renderer: &Renderer) -> mouse::Interaction {
        let cursor = self.inside(tree, layout.bounds(), cursor);
        layout.children().next().map_or(mouse::Interaction::default(), |inner| self.content.as_widget().mouse_interaction(&tree.children[0], inner, cursor, viewport, renderer))
    }

    fn draw(&self, tree: &Tree, renderer: &mut Renderer, theme: &Theme, style: &renderer::Style, layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle) {
        let Some(inner) = layout.children().next() else { return };
        let draw = |renderer: &mut Renderer| self.content.as_widget().draw(&tree.children[0], renderer, theme, style, inner, cursor, viewport);
        if tree.state.downcast_ref::<Opening>().at >= 1.0 {
            draw(renderer);
        } else if let Some(open) = layout.bounds().intersection(viewport) {
            renderer.with_layer(open, draw);
        }
    }

    fn overlay<'b>(&'b mut self, tree: &'b mut Tree, layout: Layout<'_>, renderer: &Renderer, translation: Vector) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        self.content.as_widget_mut().overlay(&mut tree.children[0], layout.children().next()?, renderer, translation)
    }
}

impl<'a, Message: 'a> From<Reveal<'a, Message>> for Element<'a, Message> {
    fn from(reveal: Reveal<'a, Message>) -> Self {
        Element::new(reveal)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(i: u64, start: Instant) -> Instant {
        start + Duration::from_millis(16 * i)
    }

    #[test]
    fn the_knob_goes_there_and_rests() {
        let (mut k, start) = (Knob { at: 0.0, clock: Clock::default() }, Instant::now());
        assert!(!k.step(false, false, start), "no frames while it rests");
        let frames = (0..100).take_while(|i| k.step(true, false, at(*i, start))).count();
        assert!((10..14).contains(&frames), "{frames}");
        // Turned back half way: from where it is.
        k.step(false, false, at(100, start));
        k.step(false, false, at(101, start));
        assert!(k.at > 0.5 && k.at < 1.0);
        assert!(!k.step(false, true, at(102, start)) && k.at == 0.0, "less motion");
    }

    #[test]
    fn the_mark_slides_from_where_it_is() {
        let node = layout::Node::with_children(Size::new(90.0, 20.0), (0..3).map(|i| layout::Node::new(Size::new(30.0, 20.0)).move_to([30.0 * i as f32, 0.0])).collect());
        let (row, start) = (Layout::new(&node), Instant::now());
        let mut m = Mark { active: Some(0), from: Rectangle::default(), at: 1.0, clock: Clock::default() };
        assert!(!m.step(Some(0), false, row, start) && m.now(row).unwrap().x == 0.0);
        for i in 0..4 {
            assert!(m.step(Some(2), false, row, at(i, start)));
        }
        let x = m.now(row).unwrap().x;
        assert!(x > 0.0 && x < 60.0);
        m.step(Some(1), false, row, at(4, start));
        assert_eq!(m.now(row).unwrap().x, x, "no jump");
        (5..40).for_each(|i| { m.step(Some(1), false, row, at(i, start)); });
        assert_eq!(m.now(row).unwrap().x, 30.0);
        m.step(None, false, row, at(50, start));
        assert!(m.now(row).is_none());
    }
}
