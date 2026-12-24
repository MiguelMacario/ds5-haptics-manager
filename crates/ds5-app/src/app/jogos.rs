//! Jogos: which games use the DualSense, what of it, and what to do on Linux.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::time::Instant;

use ds5_service::{games, linux, steam};
use ds5_service::games::{Feature, Library, Pad, Support};
use ds5_service::linux::{Fit, Linux, Tweak};
use iced::widget::{button, column, container, row, scrollable, text, tooltip};
use iced::{Alignment, Color, Element, Length, Task};

use crate::style;
use super::{App, Message, active_game, blocking, open_page};
use super::perfis::ProfilesMessage;
use super::widgets::ButtonKind;

/// A game of the Jogos page. The appid is known for installed games and for
/// those found in the store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameRef {
    pub name: String,
    pub appid: Option<String>,
}

/// Which games the list shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shelf {
    /// The installed ones.
    Mine,
    All,
}

/// Rows added to the list at a time: all of them, thousands, would make the
/// window slow.
pub(super) const MORE_GAMES: usize = 80;
/// Height of a row with a cover in the list of games, and of the list.
pub(super) const GAME_ROW: f32 = 102.0;
pub(super) const GAME_LIST: f32 = 620.0;

/// Everything the Jogos page reads from the disk.
#[derive(Debug, Clone)]
pub struct GamesRead {
    /// `None` when it was already read.
    library: Option<Result<(Library, Linux), String>>,
    installed: Vec<GameRef>,
    covers: BTreeMap<String, PathBuf>,
    protons: BTreeMap<String, String>,
    active: Option<(String, String)>,
}

pub(super) fn installed_games(roots: &[PathBuf]) -> Vec<GameRef> {
    let mut installed: Vec<GameRef> = steam::installed_games(roots).into_iter().map(|(appid, name)| GameRef { name, appid: Some(appid) }).collect();
    installed.sort_by_key(|g| g.name.to_lowercase());
    installed
}

/// `assets`: only when the lists that come with the app were not read yet.
pub(super) fn read_games(assets: Option<PathBuf>) -> GamesRead {
    let roots = steam::default_roots();
    let installed = installed_games(&roots);
    let protons = installed.iter().filter_map(|g| { let a = g.appid.clone()?; Some((a.clone(), steam::last_proton(&a, &roots)?)) }).collect();
    GamesRead {
        library: assets.map(|dir| Ok((Library::load(&dir.join("pcgamingwiki/games.json"))?, Linux::load(&dir.join("linux/games.json"))?))),
        installed,
        protons,
        covers: steam::covers_by_name(&roots),
        active: active_game(),
    }
}

fn feature_icon(feature: Feature) -> &'static str {
    match feature {
        Feature::Triggers => "gauge",
        Feature::Haptics => "vibrate",
        Feature::LightBar => "lightbulb",
        Feature::Motion => "rotate-3d",
        Feature::Touchpad => "touchpad",
        Feature::Microphone => "mic",
        Feature::Prompts => "shapes",
        Feature::Controller => "gamepad-2",
    }
}

fn game_scroll() -> scrollable::Id {
    scrollable::Id::new("games")
}

/// `3981` -> `"3.981"`.
fn thousands(n: usize) -> String {
    if n < 1000 { n.to_string() } else { format!("{}.{:03}", n / 1000, n % 1000) }
}

#[derive(Debug, Clone)]
pub enum GamesMessage {
    Refresh,
    Loaded(Box<GamesRead>),
    /// What the store says about the installed games.
    /// Which games were asked about, and the answer.
    PadsLoaded(Vec<String>, Result<BTreeMap<String, Pad>, String>),
    Search(String),
    Show(Shelf),
    Toggle(Feature),
    ClearFilters,
    More,
    Scrolled(f32),
    Select(GameRef),
    StoreSearch,
    /// The term searched, and the games found.
    StoreFound(String, Result<Vec<(String, String, Pad)>, String>),
    /// A page of the wiki or of ProtonDB, in the browser.
    OpenSource(String),
}

