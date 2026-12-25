//! The look: the logo's violets over greys with a hint of the same hue,
//! light or dark as the desktop says. The desktop's accent colour is not
//! used: it could be any hue, and a red one clashed with the icon.
//! COSMIC-like surfaces, rounded corners, Open Sans, tinted symbolic icons.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use iced::overlay::menu;
use iced::widget::{button, container, pick_list, slider, svg, text_input};
use iced::{border, Background, Border, Color, Element, Font, Length, Shadow, Theme};

pub const FONT: Font = Font::with_name("Open Sans");
pub const SEMIBOLD: Font = Font { weight: iced::font::Weight::Semibold, ..FONT };

pub const RADIUS_CARD: f32 = 14.0;
pub const RADIUS_CONTROL: f32 = 10.0;
pub const RADIUS_SEGMENT: f32 = RADIUS_CONTROL - 3.0;

/// Every colour the app uses, for one scheme.
#[derive(Debug, Clone, Copy)]
pub struct Tokens {
    pub dark: bool,
    /// The desktop shows through, blurred. The surfaces below stay the
    /// opaque colours that controls are mixed from.
    pub glass: bool,
    pub bg: Color,
    pub sidebar: Color,
    pub card: Color,
    pub card_alt: Color,
    pub border: Color,
    pub text: Color,
    pub muted: Color,
    /// Text, icons and outlines that stand out.
    pub accent: Color,
    /// Filled controls: the main button, the current choice, switches.
    pub fill: Color,
    pub on_fill: Color,
    pub accent_soft: Color,
    pub success: Color,
    pub warning: Color,
    pub danger: Color,
}

/// Blends two colours, alpha included: the pressed state of a transparent
/// button mixes a 6 % tint with the opaque text colour, and dropping the
/// alpha turned that into a solid near-white flash on every click.
fn mix(a: Color, b: Color, t: f32) -> Color {
    Color::from_rgba(a.r + (b.r - a.r) * t, a.g + (b.g - a.g) * t, a.b + (b.b - a.b) * t, a.a + (b.a - a.a) * t)
}

/// A translucent colour as it must be handed over to end up as meant. The
/// graphics card dims it by its opacity in linear light, the desktop then
/// lays it over the rest in plain sRGB: light colours came out far too
/// strong, and a light window lost all transparency.
fn for_compositor(c: Color) -> Color {
    let linear = |v: f32| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
    let encoded = |v: f32| if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
    let fix = |v: f32| encoded(linear(v * c.a) / c.a);
    Color { r: fix(c.r), g: fix(c.g), b: fix(c.b), a: c.a }
}

impl Tokens {
    pub fn new(dark: bool) -> Tokens {
        let rgb = |hex: u32| Color::from_rgb8((hex >> 16) as u8, (hex >> 8) as u8, hex as u8);
        if dark {
            // The logo's lilac, and its violet a step lighter: the original
            // is too dark to stand out from these surfaces.
            let accent = rgb(0xB9A3FF);
            Tokens {
                dark,
                glass: false,
                bg: rgb(0x17141F),
                sidebar: rgb(0x1D1928),
                card: rgb(0x231E30),
                card_alt: rgb(0x2F2940),
                border: mix(rgb(0x231E30), Color::WHITE, 0.07),
                text: rgb(0xEEEBF5),
                muted: rgb(0xA9A2BA),
                accent,
                fill: rgb(0x7B54F2),
                on_fill: Color::WHITE,
                accent_soft: mix(rgb(0x231E30), accent, 0.16),
                success: rgb(0x5CD69A),
                warning: rgb(0xF2C25C),
                danger: rgb(0xFF8A93),
            }
        } else {
            // The logo's violet as it is.
            let accent = rgb(0x5A2FE0);
            Tokens {
                dark,
                glass: false,
                bg: rgb(0xF5F3FA),
                sidebar: rgb(0xEBE7F4),
                card: Color::WHITE,
                card_alt: rgb(0xEFECF7),
                border: mix(Color::WHITE, Color::BLACK, 0.08),
                text: rgb(0x1E1A29),
                muted: rgb(0x645E74),
                accent,
                fill: accent,
                on_fill: Color::WHITE,
                accent_soft: mix(Color::WHITE, accent, 0.14),
                success: rgb(0x1B7F4E),
                warning: rgb(0x7A4B00),
                danger: rgb(0xB42834),
            }
        }
    }

