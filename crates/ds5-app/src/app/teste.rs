//! Teste: buttons, sticks, touchpad and sensors, live.

use iced::widget::{column, container, text};
use iced::{Element, Length};

use crate::controller_view;
use super::{App, Message};

/// "x 1   y 2   z 3"
fn axes(values: [String; 3]) -> String {
    let [x, y, z] = values;
    format!("x {x}   y {y}   z {z}")
}

impl App {
    pub(super) fn teste(&self) -> Element<'_, Message> {
        let t = self.t;
        let drawing = container(controller_view::view(&self.assets.join("controller"), self.input.as_ref(), t.accent))
            .height(400)
            .width(Length::Fill)
            .padding(10)
            .style(t.tile());
        let status: Element<'_, Message> = match &self.input {
            None if self.snapshot.blocked.is_some() => self.pill("Bloqueado", t.warning),
            None => self.pill("Aguardando o controle…", t.muted),
            Some(i) => {
                let pressed: Vec<&str> = i.pressed().iter().map(|b| b.name()).collect();
                if pressed.is_empty() {
                    self.pill("Conectado · pressione um botão", t.success)
                } else {
                    self.pill(pressed.join(" · "), t.accent)
                }
            }
        };
        let readouts: Element<'_, Message> = match &self.input {
            None => text("As leituras aparecem quando o controle estiver mandando dados.").size(13).color(t.muted).into(),
            Some(i) => self.rows(vec![
                column![self.bar("L2", i.left_trigger), self.bar("R2", i.right_trigger)].spacing(10).padding([10, 0]).into(),
                self.info("Analógico esquerdo", format!("x {:+.2}   y {:+.2}", i.left_stick.0, i.left_stick.1)),
                self.info("Analógico direito", format!("x {:+.2}   y {:+.2}", i.right_stick.0, i.right_stick.1)),
                self.info("Giroscópio", axes(i.gyro.map(|v| v.to_string()))),
                self.info("Acelerômetro", axes(i.accel_g().map(|v| format!("{v:+.2} g")))),
                self.info(
                    "Touchpad",
                    match i.touches.as_slice() {
                        [] => "sem toque".to_string(),
                        touches => touches.iter().map(|(x, y)| format!("x {x}  y {y}")).collect::<Vec<_>>().join("   ·   "),
                    },
                ),
                self.info("Bateria", i.battery.map(|b| format!("{b}%")).unwrap_or_else(|| "—".into())),
            ]),
        };
        column![]
            .push_maybe(self.blocked_notice())
            .push(self.section("Controle ao vivo", None, column![status, drawing].spacing(12)))
            .push(self.section("Leituras", None, readouts))
            .spacing(14)
            .into()
    }
}
