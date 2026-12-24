//! Perfis: what is saved for each game, and the controls to change it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

use ds5::{presets, Side};
use ds5::dongle::Config;
use ds5_service::profiles::{AudioTriggers, Profile};
use ds5_service::settings::Settings;
use ds5_service::{games, steam};
use ds5_service::virtual_mode::Mode;
use iced::widget::{column, container, row, scrollable, text, tooltip, Space};
use iced::{Alignment, Color, Element, Length, Task};

use crate::slide::Reveal;
use crate::style;
use super::{App, Message, Page, blocking};
use super::audio::AudioChoice;
use super::controle::LightSet;
use super::jogos::{GAME_LIST, GameRef, installed_games};
use super::widgets::ButtonKind;

#[derive(Debug, Clone)]
pub enum ProfilesMessage {
    Refresh,
    Loaded(Vec<(String, Option<Profile>)>, BTreeMap<String, PathBuf>, Vec<GameRef>),
    Search(String),
    /// The list shows only games with a profile.
    OnlySaved(bool),
    Select(String),
    /// Opens or closes the controls of a part.
    Part(usize),
    /// A change to the profile on screen, kept at once.
    Edit(Edit),
    /// The same while a slider moves: kept by `Keep`, when it is let go.
    Live(Edit),
    Keep,
    /// Whether the profile brings settings to the dongle.
    WithDongle(bool),
    DongleRead(String, Box<Result<Config, String>>),
    Stored(Result<(), String>),
    /// The profiles come and go with the games.
    Auto(bool),
    /// Shows the page, on this game.
    Open(String),
    Apply,
    Restore,
    Save,
    Changed(Result<String, String>),
    AskDelete,
    ConfirmDelete(bool),
    ConfirmReplace(bool),
}

/// One change to a profile.
#[derive(Debug, Clone)]
pub enum Edit {
    LightOn(bool),
    Color([u8; 3]),
    Channel(usize, u8),
    Brightness(u8),
    Leds(bool),
    Trigger(Side, String),
    Audio(AudioChoice),
    Mode(Mode),
}

impl Edit {
    /// `now` completes a profile from an older file, which may not have the
    /// part that changes.
    fn apply(self, p: &mut Profile, now: &Profile) {
        let light = |p: &mut Profile| p.light.or(now.light).unwrap_or(([255; 3], 100, true));
        match self {
            Edit::LightOn(on) => p.light = Some({ let (c, b, _) = light(p); (c, b, on) }),
            // To choose a colour is to want it lit.
            Edit::Color(color) => p.light = Some({ let (_, b, _) = light(p); (color, b, true) }),
            Edit::Channel(i, v) => p.light = Some({ let (mut c, b, on) = light(p); c[i] = v; (c, b, on) }),
            Edit::Brightness(v) => p.light = Some({ let (c, _, on) = light(p); (c, v, on) }),
            Edit::Leds(on) => p.player_leds = Some(on),
            Edit::Trigger(side, id) => {
                let (left, right) = p.triggers.get_or_insert_with(|| now.triggers.clone().unwrap_or_else(|| (presets::DEFAULT.into(), presets::DEFAULT.into())));
                *(if side == Side::Left { left } else { right }) = id;
            }
            Edit::Audio(choice) => {
                let mut s = Settings::default();
                if let Some(a) = p.audio.as_ref().or(now.audio.as_ref()) {
                    a.put_on(&mut s);
                }
                choice.apply(&mut s);
                p.audio = Some(AudioTriggers::of(&s));
            }
            Edit::Mode(mode) => p.virtual_mode = Some(mode),
        }
    }
}

/// A question that waits for an answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Ask {
    Delete,
    Replace,
}

#[derive(Default)]
pub(super) struct State {
    /// Every game that can have a profile, and the one it has.
    catalog: Vec<(String, Option<Profile>)>,
    search: String,
    only_saved: bool,
    selected: Option<String>,
    /// What the controls show: the profile of the chosen game, or the start
    /// of one.
    draft: Option<Profile>,
    /// Started for games without a profile, and not created yet.
    started: BTreeMap<String, Profile>,
    /// The part whose controls are open.
    part: Option<usize>,
    /// Changes go to the disk one at a time, the last one of each game.
    storing: bool,
    waiting: BTreeMap<String, Profile>,
    pub(super) ask: Option<Ask>,
}

