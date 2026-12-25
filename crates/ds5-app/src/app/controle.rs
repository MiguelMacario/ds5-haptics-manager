//! Controle: mode, triggers and lights.

use ds5::{presets, Side};
use ds5_service::profiles::{AudioTriggers, Light};
use ds5_service::virtual_mode::Mode;
use iced::widget::{button, column, container, row, slider, text, tooltip, Space};
use iced::{Alignment, Color, Element, Length};

use crate::style;
use crate::meters::Bar;
use super::{App, Choice, Message};
use super::audio::AudioChoice;
use super::widgets::{ButtonKind, value_text};

/// Parts of the Controle page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Modo,
    Gatilhos,
    Luzes,
}

/// Lightbar colours to pick with one click.
const COLORS: [(&str, [u8; 3]); 9] = [
    ("Azul", [89, 180, 250]),
    ("Azul PlayStation", [0, 64, 255]),
    ("Ciano", [0, 229, 255]),
    ("Verde", [0, 230, 90]),
    ("Amarelo", [255, 200, 0]),
    ("Laranja", [255, 96, 0]),
    ("Vermelho", [255, 0, 0]),
    ("Rosa", [255, 40, 150]),
    ("Branco", [255, 255, 255]),
];

/// What the controls of a lightbar say, for the page they are on.
#[derive(Clone)]
pub(super) struct LightSet {
    pub(super) on: fn(bool) -> Message,
    pub(super) pick: fn([u8; 3]) -> Message,
    /// While a slider moves; `done` when it is let go.
    pub(super) channel: fn(usize, u8) -> Message,
    pub(super) brightness: fn(u8) -> Message,
    pub(super) done: Message,
}

const LIGHT: LightSet = LightSet {
    on: Message::LightbarEnabled,
    pick: Message::PickColor,
    channel: Message::ColorLive,
    brightness: Message::BrightnessLive,
    done: Message::LightbarCommit,
};

