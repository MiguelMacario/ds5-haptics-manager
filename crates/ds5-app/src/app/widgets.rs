//! The building blocks that the pages share, in the look of the app.

use ds5::Link;
use iced::widget::{button, column, container, image, pick_list, progress_bar, row, stack, text, text_input, Column, Space};
use iced::{Alignment, Color, Element, Length};

use crate::style;
use crate::meters::Bar;
use crate::slide::{Marked, Switch};
use super::{App, Message};
use super::jogos::GameRef;

/// A number at the end of a row, against the right edge. Aligned by the
/// container: iced loses a right-aligned text when its content changes.
pub(super) fn value_text<'a>(value: iced::widget::Text<'a>, width: u16) -> Element<'a, Message> {
    container(value).align_right(width).into()
}

#[derive(Debug, Clone, Copy)]
pub(super) enum ButtonKind {
    Primary,
    Secondary,
    Ghost,
    Danger,
}

impl App {
    /// A dropdown in the COSMIC look: filled field, theme chevron, rounded
    /// list. The chevron is drawn over the field (clicks pass through).
    pub(super) fn dropdown<'a, T>(
        &self,
        options: Vec<T>,
        selected: Option<T>,
        placeholder: &'a str,
        width: impl Into<Length>,
        on_select: impl Fn(T) -> Message + 'a,
    ) -> Element<'a, Message>
    where
        T: ToString + PartialEq + Clone + 'a,
    {
        let t = self.t;
        let width = width.into();
        let field = pick_list(options, selected, on_select)
            .placeholder(placeholder)
            .width(width)
            .text_size(14)
            .padding(iced::Padding { top: 9.0, right: 38.0, bottom: 9.0, left: 12.0 })
            .handle(pick_list::Handle::None)
            .style(t.dropdown())
            .menu_style(t.dropdown_menu());
        let chevron = container(style::icon("chevron-down", 16.0, t.muted)).padding([0, 12]).align_right(Length::Fill).center_y(Length::Fill);
        container(stack![field, chevron]).width(width).into()
    }

    /// Two or three exclusive choices side by side.
    pub(super) fn segmented<'a, T>(&self, items: Vec<(T, &'a str)>, current: &T, on_select: impl Fn(T) -> Message + 'a) -> Element<'a, Message>
    where
        T: PartialEq + Clone + 'a,
    {
        let t = self.t;
        let active = items.iter().position(|(value, _)| value == current);
        let buttons = items.into_iter().fold(row![].spacing(2), |r, (value, label)| {
            let active = &value == current;
            let msg = (!active).then(|| on_select(value.clone()));
            r.push(
                button(text(label).size(13).font(if active { style::SEMIBOLD } else { style::FONT }))
                    .padding([6, 14])
                    .style(t.segment(active))
                    .on_press_maybe(msg),
            )
        });
        let marked = Marked { row: buttons.into(), active, still: self.motion.still, color: t.fill, radius: style::RADIUS_SEGMENT };
        container(marked).padding(3).style(t.segments()).into()
    }

    pub(super) fn switch<'a>(&self, on: bool, f: impl Fn(bool) -> Message + 'a) -> Element<'a, Message> {
        Switch { on, faded: false, still: self.motion.still, tokens: self.t, to: Some(Box::new(f)) }.into()
    }

    /// A switch that may not be usable here. While the app is busy it only
    /// waits, without changing its look.
    pub(super) fn switch_if<'a>(&self, usable: bool, on: bool, f: impl Fn(bool) -> Message + 'a) -> Element<'a, Message> {
        let to: Option<Box<dyn Fn(bool) -> Message + 'a>> = if usable && !self.busy { Some(Box::new(f)) } else { None };
        Switch { on, faded: !usable, still: self.motion.still, tokens: self.t, to }.into()
    }

    pub(super) fn notice<'a>(&self, message: impl ToString, color: Color) -> Element<'a, Message> {
        container(text(message.to_string()).size(13)).padding([10, 14]).width(Length::Fill).style(self.t.banner(color)).into()
    }

    /// Why the controller does not open and what to do about it.
    pub(super) fn blocked_notice(&self) -> Option<Element<'_, Message>> {
        let b = self.snapshot.blocked.as_ref()?;
        let body = column![
            text(format!("O controle está aí, mas não abre ({})", b.path.display())).size(14).font(style::SEMIBOLD),
            text(b.cause()).size(13),
            text(b.fix()).size(13),
        ]
        .spacing(4);
        Some(container(body).padding(14).width(Length::Fill).style(self.t.banner(self.t.warning)).into())
    }

    /// A 0..1 reading. The bar glides; the number is the reading itself,
    /// which would be a blur at the bar's pace.
    pub(super) fn meter<'a>(&self, label: &'a str, bar: Bar, value: f64) -> Element<'a, Message> {
        let t = self.t;
        row![
            text(label).size(13).width(120),
            progress_bar(0.0..=1.0, self.meters.shown(bar) as f32).height(10).style(move |_| progress_bar::Style {
                background: t.card_alt.into(),
                bar: t.fill.into(),
                border: iced::border::rounded(5),
            }),
            value_text(text(format!("{:.0}%", value * 100.0)).size(12).color(t.muted), 40),
        ]
        .spacing(12)
        .align_y(Alignment::Center)
        .into()
    }

    /// A text field with a leading icon (drawn over the field).
    pub(super) fn search_field<'a>(&self, placeholder: &'a str, value: &str, on_input: impl Fn(String) -> Message + 'a) -> Element<'a, Message> {
        let t = self.t;
        let field = text_input(placeholder, value).on_input(on_input).size(14).padding(iced::Padding { top: 9.0, right: 12.0, bottom: 9.0, left: 38.0 }).style(t.input());
        let icon = container(style::icon("search", 16.0, t.muted)).padding([0, 12]).center_y(Length::Fill);
        stack![field, icon].into()
    }

    pub(super) fn pill<'a>(&self, label: impl ToString, color: Color) -> Element<'a, Message> {
        container(text(label.to_string()).size(12).font(style::SEMIBOLD)).padding([3, 10]).style(self.t.pill(color)).into()
    }

    /// How the controller is connected, with its icon.
    pub(super) fn link_pill<'a>(&self, link: Link, color: Color) -> Element<'a, Message> {
        let t = self.t;
        let icon = match link {
            Link::Cable => "cable",
            Link::Dongle => "usb",
            Link::Bluetooth => "bluetooth",
        };
        let ink = t.pill_ink(color);
        let body = row![style::icon(icon, 13.0, ink), text(link.label()).size(12).font(style::SEMIBOLD)].spacing(5).align_y(Alignment::Center);
        container(body).padding([3, 10]).style(t.pill(color)).into()
    }

    /// A card with a title, an optional caption, and its content.
    pub(super) fn section<'a>(&self, title: &'a str, caption: Option<&'a str>, body: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
        let mut head = column![text(title).size(16).font(style::SEMIBOLD)].spacing(2);
        if let Some(c) = caption {
            head = head.push(text(c).size(13).color(self.t.muted));
        }
        container(column![head, body.into()].spacing(14)).padding(20).width(Length::Fill).style(self.t.card()).into()
    }

    /// A settings row: label (and description) on the left, control on the right.
    pub(super) fn setting<'a>(&self, label: impl ToString, description: Option<String>, control: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
        let mut left = column![text(label.to_string()).size(14)].spacing(2).width(Length::Fill);
        if let Some(d) = description {
            left = left.push(text(d).size(12).color(self.t.muted));
        }
        row![left, control.into()].spacing(16).align_y(Alignment::Center).padding([10, 0]).into()
    }

    /// Rows separated by hairlines.
    pub(super) fn rows<'a>(&self, items: Vec<Element<'a, Message>>) -> Element<'a, Message> {
        let t = self.t;
        let count = items.len();
        items
            .into_iter()
            .enumerate()
            .fold(Column::new(), |col, (i, item)| {
                let col = col.push(item);
                if i + 1 < count {
                    col.push(container(Space::with_height(1)).width(Length::Fill).height(1).style(t.divider()))
                } else {
                    col
                }
            })
            .into()
    }

    /// A key/value row for read-only information.
    pub(super) fn info<'a>(&self, label: &'a str, value: impl ToString) -> Element<'a, Message> {
        self.setting(label, None, text(value.to_string()).size(14).color(self.t.muted))
    }

    pub(super) fn yes_no<'a>(&self, label: &'a str, value: bool) -> Element<'a, Message> {
        let pill = if value { self.pill("sim", self.t.success) } else { self.pill("não", self.t.danger) };
        self.setting(label, None, pill)
    }

    pub(super) fn tile<'a>(&self, icon: &str, label: &'a str, value: impl ToString, sub: impl ToString) -> Element<'a, Message> {
        self.tile_in(self.t.text, style::icon(icon, 18.0, self.t.accent), label, value, sub)
    }

    /// A tile with a picture of its own, and a value in `color`.
    pub(super) fn tile_in<'a>(&self, color: Color, icon: impl Into<Element<'a, Message>>, label: &'a str, value: impl ToString, sub: impl ToString) -> Element<'a, Message> {
        let t = self.t;
        container(
            column![
                row![icon.into(), text(label).size(13).color(t.muted)].spacing(8).align_y(Alignment::Center),
                text(value.to_string()).size(24).font(style::SEMIBOLD).color(color),
                text(sub.to_string()).size(12).color(t.muted),
            ]
            .spacing(6),
        )
        .padding(16)
        .width(Length::Fill)
        .style(t.tile())
        .into()
    }

    /// A game in a list: its cover, its name and a line on it.
    pub(super) fn game_card<'a>(&self, game: &GameRef, picture: bool, chosen: bool, under: Element<'a, Message>, badge: Option<Element<'a, Message>>, message: Message) -> Element<'a, Message> {
        let title = column![text(game.name.clone()).size(14).font(style::SEMIBOLD), under].push_maybe(badge).spacing(7).width(Length::Fill);
        let cover = picture.then(|| self.cover(&game.name, game.appid.as_ref(), 52));
        button(row![].push_maybe(cover).push(title).spacing(14).align_y(Alignment::Center))
            .width(Length::Fill)
            .padding(if picture { [8, 10] } else { [10, 14] })
            .style(self.t.game_card(chosen, self.motion.glow(&game.name)))
            .on_press(message)
            .into()
    }

    /// The top of a game's details: its cover, its name and what matters
    /// most, in a sentence.
    pub(super) fn game_head<'a>(&self, game: &GameRef, badge: Option<Element<'a, Message>>, (mark, color, line): (&str, Color, String)) -> Element<'a, Message> {
        let line = row![style::icon(mark, 18.0, color), text(line).size(14).width(Length::Fill)].spacing(8);
        let cover = self.cover_path(&game.name, game.appid.as_ref()).map(|path| image(image::Handle::from_path(path)).width(76));
        let title = column![text(game.name.clone()).size(22).font(style::SEMIBOLD)].push_maybe(badge).push(line).spacing(8).width(Length::Fill);
        row![].push_maybe(cover).push(title).spacing(16).align_y(Alignment::Center).into()
    }

    /// One thing of a game and how it stands; `on`: filled, or only an outline.
    pub(super) fn state_tile<'a>(&self, icon: &str, label: &'a str, state: impl Into<Element<'a, Message>>, on: bool) -> Element<'a, Message> {
        let t = self.t;
        let label = column![text(label).size(14).color(if on { t.text } else { t.muted }), state.into()].spacing(3);
        container(row![style::icon(icon, 22.0, if on { t.accent } else { t.muted }), label].spacing(12).align_y(Alignment::Center))
            .width(Length::Fill)
            .padding([10, 14])
            .style(t.feature(on))
            .into()
    }

    /// A [`Self::state_tile`] that opens its controls.
    pub(super) fn open_tile<'a>(&self, icon: &str, label: &'a str, state: impl Into<Element<'a, Message>>, on: bool, open: bool, message: Message) -> Element<'a, Message> {
        let t = self.t;
        let label = column![text(label).size(14).color(if on { t.text } else { t.muted }), state.into()].spacing(3).width(Length::Fill);
        let mark = style::icon(if open { "chevron-down" } else { "chevron-right" }, 15.0, t.muted);
        button(row![style::icon(icon, 22.0, if on { t.accent } else { t.muted }), label, mark].spacing(12).align_y(Alignment::Center))
            .width(Length::Fill)
            .padding([10, 14])
            .style(t.open_tile(on, open))
            .on_press(message)
            .into()
    }

    pub(super) fn btn<'a>(&self, label: &'a str, icon: Option<&str>, kind: ButtonKind, message: Option<Message>) -> Element<'a, Message> {
        let t = self.t;
        let fg = match kind {
            ButtonKind::Primary => t.on_fill,
            ButtonKind::Danger => t.danger,
            _ => t.text,
        };
        let content: Element<'a, Message> = match icon {
            Some(name) => row![style::icon(name, 16.0, fg), text(label).size(14)].spacing(8).align_y(Alignment::Center).into(),
            None => text(label).size(14).into(),
        };
        let b = button(content).padding([8, 16]).on_press_maybe(message);
        match kind {
            ButtonKind::Primary => b.style(t.primary()),
            ButtonKind::Secondary => b.style(t.secondary()),
            ButtonKind::Ghost => b.style(t.ghost()),
            ButtonKind::Danger => b.style(t.danger()),
        }
        .into()
    }

    pub(super) fn bar<'a>(&self, label: &'a str, value: u8) -> Element<'a, Message> {
        let t = self.t;
        row![
            text(label).size(13).font(style::SEMIBOLD).width(32),
            progress_bar(0.0..=255.0, value as f32).height(10).style(move |_| progress_bar::Style {
                background: t.card_alt.into(),
                bar: t.fill.into(),
                border: iced::border::rounded(5),
            }),
            value_text(text(format!("{}%", value as u32 * 100 / 255)).size(12).color(t.muted), 40),
        ]
        .spacing(12)
        .align_y(Alignment::Center)
        .into()
    }
}