impl State {
    fn is_saved(&self, name: &str) -> bool {
        self.catalog.iter().any(|(n, p)| n == name && p.is_some())
    }

    /// The games that the search and the filter leave.
    fn found(&self) -> Vec<&(String, Option<Profile>)> {
        let needle = games::normal(&self.search);
        self.catalog.iter().filter(|(name, p)| (p.is_some() || !self.only_saved) && games::normal(name).contains(&needle)).collect()
    }
}

impl App {
    /// Shows a game's profile, or what one would start with.
    fn show_profile(&mut self) {
        let Some(name) = self.profiles.selected.clone() else { return };
        // A change that is on its way to the disk is newer than the disk.
        let kept = self.profiles.waiting.get(&name).cloned().or_else(|| self.service.profile(&name));
        self.profiles.draft = Some(kept.or_else(|| self.profiles.started.get(&name).cloned()).unwrap_or_else(|| self.service.profile_now()));
    }

    /// The change on screen: to the disk, if the game has a profile.
    fn keep_draft(&mut self) -> Task<Message> {
        let (Some(name), Some(draft)) = (self.profiles.selected.clone(), self.profiles.draft.clone()) else { return Task::none() };
        if !self.profiles.is_saved(&name) {
            self.profiles.started.insert(name, draft);
            return Task::none();
        }
        if let Some((_, p)) = self.profiles.catalog.iter_mut().find(|(n, _)| *n == name) {
            *p = Some(draft.clone());
        }
        self.profiles.waiting.insert(name, draft);
        self.store_next()
    }

    fn store_next(&mut self) -> Task<Message> {
        if self.profiles.storing {
            return Task::none();
        }
        let Some((name, profile)) = self.profiles.waiting.pop_first() else { return Task::none() };
        self.profiles.storing = true;
        let s = self.service.clone();
        blocking(move || s.store_profile(&name, &profile), |r| Message::Profiles(ProfilesMessage::Stored(r)))
    }