pub(super) struct State {
    library: Library,
    linux: Linux,
    library_error: Option<String>,
    /// The Proton that last ran each installed game, by appid.
    protons: BTreeMap<String, String>,
    /// What the store says about the controllers of each game, by appid.
    pads: BTreeMap<String, Pad>,
    pads_error: Option<String>,
    search: String,
    pub(super) shelf: Shelf,
    /// The list shows only games with all of these.
    features: BTreeSet<Feature>,
    /// How many rows the list may have.
    listed: usize,
    /// How far down the list is.
    pub(super) offset: f32,
    pub(super) chosen: Option<GameRef>,
    /// What the store found, and for what.
    store: Option<(String, Vec<GameRef>)>,
    asking_store: bool,
}

impl Default for State {
    fn default() -> State {
        State {
            library: Library::default(),
            linux: Linux::default(),
            library_error: None,
            protons: BTreeMap::new(),
            pads: BTreeMap::new(),
            pads_error: None,
            search: String::new(),
            shelf: Shelf::Mine,
            features: BTreeSet::new(),
            listed: MORE_GAMES,
            offset: 0.0,
            chosen: None,
            store: None,
            asking_store: false,
        }
    }
}

impl State {
    fn known(&self, game: &GameRef) -> Option<(&games::Game, bool)> {
        self.library.find(&game.name, game.appid.as_deref())
    }

    /// The games that the search and the filters leave, as many as the list
    /// may have, and how many there are.
    pub(super) fn found(&self, installed: &[GameRef]) -> (Vec<GameRef>, usize) {
        let needle = games::normal(&self.search);
        let wanted = |g: Option<&games::Game>| self.features.iter().all(|f| g.is_some_and(|g| g.has(*f)));
        let mine = installed.iter().map(|i| (i, self.known(i)));
        let fits = |i: &GameRef, g: Option<&games::Game>| games::normal(&i.name).contains(&needle) && wanted(g);
        if self.shelf == Shelf::Mine {
            let mine: Vec<GameRef> = mine.filter(|(i, k)| fits(i, k.map(|(g, _)| g))).map(|(i, _)| i.clone()).collect();
            let count = mine.len();
            return (mine, count);
        }
        // An installed game takes the place of the one in the library: it
        // has the name that Steam and the covers use.
        let (own, unlisted): (Vec<_>, Vec<_>) = mine.partition(|(_, k)| k.is_some_and(|(_, same)| same));
        let unlisted = unlisted.into_iter().filter(|(i, _)| fits(i, None)).map(|(i, _)| i.clone());
        let found: Vec<&games::Game> = self.library.entries().filter(|(key, g)| key.contains(&needle) && wanted(Some(g))).map(|(_, g)| g).collect();
        let mut list: Vec<GameRef> = unlisted.collect();
        let count = list.len() + found.len();
        list.extend(found.into_iter().take(self.listed).map(|g| {
            let installed = own.iter().find(|(_, k)| k.is_some_and(|(k, _)| std::ptr::eq(k, g)));
            installed.map_or_else(|| GameRef { name: g.name.clone(), appid: g.appids.first().map(u32::to_string) }, |(i, _)| (*i).clone())
        }));
        (list, count)
    }

    /// What the store found that the lists do not have.
    pub(super) fn only_in_store(&self, installed: &[GameRef]) -> Option<Vec<GameRef>> {
        let (asked, found) = self.store.as_ref()?;
        let new = |g: &&GameRef| !self.known(g).is_some_and(|(_, same)| same) && !installed.iter().any(|i| i.appid == g.appid);
        // Only while the search is still the one that was asked.
        (asked == self.search.trim()).then(|| found.iter().filter(new).cloned().collect())
    }
}