    /// A hint of `color` over a card, opaque. The graphics card blends
    /// translucent colours in linear light, which came out much lighter than
    /// meant and made the text on them hard to read.
    fn soft(self, color: Color, amount: f32) -> Color {
        mix(self.card, color, amount)
    }

    /// The same colours for a see-through window. Secondary text moves
    /// closer to the main one: what is behind may be any colour.
    pub fn with_glass(self, glass: bool) -> Tokens {
        if !glass {
            return self;
        }
        let muted = if self.dark { Color::from_rgb8(0xCD, 0xC7, 0xDC) } else { Color::from_rgb8(0x46, 0x40, 0x54) };
        Tokens { glass, muted, ..self }
    }

    /// How opaque each surface is. The sidebar, cards and tiles lie over
    /// the page, so they add to it.
    fn pane(self, color: Color, opacity: f32) -> Color {
        if self.glass { Color { a: opacity, ..color } } else { color }
    }

    fn page_fill(self) -> Color {
        let fill = self.pane(self.bg, 0.76);
        if self.glass { for_compositor(fill) } else { fill }
    }

    fn sidebar_fill(self) -> Color {
        self.pane(self.sidebar, 0.45)
    }

    fn card_fill(self) -> Color {
        self.pane(self.card, 0.5)
    }

    fn tile_fill(self) -> Color {
        self.pane(self.card_alt, 0.55)
    }

    pub fn theme(&self) -> Theme {
        Theme::custom(
            "Sistema".into(),
            iced::theme::Palette {
                background: self.bg,
                text: self.text,
                primary: self.fill,
                success: self.success,
                danger: self.danger,
            },
        )
    }

    // ---- containers ---------------------------------------------------------

    pub fn card(self) -> impl Fn(&Theme) -> container::Style {
        move |_| container::Style {
            background: Some(self.card_fill().into()),
            // No shadow: iced 0.13 draws rounded shadows without smoothing,
            // which showed as jagged card corners. COSMIC uses surface +
            // hairline border anyway.
            // And no translucent border: where the rounded corner is
            // smoothed, a semi-transparent stroke overlaps itself and the
            // corners came out lighter ("cantos brancos"). Dark cards stand
            // out by their surface alone; light ones get an opaque hairline.
            border: if self.dark && self.glass {
                // The edge of the pane catching light, opaque for the same reason.
                Border { color: mix(self.card, Color::WHITE, 0.13), width: 1.0, radius: RADIUS_CARD.into() }
            } else if self.dark {
                Border { color: Color::TRANSPARENT, width: 0.0, radius: RADIUS_CARD.into() }
            } else {
                Border { color: mix(self.card, Color::BLACK, 0.09), width: 1.0, radius: RADIUS_CARD.into() }
            },
            shadow: Shadow::default(),
            text_color: Some(self.text),
        }
    }

    pub fn tile(self) -> impl Fn(&Theme) -> container::Style {
        move |_| container::Style {
            background: Some(self.tile_fill().into()),
            border: border::rounded(RADIUS_CONTROL),
            text_color: Some(self.text),
            ..Default::default()
        }
    }

    /// The side of the window, in its own shade.
    pub fn sidebar(self) -> impl Fn(&Theme) -> container::Style {
        move |_| container::Style { background: Some(self.sidebar_fill().into()), text_color: Some(self.text), ..Default::default() }
    }

    pub fn page(self) -> impl Fn(&Theme) -> container::Style {
        move |_| container::Style { background: Some(self.page_fill().into()), text_color: Some(self.text), ..Default::default() }
    }

    pub fn pill_ink(self, color: Color) -> Color {
        if self.dark { color } else { mix(color, Color::BLACK, 0.2) }
    }

    /// What a game has or not of the controller: filled, or only an outline.
    pub fn feature(self, has: bool) -> impl Fn(&Theme) -> container::Style {
        move |_| container::Style {
            background: has.then(|| self.tile_fill().into()),
            border: Border { color: if has { Color::TRANSPARENT } else { mix(self.card, self.text, 0.12) }, width: if has { 0.0 } else { 1.0 }, radius: RADIUS_CONTROL.into() },
            text_color: Some(self.text),
            ..Default::default()
        }
    }

