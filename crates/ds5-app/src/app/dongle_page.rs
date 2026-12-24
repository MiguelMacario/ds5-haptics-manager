//! Dongle: the settings that live in the dongle itself.

use std::time::{Duration, Instant};

use ds5::{dongle, Link};
use ds5::dongle::{Config, Layout};
use ds5_service::DongleInfo;
use iced::widget::{column, container, row, slider, text};
use iced::{Alignment, Element, Length, Task};

use crate::{dongle_form, style};
use crate::dongle_form::Kind;
use super::{App, Choice, Message, Page, blocking};
use super::widgets::{ButtonKind, value_text};

/// Repeats `f` until it works or `limit` has passed.
pub(super) fn retry<T>(limit: Duration, mut f: impl FnMut() -> Result<T, String>) -> Result<T, String> {
    let deadline = Instant::now() + limit;
    loop {
        match f() {
            Err(_) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(300)),
            result => return result,
        }
    }
}

#[derive(Debug, Clone)]
pub enum DongleMessage {
    Read,
    /// Reads again, asking first if that would lose changes.
    AskRead,
    ConfirmRead(bool),
    Loaded(Result<DongleInfo, String>),
    Edit(&'static str, f64),
    Defaults,
    Discard,
    AskSave,
    ConfirmSave(bool),
    Saved(Result<String, String>),
    Export,
    Import(Choice),
    /// About settings the dongle lost: put them back, or leave it.
    Restore,
    Accept,
    Accepted(Result<String, String>),
}

/// A question that waits for an answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Ask {
    /// Reading again loses the changes.
    Read,
    Save,
}

#[derive(Default)]
pub(super) struct State {
    /// As last read.
    pub(super) info: Option<DongleInfo>,
    /// The form.
    edit: Config,
    error: Option<String>,
    pub(super) ask: Option<Ask>,
    /// Exported files and backups that can be imported.
    files: Vec<Choice>,
}

impl State {
    /// What the form changes and was not written yet, as text.
    fn changes(&self) -> Vec<String> {
        let Some(d) = &self.info else { return Vec::new() };
        dongle_form::groups(d.layout)
            .into_iter()
            .flat_map(|(_, items)| items)
            .filter_map(|item| {
                let (old, new) = (d.config.get(item.key)?, self.edit.get(item.key)?);
                (old != new).then(|| format!("{}: de {} para {}", item.label, dongle_form::display(&item, *old), dongle_form::display(&item, *new)))
            })
            .collect()
    }
}

