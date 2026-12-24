//! Which games use the DualSense, and what of it.
//!
//! Two sources that complete each other:
//! - PCGamingWiki, in a file that comes with the app
//!   (`assets/pcgamingwiki/games.json`, made by `tools/pcgw/build.py`). The
//!   wiki answers browsers only, so the app does not ask it. That content is
//!   CC BY-NC-SA 3.0: it stays a file of its own, never inside the binary.
//! - The Steam store, which says whether a game takes the DualSense over
//!   USB and Bluetooth, but nothing about triggers or haptics.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::process::Command;

use serde::Deserialize;
use serde_json::{json, Value};

const WIKI: &str = "https://www.pcgamingwiki.com/wiki/";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Feature {
    Triggers,
    Haptics,
    LightBar,
    Motion,
    /// The wiki's list is about the DualShock 4.
    Touchpad,
    /// Voice commands, with any microphone.
    Microphone,
    /// PlayStation buttons drawn on the screen.
    Prompts,
    /// Takes a PlayStation controller without Steam Input.
    Controller,
}

impl Feature {
    pub const ALL: [Feature; 8] = [
        Feature::Triggers, Feature::Haptics, Feature::LightBar, Feature::Motion,
        Feature::Touchpad, Feature::Microphone, Feature::Prompts, Feature::Controller,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Feature::Triggers => "Gatilhos adaptativos",
            Feature::Haptics => "Haptic feedback",
            Feature::LightBar => "Barra de luz",
            Feature::Motion => "Sensores de movimento",
            Feature::Touchpad => "Touchpad",
            Feature::Microphone => "Comandos de voz",
            Feature::Prompts => "Botões PlayStation",
            Feature::Controller => "Controle PlayStation",
        }
    }

    /// For filters and lists.
    pub fn short(self) -> &'static str {
        match self {
            Feature::Triggers => "Gatilhos",
            Feature::Haptics => "Haptics",
            Feature::LightBar => "Barra de luz",
            Feature::Motion => "Movimento",
            Feature::Touchpad => "Touchpad",
            Feature::Microphone => "Voz",
            Feature::Prompts => "Botões PS",
            Feature::Controller => "Controle PS",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Support {
    Native,
    Limited,
    AlwaysOn,
    /// Works after a mod or another manual step.
    Manual,
    No,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Game {
    pub name: String,
    /// Its page on the wiki, when the name does not give it; empty if it has
    /// none.
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    pub systems: Vec<String>,
    /// What the wiki knows; a feature that is not here is unknown.
    pub support: BTreeMap<Feature, Support>,
    /// The game's Steam appid first, then the ones of its extras.
    #[serde(default)]
    pub appids: Vec<u32>,
    /// The PlayStation controllers it knows by itself.
    #[serde(default)]
    pub models: Vec<String>,
    /// How those controllers may be connected, as the wiki writes it.
    #[serde(default)]
    pub connection: Vec<String>,
    /// The same, for the adaptive triggers.
    #[serde(default)]
    pub trigger_modes: Vec<String>,
}

impl Game {
    pub fn has(&self, feature: Feature) -> bool {
        self.support.get(&feature).is_some_and(|s| *s != Support::No)
    }

    /// Its page on the wiki.
    pub fn page(&self) -> Option<String> {
        match &self.url {
            None => Some(page_url(&self.name)),
            Some(url) => is_wiki_page(url).then(|| url.clone()),
        }
    }
}

/// `["Wired", "Wireless (Bluetooth)"]` -> `"cabo e Bluetooth"`.
pub fn connections(modes: &[String]) -> Option<String> {
    let mut names: Vec<&str> = Vec::new();
    for mode in modes {
        let name = match mode.to_lowercase().as_str() {
            "wired" | "usb" | "wired (usb)" => "cabo",
            "wireless (bluetooth)" | "bluetooth" => "Bluetooth",
            "wireless (dualshock 4 usb wireless adapter)" => "adaptador sem fio do DualShock 4",
            _ => mode,
        };
        if !names.contains(&name) {
            names.push(name);
        }
    }
    let (last, rest) = names.split_last()?;
    Some(if rest.is_empty() { last.to_string() } else { format!("{} e {last}", rest.join(", ")) })
}

/// The games the wiki knows about, in alphabetical order.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Library {
    /// When the wiki was read (`YYYY-MM-DD`).
    #[serde(default)]
    pub date: String,
    games: Vec<Game>,
    /// Normalized names, in the order of `games`.
    #[serde(skip)]
    keys: Vec<String>,
    /// Places in `games`: the page asks for every game on each redraw.
    #[serde(skip)]
    by_key: HashMap<String, usize>,
    #[serde(skip)]
    by_key_without_year: HashMap<String, usize>,
    /// `None` for an appid that several pages have ("Doom + Doom II"): it
    /// says nothing.
    #[serde(skip)]
    by_appid: HashMap<u32, Option<usize>>,
}

impl Library {
    pub fn load(path: &Path) -> Result<Library, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("Não foi possível ler {}: {e}", path.display()))?;
        Library::parse(&text).map_err(|e| format!("{} está danificado: {e}", path.display()))
    }

    fn parse(text: &str) -> Result<Library, String> {
        let mut library: Library = serde_json::from_str(text).map_err(|e| e.to_string())?;
        for (i, game) in library.games.iter().enumerate() {
            let key = normal(&game.name);
            library.by_key.entry(key.clone()).or_insert(i);
            library.by_key_without_year.entry(without_year(&key).to_string()).or_insert(i);
            for appid in &game.appids {
                library.by_appid.entry(*appid).and_modify(|place| *place = place.filter(|p| *p == i)).or_insert(Some(i));
            }
            library.keys.push(key);
        }
        Ok(library)
    }

    /// The game, and whether it is surely this one: by its name, then by its
    /// appid (the name may be another one on Steam). Else, one whose name
    /// differs only by the edition or the year.
    pub fn find(&self, name: &str, appid: Option<&str>) -> Option<(&Game, bool)> {
        let key = normal(name);
        let by_appid = || appid.and_then(|a| a.parse().ok()).and_then(|a: u32| *self.by_appid.get(&a)?);
        if let Some(i) = self.by_key.get(&key).copied().or_else(by_appid) {
            return Some((&self.games[i], true));
        }
        let base = without_edition(&key);
        let near = self.by_key.get(base).or_else(|| self.by_key_without_year.get(base))?;
        Some((&self.games[*near], false))
    }

    /// The appids of the games that drive the adaptive triggers themselves.
    pub fn with_own_triggers(&self) -> std::collections::HashSet<u32> {
        let own = |g: &&Game| matches!(g.support.get(&Feature::Triggers), Some(Support::Native | Support::AlwaysOn));
        self.games.iter().filter(own).flat_map(|g| g.appids.iter().copied()).collect()
    }

    pub fn is_empty(&self) -> bool {
        self.games.is_empty()
    }

    /// Every game with its normalized name.
    pub fn entries(&self) -> impl Iterator<Item = (&str, &Game)> {
        self.keys.iter().map(String::as_str).zip(&self.games)
    }
}