impl App {
    pub(super) fn controle(&self) -> Element<'_, Message> {
        let tabs = self.segmented(vec![(Tab::Modo, "Modo"), (Tab::Gatilhos, "Gatilhos"), (Tab::Luzes, "Luzes")], &self.tab, Message::GoTab);
        let body = match self.tab {
            Tab::Modo => self.mode_tab(),
            Tab::Gatilhos => self.triggers_tab(),
            Tab::Luzes => self.lights_tab(),
        };
        column![tabs, body].spacing(14).into()
    }

    fn mode_tab(&self) -> Element<'_, Message> {
        let t = self.t;
        let current = self.snapshot.virtual_mode;
        let modes = [
            (Mode::None, "ds5-controller-symbolic", "DualSense", "Gatilhos, luz e vibração nativos"),
            (Mode::Xbox360, "xbox-controller-symbolic", "Xbox 360", "Para jogos que só entendem XInput"),
            (Mode::Ds4, "ds4-controller-symbolic", "DualShock 4", "Para jogos que só entendem PS4"),
        ]
        .into_iter()
        .fold(row![].spacing(12), |r, (m, icon, title, desc)| {
            let active = m == current;
            let unavailable = self.service.virtual_unavailable(m);
            let mut col = column![
                row![style::icon(icon, 34.0, if active { t.accent } else { t.muted }), Space::with_width(Length::Fill)].align_y(Alignment::Center),
                text(title).size(15).font(style::SEMIBOLD),
                text(desc).size(12).color(t.muted),
            ]
            .spacing(6);
            if active {
                col = col.push(self.pill("Ativo", t.accent));
            } else if unavailable.is_some() {
                col = col.push(self.pill("Indisponível", t.muted));
            }
            r.push(
                button(col)
                    .width(Length::Fill)
                    .padding(14)
                    .style(t.row_item(active))
                    .on_press_maybe((!active && unavailable.is_none() && !self.busy).then_some(Message::VirtualMode(m))),
            )
        });
        let mut mode_body = column![modes].spacing(12);
        if current != Mode::None {
            mode_body = mode_body.push(
                container(text("Para o jogo ver só o controle virtual, use nas opções de lançamento da Steam:  ds5-profile -- %command%").size(13))
                    .padding([10, 14])
                    .style(t.banner(t.accent)),
            );
        }
        for m in [Mode::Xbox360, Mode::Ds4] {
            if let Some(reason) = self.service.virtual_unavailable(m) {
                mode_body = mode_body.push(text(format!("{}: {reason}", m.label())).size(12).color(t.muted));
            }
        }
        if let Some(e) = &self.snapshot.virtual_error {
            mode_body = mode_body.push(container(text(e.clone()).size(13)).padding([10, 14]).style(t.banner(t.warning)));
        }
        let hide = &self.snapshot.hide;
        mode_body = mode_body.push(self.setting(
            "Esconder o DualSense dos outros programas",
            Some(if hide.installed {
                "Com o Xbox 360 ou o DualShock 4 ativo, os jogos só veem o controle virtual.".into()
            } else {
                "Precisa de uma parte instalada no sistema. Na pasta do projeto, rode: ./install.sh --hide".into()
            }),
            row![if hide.armed { self.pill("Escondido agora", t.accent) } else { text("").into() }, self.switch_if(hide.installed || hide.enabled, hide.enabled, Message::Hide)]
                .spacing(12)
                .align_y(Alignment::Center),
        ));
        if hide.enabled && hide.installed {
            mode_body = mode_body.push(self.notice(
                "Pode trocar com a Steam aberta: ela passa a ver só o controle virtual em cerca de um segundo. Um jogo já aberto pode precisar ser reaberto.",
                t.accent,
            ));
        }
        if let Some(e) = &hide.error {
            mode_body = mode_body.push(self.notice(e, t.warning));
        }
        self.section("Modo do controle", Some("Como os jogos enxergam o seu DualSense."), mode_body)
    }

    fn lights_tab(&self) -> Element<'_, Message> {
        let s = &self.snapshot.settings;
        let light = (self.color, self.brightness, s.lightbar_enabled);
        let lightbar = self.section("Barra de luz", None, self.light_controls(light, Length::Fixed(240.0), LIGHT));
        let leds = self.section(
            "LEDs de jogador",
            None,
            self.setting("Acesos", Some("Mostram o jogador 1 abaixo do touchpad.".into()), self.switch(s.player_leds_enabled, Message::PlayerLeds)),
        );
        column![lightbar, leds].spacing(14).into()
    }

    /// The colour, the brightness and the switch of a lightbar.
    pub(super) fn light_controls<'a>(&self, ([r, g, b], brightness, on): Light, width: Length, set: LightSet) -> Element<'a, Message> {
        let t = self.t;
        let swatches = COLORS.iter().fold(row![].spacing(10), |row, (name, c)| {
            let color = Color::from_rgb8(c[0], c[1], c[2]);
            let dot = button(Space::new(26, 26)).padding(0).style(t.swatch_button(color, *c == [r, g, b])).on_press((set.pick)(*c));
            row.push(tooltip(dot, container(text(*name).size(12)).padding([4, 8]).style(t.tile()), tooltip::Position::Top))
        });
        let channel = |i: usize, value: u8, name: &'static str| {
            row![
                text(name).size(13).color(t.muted).width(64),
                slider(0..=255u8, value, move |v| (set.channel)(i, v)).on_release(set.done.clone()).style(t.slider()),
                value_text(text(value.to_string()).size(13), 40),
            ]
            .spacing(12)
            .align_y(Alignment::Center)
        };
        self.rows(vec![
            self.setting("Ligada", None, self.switch(on, set.on)),
            self.setting("Cor", Some(format!("#{r:02X}{g:02X}{b:02X}")), container(Space::new(44, 26)).style(style::Tokens::swatch(Color::from_rgb8(r, g, b)))),
            container(swatches.wrap()).padding([12, 0]).into(),
            column![channel(0, r, "Vermelho"), channel(1, g, "Verde"), channel(2, b, "Azul")].spacing(8).padding([10, 0]).into(),
            self.setting(
                "Brilho",
                None,
                row![
                    slider(0..=100u8, brightness, set.brightness).on_release(set.done.clone()).width(width).style(t.slider()),
                    value_text(text(format!("{brightness}%")).size(13), 40),
                ]
                .spacing(12)
                .align_y(Alignment::Center),
            ),
        ])
    }

    /// The list of presets of a trigger.
    pub(super) fn preset_choice<'a>(&self, current: &str, width: Length, on: impl Fn(Choice) -> Message + 'a) -> Element<'a, Message> {
        let choices: Vec<Choice> = presets::PRESETS.iter().map(|p| Choice { id: p.id.into(), label: p.label.into() }).collect();
        let selected = choices.iter().find(|c| c.id == current).cloned();
        self.dropdown(choices, selected, "", width, on)
    }

    fn triggers_tab(&self) -> Element<'_, Message> {
        let trigger_row = |side: Side, current: &str| {
            let description = presets::get(current).map(|p| p.description.to_string());
            self.setting(
                if side == Side::Left { "L2" } else { "R2" },
                description,
                row![
                    self.preset_choice(current, Length::Fixed(220.0), move |c| Message::Trigger(side, c)),
                    self.btn("Testar", None, ButtonKind::Ghost, Some(Message::TestTrigger(side))),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            )
        };
        let triggers = self.section(
            "Gatilhos adaptativos",
            Some("A resistência de cada gatilho quando nenhum jogo está controlando."),
            self.rows(vec![trigger_row(Side::Left, &self.snapshot.left_preset), trigger_row(Side::Right, &self.snapshot.right_preset)]),
        );
        let game = self.snapshot.triggers_of_game.as_ref();
        let notice = game.map(|g| self.notice(format!("{g} controla os gatilhos agora. Os seus voltam quando ele fechar, ou se você mudar algo aqui."), self.t.accent));
        column![].push_maybe(notice).push(triggers).push(self.audio_triggers()).spacing(14).into()
    }

    fn audio_triggers(&self) -> Element<'_, Message> {
        let mut now = AudioTriggers::of(&self.snapshot.settings);
        if let Some((sensitivity, intensity)) = self.levels {
            (now.sensitivity, now.intensity) = (sensitivity, intensity);
        }
        let mut rows = self.audio_controls(&now, Length::Fixed(240.0), Message::AudioSet, Message::LevelsLive);
        if now.enabled {
            let t = self.t;
            if let Some(a) = &self.analysis {
                let w = &a.engine.triggers;
                let mut live = column![self.meter("L2", Bar::L2, w.left), self.meter("R2", Bar::R2, w.right)].spacing(8).padding([10, 0]);
                let state = match () {
                    _ if a.engine.reading.is_none() => Some("Nenhum som chegando agora."),
                    _ if self.udp.left.is_some() || self.udp.right.is_some() => Some("O jogo está comandando pela ponte DSX; o áudio espera."),
                    _ if w.failing => Some("O controle não recebeu o último comando. Ele está ligado?"),
                    _ => None,
                };
                if let Some(state) = state {
                    live = live.push(text(state).size(12).color(t.muted));
                }
                rows.push(live.into());
            }
        }
        self.section("Gatilhos por áudio", Some("O app escuta o som que vai para o controle e transforma em resistência."), self.rows(rows))
    }

    /// How the triggers react to sound: only the switch while they do not.
    pub(super) fn audio_controls<'a>(&self, a: &AudioTriggers, width: Length, set: fn(AudioChoice) -> Message, live: fn(u8, u8) -> Message) -> Vec<Element<'a, Message>> {
        let t = self.t;
        let mut rows = vec![self.setting(
            "Ligados",
            Some("Um jogo que usa DSX continua mandando nos gatilhos. Sem som, vale o preset de cada gatilho.".into()),
            self.switch(a.enabled, move |v| set(AudioChoice::Triggers(v))),
        )];
        if !a.enabled {
            return rows;
        }
        let known = |value: &str, options: &[&'static str]| options.iter().copied().find(|o| *o == value).unwrap_or(options[0]);
        let (sensitivity, intensity) = (a.sensitivity, a.intensity);
        let level = |value: u8, to: fn(u8, u8, u8) -> (u8, u8)| {
            let moved = move |v| { let (s, i) = to(v, sensitivity, intensity); live(s, i) };
            row![
                slider(0..=100u8, value, moved).on_release(set(AudioChoice::Levels(sensitivity, intensity))).width(width).style(t.slider()),
                value_text(text(format!("{value}%")).size(13), 40),
            ]
            .spacing(12)
            .align_y(Alignment::Center)
        };
        rows.push(self.setting(
            "Modo",
            Some(if a.mode == "continuous" { "A resistência segue a intensidade do som, como num motor." } else { "O gatilho firma a cada som forte, como um tiro." }.into()),
            self.segmented(vec![("impact", "Impacto"), ("continuous", "Contínuo")], &known(&a.mode, &["impact", "continuous"]), move |m| set(AudioChoice::Mode(m))),
        ));
        rows.push(self.setting(
            "Gatilhos",
            None,
            self.segmented(vec![("l2", "L2"), ("r2", "R2"), ("both", "Ambos")], &known(&a.target, &["both", "l2", "r2"]), move |m| set(AudioChoice::Target(m))),
        ));
        rows.push(self.setting("Sensibilidade", Some("Mais alta: reage também a sons mais fracos.".into()), level(sensitivity, |v, _, i| (v, i))));
        rows.push(self.setting("Intensidade", Some("A força do efeito no gatilho.".into()), level(intensity, |v, s, _| (s, v))));
        if a.mode != "continuous" {
            rows.push(self.setting(
                "Análise de frequência",
                Some("Sons graves seguram o gatilho por mais tempo; agudos dão um toque seco.".into()),
                self.switch(a.bands, move |v| set(AudioChoice::Bands(v))),
            ));
        }
        rows
    }
}