    pub(super) fn update_profiles(&mut self, message: ProfilesMessage) -> Task<Message> {
        match message {
            ProfilesMessage::Refresh => {
                let s = self.service.clone();
                blocking(
                    move || {
                        let roots = steam::default_roots();
                        let catalog = s.catalog().into_iter().map(|(name, _)| { let p = s.profile(&name); (name, p) }).collect();
                        (catalog, steam::covers_by_name(&roots), installed_games(&roots))
                    },
                    |(c, v, i)| Message::Profiles(ProfilesMessage::Loaded(c, v, i)),
                )
            }
            ProfilesMessage::Loaded(catalog, covers, installed) => {
                self.profiles.catalog = catalog;
                // Open on what matters now: the profile in use, the game that
                // is running, or the first that has one.
                if self.profiles.selected.is_none() {
                    let list = &self.profiles.catalog;
                    let game = self.active_game.as_ref().map(|(_, name)| name.clone());
                    let now = self.snapshot.active_profile.clone().or(game).filter(|n| list.iter().any(|(c, _)| c == n));
                    self.profiles.selected = now.or_else(|| Some(list.iter().find(|(_, p)| p.is_some()).or(list.first())?.0.clone()));
                }
                self.show_profile();
                self.covers.steam = covers;
                self.installed = installed;
                self.covers.due = Some(Instant::now());
                Task::none()
            }
            ProfilesMessage::Search(t) => {
                self.profiles.search = t;
                Task::none()
            }
            ProfilesMessage::OnlySaved(on) => {
                self.profiles.only_saved = on;
                Task::none()
            }
            ProfilesMessage::Select(n) => {
                self.profiles.selected = Some(n);
                self.profiles.ask = None;
                self.show_profile();
                Task::none()
            }
            ProfilesMessage::Part(i) => {
                self.profiles.part = (self.profiles.part != Some(i)).then_some(i);
                Task::none()
            }
            ProfilesMessage::Live(edit) => {
                let now = self.service.profile_now();
                if let Some(draft) = &mut self.profiles.draft {
                    edit.apply(draft, &now);
                }
                Task::none()
            }
            ProfilesMessage::Edit(edit) => {
                let _ = self.update_profiles(ProfilesMessage::Live(edit));
                self.keep_draft()
            }
            ProfilesMessage::Keep => self.keep_draft(),
            ProfilesMessage::WithDongle(false) => {
                if let Some(draft) = &mut self.profiles.draft {
                    draft.dongle = None;
                }
                self.keep_draft()
            }
            ProfilesMessage::WithDongle(true) => {
                let Some(name) = self.profiles.selected.clone() else { return Task::none() };
                let s = self.service.clone();
                self.begin("Lendo o dongle…");
                blocking(move || s.dongle_for_profile(), move |r| Message::Profiles(ProfilesMessage::DongleRead(name.clone(), Box::new(r))))
            }
            ProfilesMessage::DongleRead(name, read) => {
                self.busy = false;
                self.working = None;
                // Another game may have been chosen meanwhile.
                match (*read, self.profiles.selected.as_ref() == Some(&name)) {
                    (Ok(config), true) => {
                        if let Some(draft) = &mut self.profiles.draft {
                            draft.dongle = Some(config);
                        }
                        self.keep_draft()
                    }
                    (Ok(_), false) => Task::none(),
                    (Err(e), _) => {
                        self.toast_result(Err(e));
                        Task::none()
                    }
                }
            }
            ProfilesMessage::Stored(result) => {
                self.profiles.storing = false;
                self.snapshot = self.service.snapshot();
                if let Err(e) = result {
                    self.toast_result(Err(format!("O perfil não foi salvo: {e}")));
                }
                self.store_next()
            }
            ProfilesMessage::Auto(on) => {
                let r = self.service.update_settings(|s| s.auto_profiles = on);
                self.act(r, if on { "Os perfis acompanham os jogos." } else { "Os perfis só mudam à mão." });
                Task::none()
            }
            ProfilesMessage::Open(name) => {
                self.profiles.selected = Some(name);
                self.show_profile();
                self.profiles.search.clear();
                self.profiles.only_saved = false;
                self.update(Message::Go(Page::Perfis))
            }
            ProfilesMessage::Apply => {
                let Some(name) = self.profiles.selected.clone() else { return Task::none() };
                let s = self.service.clone();
                self.begin("Aplicando o perfil…");
                blocking(move || s.apply_profile(&name).map(|()| format!("Perfil aplicado: {name}")), Message::Done)
            }
            ProfilesMessage::Restore => {
                let s = self.service.clone();
                self.begin("Desfazendo o perfil…");
                let done = "Perfil desfeito: valem de novo a sua luz e os seus gatilhos.";
                blocking(move || { s.restore_defaults(); Ok(done.to_string()) }, Message::Done)
            }
            ProfilesMessage::Save => {
                let (Some(name), Some(draft)) = (self.profiles.selected.clone(), self.profiles.draft.clone()) else { return Task::none() };
                // The profile may have just been made by the command line.
                if self.service.profile(&name).is_some() {
                    self.profiles.ask = Some(Ask::Replace);
                    return Task::none();
                }
                self.profiles.started.remove(&name);
                let s = self.service.clone();
                self.begin("Salvando o perfil…");
                let game = self.game_named(&name);
                let when = match (self.snapshot.settings.auto_profiles && game.appid.is_some(), self.is_running(&game)) {
                    (true, true) => "Ele entra em alguns segundos.",
                    (true, false) => "Ele entra sozinho quando o jogo abrir.",
                    _ => "Use Aplicar agora para ele valer.",
                };
                blocking(move || s.store_profile(&name, &draft).map(|()| format!("Perfil criado. {when}")), |x| Message::Profiles(ProfilesMessage::Changed(x)))
            }
            ProfilesMessage::ConfirmReplace(yes) => {
                self.profiles.ask = None;
                if !yes {
                    return Task::none();
                }
                let now = self.service.profile_now();
                let dongle = self.profiles.draft.take().and_then(|d| d.dongle);
                self.profiles.draft = Some(Profile { dongle, ..now });
                self.toast_result(Ok("O perfil ficou igual aos ajustes de agora.".into()));
                self.keep_draft()
            }
            ProfilesMessage::Changed(result) => {
                let done = self.update(Message::Done(result));
                Task::batch([done, self.update_profiles(ProfilesMessage::Refresh)])
            }
            ProfilesMessage::AskDelete => {
                self.profiles.ask = Some(Ask::Delete);
                Task::none()
            }
            ProfilesMessage::ConfirmDelete(yes) => {
                self.profiles.ask = None;
                if !yes {
                    return Task::none();
                }
                let Some(name) = self.profiles.selected.clone() else { return Task::none() };
                let s = self.service.clone();
                self.begin("Excluindo o perfil…");
                blocking(move || s.delete_profile(&name).map(|()| format!("Perfil excluído: {name}")), |x| Message::Profiles(ProfilesMessage::Changed(x)))
            }
        }
    }