/// `"Marvel's Spider-Man™ 2"` -> `"marvels spider man 2"`.
pub fn normal(name: &str) -> String {
    let kept: String = name
        .to_lowercase()
        .chars()
        .filter(|c| !matches!(c, '\'' | '’' | '™' | '®' | '©'))
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect();
    kept.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn without_edition(key: &str) -> &str {
    const EDITIONS: [&str; 10] = [
        " game of the year edition", " goty edition", " definitive edition", " complete edition", " ultimate edition",
        " deluxe edition", " enhanced edition", " special edition", " directors cut", " remastered",
    ];
    EDITIONS.iter().find_map(|e| key.strip_suffix(e)).unwrap_or(key)
}

/// The wiki tells games of the same name apart by year: "Tomb Raider (2013)".
fn without_year(key: &str) -> &str {
    match key.rsplit_once(' ') {
        Some((rest, year)) if year.len() == 4 && (year.starts_with("19") || year.starts_with("20")) && year.bytes().all(|b| b.is_ascii_digit()) => rest,
        _ => key,
    }
}

/// The address of the page with this title.
fn page_url(title: &str) -> String {
    let path = title.replace('%', "%25").replace('?', "%3F").replace('#', "%23").replace('"', "%22").replace(' ', "_");
    format!("{WIKI}{path}")
}

pub fn is_wiki_page(url: &str) -> bool {
    url.starts_with(WIKI)
}

// --------------------------------------------------------------------- Steam

/// What the store says about controllers.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Pad {
    pub usb: bool,
    pub bluetooth: bool,
    pub full: bool,
    pub partial: bool,
}

