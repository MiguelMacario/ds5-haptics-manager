//! Covers: from SteamGridDB with the user's key, or else the ones Steam keeps.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use ds5_service::{covers, paths};
use iced::widget::{container, image, text};
use iced::{Element, Task};

use crate::style;
use super::{App, Message, Page, blocking, open_page};
use super::jogos::{GAME_LIST, GAME_ROW, Shelf};

/// The list must rest this long before covers are asked for: not at every
/// letter, nor for what only scrolls by.
const COVERS_REST: Duration = Duration::from_millis(400);

#[derive(Debug, Clone)]
pub enum CoversMessage {
    Loaded(Vec<String>, Result<BTreeMap<String, PathBuf>, String>),
    KeyInput(String),
    SaveKey,
    KeyChecked(Result<String, String>),
    ForgetKey,
    OpenKeyPage,
}

pub(super) struct State {
    /// Those that Steam keeps, by the name of the game.
    pub(super) steam: BTreeMap<String, PathBuf>,
    /// The user's key of SteamGridDB, and what is being typed.
    pub(super) key: Option<String>,
    pub(super) key_text: String,
    pub(super) checking_key: bool,
    /// Its covers, by appid.
    grid: BTreeMap<String, PathBuf>,
    /// Games not to ask about again: they have no cover, or it did not come.
    asked: BTreeSet<String>,
    /// What is on the screen changed then, and its covers were not asked yet.
    pub(super) due: Option<Instant>,
    asking: bool,
}

impl State {
    /// With the key and the covers that are on the disk.
    pub(super) fn load() -> State {
        let (grid, asked) = covers::cached(&paths::covers_dir());
        State {
            steam: BTreeMap::new(),
            key: covers::load_key(&paths::grid_key_file()),
            key_text: String::new(),
            checking_key: false,
            grid,
            asked,
            due: None,
            asking: false,
        }
    }
}

impl App {
    pub(super) fn update_covers(&mut self, message: CoversMessage) -> Task<Message> {
        match message {
            CoversMessage::Loaded(asked, result) => {
                self.covers.asking = false;
                match result {
                    Ok(covers) => {
                        self.covers.asked.extend(asked);
                        self.covers.grid.extend(covers);
                        // The list may have moved meanwhile.
                        self.covers.due = Some(Instant::now());
                    }
                    // Asked again when the list moves, not without end.
                    Err(e) => self.toast_result(Err(e)),
                }
                Task::none()
            }
            CoversMessage::KeyInput(t) => {
                self.covers.key_text = t;
                Task::none()
            }
            CoversMessage::SaveKey if self.covers.checking_key || self.covers.key_text.trim().is_empty() => Task::none(),
            CoversMessage::SaveKey => {
                self.covers.checking_key = true;
                let key = self.covers.key_text.trim().to_string();
                let save = move || {
                    covers::check_key(&key)?;
                    covers::save_key(&paths::grid_key_file(), &key)?;
                    Ok(key)
                };
                blocking(save, |x| Message::Covers(CoversMessage::KeyChecked(x)))
            }
            CoversMessage::KeyChecked(result) => {
                self.covers.checking_key = false;
                if let Ok(key) = &result {
                    self.covers.key = Some(key.clone());
                    self.covers.key_text.clear();
                    (self.covers.grid, self.covers.asked) = covers::cached(&paths::covers_dir());
                }
                self.toast_result(result.map(|_| "Chave salva. As capas vêm do SteamGridDB.".into()));
                Task::none()
            }
            CoversMessage::ForgetKey => {
                let r = covers::forget_key(&paths::grid_key_file());
                if r.is_ok() {
                    self.covers.key = None;
                }
                self.toast_result(r.map(|()| "Chave apagada deste computador.".into()));
                Task::none()
            }
            CoversMessage::OpenKeyPage => {
                open_page(covers::KEY_PAGE.into());
                Task::none()
            }
        }
    }

    /// Asks SteamGridDB for the covers on the screen that are not here yet,
    /// one request at a time.
    pub(super) fn ask_covers(&mut self) -> Task<Message> {
        let (Some(key), false) = (self.covers.key.clone(), self.covers.asking) else { return Task::none() };
        if !self.covers.due.is_some_and(|since| since.elapsed() >= COVERS_REST) {
            return Task::none();
        }
        self.covers.due = None;
        let shown = match self.page {
            Page::Jogos => {
                let mut list = self.games.found(&self.installed).0;
                if self.games.shelf == Shelf::All {
                    list.extend(self.games.only_in_store(&self.installed).unwrap_or_default());
                }
                // One screen, and a little of what comes before and after.
                let first = (self.games.offset / GAME_ROW) as usize;
                let some = (GAME_LIST / GAME_ROW) as usize + 6;
                self.games.chosen.iter().cloned().chain(list.into_iter().skip(first.saturating_sub(2)).take(some)).collect()
            }
            Page::Perfis => self.installed.clone(),
            _ => Vec::new(),
        };
        let mut seen = BTreeSet::new();
        let missing = |a: &String| !self.covers.grid.contains_key(a) && !self.covers.asked.contains(a) && seen.insert(a.clone());
        let asked: Vec<String> = shown.into_iter().filter_map(|g| g.appid).filter(missing).take(covers::AT_ONCE).collect();
        if asked.is_empty() {
            return Task::none();
        }
        self.covers.asking = true;
        let appids = asked.clone();
        blocking(move || covers::fetch(&key, &appids, &paths::covers_dir()), move |r| Message::Covers(CoversMessage::Loaded(asked.clone(), r)))
    }

    /// The cover from SteamGridDB, or else the one Steam keeps.
    pub(super) fn cover_path(&self, name: &str, appid: Option<&String>) -> Option<&PathBuf> {
        let grid = appid.filter(|_| self.covers.key.is_some()).and_then(|a| self.covers.grid.get(a));
        grid.or_else(|| self.covers.steam.get(name))
    }

    /// The game's cover, or its first letters.
    pub(super) fn cover<'a>(&self, name: &str, appid: Option<&String>, width: u16) -> Element<'a, Message> {
        match self.cover_path(name, appid) {
            Some(path) => image(image::Handle::from_path(path)).width(width).into(),
            None => container(text(name.chars().take(2).collect::<String>().to_uppercase()).size(12).font(style::SEMIBOLD))
                .width(width)
                .height(width * 3 / 2)
                .center_x(width)
                .center_y(width * 3 / 2)
                .style(self.t.tile())
                .into(),
        }
    }
}