    /// The same, to be clicked; the open one has the outline of a chosen card.
    pub fn open_tile(self, has: bool, open: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
        move |_, s| {
            let fill = if has { self.tile_fill() } else { Color::TRANSPARENT };
            let mut style = self.button(fill, self.text, if has { mix(self.card_alt, self.text, 0.08) } else { Color { a: 0.05, ..self.text } }, s);
            let line = if open { self.accent } else if has { Color::TRANSPARENT } else { mix(self.card, self.text, 0.12) };
            style.border = Border { color: line, width: if open { 1.5 } else if has { 0.0 } else { 1.0 }, radius: RADIUS_CONTROL.into() };
            style
        }
    }

    /// A small rounded badge in `color` (soft background, strong text).
    pub fn pill(self, color: Color) -> impl Fn(&Theme) -> container::Style {
        move |_| container::Style {
            background: Some(self.soft(color, 0.16).into()),
            border: border::rounded(999),
            text_color: Some(self.pill_ink(color)),
            ..Default::default()
        }
    }

    /// Notice banner: info (accent), warning or error.
    pub fn banner(self, color: Color) -> impl Fn(&Theme) -> container::Style {
        move |_| container::Style {
            background: Some(self.soft(color, 0.12).into()),
            border: Border { color: Color::TRANSPARENT, width: 0.0, radius: RADIUS_CONTROL.into() },
            text_color: Some(self.text),
            ..Default::default()
        }
    }

    /// A message floating over the page: opaque, so what is under it does
    /// not mix with the text.
    /// `there`: how present it is, 0 to 1.
    pub fn toast(self, color: Color, there: f32) -> impl Fn(&Theme) -> container::Style {
        let faded = move |c: Color| Color { a: c.a * there, ..c };
        move |_| container::Style {
            background: Some(faded(mix(self.card_alt, color, 0.14)).into()),
            border: Border { color: faded(mix(self.card_alt, color, 0.45)), width: 1.0, radius: RADIUS_CONTROL.into() },
            text_color: Some(faded(self.text)),
            ..Default::default()
        }
    }

    pub fn divider(self) -> impl Fn(&Theme) -> container::Style {
        move |_| container::Style { background: Some(self.border.into()), ..Default::default() }
    }

    pub fn swatch(color: Color) -> impl Fn(&Theme) -> container::Style {
        move |_| container::Style {
            background: Some(color.into()),
            border: Border { color: Color::from_rgba(0.5, 0.5, 0.5, 0.4), width: 1.0, radius: 8.0.into() },
            ..Default::default()
        }
    }

    // ---- buttons ------------------------------------------------------------

    fn button(self, bg: Color, fg: Color, hover: Color, status: button::Status) -> button::Style {
        let background = match status {
            button::Status::Hovered => hover,
            button::Status::Pressed => mix(hover, fg, 0.08),
            _ => bg,
        };
        let disabled = matches!(status, button::Status::Disabled);
        button::Style {
            background: Some(Background::Color(if disabled { Color { a: bg.a * 0.5, ..bg } } else { background })),
            text_color: if disabled { Color { a: 0.45, ..fg } } else { fg },
            border: border::rounded(RADIUS_CONTROL),
            shadow: Shadow::default(),
        }
    }

    pub fn primary(self) -> impl Fn(&Theme, button::Status) -> button::Style {
        move |_, s| self.button(self.fill, self.on_fill, mix(self.fill, self.on_fill, 0.12), s)
    }

    pub fn secondary(self) -> impl Fn(&Theme, button::Status) -> button::Style {
        move |_, s| self.button(self.card_alt, self.text, mix(self.card_alt, self.text, 0.08), s)
    }

    pub fn ghost(self) -> impl Fn(&Theme, button::Status) -> button::Style {
        move |_, s| self.button(Color::TRANSPARENT, self.text, Color { a: 0.07, ..self.text }, s)
    }

    /// A filter that is on or off.
    pub fn chip(self, on: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
        move |_, s| {
            let mut style = if on {
                self.button(self.fill, self.on_fill, mix(self.fill, self.on_fill, 0.12), s)
            } else {
                self.button(self.card_alt, self.text, mix(self.card_alt, self.text, 0.08), s)
            };
            style.border = border::rounded(999);
            style
        }
    }

    /// A colour to pick; the current one has a ring.
    pub fn swatch_button(self, color: Color, chosen: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
        move |_, s| {
            let ring = if chosen || matches!(s, button::Status::Hovered | button::Status::Pressed) { self.text } else { Color::from_rgba(0.5, 0.5, 0.5, 0.4) };
            button::Style {
                background: Some(color.into()),
                border: Border { color: ring, width: if chosen { 2.5 } else { 1.0 }, radius: 999.0.into() },
                ..Default::default()
            }
        }
    }