    pub(super) fn perfis(&self) -> Element<'_, Message> {
        let t = self.t;
        let bar = row![
            self.search_field("Buscar jogo…", &self.profiles.search, |x| Message::Profiles(ProfilesMessage::Search(x))),
            self.segmented(vec![(false, "Todos"), (true, "Com perfil")], &self.profiles.only_saved, |x| Message::Profiles(ProfilesMessage::OnlySaved(x))),
        ]
        .spacing(12)
        .align_y(Alignment::Center);
        let auto = self.setting(
            "Acompanhar os jogos da Steam",
            Some("O perfil entra quando o jogo abre e sai quando ele fecha. Um jogo com gatilhos próprios fica com eles, se o perfil não pedir outra coisa.".into()),
            self.switch(self.snapshot.settings.auto_profiles, |x| Message::Profiles(ProfilesMessage::Auto(x))),
        );
        let games = self.profiles.found();
        let label = match games.len() {
            1 => "1 jogo".to_string(),
            n => format!("{n} jogos"),
        };
        let found = container(text(label).size(13).font(style::SEMIBOLD).color(t.muted)).height(26).align_y(Alignment::Center);
        let detail: Element<'_, Message> = match &self.profiles.selected {
            None => container(text("Escolha um jogo na lista para criar ou aplicar um perfil.").size(14).color(t.muted)).padding([40, 0]).center_x(Length::Fill).into(),
            Some(name) => self.profile_detail(name),
        };
        let columns = row![
            container(self.profile_list(&games)).width(Length::FillPortion(5)),
            container(detail).padding(20).width(Length::FillPortion(8)).style(t.card()),
        ]
        .spacing(14);
        column![bar, container(auto).padding([0, 14]).style(t.tile()), column![found, columns].spacing(6)].spacing(14).into()
    }

    fn profile_list<'a>(&self, games: &[&(String, Option<Profile>)]) -> Element<'a, Message> {
        let t = self.t;
        let mut list = games.iter().fold(column![].spacing(8), |col, (name, profile)| {
            let chosen = self.profiles.selected.as_ref() == Some(name);
            let game = self.game_named(name);
            let badge = if self.snapshot.active_profile.as_ref() == Some(name) {
                Some(self.pill("ativo", t.success))
            } else {
                self.is_running(&game).then(|| self.pill("aberto", t.success))
            };
            let under = self.changes(profile.as_ref(), if chosen { t.text } else { t.muted });
            col.push(self.game_card(&game, true, chosen, under, badge, Message::Profiles(ProfilesMessage::Select(name.clone()))))
        });
        if games.is_empty() {
            let searching = !self.profiles.search.trim().is_empty();
            let (why, all) = match (self.profiles.catalog.is_empty(), self.profiles.only_saved) {
                (true, _) => ("Nenhum jogo da Steam instalado.", false),
                (_, true) if searching => ("Nenhum jogo com perfil corresponde à busca.", true),
                (_, true) => ("Nenhum jogo tem perfil ainda. Escolha um e crie o primeiro.", true),
                _ => ("Nenhum jogo corresponde à busca.", false),
            };
            let way = all.then(|| self.btn("Ver todos", None, ButtonKind::Secondary, Some(Message::Profiles(ProfilesMessage::OnlySaved(false)))));
            list = list.push(column![text(why).size(14).color(t.muted)].push_maybe(way).spacing(12).padding([10, 0]));
        }
        let list = scrollable(container(list).padding(iced::Padding { right: 14.0, ..iced::Padding::ZERO }));
        container(list).max_height(GAME_LIST).into()
    }

    /// A game of the list, with its appid when Steam has it installed.
    fn game_named(&self, name: &str) -> GameRef {
        self.installed.iter().find(|g| g.name == name).cloned().unwrap_or_else(|| GameRef { name: name.into(), appid: None })
    }

    /// What a profile sets, as the pictures of its details.
    fn changes<'a>(&self, profile: Option<&Profile>, ink: Color) -> Element<'a, Message> {
        let t = self.t;
        let words = |what: &'static str| text(what).size(12).color(ink).into();
        let Some(p) = profile else { return words("Sem perfil") };
        let set: Vec<Part> = parts(p).into_iter().filter(|part| part.on).collect();
        if set.is_empty() {
            return words("Perfil salvo");
        }
        let used = set.into_iter().fold(row![].spacing(10), |r, part| {
            let name = container(text(format!("{}: {}", part.label, part.state)).size(12)).padding([4, 8]).style(t.tile());
            r.push(tooltip(style::icon(part.icon, 17.0, t.accent), name, tooltip::Position::Top))
        });
        used.wrap().into()
    }

    fn profile_detail<'a>(&'a self, name: &'a str) -> Element<'a, Message> {
        let t = self.t;
        let game = self.game_named(name);
        let saved = self.profiles.is_saved(name);
        let active = self.snapshot.active_profile.as_deref() == Some(name);
        let act = |m: ProfilesMessage| (!self.busy && !self.profiles.storing).then_some(Message::Profiles(m));

        let auto = self.snapshot.settings.auto_profiles && game.appid.is_some();
        let (state, hint) = match (saved, active) {
            (_, true) => (("circle-check", t.success, "O perfil está valendo agora."), "Clique em um bloco para mudar. Vale na hora no controle, e já fica salvo."),
            (true, _) if auto => (("circle-check", t.accent, "O perfil entra sozinho quando o jogo abre."), "Clique em um bloco para mudar. Fica salvo na hora; para sentir sem abrir o jogo, use Aplicar agora."),
            (true, _) => (("info", t.accent, "O perfil está salvo e entra quando você o aplicar."), "Clique em um bloco para mudar. Fica salvo na hora; para sentir no controle, use Aplicar agora."),
            _ if auto => (("info", t.muted, "Este jogo ainda não tem perfil."), "Começa com os ajustes de agora. Mude o que quiser e crie o perfil: ele entra sozinho sempre que o jogo abrir."),
            _ => (("info", t.muted, "Este jogo ainda não tem perfil."), "Começa com os ajustes de agora. Clique em um bloco para mudar, e depois crie o perfil."),
        };
        let state = (state.0, state.1, state.2.to_string());
        let badge = self.is_running(&game).then(|| self.pill("aberto agora", t.success));
        let mut col = column![self.game_head(&game, badge, state)].spacing(16);
        if let Some(profile) = &self.profiles.draft {
            col = col.push(column![text(hint).size(12).color(t.muted), self.profile_parts(profile, saved)].spacing(8));
        }

        let mut actions = row![].spacing(8);
        if saved {
            actions = actions
                .push(if active {
                    self.btn("Desfazer", None, ButtonKind::Primary, act(ProfilesMessage::Restore))
                } else {
                    self.btn("Aplicar agora", Some("play"), ButtonKind::Primary, act(ProfilesMessage::Apply))
                })
                .push(self.btn("Usar os ajustes de agora", None, ButtonKind::Secondary, act(ProfilesMessage::Save)));
            if self.profiles.ask.is_none() {
                actions = actions.push(self.btn("Excluir", Some("trash-2"), ButtonKind::Danger, act(ProfilesMessage::AskDelete)));
            }
        } else {
            actions = actions.push(self.btn("Criar perfil", Some("save"), ButtonKind::Primary, act(ProfilesMessage::Save)));
        }
        let question = self.profiles.ask.map(|ask| {
            let (what, color, yes, no) = match ask {
                Ask::Replace => (
                    format!("Trocar o que está salvo em {name} pelos ajustes de agora?"),
                    t.warning,
                    self.btn("Substituir", None, ButtonKind::Primary, act(ProfilesMessage::ConfirmReplace(true))),
                    ProfilesMessage::ConfirmReplace(false),
                ),
                Ask::Delete => (format!("Excluir o perfil de {name}?"), t.danger, self.btn("Excluir", None, ButtonKind::Danger, act(ProfilesMessage::ConfirmDelete(true))), ProfilesMessage::ConfirmDelete(false)),
            };
            let no = self.btn("Cancelar", None, ButtonKind::Ghost, Some(Message::Profiles(no)));
            container(row![text(what).size(14).width(Length::Fill), yes, no].spacing(8).align_y(Alignment::Center)).padding([10, 14]).style(t.banner(color))
        });
        col.push(actions.wrap()).push_maybe(question).push_maybe(saved.then(|| self.launch_option(name))).into()
    }

    /// The parts in pairs, and under its pair the controls of the open one.
    fn profile_parts<'a>(&self, profile: &Profile, saved: bool) -> Element<'a, Message> {
        let t = self.t;
        let mut grid = column![].spacing(8);
        let mut pair = row![].spacing(8);
        for (i, part) in parts(profile).into_iter().enumerate() {
            let dot = profile.light.filter(|(_, _, on)| i == LIGHT && *on).map(|([r, g, b], ..)| container(Space::new(22, 12)).style(style::Tokens::swatch(Color::from_rgb8(r, g, b))));
            let state = row![].push_maybe(dot).push(text(part.state).size(12).color(t.muted)).spacing(8).align_y(Alignment::Center);
            pair = pair.push(self.open_tile(part.icon, part.label, state, saved && part.on, self.profiles.part == Some(i), Message::Profiles(ProfilesMessage::Part(i))));
            if i % 2 == 1 {
                grid = grid.push(std::mem::replace(&mut pair, row![].spacing(8)));
                if let Some(open) = self.profiles.part.filter(|open| open / 2 == i / 2) {
                    let controls = container(self.part_controls(open, profile)).padding([4, 14]).width(Length::Fill).style(t.tile());
                    grid = grid.push(Reveal { content: controls.into(), key: open, still: self.motion.still });
                }
            }
        }
        grid.into()
    }

    fn part_controls<'a>(&self, part: usize, p: &Profile) -> Element<'a, Message> {
        fn edit(e: Edit) -> Message {
            Message::Profiles(ProfilesMessage::Edit(e))
        }
        fn live(e: Edit) -> Message {
            Message::Profiles(ProfilesMessage::Live(e))
        }
        let t = self.t;
        let now = self.service.profile_now();
        match part {
            LIGHT => {
                let set = LightSet {
                    on: |v| edit(Edit::LightOn(v)),
                    pick: |c| edit(Edit::Color(c)),
                    channel: |i, v| live(Edit::Channel(i, v)),
                    brightness: |v| live(Edit::Brightness(v)),
                    done: Message::Profiles(ProfilesMessage::Keep),
                };
                let light = p.light.or(now.light).unwrap_or(([255; 3], 100, true));
                self.light_controls(light, Length::Fill, set)
            }
            LEDS => self.setting("Acesos", Some("Mostram o jogador 1 abaixo do touchpad.".into()), self.switch(p.player_leds.or(now.player_leds).unwrap_or(true), |v| edit(Edit::Leds(v)))),
            TRIGGERS => {
                let (left, right) = p.triggers.clone().or(now.triggers).unwrap_or_else(|| (presets::DEFAULT.into(), presets::DEFAULT.into()));
                let row = |side: Side, label: &'static str, id: String| {
                    let about = presets::get(&id).map(|p| p.description).unwrap_or_default();
                    let choice = self.preset_choice(&id, Length::Fill, move |c| edit(Edit::Trigger(side, c.id)));
                    column![row![text(label).size(14).width(30), choice].spacing(12).align_y(Alignment::Center), text(about).size(12).color(t.muted)].spacing(6).padding([10, 0]).into()
                };
                self.rows(vec![row(Side::Left, "L2", left), row(Side::Right, "R2", right)])
            }
            AUDIO => {
                let own = AudioTriggers::of(&self.snapshot.settings);
                let audio = p.audio.as_ref().or(now.audio.as_ref()).unwrap_or(&own);
                self.rows(self.audio_controls(audio, Length::Fill, |c| edit(Edit::Audio(c)), |s, i| live(Edit::Audio(AudioChoice::Levels(s, i)))))
            }
            MODE => {
                let mode = p.virtual_mode.unwrap_or(Mode::None);
                let about = match mode {
                    Mode::None => "Gatilhos, luz e vibração nativos.",
                    Mode::Xbox360 => "Para jogos que só entendem XInput.",
                    Mode::Ds4 => "Para jogos que só entendem PS4.",
                };
                let choice = self.segmented(vec![(Mode::None, "DualSense"), (Mode::Xbox360, "Xbox 360"), (Mode::Ds4, "DualShock 4")], &mode, |m| edit(Edit::Mode(m)));
                let problem = self.service.virtual_unavailable(mode).map(|why| self.notice(why, t.warning));
                column![choice, text(about).size(12).color(t.muted)].push_maybe(problem).spacing(8).padding([10, 0]).into()
            }
            _ => self.setting(
                "Levar os ajustes do dongle",
                Some("Guarda os que estão no dongle agora. Eles valem com o perfil e voltam ao normal quando ele sai.".into()),
                self.switch_if(!self.busy, p.dongle.is_some(), |v| Message::Profiles(ProfilesMessage::WithDongle(v))),
            ),
        }
    }

    /// For a game that has to find the profile already there.
    fn launch_option<'a>(&self, name: &str) -> Element<'a, Message> {
        let t = self.t;
        let launch = launch_line(std::env::current_exe().ok().as_deref(), name);
        let copy = self.btn("Copiar", Some("copy"), ButtonKind::Ghost, Some(Message::CopyText(launch.clone())));
        let title = row![text("Aplicar antes de o jogo abrir").size(14).font(style::SEMIBOLD).width(Length::Fill), copy].align_y(Alignment::Center);
        let why = text("Só é preciso se o jogo não perceber a troca do modo do controle. Cole nas opções de lançamento dele, na Steam:").size(13);
        container(column![title, why, text(launch).size(13).font(iced::Font::MONOSPACE).color(t.muted)].spacing(8)).padding([10, 14]).width(Length::Fill).style(t.tile()).into()
    }
}

