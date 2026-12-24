//! Áudio: the sound that becomes vibration, and where it goes.

use std::time::Instant;

use ds5::Link;
use ds5_service::{pipewire, Settings};
use ds5_service::audio_setup::Level;
use iced::widget::{column, container, row, text};
use iced::{Alignment, Element, Length, Task};

use super::{App, Choice, Message, blocking};
use super::widgets::ButtonKind;

/// One choice of the audio analysis settings.
#[derive(Debug, Clone)]
pub enum AudioChoice {
    Analysis(bool),
    Triggers(bool),
    Target(&'static str),
    Mode(&'static str),
    Levels(u8, u8),
    Bands(bool),
    AutoGain(bool),
}

impl AudioChoice {
    pub(super) fn apply(self, s: &mut Settings) {
        match self {
            AudioChoice::Analysis(on) => s.set_analysis(on),
            AudioChoice::Triggers(on) => s.audio_triggers_enabled = on,
            AudioChoice::Target(t) => s.audio_triggers_target = t.into(),
            AudioChoice::Mode(m) => s.audio_triggers_mode = m.into(),
            AudioChoice::Levels(sensitivity, intensity) => {
                s.audio_triggers_sensitivity = sensitivity;
                s.audio_triggers_intensity = intensity;
            }
            AudioChoice::Bands(on) => s.audio_bands_enabled = on,
            AudioChoice::AutoGain(on) => s.auto_haptic_gain_enabled = on,
        }
    }

    pub(super) fn done(&self) -> &'static str {
        match self {
            AudioChoice::Analysis(true) => "Análise do áudio ligada.",
            AudioChoice::Analysis(false) => "Análise do áudio desligada.",
            AudioChoice::Triggers(true) => "Gatilhos por áudio ligados.",
            AudioChoice::Triggers(false) => "Gatilhos por áudio desligados.",
            AudioChoice::AutoGain(true) => "Ganho automático ligado.",
            AudioChoice::AutoGain(false) => "Ganho automático desligado.",
            _ => "Gatilhos por áudio atualizados.",
        }
    }
}

impl App {
    pub(super) fn check_setup(&mut self) -> Task<Message> {
        self.last_setup = Some(Instant::now());
        let s = self.service.clone();
        blocking(move || s.audio_setup(), |r| Message::SetupLoaded(Box::new(r)))
    }

    pub(super) fn repair_button(&self) -> Element<'_, Message> {
        self.btn("Configurar automaticamente", Some("settings-2"), ButtonKind::Primary, (!self.busy).then_some(Message::RepairAudio))
    }