impl App {
    pub(super) fn update_games(&mut self, message: GamesMessage) -> Task<Message> {
        match message {
            GamesMessage::Refresh => {
                let assets = self.games.library.is_empty().then(|| self.assets.clone());
                blocking(move || read_games(assets), |g| Message::Games(GamesMessage::Loaded(Box::new(g))))
            }
            GamesMessage::Loaded(read) => {
                match read.library {
                    Some(Ok((library, linux))) => {
                        self.games.library = library;
                        self.games.linux = linux;
                        self.games.library_error = None;
                    }
                    Some(Err(e)) => self.games.library_error = Some(e),
                    None => {}
                }
                self.installed = read.installed;
                self.covers.steam = read.covers;
                self.games.protons = read.protons;
                self.active_game = read.active;
                if self.installed.is_empty() {
                    self.games.shelf = Shelf::All;
                }
                if self.games.chosen.is_none() {
                    let running = self.active_game.as_ref().map(|(appid, _)| appid);
                    let game = self.installed.iter().find(|g| running.is_some() && g.appid.as_ref() == running).or(self.installed.first());
                    self.games.chosen = game.cloned();
                }
                self.covers.due = Some(Instant::now());
                self.ask_pads(self.installed.iter().chain(&self.games.chosen).filter_map(|g| g.appid.clone()))
            }
            GamesMessage::PadsLoaded(asked, result) => {
                match result {
                    Ok(pads) => {
                        // The store may not have the game anymore.
                        self.games.pads.extend(asked.into_iter().map(|a| {
                            let pad = pads.get(&a).copied().unwrap_or_default();
                            (a, pad)
                        }));
                        self.games.pads_error = None;
                    }
                    Err(e) => self.games.pads_error = Some(e),
                }
                Task::none()
            }
            GamesMessage::Search(t) => {
                self.games.search = t;
                self.list_from_top()
            }
            GamesMessage::Show(shelf) => {
                self.games.shelf = shelf;
                self.list_from_top()
            }
            GamesMessage::Toggle(feature) => {
                if !self.games.features.remove(&feature) {
                    self.games.features.insert(feature);
                }
                self.list_from_top()
            }
            GamesMessage::ClearFilters => {
                self.games.features.clear();
                self.list_from_top()
            }
            GamesMessage::More => {
                self.games.listed += MORE_GAMES;
                self.covers.due = Some(Instant::now());
                Task::none()
            }
            GamesMessage::Scrolled(offset) => {
                self.games.offset = offset;
                self.covers.due = Some(Instant::now());
                Task::none()
            }
            GamesMessage::Select(game) => {
                let task = self.ask_pads(game.appid.iter().cloned());
                self.games.chosen = Some(game);
                self.covers.due = Some(Instant::now());
                task
            }
            GamesMessage::StoreSearch if self.games.asking_store => Task::none(),
            GamesMessage::StoreSearch => {
                let term = self.games.search.trim().to_string();
                if term.is_empty() {
                    return Task::none();
                }
                self.games.asking_store = true;
                let asked = term.clone();
                blocking(move || games::steam_search(&term), move |r| Message::Games(GamesMessage::StoreFound(asked.clone(), r)))
            }
            GamesMessage::StoreFound(term, result) => {
                self.games.asking_store = false;
                match result {
                    Ok(found) => {
                        let games = found.into_iter().map(|(appid, name, pad)| {
                            self.games.pads.insert(appid.clone(), pad);
                            GameRef { name, appid: Some(appid) }
                        });
                        self.games.store = Some((term, games.collect()));
                        self.covers.due = Some(Instant::now());
                    }
                    Err(e) => self.toast_result(Err(e)),
                }
                Task::none()
            }
            GamesMessage::OpenSource(url) => {
                if games::is_wiki_page(&url) || linux::is_reports_page(&url) {
                    open_page(url);
                }
                Task::none()
            }
        }
    }

    /// Asks the store about the controllers of games it was not asked about.
    pub(super) fn ask_pads(&self, appids: impl Iterator<Item = String>) -> Task<Message> {
        let appids: BTreeSet<String> = appids.filter(|a| !self.games.pads.contains_key(a)).collect();
        let appids: Vec<String> = appids.into_iter().collect();
        if appids.is_empty() {
            return Task::none();
        }
        let asked = appids.clone();
        blocking(move || games::steam_pads(&appids), move |r| Message::Games(GamesMessage::PadsLoaded(asked.clone(), r)))
    }

    /// Another search or filter: the list starts again.
    pub(super) fn list_from_top(&mut self) -> Task<Message> {
        self.games.listed = MORE_GAMES;
        self.games.offset = 0.0;
        self.covers.due = Some(Instant::now());
        scrollable::scroll_to(game_scroll(), scrollable::AbsoluteOffset::default())
    }