/// GET with curl, like the other tools the app calls; no HTTP library.
fn get(url: &str, params: &[(&str, &str)]) -> Result<Value, String> {
    let mut curl = Command::new("curl");
    curl.args(["--silent", "--fail", "--get", "--proto", "=https", "--max-time", "15", "--max-filesize", "10000000"]);
    for (key, value) in params {
        curl.arg("--data-urlencode").arg(format!("{key}={value}"));
    }
    let out = curl.arg(url).output().map_err(|e| format!("Não foi possível usar o curl: {e}"))?;
    if !out.status.success() {
        return Err("A Steam não respondeu. Confira a internet e tente de novo.".into());
    }
    serde_json::from_slice(&out.stdout).map_err(|_| "A Steam respondeu algo que o app não entende.".into())
}

/// `{appid: controllers}`, only for games (no DLC, no soundtracks).
fn pads_from(answer: &Value) -> BTreeMap<String, Pad> {
    let items = answer["response"]["store_items"].as_array().into_iter().flatten();
    items
        // 0 is a game; 14 is an edition sold inside another (Metro Exodus).
        .filter(|item| item["success"] == 1 && matches!(item["type"].as_u64(), Some(0 | 14)))
        .filter_map(|item| {
            let ids: Vec<u64> = item["categories"]["controller_categoryids"].as_array().into_iter().flatten().filter_map(Value::as_u64).collect();
            let has = |id| ids.contains(&id);
            Some((item["appid"].as_u64()?.to_string(), Pad { usb: has(57), bluetooth: has(58), full: has(28), partial: has(18) }))
        })
        .collect()
}

pub fn steam_pads(appids: &[String]) -> Result<BTreeMap<String, Pad>, String> {
    let mut pads = BTreeMap::new();
    for some in appids.chunks(50) {
        let ids: Vec<Value> = some.iter().filter_map(|a| a.parse::<u32>().ok()).map(|a| json!({ "appid": a })).collect();
        if ids.is_empty() {
            continue;
        }
        let input = json!({
            "ids": ids,
            "context": { "language": "brazilian", "country_code": "BR" },
            "data_request": { "include_categories": true },
        });
        let answer = get("https://api.steampowered.com/IStoreBrowseService/GetItems/v1/", &[("input_json", &input.to_string())])?;
        pads.extend(pads_from(&answer));
    }
    Ok(pads)
}