impl App {
    pub(super) fn update_dongle(&mut self, message: DongleMessage) -> Task<Message> {
        match message {
            DongleMessage::AskRead => {
                if self.dongle.changes().is_empty() {
                    return self.update_dongle(DongleMessage::Read);
                }
                self.dongle.ask = Some(Ask::Read);
                Task::none()
            }
            DongleMessage::ConfirmRead(yes) => {
                self.dongle.ask = None;
                if yes { self.update_dongle(DongleMessage::Read) } else { Task::none() }
            }
            DongleMessage::Read => {
                let s = self.service.clone();
                self.dongle.error = Some("Lendo dongle…".into());
                blocking(move || s.dongle_read(), |x| Message::Dongle(DongleMessage::Loaded(x)))
            }
            DongleMessage::Loaded(result) => {
                match result {
                    Ok(info) => {
                        self.dongle.edit = info.config.clone();
                        self.dongle.info = Some(info);
                        self.dongle.error = None;
                        self.dongle.files = self
                            .service
                            .dongle_files()
                            .into_iter()
                            .map(|p| Choice {
                                label: p.file_name().unwrap_or_default().to_string_lossy().into_owned(),
                                id: p.display().to_string(),
                            })
                            .collect();
                    }
                    Err(e) => {
                        self.dongle.info = None;
                        self.dongle.error = Some(e);
                    }
                }
                Task::none()
            }
            DongleMessage::Edit(key, value) => {
                self.dongle.edit.insert(key.to_string(), value);
                self.dongle.ask = None;
                Task::none()
            }
            DongleMessage::Defaults => {
                if let Some(d) = &self.dongle.info {
                    self.dongle.edit = d.layout.defaults();
                    self.toast_result(Ok("Padrões preenchidos. Nada foi gravado ainda.".into()));
                }
                Task::none()
            }
            DongleMessage::Discard => {
                if let Some(d) = &self.dongle.info {
                    self.dongle.edit = d.config.clone();
                }
                self.dongle.ask = None;
                Task::none()
            }
            DongleMessage::AskSave => {
                self.dongle.ask = Some(Ask::Save);
                Task::none()
            }
            DongleMessage::ConfirmSave(yes) => {
                self.dongle.ask = None;
                if !yes {
                    return Task::none();
                }
                let (s, config) = (self.service.clone(), self.dongle.edit.clone());
                self.begin("Gravando no dongle…");
                blocking(
                    move || {
                        s.dongle_save(&config).map(|reconnected| {
                            if reconnected { "Gravado. O dongle reconectou no USB." } else { "Gravado no dongle." }.to_string()
                        })
                    },
                    |x| Message::Dongle(DongleMessage::Saved(x)),
                )
            }
            DongleMessage::Saved(result) => {
                let saved = result.is_ok();
                let done = self.update(Message::Done(result));
                if !saved {
                    // Reading now would throw away what the user typed.
                    return done;
                }
                let s = self.service.clone();
                // After a USB reconnection the dongle takes a moment.
                Task::batch([done, blocking(move || retry(Duration::from_secs(10), || s.dongle_read()), |x| Message::Dongle(DongleMessage::Loaded(x)))])
            }
            DongleMessage::Restore | DongleMessage::Accept if self.busy => Task::none(),
            DongleMessage::Restore => {
                let s = self.service.clone();
                self.begin("Restaurando os ajustes do dongle…");
                blocking(move || s.restore_dongle().map(|_| "Ajustes do dongle restaurados.".to_string()), |x| Message::Dongle(DongleMessage::Saved(x)))
            }
            DongleMessage::Accept => {
                let s = self.service.clone();
                self.begin("Guardando…");
                blocking(move || s.accept_dongle().map(|()| "O dongle fica como está.".to_string()), |x| Message::Dongle(DongleMessage::Accepted(x)))
            }
            DongleMessage::Accepted(result) => self.update(Message::Done(result)),
            DongleMessage::Export => {
                let Some(info) = &self.dongle.info else { return Task::none() };
                let r = self.service.dongle_export(info, &self.dongle.edit).map(|p| format!("Exportado para {}", p.display()));
                self.toast_result(r);
                Task::none()
            }
            DongleMessage::Import(choice) => {
                let Some(info) = &self.dongle.info else { return Task::none() };
                match self.service.dongle_import(std::path::Path::new(&choice.id), info.layout, &self.dongle.edit) {
                    Ok((config, note)) => {
                        self.dongle.edit = config;
                        self.dongle.ask = None;
                        let mut message = format!("Valores de {} carregados. Revise e clique em Aplicar e salvar.", choice.label);
                        if let Some(n) = note {
                            message.push(' ');
                            message.push_str(&n);
                        }
                        self.toast_result(Ok(message));
                    }
                    Err(e) => self.toast_result(Err(e)),
                }
                Task::none()
            }
        }
    }