    pub(super) fn setup_pill(&self, level: Level) -> Element<'_, Message> {
        let t = self.t;
        match level {
            Level::Ok => self.pill("certo", t.success),
            Level::Waiting => self.pill("aguardando", t.muted),
            Level::Attention => self.pill("atenção", t.warning),
            Level::Problem => self.pill("a resolver", t.danger),
        }
    }

    /// What PipeWire needs to carry sound to the controller, item by item.
    fn setup_section(&self) -> Element<'_, Message> {
        let title = "Configuração do PipeWire";
        let Some(report) = &self.setup else {
            return self.section(title, None, text("Verificando…").size(14).color(self.t.muted));
        };
        if report.level() == Level::Ok {
            return self.section(title, None, row![text(report.summary()).size(14).width(Length::Fill), self.setup_pill(Level::Ok)].align_y(Alignment::Center));
        }
        let items = report.checks.iter().map(|c| self.setting(c.item.label(), Some(c.detail.clone()), self.setup_pill(c.level))).collect();
        let mut body = column![self.rows(items)].spacing(12);
        if let Some(command) = &report.install {
            body = body.push(
                row![
                    container(text(command.clone()).size(13)).padding([10, 14]).width(Length::Fill).style(self.t.banner(self.t.accent)),
                    self.btn("Copiar", Some("copy"), ButtonKind::Secondary, Some(Message::CopyText(command.clone()))),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            );
        }
        if report.can_repair() {
            body = body.push(
                row![
                    self.repair_button(),
                    text("Só muda arquivos da sua pasta pessoal, sem senha. O som do PC pode parar por um instante.").size(12).color(self.t.muted).width(Length::Fill),
                ]
                .spacing(12)
                .align_y(Alignment::Center),
            );
        }
        self.section(title, Some(report.summary()), body)
    }

    fn auto_gain(&self) -> Element<'_, Message> {
        let t = self.t;
        let s = &self.snapshot.settings;
        let speaker = s.audio_role == "speaker";
        let mut body = column![self.setting(
            "Ligado",
            Some("Ouve 45 s de cada jogo e ajusta uma vez a força da vibração. Ao desligar ou fechar, o dongle volta aos seus valores.".into()),
            self.switch_if(speaker, speaker && s.auto_haptic_gain_enabled, |v| Message::AudioSet(AudioChoice::AutoGain(v))),
        )]
        .spacing(10);
        if !speaker {
            body = body.push(self.notice(
                "Só funciona com os canais em Alto-falante · AUX0/1. No par AUX2/3 o firmware do dongle não passa a vibração por esse ganho, então mudá-lo não teria efeito.",
                t.muted,
            ));
        } else if let Some(g) = self.analysis.as_ref().and_then(|a| a.gain.as_ref()) {
            let now = match (&g.applied, g.user) {
                (Some(a), Some(u)) => format!("Ganho {:.0}% para este jogo (o seu é {:.0}%) · limite de {:.0} Hz", a.gain, u.gain, a.cutoff),
                (None, Some(u)) if g.decided => format!("O seu ganho, {:.0}%, já serve para este jogo.", u.gain),
                (_, Some(u)) => format!("Aprendendo o volume do jogo: {:.0}% · ganho atual {:.0}%", g.learning * 100.0, u.gain),
                _ => "Lendo o dongle…".into(),
            };
            body = body.push(text(now).size(13).color(t.muted));
            if let Some(e) = &g.error {
                body = body.push(self.notice(e, t.warning));
            }
        }
        self.section("Ganho automático da vibração", Some("Para um jogo baixo vibrar como um jogo alto."), body)
    }

    pub(super) fn audio_page(&self) -> Element<'_, Message> {
        let t = self.t;
        let Some(a) = &self.audio else {
            return self.section("Áudio", None, text("Lendo o PipeWire…").size(14).color(t.muted));
        };
        let sinks: Vec<Choice> =
            a.sinks.iter().map(|s| Choice { id: s.id.to_string(), label: s.description.clone() }).collect();
        let current = a.current.as_ref().and_then(|c| sinks.iter().find(|s| s.id == c.id.to_string()).cloned());
        let roles = [
            Choice { id: "speaker".into(), label: "AUX0/AUX1 · alto-falante".into() },
            Choice { id: "haptics".into(), label: "AUX2/AUX3 · vibração".into() },
        ];
        let role = roles.iter().find(|r| r.id == a.role.as_str()).cloned();
        let busy = self.busy;
        let device: Element<'_, Message> = if sinks.is_empty() {
            self.pill("nenhuma saída do controle", t.danger)
        } else {
            self.dropdown(sinks, current, "Escolha o dispositivo", 380, Message::PickSink)
        };
        let output = self.section(
            "Saída do controle",
            Some("O dispositivo e o par de canais que recebem o áudio que vira vibração."),
            self.rows(vec![
                self.setting("Dispositivo", None, device),
                self.setting("Canais", Some("Com a vibração pelo som do dongle em \"Mista\", os dois pares vibram.".into()), self.segmented(roles.iter().map(|c| (c.clone(), if c.id == "speaker" { "Alto-falante · AUX0/1" } else { "Vibração · AUX2/3" })).collect(), &role.unwrap_or(Choice { id: String::new(), label: String::new() }), Message::PickRole)),
            ]),
        );
        let isolate = self.section(
            "Isolar um app",
            Some("Só o som do app escolhido vira vibração, em vez de todo o som do PC."),
            column![
                match self.service.isolated_app() {
                    Some(app) => self.pill(format!("Isolado agora: {app}"), t.accent),
                    None => self.pill("Agora: todo o som do PC vibra", t.muted),
                },
                self.dropdown(a.apps.clone(), self.app_choice.clone(), "Escolha um app que esteja tocando", Length::Fill, Message::PickApp),
                row![
                    self.btn("Isolar este app", Some("audio-lines"), ButtonKind::Primary, (!busy && self.app_choice.is_some()).then_some(Message::Isolate)),
                    self.btn("Voltar a todo o som do PC", None, ButtonKind::Secondary, (!busy).then_some(Message::RestoreAudio)),
                ]
                .spacing(8),
            ]
            .spacing(12),
        );
        let tone = self.section(
            "Teste de vibração",
            Some("Um tom grave de 1,2 s direto no par de canais escolhido."),
            row![
                self.btn("Esquerdo", None, ButtonKind::Secondary, (!busy).then_some(Message::Tone(Some(pipewire::Channel::Left)))),
                self.btn("Direito", None, ButtonKind::Secondary, (!busy).then_some(Message::Tone(Some(pipewire::Channel::Right)))),
                self.btn("Ambos", None, ButtonKind::Secondary, (!busy).then_some(Message::Tone(None))),
            ]
            .spacing(8),
        );
        let bluetooth = (self.snapshot.link == Some(Link::Bluetooth)).then(|| {
            self.notice(
                "O controle está no Bluetooth do PC, que não leva som até ele. A vibração pelo som precisa do cabo ou do DS5Dongle.",
                t.warning,
            )
        });
        column![].push_maybe(bluetooth).push(self.setup_section()).push(output).push(isolate).push(tone).push(self.auto_gain()).spacing(14).into()
    }
}