    pub fn danger(self) -> impl Fn(&Theme, button::Status) -> button::Style {
        move |_, s| self.button(self.soft(self.danger, 0.16), self.danger, self.soft(self.danger, 0.2), s)
    }

    /// Sidebar entry: filled when it is the page on the screen.
    pub fn nav(self, active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
        move |_, s| {
            if active {
                self.button(self.fill, self.on_fill, mix(self.fill, self.on_fill, 0.12), s)
            } else {
                self.button(Color::TRANSPARENT, self.text, Color { a: 0.06, ..self.text }, s)
            }
        }
    }

    /// A selectable list row (profiles).
    pub fn row_item(self, selected: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
        move |_, s| {
            if selected {
                // The chosen row has no action, but it must not look dimmed.
                let s = if matches!(s, button::Status::Disabled) { button::Status::Active } else { s };
                self.button(self.accent_soft, self.text, self.soft(self.accent, 0.22), s)
            } else {
                self.button(Color::TRANSPARENT, self.text, Color { a: 0.05, ..self.text }, s)
            }
        }
    }

    /// A game in the list: a card of its own, outlined when it is the one
    /// whose details are shown.
    /// `glow`: a light that passes over it, and how strong it is.
    pub fn game_card(self, selected: bool, glow: Option<(Color, f32)>) -> impl Fn(&Theme, button::Status) -> button::Style {
        move |_, s| {
            let mut style = if selected {
                self.button(self.accent_soft, self.text, self.soft(self.accent, 0.22), s)
            } else {
                self.button(self.card_fill(), self.text, mix(self.card, self.text, 0.06), s)
            };
            let line = if selected { self.accent } else { mix(self.card, self.text, 0.10) };
            style.border = Border { color: line, width: if selected { 1.5 } else { 1.0 }, radius: RADIUS_CARD.into() };
            if let Some((color, amount)) = glow {
                style.border.color = mix(line, color, amount);
                style.border.width += amount;
                style.shadow = Shadow { color: Color { a: 0.75 * amount, ..color }, offset: iced::Vector::ZERO, blur_radius: 22.0 * amount };
            }
            style
        }
    }

    /// Field surface shared by text inputs and dropdowns: filled, with an
    /// outline that tells it from the card (3:1), a lighter fill on hover,
    /// an accent ring when open or focused.
    fn field(self, hovered: bool, focused: bool) -> (Background, Border) {
        let background = if hovered && !focused { mix(self.card_alt, self.text, 0.06) } else { self.card_alt };
        let color = if focused {
            self.accent
        } else if self.dark {
            mix(self.card_alt, self.text, 0.35)
        } else {
            mix(self.card_alt, Color::BLACK, 0.4)
        };
        (background.into(), Border { color, width: if focused { 1.5 } else { 1.0 }, radius: RADIUS_CONTROL.into() })
    }

    pub fn input(self) -> impl Fn(&Theme, text_input::Status) -> text_input::Style {
        move |_, status| {
            let (background, border) =
                self.field(matches!(status, text_input::Status::Hovered), matches!(status, text_input::Status::Focused));
            text_input::Style {
                background,
                border,
                icon: self.muted,
                placeholder: self.muted,
                value: self.text,
                selection: Color { a: 0.35, ..self.accent },
            }
        }
    }

    pub fn dropdown(self) -> impl Fn(&Theme, pick_list::Status) -> pick_list::Style {
        move |_, status| {
            let (background, border) =
                self.field(matches!(status, pick_list::Status::Hovered), matches!(status, pick_list::Status::Opened));
            pick_list::Style { text_color: self.text, placeholder_color: self.muted, handle_color: self.muted, background, border }
        }
    }

    /// The open list: a raised rounded surface; the row under the pointer
    /// gets the soft accent.
    pub fn dropdown_menu(self) -> impl Fn(&Theme) -> menu::Style {
        move |_| menu::Style {
            background: (if self.dark { mix(self.card_alt, Color::WHITE, 0.04) } else { Color::WHITE }).into(),
            border: Border {
                color: if self.dark { Color::from_rgba(1.0, 1.0, 1.0, 0.10) } else { mix(Color::WHITE, Color::BLACK, 0.14) },
                width: 1.0,
                radius: RADIUS_CONTROL.into(),
            },
            text_color: self.text,
            selected_text_color: self.text,
            selected_background: self.accent_soft.into(),
        }
    }

