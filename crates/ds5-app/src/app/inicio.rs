//! Início: the controller at a glance and the settings changed most often.

use ds5::Link;
use ds5_service::steam;
use ds5_service::audio_setup::Level;
use ds5_service::virtual_mode::Mode;
use iced::widget::{canvas, column, container, image, row, stack, text, Space};
use iced::{Alignment, Color, Element, Length, Theme};

use crate::style;
use crate::system::MODES;
use super::{App, Message, Page, low_battery};
use super::audio::AudioChoice;
use super::controle::Tab;
use super::widgets::ButtonKind;

impl App {
    /// On the dashboard, only what stops the vibration of a controller that
    /// is here and could be vibrating.
    fn setup_notice(&self) -> Option<Element<'_, Message>> {
        let s = &self.snapshot;
        let carries_sound = matches!(s.link, Some(Link::Cable | Link::Dongle)) || s.dongle_idle;
        let report = self.setup.as_ref().filter(|r| carries_sound && r.level() == Level::Problem)?;
        let body = row![
            column![text(report.summary()).size(14).font(style::SEMIBOLD), text("Sem isso, a vibração pelo som não funciona.").size(13)].spacing(4).width(Length::Fill),
            self.btn("Ver", None, ButtonKind::Ghost, Some(Message::Go(Page::Audio))),
        ]
        .push_maybe(report.can_repair().then(|| self.repair_button()))
        .spacing(12)
        .align_y(Alignment::Center);
        Some(container(body).padding(14).width(Length::Fill).style(self.t.banner(self.t.warning)).into())
    }

    /// A game is driving the controller through the bridge, not just able to.
    pub(super) fn dsx_in_use(&self) -> bool {
        self.udp.rate > 0 || self.udp.left.is_some() || self.udp.right.is_some()
    }

    /// The battery of the other icons' set, with its level inside. Made of
    /// boxes: this page is redrawn all the time, and a drawing costs more.
    fn battery_picture<'a>(&self, level: Option<f32>, fill: Color) -> Element<'a, Message> {
        const INSIDE: f32 = 9.0;
        let line = self.t.accent;
        let block = |width: f32, height: f32, radius: f32, color: Color| {
            container(Space::new(width, height)).style(move |_: &Theme| container::Style { background: Some(color.into()), border: iced::border::rounded(radius), ..Default::default() })
        };
        let level = level.unwrap_or(0.0);
        let charge = self.motion.filled(level).map(|(to, solid)| block(INSIDE * (to - level), 5.0, 0.0, Color { a: 0.6 * solid, ..fill }));
        let inside = row![block(INSIDE * level, 5.0, 0.0, fill)].push_maybe(charge);
        let shell = container(inside).width(INSIDE + 5.0).height(10.0).padding(2.5).style(move |_: &Theme| container::Style { border: iced::Border { color: line, width: 1.5, radius: 2.5.into() }, ..Default::default() });
        container(row![shell, block(1.5, 4.0, 0.75, line)].spacing(1.5).align_y(Alignment::Center)).width(18).height(18).center_y(18).into()
    }

    /// The controller: dim while it is away. When it comes it shakes, and
    /// sends out the waves of the opening.
    fn pad_picture(&self) -> Element<'_, Message> {
        // Room around the picture for the waves and the shaking.
        const ROOM: (f32, f32) = (278.0, 152.0);
        const SIZE: (f32, f32) = (230.0, 128.0);
        let aside = 3.0 * self.motion.pad_shake();
        let picture = image(image::Handle::from_path(self.assets.join("gamepad-pack/dualsense-midnight-460.png"))).width(SIZE.0).height(SIZE.1).opacity(0.38 + 0.62 * self.motion.pad_there());
        let around = iced::Padding { left: (ROOM.0 - SIZE.0) / 2.0 + aside, top: (ROOM.1 - SIZE.1) / 2.0, ..iced::Padding::ZERO };
        let waves = self.motion.waves(self.t.accent).map(|w| canvas(w).width(ROOM.0).height(ROOM.1));
        // The waves come out from behind it.
        stack![Space::new(ROOM.0, ROOM.1)].push_maybe(waves).push(container(picture).padding(around).width(ROOM.0).height(ROOM.1)).into()
    }

    pub(super) fn dashboard(&self) -> Element<'_, Message> {
        let t = self.t;
        let s = &self.snapshot;
        let mode = s.virtual_mode;
        let mode_text = if mode == Mode::None { "Nativo".to_string() } else { mode.label().to_string() };
        let mut chips = row![].spacing(8);
        chips = chips.push(if s.connected {
            self.pill("Conectado", t.success)
        } else if s.blocked.is_some() {
            self.pill("Bloqueado", t.warning)
        } else {
            self.pill("Desconectado", t.muted)
        });
        if let Some(link) = s.link {
            chips = chips.push(self.link_pill(link, t.accent));
        } else if s.dongle_idle {
            chips = chips.push(self.link_pill(Link::Dongle, t.muted));
        }
        if self.udp.running {
            chips = chips.push(if self.dsx_in_use() { self.pill("DSX em uso", t.accent) } else { self.pill("DSX pronto", t.muted) });
        }
        let hero = container(
            row![
                // Made twice the size it is shown. The 1467 px original was
                // shrunk six times at once by the renderer and came out jagged.
                self.pad_picture(),
                column![
                    text("SEU CONTROLE").size(12).color(t.muted).font(style::SEMIBOLD),
                    text("DualSense").size(32).font(style::SEMIBOLD),
                    text(if let Some(link) = s.link {
                        match link {
                            Link::Cable => "Pronto para jogar, ligado pelo cabo USB.",
                            Link::Dongle => "Pronto para jogar, sem fio pelo DS5Dongle.",
                            Link::Bluetooth => "Pronto para jogar, sem fio pelo Bluetooth do PC.",
                        }
                    } else if s.connected {
                        "Pronto para jogar."
                    } else if s.blocked.is_some() {
                        "O app não tem acesso a ele."
                    } else if s.dongle_idle {
                        "O dongle está pronto. Ligue o controle no botão PS."
                    } else {
                        "Ligue o controle ou conecte o dongle."
                    })
                    .size(14)
                    .color(t.muted),
                    chips,
                    text(format!("Perfil: {}", s.active_profile.clone().unwrap_or_else(|| "padrão".into()))).size(13).color(t.muted),
                ]
                .spacing(10)
                .width(Length::Fill),
            ]
            .spacing(4)
            .align_y(Alignment::Center),
        )
        // The picture brings its own room on the left.
        .padding(iced::Padding { left: 0.0, ..24.0.into() })
        .width(Length::Fill)
        .style(t.card());
        let low = low_battery(s);
        let battery = match s.battery {
            Some(b) => format!("{b}%"),
            None => "—".into(),
        };
        let battery_sub = match (s.battery, s.charging) {
            (Some(100..), true) => "carregada",
            (Some(_), true) => "carregando",
            (Some(_), false) if low => "baixa: conecte o cabo",
            (Some(_), false) => "na bateria",
            _ => "aguardando o controle",
        };
        let virtual_sub = match (mode, s.virtual_running) {
            (Mode::None, _) => "DualSense como ele é",
            (_, true) => "controle virtual ativo",
            _ => "aguardando o controle",
        };
        let picture = self.battery_picture(s.battery.map(|b| b as f32 / 100.0), if low { t.warning } else { t.accent });
        let tiles = row![
            self.tile_in(if low { t.warning } else { t.text }, picture, "Bateria", battery, battery_sub),
            self.tile("gamepad-2", "Modo", mode_text, virtual_sub),
            self.tile(
                "radio",
                "Ponte DSX",
                match (self.udp.running, self.dsx_in_use()) {
                    (false, _) => "Desligada",
                    (_, true) => "Em uso",
                    _ => "Pronta",
                },
                format!("{}:{}", self.udp.host, self.udp.port)
            ),
        ]
        .spacing(14);
        let (l2, r2) = self.input.as_ref().map(|i| (i.left_trigger, i.right_trigger)).unwrap_or((0, 0));
        let triggers = self.section(
            "Atividade dos gatilhos",
            Some("Ao vivo, enquanto esta página está aberta."),
            column![self.bar("L2", l2), self.bar("R2", r2), text(format!("{} comandos DSX aplicados", self.udp.applied)).size(12).color(t.muted)].spacing(10),
        );
        let game: Element<'_, Message> = match &self.active_game {
            Some((appid, name)) => {
                let cover = steam::cover_path(appid, &steam::default_roots());
                // The list of games is only read by the Perfis page.
                let saved = self.service.profile(name).is_some();
                let mut r = row![].spacing(18).align_y(Alignment::Center);
                if let Some(path) = cover {
                    r = r.push(image(image::Handle::from_path(path)).width(88));
                }
                r.push(
                    column![
                        self.pill("Em execução", t.success),
                        text(name.clone()).size(20).font(style::SEMIBOLD),
                        text(if saved { "Perfil salvo para este jogo" } else { "Sem perfil salvo" }).size(13).color(t.muted),
                    ]
                    .spacing(6),
                )
                .into()
            }
            None => row![style::icon("gamepad-2", 20.0, t.muted), text("Nenhum jogo da Steam em execução").size(14).color(t.muted)]
                .spacing(10)
                .align_y(Alignment::Center)
                .into(),
        };
        column![].push_maybe(self.blocked_notice()).push_maybe(self.lost_notice()).push_maybe(self.setup_notice()).push(hero).push(tiles).push(self.quick_settings()).push(row![triggers, self.section("Jogo ativo", None, game)].spacing(14)).spacing(14).into()
    }

    /// The settings changed most often, without leaving the dashboard.
    fn quick_settings(&self) -> Element<'_, Message> {
        let s = &self.snapshot;
        let mode = match (s.virtual_mode, &s.virtual_error) {
            (Mode::None, _) => "Os jogos veem o DualSense.".to_string(),
            (_, Some(e)) => e.clone(),
            _ if s.hide.armed => "Os jogos veem só o controle virtual.".into(),
            _ if s.virtual_running => "Os jogos veem o controle virtual e também o DualSense.".into(),
            _ => "Aguardando o controle.".into(),
        };
        let audio = &s.settings.audio_triggers_enabled;
        self.section(
            "Ajustes rápidos",
            None,
            self.rows(vec![
                self.setting("Modo do controle", Some(mode), self.segmented(MODES.to_vec(), &s.virtual_mode, Message::VirtualMode)),
                self.setting(
                    "Gatilhos por áudio",
                    Some("L2 e R2 reagem ao som do jogo.".into()),
                    row![self.btn("Ajustar", None, ButtonKind::Ghost, Some(Message::GoTab(Tab::Gatilhos))), self.switch_if(true, *audio, |v| Message::AudioSet(AudioChoice::Triggers(v)))]
                        .spacing(12)
                        .align_y(Alignment::Center),
                ),
            ]),
        )
    }
}
