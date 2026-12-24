//! Eventos: what the bridge receives and what the app did.

use iced::widget::{column, container, row, text, Column};
use iced::{Element, Length};

use super::{App, Message};

impl App {
    pub(super) fn eventos(&self) -> Element<'_, Message> {
        let t = self.t;
        let tiles = row![
            self.tile("radio", "Pacotes por segundo", self.udp.rate, "da ponte DSX"),
            self.tile("circle-check", "Comandos aplicados", self.udp.applied, format!("de {} recebidos", self.udp.packets)),
            self.tile(
                "gamepad-2",
                "Gatilhos (DSX)",
                format!("{} / {}", self.udp.left.clone().unwrap_or_else(|| "—".into()), self.udp.right.clone().unwrap_or_else(|| "—".into())),
                "L2 / R2",
            ),
        ]
        .spacing(14);
        let lines: Element<'_, Message> = if self.events.is_empty() {
            text("Aguardando eventos…").size(13).color(t.muted).into()
        } else {
            self.events
                .iter()
                .rev()
                .take(300)
                .fold(Column::new().spacing(3), |c, e| c.push(text(e.line.clone()).size(12).font(iced::Font::MONOSPACE)))
                .into()
        };
        let history = self.section(
            "Histórico",
            Some("Os eventos mais recentes primeiro."),
            container(lines).padding(14).width(Length::Fill).style(t.tile()),
        );
        column![tiles, history].spacing(14).into()
    }
}