    /// The track of a segmented control.
    pub fn segments(self) -> impl Fn(&Theme) -> container::Style {
        move |_| container::Style {
            background: Some(self.card_alt.into()),
            border: border::rounded(RADIUS_CONTROL),
            ..Default::default()
        }
    }

    /// One segment: the chosen one is filled with the accent.
    pub fn segment(self, active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
        move |_, s| {
            let mut style = if active {
                // The current choice has nothing to do when pressed, but it
                // must not look dimmed: it is the one that counts.
                // Its colour is the mark's, which slides behind it.
                self.button(Color::TRANSPARENT, self.on_fill, Color::TRANSPARENT, button::Status::Active)
            } else {
                self.button(Color::TRANSPARENT, self.muted, Color { a: 0.07, ..self.text }, s)
            };
            style.border = border::rounded(RADIUS_SEGMENT);
            if !active && matches!(s, button::Status::Hovered) {
                style.text_color = self.text;
            }
            style
        }
    }

    /// Thin rail, accent up to the value, round accent handle that grows
    /// a little under the pointer.
    pub fn slider(self) -> impl Fn(&Theme, slider::Status) -> slider::Style {
        move |_, status| {
            let radius = match status {
                slider::Status::Active => 8.0,
                slider::Status::Hovered => 9.0,
                slider::Status::Dragged => 10.0,
            };
            let rest = if self.dark { mix(self.card_alt, self.text, 0.12) } else { mix(self.card_alt, Color::BLACK, 0.12) };
            slider::Style {
                rail: slider::Rail { backgrounds: (self.fill.into(), rest.into()), width: 4.0, border: border::rounded(2) },
                handle: slider::Handle {
                    shape: slider::HandleShape::Circle { radius },
                    background: self.accent.into(),
                    border_width: 3.0,
                    border_color: self.card,
                },
            }
        }
    }

    /// COSMIC-like switch: accent track when on, grey when off, light knob.
    ///
    /// `on` is passed in because iced does not say which way a disabled
    /// switch is: one waiting for the app to finish used to look off.
    /// `faded` marks a switch that cannot be used at all.
    /// The colours of a switch's track and knob; `at` is 0 for off and 1 for on.
    pub fn switch(self, at: f32, faded: bool, hovered: bool) -> (Color, Color) {
        let fade = |c: Color| if faded { Color { a: 0.4, ..c } } else { c };
        let off = if self.dark { mix(self.card_alt, self.text, 0.18) } else { mix(self.card_alt, Color::BLACK, 0.18) };
        let (off, on) = if hovered { (mix(off, self.text, 0.08), mix(self.fill, self.on_fill, 0.12)) } else { (off, self.fill) };
        let knob = if self.dark { Color::from_rgb8(0xE6, 0xE6, 0xE6) } else { Color::WHITE };
        (fade(mix(off, on, at)), fade(mix(knob, self.on_fill, at)))
    }
}

// ---- icons ---------------------------------------------------------------

static ASSETS: OnceLock<PathBuf> = OnceLock::new();

/// Where the app's own icons are (`<assets>/icons/ui`, the Lucide set the
/// old app used, and `<assets>/icons/hicolor/scalable/apps`, the
/// controller drawings).
pub fn set_assets(assets: &std::path::Path) {
    let _ = ASSETS.set(assets.to_path_buf());
}

/// The app's own icon, else a symbolic icon from the system themes
/// (COSMIC first).
fn icon_path(name: &str) -> Option<PathBuf> {
    static CACHE: OnceLock<Mutex<HashMap<String, Option<PathBuf>>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(found) = cache.lock().ok()?.get(name) {
        return found.clone();
    }
    let file = format!("{name}-symbolic.svg");
    let own = ASSETS.get().into_iter().flat_map(|a| {
        [a.join(format!("icons/ui/{name}.svg")), a.join(format!("icons/hicolor/scalable/apps/{name}.svg"))]
    });
    let mut found = own.into_iter().find(|p| p.is_file());
    if found.is_some() {
        cache.lock().ok()?.insert(name.to_string(), found.clone());
        return found;
    }
    'search: for theme in ["Cosmic", "Pop", "Adwaita"] {
        for base in [format!("/usr/share/icons/{theme}/scalable"), format!("/usr/share/icons/{theme}/symbolic")] {
            let Ok(dirs) = std::fs::read_dir(&base) else { continue };
            for dir in dirs.flatten() {
                let candidate = dir.path().join(&file);
                if candidate.is_file() {
                    found = Some(candidate);
                    break 'search;
                }
            }
        }
    }
    cache.lock().ok()?.insert(name.to_string(), found.clone());
    found
}