    /// What the game uses, as the pictures of the filters and the details;
    /// in words when it uses nothing beyond the controller itself.
    fn uses<'a>(&self, known: Option<&games::Game>, ink: Color) -> Element<'a, Message> {
        const SHOWN: [Feature; 6] = [Feature::Triggers, Feature::Haptics, Feature::LightBar, Feature::Motion, Feature::Touchpad, Feature::Microphone];
        let t = self.t;
        let words = |what: &'static str| text(what).size(12).color(ink).into();
        let Some(game) = known else { return words("Sem registro no PCGamingWiki") };
        if !SHOWN.iter().any(|f| game.has(*f)) {
            return words(if game.has(Feature::Controller) {
                "Aceita o controle PlayStation"
            } else if game.has(Feature::Prompts) {
                "Mostra os botões PlayStation"
            } else {
                "Sem recursos do DualSense"
            });
        }
        let used = SHOWN.into_iter().filter(|f| game.has(*f)).fold(row![].spacing(10), |r, f| {
            let (_, color, state) = self.support_state(game.support.get(&f).copied());
            let color = if color == t.warning { t.warning } else { t.accent };
            let name = container(text(format!("{}: {}", f.label(), state.to_lowercase())).size(12)).padding([4, 8]).style(t.tile());
            r.push(tooltip(style::icon(feature_icon(f), 17.0, color), name, tooltip::Position::Top))
        });
        used.wrap().into()
    }

    fn game_row<'a>(&self, game: &GameRef) -> Element<'a, Message> {
        let t = self.t;
        let chosen = self.games.chosen.as_ref().is_some_and(|g| g.name == game.name);
        let known = self.games.known(game).map(|(g, _)| g);
        let under = self.uses(known, if chosen { t.text } else { t.muted });
        // Steam keeps covers only of the user's games.
        let picture = self.games.shelf == Shelf::Mine || self.covers.key.is_some();
        let badge = self.is_running(game).then(|| self.pill("aberto", t.success));
        self.game_card(game, picture, chosen, under, badge, Message::Games(GamesMessage::Select(game.clone())))
    }

    pub(super) fn is_running(&self, game: &GameRef) -> bool {
        self.active_game.as_ref().is_some_and(|(appid, _)| game.appid.as_ref() == Some(appid))
    }

    /// A filter that is on or off; the mark says it besides the colour.
    fn chip<'a>(&self, feature: Feature) -> Element<'a, Message> {
        let t = self.t;
        let on = self.games.features.contains(&feature);
        // The picture is the one the list shows, so the filters explain it.
        let mark = if on { style::icon("check", 15.0, t.on_fill) } else { style::icon(feature_icon(feature), 15.0, t.muted) };
        button(row![mark].push(text(feature.short()).size(13)).spacing(6).align_y(Alignment::Center))
            .padding([6, 13])
            .style(t.chip(on))
            .on_press(Message::Games(GamesMessage::Toggle(feature)))
            .into()
    }

    pub(super) fn jogos(&self) -> Element<'_, Message> {
        let t = self.t;
        let bar = row![
            self.search_field("Buscar jogo…", &self.games.search, |x| Message::Games(GamesMessage::Search(x))),
            self.segmented(vec![(Shelf::Mine, "Meus jogos"), (Shelf::All, "Todos")], &self.games.shelf, |x| Message::Games(GamesMessage::Show(x))),
        ]
        .spacing(12)
        .align_y(Alignment::Center);
        let clear = (!self.games.features.is_empty()).then(|| {
            button(text("Limpar filtros").size(13)).padding([3, 10]).style(t.ghost()).on_press(Message::Games(GamesMessage::ClearFilters))
        });
        let chips = Feature::ALL.into_iter().fold(row![].spacing(8), |r, f| r.push(self.chip(f))).wrap();
        let (games, count) = self.games.found(&self.installed);
        let label = match count {
            1 => "1 jogo".to_string(),
            n => format!("{} jogos", thousands(n)),
        };
        // As high with the button as without it, so that the page stays put.
        let found = row![text(label).size(13).font(style::SEMIBOLD).color(t.muted)].push_maybe(clear).spacing(8).height(26).align_y(Alignment::Center);