    /// A new firmware makes the dongle forget; the app does not.
    pub(super) fn lost_notice(&self) -> Option<Element<'_, Message>> {
        let when = self.snapshot.dongle_lost.as_ref()?;
        let words = column![
            text("Os ajustes do dongle voltaram ao padrão").size(14).font(style::SEMIBOLD),
            text(format!("Isso acontece ao gravar um firmware. O app guardou uma cópia dos seus em {when}.")).size(13),
        ]
        .spacing(4);
        let ask = |message| (!self.busy).then_some(Message::Dongle(message));
        let buttons = row![
            self.btn("Restaurar", Some("refresh-cw"), ButtonKind::Primary, ask(DongleMessage::Restore)),
            self.btn("Deixar como está", None, ButtonKind::Ghost, ask(DongleMessage::Accept)),
        ]
        .spacing(8);
        Some(container(column![words, buttons].spacing(12)).padding(14).width(Length::Fill).style(self.t.banner(self.t.warning)).into())
    }

    /// The form is long: saving stays in reach wherever it is scrolled.
    pub(super) fn pending_dongle(&self) -> Option<Element<'_, Message>> {
        let t = self.t;
        let changes = self.dongle.changes();
        let d = self.dongle.info.as_ref().filter(|_| self.page == Page::Dongle && !changes.is_empty())?;
        let count = if changes.len() == 1 { "1 alteração não gravada".to_string() } else { format!("{} alterações não gravadas", changes.len()) };
        let body = if self.dongle.ask == Some(Ask::Read) {
            column![
                text(format!("Reler o dongle descarta {}.", if changes.len() == 1 { "a alteração não gravada".to_string() } else { format!("as {} alterações não gravadas", changes.len()) }))
                    .size(14),
                row![
                    self.btn("Reler e descartar", Some("refresh-cw"), ButtonKind::Danger, (!self.busy).then_some(Message::Dongle(DongleMessage::ConfirmRead(true)))),
                    self.btn("Continuar editando", None, ButtonKind::Ghost, Some(Message::Dongle(DongleMessage::ConfirmRead(false)))),
                ]
                .spacing(8),
            ]
            .spacing(10)
        } else if self.dongle.ask == Some(Ask::Save) {
            const SHOWN: usize = 6;
            let mut list = column![text("Gravar no dongle?").size(15).font(style::SEMIBOLD)].spacing(4);
            for change in changes.iter().take(SHOWN) {
                list = list.push(text(change.clone()).size(13));
            }
            if changes.len() > SHOWN {
                list = list.push(text(format!("e mais {}", changes.len() - SHOWN)).size(13).color(t.muted));
            }
            if dongle::needs_reconnect(&d.config, &self.dongle.edit) {
                list = list.push(text("O dongle vai reconectar no USB.").size(13).color(t.warning));
            }
            column![
                list,
                row![
                    self.btn("Gravar", Some("save"), ButtonKind::Primary, (!self.busy).then_some(Message::Dongle(DongleMessage::ConfirmSave(true)))),
                    self.btn("Cancelar", None, ButtonKind::Ghost, Some(Message::Dongle(DongleMessage::ConfirmSave(false)))),
                ]
                .spacing(8),
            ]
            .spacing(10)
        } else {
            column![row![
                text(count).size(14).width(Length::Fill),
                self.btn("Descartar", None, ButtonKind::Ghost, (!self.busy).then_some(Message::Dongle(DongleMessage::Discard))),
                self.btn("Aplicar e salvar", Some("save"), ButtonKind::Primary, (!self.busy).then_some(Message::Dongle(DongleMessage::AskSave))),
            ]
            .spacing(8)
            .align_y(Alignment::Center)]
        };
        Some(container(body).max_width(640).padding([10, 14]).style(t.toast(t.accent, 1.0)).into())
    }

    pub(super) fn dongle_page(&self) -> Element<'_, Message> {
        let t = self.t;
        let Some(d) = &self.dongle.info else {
            return self.section(
                "Nenhum dongle respondendo",
                Some(match self.snapshot.link {
                    Some(Link::Cable) => "O controle está no cabo. Esta página é só para quem usa o DS5Dongle.",
                    Some(Link::Bluetooth) => "O controle está no Bluetooth do PC. Esta página é só para quem usa o DS5Dongle.",
                    _ => "Conecte o DS5Dongle em uma porta USB e clique em Ler de novo.",
                }),
                // With the pad elsewhere the reason is already said above.
                column![].push_maybe(
                    self.dongle.error.clone().filter(|_| !matches!(self.snapshot.link, Some(Link::Cable | Link::Bluetooth))).map(|e| text(e).size(13).color(t.muted)),
                ).push(
                    self.btn("Ler de novo", Some("refresh-cw"), ButtonKind::Secondary, Some(Message::Dongle(DongleMessage::Read))),
                )
                .spacing(12),
            );
        };
        let mut top = column![
            row![
                self.pill(format!("firmware {}", d.firmware.clone().unwrap_or_else(|| "?".into())), t.accent),
                self.pill(format!("formato de {} bytes", d.layout.size()), t.muted),
            ]
            .spacing(8),
            row![
                self.btn("Exportar para arquivo", None, ButtonKind::Secondary, Some(Message::Dongle(DongleMessage::Export))),
                self.btn("Preencher com padrões", None, ButtonKind::Ghost, Some(Message::Dongle(DongleMessage::Defaults))),
            ]
            .spacing(8),
            self.dropdown(self.dongle.files.clone(), None::<Choice>, "Importar de arquivo ou backup…", Length::Fill, |x| Message::Dongle(DongleMessage::Import(x))),
        ]
        .spacing(12);
        for c in dongle::conflicts(&self.dongle.edit) {
            top = top.push(
                container(column![text(c.title).size(14).font(style::SEMIBOLD), text(c.text).size(13)].spacing(4)).padding(14).style(t.banner(t.warning)),
            );
        }
        let mut page = column![].push_maybe(self.lost_notice()).push(self.section("DS5Dongle", Some("Nada é gravado até você clicar em Aplicar e salvar."), top)).spacing(14);
        for (title, items) in dongle_form::groups(d.layout) {
            let rows = items.into_iter().map(|item| self.dongle_control(item, d.layout)).collect();
            page = page.push(self.section(title, None, self.rows(rows)));
        }
        page.into()
    }

    fn dongle_control(&self, item: dongle_form::Item, layout: Layout) -> Element<'_, Message> {
        let value = self.dongle.edit.get(item.key).copied().unwrap_or_else(|| layout.defaults()[item.key]);
        let key = item.key;
        let control: Element<'_, Message> = match item.kind {
            Kind::Switch => self.switch(value != 0.0, move |on| Message::Dongle(DongleMessage::Edit(key, if on { 1.0 } else { 0.0 }))),
            Kind::Choice(options) => {
                let choices: Vec<Choice> = options.iter().enumerate().map(|(i, o)| Choice { id: i.to_string(), label: o.to_string() }).collect();
                let pick = move |c: Choice| Message::Dongle(DongleMessage::Edit(key, c.id.parse().unwrap_or(0.0)));
                let short = options.len() <= 3 && options.iter().map(|o| o.len()).sum::<usize>() <= 36;
                match choices.get(value as usize).cloned() {
                    Some(current) if short => self.segmented(choices.iter().zip(options.iter()).map(|(c, o)| (c.clone(), *o)).collect(), &current, pick),
                    selected => self.dropdown(choices, selected, "", 260, pick),
                }
            }
            Kind::Scale { min, max, suffix, factor } => {
                let shown = (value / factor).round();
                row![
                    slider(min..=max, shown, move |v| Message::Dongle(DongleMessage::Edit(key, v * factor))).width(240).style(self.t.slider()),
                    value_text(text(format!("{shown}{suffix}")).size(13).color(self.t.muted), 84),
                ]
                .spacing(12)
                .align_y(Alignment::Center)
                .into()
            }
        };
        self.setting(item.label, Some(dongle_form::help(key).to_string()).filter(|h| !h.is_empty()), control)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read() -> State {
        let layout = Layout::V3;
        let info = DongleInfo { layout, config: layout.defaults(), firmware: None, path: "/dev/hidraw0".into() };
        State { edit: info.config.clone(), info: Some(info), ..State::default() }
    }

    #[test]
    fn only_what_differs_from_the_dongle_is_a_change() {
        let mut s = read();
        assert!(s.changes().is_empty() && State::default().changes().is_empty());
        s.edit.insert("haptics_gain".into(), 1.7);
        let changes = s.changes();
        assert!(changes.len() == 1 && changes[0].ends_with("de 100% para 170%"), "{changes:?}");
        s.edit.insert("haptics_gain".into(), 1.0);
        assert!(s.changes().is_empty(), "back to what it was");
    }

    #[test]
    fn retry_waits_for_the_dongle_and_then_gives_up() {
        let mut tries = 0;
        let result = retry(Duration::from_secs(5), || {
            tries += 1;
            if tries < 3 { Err("ausente".into()) } else { Ok(tries) }
        });
        assert_eq!(result, Ok(3));
        assert_eq!(retry(Duration::ZERO, || Err::<(), _>("ausente".into())), Err("ausente".into()));
    }
}