/// What goes in the game's launch options. With the whole path of the program,
/// which is installed beside this one: a Steam opened from the menu does not
/// have the terminal's `PATH`.
fn launch_line(app: Option<&Path>, name: &str) -> String {
    let beside = app.and_then(|exe| Some(exe.parent()?.join("ds5-profile"))).filter(|p| p.is_file());
    let program = beside.map_or_else(|| "ds5-profile".into(), |p| p.display().to_string());
    let program = if program.contains(' ') { format!("\"{program}\"") } else { program };
    format!("{program} \"{name}\" -- %command%")
}

/// One thing that a profile sets, as the page shows it.
struct Part {
    icon: &'static str,
    label: &'static str,
    state: String,
    /// It does something: worth a picture in the list.
    on: bool,
}

/// Where each part is in [`parts`]; the dongle is the last.
const LIGHT: usize = 0;
const LEDS: usize = 1;
const TRIGGERS: usize = 2;
const AUDIO: usize = 3;
const MODE: usize = 4;

fn parts(p: &Profile) -> [Part; 6] {
    let same = || "Não muda".to_string();
    let preset = |id: &str| presets::get(id).map_or("Normal", |p| p.label);
    let light = p.light.map_or_else(same, |(_, brightness, on)| if on { format!("Acesa, {brightness}%") } else { "Apagada".into() });
    let triggers = p.triggers.as_ref().map_or_else(same, |(l, r)| if l == r { format!("{} nos dois", preset(l)) } else { format!("L2 {} · R2 {}", preset(l), preset(r)) });
    let sound = p.audio.as_ref().map_or_else(same, |a| match (a.enabled, a.target.as_str()) {
        (false, _) => "Desligados".into(),
        (_, "l2") => "Só no L2".into(),
        (_, "r2") => "Só no R2".into(),
        _ => "Nos dois".into(),
    });
    [
        Part { icon: "lightbulb", label: "Barra de luz", state: light, on: p.light.is_some_and(|(_, _, on)| on) },
        Part { icon: "ellipsis", label: "LEDs de jogador", state: p.player_leds.map_or_else(same, |on| if on { "Acesos" } else { "Apagados" }.into()), on: p.player_leds == Some(true) },
        Part { icon: "gauge", label: "Gatilhos", state: triggers, on: p.triggers.as_ref().is_some_and(|(l, r)| [l, r].iter().any(|id| *id != presets::DEFAULT)) },
        Part { icon: "audio-lines", label: "Gatilhos por áudio", state: sound, on: p.audio.as_ref().is_some_and(|a| a.enabled) },
        Part { icon: "gamepad-2", label: "Modo do controle", state: p.virtual_mode.map_or_else(same, |m| m.label().into()), on: p.virtual_mode.is_some_and(|m| m != Mode::None) },
        Part { icon: "usb", label: "Ajustes do dongle", state: if p.dongle.is_some() { "Vão junto".into() } else { "Não mudam".into() }, on: p.dongle.is_some() },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_obeys_the_search_and_the_filter() {
        let mut s = State { catalog: vec![("ELDEN RING".into(), Some(Profile::default())), ("SILENT HILL 2".into(), None)], ..State::default() };
        let names = |s: &State| s.found().iter().map(|(n, _)| n.clone()).collect::<Vec<_>>();
        assert_eq!(names(&s).len(), 2);
        s.only_saved = true;
        assert_eq!(names(&s), ["ELDEN RING"]);
        s.search = "silent".into();
        assert!(names(&s).is_empty());
        s.only_saved = false;
        assert_eq!(names(&s), ["SILENT HILL 2"]);
    }

    #[test]
    fn an_edit_changes_its_part_and_completes_an_old_file() {
        let now = Profile { light: Some(([1, 2, 3], 40, false)), triggers: Some(("hard".into(), "soft".into())), ..Profile::default() };
        let mut p = Profile::default();
        Edit::Trigger(Side::Right, "off".into()).apply(&mut p, &now);
        assert_eq!(p, Profile { triggers: Some(("hard".into(), "off".into())), ..Profile::default() }, "nothing else");
        Edit::Channel(1, 9).apply(&mut p, &now);
        assert_eq!(p.light, Some(([1, 9, 3], 40, false)));
        Edit::Color([7, 8, 9]).apply(&mut p, &now);
        assert_eq!(p.light, Some(([7, 8, 9], 40, true)), "a colour chosen is a colour lit");
        Edit::Audio(AudioChoice::Triggers(true)).apply(&mut p, &now);
        Edit::Audio(AudioChoice::Target("r2")).apply(&mut p, &now);
        let audio = p.audio.unwrap();
        assert!(audio.enabled && audio.target == "r2");
    }

    #[test]
    fn the_launch_line_names_the_program_in_full() {
        assert_eq!(launch_line(Some(Path::new("/nao/existe/app")), "Hades"), "ds5-profile \"Hades\" -- %command%");
        let dir = std::env::temp_dir().join(format!("ds5 launch {}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("ds5-profile"), "").unwrap();
        assert_eq!(launch_line(Some(&dir.join("app")), "Hades"), format!("\"{}/ds5-profile\" \"Hades\" -- %command%", dir.display()));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_part_is_on_only_when_it_does_something() {
        let on = |p: &Profile| parts(p).into_iter().filter(|x| x.on).map(|x| x.label).collect::<Vec<_>>();
        assert!(on(&Profile::default()).is_empty());
        let p = Profile {
            light: Some(([1, 2, 3], 60, true)),
            player_leds: Some(false),
            triggers: Some(("off".into(), "hard".into())),
            virtual_mode: Some(Mode::None),
            ..Profile::default()
        };
        assert_eq!(on(&p), ["Barra de luz", "Gatilhos"]);
        assert_eq!(parts(&p)[0].state, "Acesa, 60%");
    }
}