/// A system symbolic icon tinted with `color`; empty space if missing.
pub fn icon<'a, M: 'a>(name: &str, size: f32, color: Color) -> Element<'a, M> {
    match icon_path(name) {
        Some(path) => svg(svg::Handle::from_path(path))
            .width(size)
            .height(size)
            .style(move |_, _| svg::Style { color: Some(color) })
            .into(),
        None => iced::widget::Space::new(Length::Fixed(size), Length::Fixed(size)).into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// WCAG contrast of `top` (blended by its alpha) over an opaque `under`.
    fn contrast(top: Color, under: Color) -> f32 {
        let lin = |c: f32| if c <= 0.03928 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) };
        let lum = |c: Color| 0.2126 * lin(c.r) + 0.7152 * lin(c.g) + 0.0722 * lin(c.b);
        let (a, b) = (lum(mix(under, Color { a: 1.0, ..top }, top.a)), lum(under));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn everything_written_can_be_read() {
        for t in [Tokens::new(true), Tokens::new(false)] {
            let soft = |c: Color, a: f32| mix(t.card, c, a);
            let pill = |c: Color| if t.dark { c } else { mix(c, Color::BLACK, 0.2) };
            let toast = mix(t.card_alt, t.accent, 0.14);
            let mut pairs = vec![
                ("text", t.text, t.card), ("text on the page", t.text, t.bg), ("muted", t.muted, t.card),
                ("muted on a tile", t.muted, t.card_alt), ("muted on the sidebar", t.muted, t.sidebar), ("muted on the page", t.muted, t.bg),
                ("main button", t.on_fill, t.fill), ("delete button", t.danger, soft(t.danger, 0.16)),
                ("message", t.text, toast), ("warning in a message", t.warning, toast),
                ("a feature it has", pill(t.success), t.card_alt), ("a feature with limits", pill(t.warning), t.card_alt),
            ];
            for (name, c) in [("accent", t.accent), ("success", t.success), ("warning", t.warning), ("danger", t.danger), ("muted", t.muted)] {
                pairs.push((name, pill(c), soft(c, 0.16)));
            }
            for (name, top, under) in pairs {
                let ratio = contrast(top, under);
                assert!(ratio >= 4.5, "dark {}: {name} {ratio:.2}", t.dark);
            }
            // Shapes: what a switch or a slider is set to, and icons.
            for (name, c) in [("fill", t.fill), ("accent", t.accent)] {
                let ratio = contrast(c, t.card);
                assert!(ratio >= 3.0, "dark {}: {name} {ratio:.2}", t.dark);
            }
        }
    }

    #[test]
    fn glass_can_be_read_over_anything() {
        for t in [Tokens::new(true).with_glass(true), Tokens::new(false).with_glass(true)] {
            let over = |top: Color, under: Color| mix(under, Color { a: 1.0, ..top }, top.a);
            for behind in [Color::WHITE, Color::BLACK] {
                let page = over(t.pane(t.bg, t.page_fill().a), behind);
                let panes = [("page", page), ("sidebar", over(t.sidebar_fill(), page)), ("card", over(t.card_fill(), page)), ("tile", over(t.tile_fill(), page))];
                for (name, pane) in panes {
                    for (what, ink, least) in [("text", t.text, 4.5), ("muted", t.muted, 4.5), ("icon", t.accent, 3.0)] {
                        let ratio = contrast(ink, pane);
                        assert!(ratio >= least, "dark {}: {what} on the {name} {ratio:.2}", t.dark);
                    }
                }
            }
        }
    }

    #[test]
    fn pressed_transparent_button_stays_translucent() {
        let text = Color::from_rgb8(0xEC, 0xEC, 0xEC);
        let pressed = mix(Color { a: 0.06, ..text }, text, 0.08);
        assert!(pressed.a < 0.2, "alpha {}", pressed.a);
    }
}
