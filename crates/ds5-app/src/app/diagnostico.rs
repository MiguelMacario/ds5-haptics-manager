//! Diagnóstico: what each part of the app sees.

use ds5::Link;
use ds5::hidraw::NodeState;
use ds5_service::Service;
use ds5_service::pipewire::Role;
use ds5_service::virtual_mode::Mode;
use iced::widget::{column, container, row, text};
use iced::Element;

use crate::meters::Bar;
use super::{App, Message};
use super::audio::AudioChoice;

#[derive(Debug, Clone)]
pub struct Diagnostics {
    pub nodes: Vec<String>,
    pub uinput: bool,
    pub uhid: bool,
    pub sink: Option<String>,
    pub role: Role,
    /// The first node accepts commands; `None` without a node.
    pub writable: Option<bool>,
}

pub(super) fn diagnostics(service: &Service) -> Diagnostics {
    let found = ds5::DualSense::probe_all();
    let accepts = found.first().map(|(n, _)| ds5::hidraw::HidRaw::open(&n.path, true, true).is_ok());
    let nodes = found
        .into_iter()
        .map(|(n, state)| {
            let state = match state {
                NodeState::Flowing => "mandando dados",
                NodeState::Silent => "em silêncio",
                NodeState::Blocked => "bloqueado",
                NodeState::Absent => "ausente",
            };
            let bus = if n.bus == ds5::Bus::Bluetooth { "Bluetooth" } else { "USB" };
            format!("{} · {bus} · {state}", n.path.display())
        })
        .collect();
    let writable = |p: &str| std::fs::OpenOptions::new().write(true).open(p).is_ok();
    let audio = service.audio_info();
    Diagnostics {
        nodes,
        uinput: writable("/dev/uinput"),
        uhid: writable("/dev/uhid"),
        sink: audio.current.map(|s| s.description),
        role: audio.role,
        writable: accepts,
    }
}