/// Games in the store that match `term`: `(appid, name, controllers)`.
pub fn steam_search(term: &str) -> Result<Vec<(String, String, Pad)>, String> {
    let answer = get("https://store.steampowered.com/api/storesearch/", &[("term", term), ("l", "brazilian"), ("cc", "BR")])?;
    let found: Vec<(String, String)> = answer["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|i| Some((i["id"].as_u64()?.to_string(), i["name"].as_str()?.to_string())))
        .collect();
    let pads = steam_pads(&found.iter().map(|(id, _)| id.clone()).collect::<Vec<_>>())?;
    Ok(found.into_iter().filter_map(|(id, name)| pads.get(&id).map(|&pad| (id, name, pad))).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn library() -> Library {
        Library::parse(
            r#"{"date": "2026-12-24", "games": [
                {"name": "Assassin's Creed?", "support": {"triggers": "native", "haptics": "no", "prompts": "manual"},
                 "appids": [10, 11], "trigger_modes": ["Wired"], "connection": ["Wired", "Wireless (Bluetooth)"]},
                {"name": "Par A", "support": {"prompts": "always_on"}, "appids": [20], "url": ""},
                {"name": "Par B", "support": {"prompts": "limited"}, "appids": [20], "url": "https://example.com/"},
                {"name": "The Witcher 3: Wild Hunt", "support": {"light_bar": "native"}},
                {"name": "Tomb Raider (2013)", "support": {"controller": "native"}}
            ]}"#,
        )
        .unwrap()
    }

    #[test]
    fn a_game_says_what_it_has() {
        let l = library();
        let game = l.find("assassins creed", None).unwrap().0;
        assert!(game.has(Feature::Triggers) && !game.has(Feature::Haptics) && !game.has(Feature::Motion));
        assert_eq!(connections(&game.trigger_modes).as_deref(), Some("cabo"));
        assert_eq!(connections(&game.connection).as_deref(), Some("cabo e Bluetooth"));
        assert_eq!(connections(&[]), None);
        assert_eq!(game.page().as_deref(), Some("https://www.pcgamingwiki.com/wiki/Assassin's_Creed%3F"));
        // Without a page, and with one that is not the wiki's.
        assert!(l.find("Par A", None).unwrap().0.page().is_none() && l.find("Par B", None).unwrap().0.page().is_none());
    }

    #[test]
    fn another_edition_is_found_but_not_taken_for_the_same() {
        let l = library();
        let found = |name: &str, appid| l.find(name, appid).map(|(g, same)| (g.name.as_str(), same));
        assert_eq!(found("THE WITCHER® 3: Wild Hunt", None), Some(("The Witcher 3: Wild Hunt", true)));
        assert_eq!(found("The Witcher 3: Wild Hunt — Remastered", None), Some(("The Witcher 3: Wild Hunt", false)));
        assert_eq!(found("Tomb Raider", None), Some(("Tomb Raider (2013)", false)));
        // The appid finds it under another name, unless two pages share it.
        assert_eq!(found("AC", Some("10")), Some(("Assassin's Creed?", true)));
        assert_eq!(found("Par B", Some("20")), Some(("Par B", true)));
        assert!(found("Par", Some("20")).is_none() && found("AC", None).is_none());
    }

    #[test]
    fn the_file_that_comes_with_the_app_is_good() {
        let l = Library::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/pcgamingwiki/games.json")).unwrap();
        assert!(l.games.len() > 3000 && l.date.len() == 10, "{} {}", l.games.len(), l.date);
        for feature in Feature::ALL {
            assert!(l.entries().any(|(_, g)| g.has(feature)), "{feature:?}");
        }
        let names: Vec<String> = l.entries().map(|(_, g)| g.name.to_lowercase()).collect();
        assert!(names.is_sorted());
        assert!(l.find("Silent Hill 2", Some("2124490")).unwrap().0.has(Feature::Haptics));
    }

    #[test]
    fn the_store_answer_becomes_controllers() {
        let answer = json!({"response": {"store_items": [
            {"appid": 1, "success": 1, "type": 0, "categories": {"controller_categoryids": [28, 57, 58]}},
            {"appid": 2, "success": 1, "type": 0},
            {"appid": 3, "success": 1, "type": 4, "categories": {"controller_categoryids": [57]}},
            {"id": 9, "success": 15},
        ]}});
        let pads = pads_from(&answer);
        assert_eq!(pads.len(), 2);
        assert_eq!(pads["1"], Pad { usb: true, bluetooth: true, full: true, partial: false });
        assert_eq!(pads["2"], Pad::default());
        assert!(pads_from(&json!({})).is_empty());
    }
}
