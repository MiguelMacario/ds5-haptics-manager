//! Configurações: bridge, looks, covers, notifications and version.

use iced::widget::{column, row, text_input};
use iced::{Alignment, Element};

use super::{App, Message};
use super::capas::CoversMessage;
use super::widgets::ButtonKind;

/// One switch of the notifications.
#[derive(Debug, Clone, Copy)]
pub enum Notice {
    Connect,
    Disconnect,
    Battery,
    Charge,
    Sound,
}

impl App {
    pub(super) fn configuracoes(&self) -> Element<'_, Message> {
        let t = self.t;
        let s = &self.snapshot.settings;
        let udp = self.section(
            "Ponte DSX (UDP)",
            Some("Jogos com suporte a DSX e o ds5-profile falam com o app por esta porta."),
            self.rows(vec![
                self.setting("Receber comandos de jogos", Some(format!("{} pacotes recebidos", self.udp.packets)), self.switch(self.udp.running, Message::Udp)),
                self.setting(
                    "Porta",
                    Some(format!("Ouvindo em {}:{}", self.udp.host, self.udp.port)),
                    row![
                        text_input("6969", &self.port_text).on_input(Message::PortInput).width(110).size(14).padding([9, 12]).style(t.input()),
                        self.btn("Salvar", None, ButtonKind::Secondary, (!self.busy).then_some(Message::SavePort)),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                ),
            ]),
        );
        let notify = self.section(
            "Notificações",
            None,
            self.rows(vec![
                self.setting("Ao conectar o controle", None, self.switch(s.notify_connect, |v| Message::Notify(Notice::Connect, v))),
                self.setting("Ao desconectar", None, self.switch(s.notify_disconnect, |v| Message::Notify(Notice::Disconnect, v))),
                self.setting("Mostrar a bateria ao conectar", None, self.switch(s.notify_battery_on_connect, |v| Message::Notify(Notice::Battery, v))),
                self.setting("Bateria baixa e carregada", Some("Avisa abaixo de 30%, de novo aos 15% e quando a carga termina.".into()), self.switch(s.notify_battery, |v| Message::Notify(Notice::Charge, v))),
                self.setting("Sons", Some("Um para cada aviso: conectado, desconectado, bateria baixa e carregada.".into()), self.switch(s.notify_sound, |v| Message::Notify(Notice::Sound, v))),
            ]),
        );
        let about = self.section(
            "Sobre",
            None,
            self.rows(vec![
                self.info("Versão", env!("CARGO_PKG_VERSION")),
                self.info("Janela", "Fechar esconde na bandeja; Sair no ícone da bandeja encerra."),
            ]),
        );
        let look = self.section(
            "Aparência",
            None,
            self.rows(vec![
                self.setting(
                    "Fundo translúcido com desfoque",
                    Some(if s.window_blur && !self.glass {
                        "O seu ambiente não oferece o desfoque, então o fundo fica sólido.".into()
                    } else {
                        "O que está atrás da janela aparece desfocado.".into()
                    }),
                    self.switch(s.window_blur, Message::WindowBlur),
                ),
                self.setting("Animação ao abrir", Some("Dura menos de 2 segundos; um clique pula.".into()), self.switch(s.opening, Message::Opening)),
            ]),
        );
        let key: Element<'_, Message> = if self.covers.key.is_some() {
            self.setting("Chave do SteamGridDB", Some("Salva só neste computador.".into()), self.btn("Apagar chave", Some("trash-2"), ButtonKind::Secondary, Some(Message::Covers(CoversMessage::ForgetKey))))
        } else {
            let ready = !self.covers.checking_key && !self.covers.key_text.trim().is_empty();
            let field = text_input("Cole a chave aqui", &self.covers.key_text).secure(true).on_input(|x| Message::Covers(CoversMessage::KeyInput(x))).on_submit(Message::Covers(CoversMessage::SaveKey)).width(220).size(14).padding([9, 12]).style(t.input());
            self.setting(
                "Chave do SteamGridDB",
                Some("Gratuita. Crie a sua no site, na página da sua conta.".into()),
                row![
                    self.btn("Criar chave", None, ButtonKind::Ghost, Some(Message::Covers(CoversMessage::OpenKeyPage))),
                    field,
                    self.btn(if self.covers.checking_key { "Conferindo…" } else { "Salvar" }, None, ButtonKind::Secondary, ready.then_some(Message::Covers(CoversMessage::SaveKey))),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            )
        };
        let pictures = self.section(
            "Capas dos jogos",
            Some("Com a chave, as capas vêm do SteamGridDB, que recebe o código Steam dos jogos na tela. Sem ela, o app usa as que a Steam guarda dos seus jogos."),
            key,
        );
        column![udp, look, pictures, notify, about].spacing(14).into()
    }
}