impl App {
    fn analysis_section(&self) -> Element<'_, Message> {
        let t = self.t;
        let on = self.snapshot.settings.audio_dsp_enabled;
        let mut rows = vec![self.setting(
            "Ligada",
            Some("Liga e desliga sozinha com os gatilhos por áudio e o ganho automático. Desligar aqui desliga os dois.".into()),
            self.switch_if(true, on, |v| Message::AudioSet(AudioChoice::Analysis(v))),
        )];
        if let Some(a) = self.analysis.as_ref().filter(|_| on) {
            let e = &a.engine;
            rows.push(self.info("Escutando", e.source.clone().unwrap_or_else(|| "procurando o dispositivo…".into())));
            if e.source.is_some() && !e.from_dongle {
                rows.push(self.notice("Nenhum dongle de áudio encontrado: a análise usa a saída do computador até ele aparecer.", t.muted));
            }
            match &e.reading {
                Some(r) => {
                    rows.push(column![self.meter("Intensidade", Bar::Intensity, r.absolute), self.meter("Destaque", Bar::Level, r.level)].spacing(8).padding([10, 0]).into());
                    let character = match r.tilt {
                        x if x <= -0.25 => "mais grave",
                        x if x >= 0.25 => "mais agudo",
                        _ => "equilibrado",
                    };
                    rows.push(self.info("Sons fortes detectados", r.events));
                    rows.push(self.info("Timbre", format!("{character} ({:+.2})", r.tilt)));
                    rows.push(self.info("Calibração", if r.calibrated { "pronta" } else { "aprendendo o volume" }));
                }
                None => rows.push(self.info("Som", "nada tocando agora")),
            }
            rows.push(self.info("Blocos", format!("{} lidos · {} perdidos · {} reinícios", e.blocks, e.dropped, e.restarts)));
            rows.push(self.info("Custo por bloco", format!("{:.0} µs ({:.1}% do tempo disponível)", e.cost * 1e6, e.load() * 100.0)));
            if let Some(error) = &e.error {
                rows.push(self.notice(error, t.warning));
            }
        }
        self.section("Análise do áudio", Some("O que o app entende do som que vai para o controle."), self.rows(rows))
    }

    pub(super) fn diagnostico(&self) -> Element<'_, Message> {
        let t = self.t;
        let Some(d) = &self.diagnostics else {
            return self.section("Diagnóstico", None, text("Coletando…").size(14).color(t.muted));
        };
        let s = &self.snapshot;
        let mut connection = vec![
            self.yes_no("Controle mandando dados", s.connected),
            self.info(
                "Ligado por",
                match s.link {
                    Some(Link::Cable) => "cabo USB",
                    Some(Link::Dongle) => "DS5Dongle",
                    Some(Link::Bluetooth) => "Bluetooth do PC",
                    None if s.dongle_idle => "nada ainda, com o DS5Dongle à espera",
                    None => "—",
                },
            ),
            self.info("Bateria", match s.battery {
                Some(b) if s.charging => format!("{b}% · carregando"),
                Some(b) => format!("{b}%"),
                None => "—".into(),
            }),
        ];
        if let Some(writable) = d.writable {
            connection.push(self.yes_no("Aceita comandos deste app", writable));
        }
        connection.extend(d.nodes.iter().map(|n| self.info("Nó", n.clone())));
        let row1 = row![
            self.section("Conexão", None, self.rows(connection)),
            self.section(
                "Controle virtual",
                None,
                self.rows(vec![
                    self.info("Modo", s.virtual_mode.label()),
                    self.info(
                        "Estado",
                        match (s.virtual_mode, s.virtual_running, &s.virtual_error) {
                            (Mode::None, ..) => "desligado".to_string(),
                            (_, true, _) => "ativo".into(),
                            (_, _, Some(e)) => e.clone(),
                            _ => "aguardando o controle".into(),
                        },
                    ),
                    self.info(
                        "DualSense escondido",
                        match (s.hide.armed, s.hide.enabled, s.hide.installed) {
                            (true, ..) => "sim",
                            (_, _, false) => "não instalado",
                            (_, true, _) => "não, aguardando o controle virtual",
                            _ => "não",
                        },
                    ),
                    self.yes_no("/dev/uinput gravável (Xbox 360)", d.uinput),
                    self.yes_no("/dev/uhid gravável (DualShock 4)", d.uhid),
                ]),
            ),
        ]
        .spacing(14);
        let row2 = row![
            self.section(
                "Áudio",
                None,
                self.rows(vec![
                    self.setting(
                        "Configuração do PipeWire",
                        self.setup.as_ref().and_then(|r| r.worst()).map(|c| format!("{}: {}", c.item.label(), c.detail)),
                        self.setup.as_ref().map_or_else(|| text("…").size(14).into(), |r| self.setup_pill(r.level())),
                    ),
                    self.info("Dispositivo", d.sink.clone().unwrap_or_else(|| "—".into())),
                    self.info("Canais", if d.role == Role::Haptics { "Vibração · AUX2/3" } else { "Alto-falante · AUX0/1" }),
                ]),
            ),
            self.section(
                "Ponte DSX",
                None,
                self.rows(vec![
                    self.info("Endereço", format!("{}:{}", self.udp.host, self.udp.port)),
                    self.info("Estado", match (self.udp.running, self.dsx_in_use()) { (false, _) => "desligada", (_, true) => "em uso por um jogo", _ => "pronta, nenhum jogo usando" }),
                    self.info("Pacotes", format!("{} recebidos · {} aplicados · {} descartados", self.udp.packets, self.udp.applied, self.udp.dropped)),
                ]),
            ),
        ]
        .spacing(14);
        let mut page = column![].push_maybe(self.blocked_notice()).push(row1).push(self.analysis_section()).push(row2).spacing(14);
        if let Some(e) = &self.udp.error {
            page = page.push(container(text(e.clone()).size(13)).padding([10, 14]).style(t.banner(t.danger)));
        }
        page.into()
    }
}