        let detail: Element<'_, Message> = match &self.games.chosen {
            None => container(text("Escolha um jogo na lista para ver o que ele usa do controle.").size(14).color(t.muted)).padding([40, 0]).center_x(Length::Fill).into(),
            Some(game) => self.game_detail(game),
        };
        let columns = row![
            container(self.game_list(&games, count)).width(Length::FillPortion(5)),
            container(detail).padding(20).width(Length::FillPortion(8)).style(t.card()),
        ]
        .spacing(14);
        let problem = self.games.library_error.as_ref().map(|e| self.notice(e, t.danger));
        column![].push_maybe(problem).push(bar).push(chips).push(column![found, columns].spacing(6)).spacing(14).into()
    }

    fn game_list<'a>(&'a self, games: &[GameRef], count: usize) -> Element<'a, Message> {
        let t = self.t;
        let term = self.games.search.trim();
        let all = self.games.shelf == Shelf::All;
        let left = count.saturating_sub(games.len());
        let mut list = games.iter().fold(column![].spacing(8), |col, g| col.push(self.game_row(g)));
        if left > 0 {
            list = list.push(container(self.btn("Mostrar mais", None, ButtonKind::Secondary, Some(Message::Games(GamesMessage::More)))).padding([8, 0]).center_x(Length::Fill));
        }
        if count == 0 {
            let why = match (self.installed.is_empty(), all) {
                (true, false) => "Nenhum jogo da Steam instalado.",
                (_, false) => "Nenhum dos seus jogos corresponde à busca e aos filtros.",
                _ => "Nenhum jogo corresponde à busca e aos filtros.",
            };
            let way = if !all {
                Some(self.btn("Procurar em todos", None, ButtonKind::Secondary, Some(Message::Games(GamesMessage::Show(Shelf::All)))))
            } else {
                (!self.games.features.is_empty()).then(|| self.btn("Limpar filtros", None, ButtonKind::Secondary, Some(Message::Games(GamesMessage::ClearFilters))))
            };
            list = list.push(column![text(why).size(14).color(t.muted)].push_maybe(way).spacing(12).padding([10, 0]));
        }
        // The store knows games that the wiki does not, but not what they use.
        if all && !term.is_empty() && self.games.features.is_empty() {
            match self.games.only_in_store(&self.installed) {
                None => {
                    let label = if self.games.asking_store { "Buscando na Steam…" } else { "Buscar na Steam" };
                    let ask = self.btn(label, Some("search"), ButtonKind::Secondary, (!self.games.asking_store).then_some(Message::Games(GamesMessage::StoreSearch)));
                    list = list.push(container(ask).padding([8, 0]).center_x(Length::Fill));
                }
                Some(found) if found.is_empty() => {
                    list = list.push(container(text("A Steam não tem outros jogos com esse nome.").size(13).color(t.muted)).padding([8, 10]));
                }
                Some(found) => {
                    list = found.iter().fold(list.push(text("Só na Steam").size(12).font(style::SEMIBOLD).color(t.muted)), |col, g| col.push(self.game_row(g)));
                }
            }
        }
        // Scrolls by itself: far down a long page, the details would be out
        // of sight.
        let list = scrollable(container(list).padding(iced::Padding { right: 14.0, ..iced::Padding::ZERO })).id(game_scroll()).on_scroll(|v| Message::Games(GamesMessage::Scrolled(v.absolute_offset().y)));
        container(list).max_height(GAME_LIST).into()
    }

    /// The answer to what the page is for, in a sentence.
    fn verdict(&self, known: Option<&games::Game>) -> (&'static str, Color, String) {
        let t = self.t;
        let Some(game) = known else {
            return ("info", t.muted, "O PCGamingWiki não tem registro deste jogo. Isso não quer dizer que ele não tenha suporte.".into());
        };
        let main = [Feature::Triggers, Feature::Haptics];
        let manual = main.iter().any(|f| game.support.get(f) == Some(&Support::Manual));
        let what = match main.map(|f| game.has(f)) {
            [true, true] => "Usa os gatilhos adaptativos e o haptic feedback",
            [true, false] => "Usa os gatilhos adaptativos",
            [false, true] => "Usa o haptic feedback",
            _ => {
                let without = main.iter().all(|f| game.support.get(f) == Some(&Support::No));
                let rest = if without { "não usa gatilhos adaptativos nem haptic feedback" } else { "não há registro de gatilhos adaptativos nem de haptic feedback" };
                return if game.has(Feature::Controller) {
                    ("gamepad-2", t.accent, format!("Aceita o controle PlayStation, mas {rest}."))
                } else {
                    let mut rest = rest.to_string();
                    rest.replace_range(..1, "N");
                    ("info", t.muted, format!("{rest}."))
                };
            }
        };
        if manual {
            ("triangle-alert", t.warning, format!("{what}, com ajuste manual."))
        } else {
            ("circle-check", t.success, format!("{what}."))
        }
    }

    /// How a feature is supported: its mark, colour and words.
    fn support_state(&self, support: Option<Support>) -> (Option<&'static str>, Color, &'static str) {
        let t = self.t;
        match support {
            Some(Support::Native) => (Some("check"), t.success, "Nativo"),
            Some(Support::AlwaysOn) => (Some("check"), t.success, "Sempre ligado"),
            Some(Support::Limited) => (Some("triangle-alert"), t.warning, "Limitado"),
            Some(Support::Manual) => (Some("triangle-alert"), t.warning, "Com ajuste manual"),
            Some(Support::No) => (Some("x"), t.muted, "Não tem"),
            None => (None, t.muted, "Sem registro"),
        }
    }

    fn feature_tile<'a>(&self, feature: Feature, support: Option<Support>) -> Element<'a, Message> {
        let t = self.t;
        let (mark, color, state) = self.support_state(support);
        let has = support.is_some_and(|s| s != Support::No);
        let state = row![].push_maybe(mark.map(|m| style::icon(m, 13.0, color))).push(text(state).size(12).color(t.pill_ink(color))).spacing(5).align_y(Alignment::Center);
        self.state_tile(feature_icon(feature), feature.label(), state, has)
    }

    /// What to do on Linux for the game to use the controller in full.
    fn on_linux<'a>(&self, game: &GameRef, data: Option<&games::Game>) -> Option<Element<'a, Message>> {
        let t = self.t;
        // With a version for Linux there is no Proton to choose.
        if data.is_some_and(|g| g.systems.iter().any(|s| s == "Linux")) {
            return None;
        }
        let entry = game.appid.as_deref().and_then(|a| self.games.linux.get(a));
        let tweaks = entry.map_or(&[][..], |e| &e.ge);
        let full = data.is_some_and(|g| g.has(Feature::Triggers) || g.has(Feature::Haptics));
        if !full && entry.is_none() {
            return None;
        }
        let mut lines: Vec<(&str, Color, String)> = Vec::new();
        let used = game.appid.as_ref().and_then(|a| self.games.protons.get(a)).filter(|_| full);
        let fit = used.map(|v| linux::fit(v, entry.and_then(|e| e.since.as_deref())));
        if let (Some(version), Some(fit)) = (used, fit) {
            let what = format!("Neste PC, ele rodou por último com o {}", linux::proton_name(version));
            lines.push(match fit {
                Fit::Good => ("circle-check", t.success, format!("{what}, que leva gatilhos e haptics no cabo e no Bluetooth.")),
                Fit::GoodByCable => ("circle-check", t.success, format!("{what}, que leva gatilhos e haptics no cabo ou com o DS5Dongle.")),
                Fit::Old => ("triangle-alert", t.warning, format!("{what}, que é antigo para isso. Instale um mais novo.")),
                Fit::Unsure => ("triangle-alert", t.warning, format!("{what}, que pode não levar os haptics. Troque nas propriedades do jogo, em Compatibilidade.")),
            });
        }
        // What to use, unless it is what is used.
        if full && !matches!(fit, Some(Fit::Good | Fit::GoodByCable)) {
            lines.push(("check", t.success, format!("Use o GE-Proton {} ou mais novo, no cabo ou no Bluetooth. O Proton-CachyOS também serve, no cabo ou com o DS5Dongle.", self.games.linux.ge_proton)));
        }
        if full || !tweaks.is_empty() {
            lines.push(("check", t.success, "Desligue o Steam Input nas propriedades do jogo, na Steam.".into()));
        }
        let since = entry.and_then(|e| e.since.as_ref()).map(|v| format!(" desde a versão {v}")).unwrap_or_default();
        for tweak in tweaks {
            lines.push(("info", t.accent, match tweak {
                Tweak::Haptics => format!("O GE-Proton já faz o ajuste de haptics deste jogo{since}."),
                Tweak::DualShock4 => {
                    let mods = if full { " Para usar um mod de gatilhos, ponha PROTON_SONY_DUALSENSE_AS_DUALSHOCK4=0 nas opções de lançamento." } else { "" };
                    format!("O GE-Proton mostra o DualSense a este jogo como um DualShock 4: os botões ficam certos, mas sem gatilhos adaptativos nem haptics.{mods}")
                }
                Tweak::Edge => "O GE-Proton mostra o DualSense Edge a este jogo como um DualSense comum.".into(),
                Tweak::OnePad => "O GE-Proton já evita que este jogo veja o controle duas vezes.".into(),
            }));
        }
        if let (true, Some(v)) = (tweaks.is_empty(), entry.and_then(|e| e.since.as_ref())) {
            lines.push(("triangle-alert", t.warning, format!("Prefira o GE-Proton {v} ou mais novo: versões anteriores tiveram problemas com o controle neste jogo.")));
        }
        if let Some(r) = entry.and_then(|e| e.report.as_ref()) {
            let proton = r.proton.as_ref().map(|p| format!(", com {p}")).unwrap_or_default();
            lines.push(("list", t.muted, format!("Relato de {}{proton}: {}", r.when(), r.text)));
        }
        let steps = lines.into_iter().fold(column![].spacing(8), |col, (mark, color, line)| {
            col.push(row![container(style::icon(mark, 15.0, color)).padding([2, 0]), text(line).size(13).width(Length::Fill)].spacing(10))
        });
        let page = game.appid.as_deref().and_then(linux::reports_page);
        let more = page.map(|url| self.btn("Ver no ProtonDB", None, ButtonKind::Ghost, Some(Message::Games(GamesMessage::OpenSource(url)))));
        let title = row![text("No Linux").size(14).font(style::SEMIBOLD).width(Length::Fill)].push_maybe(more).align_y(Alignment::Center);
        Some(container(column![title, steps].spacing(8)).padding([10, 14]).width(Length::Fill).style(t.tile()).into())
    }

    fn game_detail<'a>(&'a self, game: &'a GameRef) -> Element<'a, Message> {
        let t = self.t;
        let known = self.games.known(game);
        let data = known.map(|(g, _)| g);

        let badge = self.is_running(game).then(|| self.pill("aberto agora", t.success));
        let mut col = column![self.game_head(game, badge, self.verdict(data))].spacing(16);
        if let Some((g, false)) = known {
            col = col.push(self.notice(format!("Os dados são de \"{}\". Outra edição pode ser diferente.", g.name), t.warning));
        }

        if let Some(g) = data {
            let grid = Feature::ALL.chunks(2).fold(column![].spacing(8), |col, pair| {
                col.push(pair.iter().fold(row![].spacing(8), |r, f| r.push(self.feature_tile(*f, g.support.get(f).copied()))))
            });
            col = col.push(grid);
            if g.has(Feature::Touchpad) {
                col = col.push(text("O touchpad vem da lista do DualShock 4.").size(12).color(t.muted));
            }
        }
        col = col.push_maybe(self.on_linux(game, data));

        if self.installed.iter().any(|g| g.name == game.name) {
            let saved = self.service.profile(&game.name).is_some();
            let auto = self.snapshot.settings.auto_profiles;
            let state = match (saved, auto) {
                (true, true) => "O perfil salvo é aplicado quando o jogo abre.",
                (true, false) => "Há um perfil salvo; ele é aplicado à mão.",
                _ => "Guarda a luz, os gatilhos e o modo do controle para este jogo.",
            };
            let open = self.btn(if saved { "Ver perfil" } else { "Criar perfil" }, None, ButtonKind::Secondary, Some(Message::Profiles(ProfilesMessage::Open(game.name.clone()))));
            col = col.push(self.setting("Perfil", Some(state.into()), open));
        }

        let mut rows = Vec::new();
        let mut fact = |label: &'static str, value: String| {
            let value = container(text(value).size(14).color(t.muted)).max_width(320);
            rows.push(self.setting(label, None, value));
        };
        if let Some(g) = data {
            if let Some(modes) = games::connections(&g.trigger_modes) {
                fact("Conexão para os gatilhos", modes);
            }
            if let Some(modes) = games::connections(&g.connection) {
                fact("Conexão do controle", modes);
            }
            if !g.models.is_empty() {
                fact("Controles reconhecidos", g.models.join(", "));
            }
        }
        if let Some(appid) = &game.appid {
            let pad = match self.games.pads.get(appid) {
                Some(p) => match (p.usb, p.bluetooth) {
                    (true, true) => "cabo e Bluetooth",
                    (true, false) => "cabo",
                    (false, true) => "Bluetooth",
                    _ => "não informado",
                },
                None if self.games.pads_error.is_some() => "a Steam não respondeu",
                None => "consultando…",
            };
            fact("DualSense, segundo a Steam", pad.into());
        }
        if let Some(g) = data.filter(|g| !g.systems.is_empty()) {
            fact("Sistemas", g.systems.join(", "));
        }
        if !rows.is_empty() {
            col = col.push(self.rows(rows));
        }

        if let Some(g) = data {
            let date = self.games.library.date.split('-').rev().collect::<Vec<_>>().join("/");
            let pictures = if self.covers.key.is_some() { " Capas do SteamGridDB." } else { "" };
            let credit = text(format!("Dados do PCGamingWiki de {date}, adaptados. Licença CC BY-NC-SA 3.0. Linux: GE-Proton e ProtonDB (ODbL).{pictures}")).size(12).color(t.muted).width(Length::Fill);
            let page = g.page().map(|url| self.btn("Ver no PCGamingWiki", None, ButtonKind::Ghost, Some(Message::Games(GamesMessage::OpenSource(url)))));
            col = col.push(row![credit].push_maybe(page).spacing(12).align_y(Alignment::Center));
        }
        col.into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn game(name: &str, appid: &str) -> GameRef {
        GameRef { name: name.into(), appid: Some(appid.into()) }
    }

    /// The real library, with two games installed: one it has, one it has not.
    fn state() -> (State, Vec<GameRef>) {
        let library = Library::load(&PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/pcgamingwiki/games.json")).unwrap();
        (State { library, ..State::default() }, vec![game("SILENT HILL 2", "2124490"), game("Jogo sem registro", "1")])
    }

    fn names(games: &[GameRef]) -> Vec<&str> {
        games.iter().map(|g| g.name.as_str()).collect()
    }

    #[test]
    fn my_games_obey_the_search_and_the_filters() {
        let (mut s, mine) = state();
        assert_eq!(s.found(&mine).1, 2);
        s.search = "silent".into();
        assert_eq!(names(&s.found(&mine).0), ["SILENT HILL 2"]);
        s.search.clear();
        s.features.insert(Feature::Haptics);
        assert_eq!(names(&s.found(&mine).0), ["SILENT HILL 2"], "nothing is known of the other");
    }

    #[test]
    fn an_installed_game_takes_the_place_of_the_one_in_the_library() {
        let (mut s, mine) = state();
        s.shelf = Shelf::All;
        s.search = "silent hill 2".into();
        let found = names(&s.found(&mine).0).into_iter().filter(|n| n.eq_ignore_ascii_case("silent hill 2")).map(str::to_string).collect::<Vec<_>>();
        assert_eq!(found, ["SILENT HILL 2"], "once, as Steam writes it");
        // The one the library does not have is still listed.
        s.search = "sem registro".into();
        assert_eq!(names(&s.found(&mine).0), ["Jogo sem registro"]);
    }

    #[test]
    fn the_list_is_cut_but_the_count_is_not() {
        let (mut s, _) = state();
        s.shelf = Shelf::All;
        let (list, count) = s.found(&[]);
        assert_eq!(list.len(), MORE_GAMES);
        assert!(count > 3000, "{count}");
    }

    #[test]
    fn the_store_adds_only_what_is_new_and_was_asked() {
        let (mut s, mine) = state();
        s.search = "silent".into();
        assert_eq!(s.only_in_store(&mine), None, "never asked");
        s.store = Some(("silent".into(), vec![game("SILENT HILL 2", "2124490"), game("Silent Coisa Nova", "2")]));
        assert_eq!(names(&s.only_in_store(&mine).unwrap()), ["Silent Coisa Nova"]);
        s.search = "outra".into();
        assert_eq!(s.only_in_store(&mine), None, "the search changed");
    }
}
