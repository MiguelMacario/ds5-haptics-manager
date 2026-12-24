//! What a game asks for on Linux so that the DualSense works in full.
//!
//! No list of this exists. `assets/linux/games.json` puts together what
//! GE-Proton does by itself for some games (read from its source by
//! `tools/linux/build.py`) and what players told ProtonDB (summed up by
//! hand). It is under the ODbL, like ProtonDB's data, so it stays a file of
//! its own.

use std::collections::HashMap;
use std::path::Path;

use serde::Deserialize;

const REPORTS: &str = "https://www.protondb.com/app/";

/// What GE-Proton changes for a game without being asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tweak {
    /// The sound device that carries the haptics, as this game looks for it.
    Haptics,
    /// The game sees a DualShock 4.
    #[serde(rename = "dualshock4")]
    DualShock4,
    /// The game sees a common DualSense in place of an Edge.
    Edge,
    /// No second, virtual controller.
    OnePad,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Report {
    /// `YYYY-MM`.
    date: String,
    pub proton: Option<String>,
    pub text: String,
}

impl Report {
    /// `"agosto de 2026"`.
    pub fn when(&self) -> String {
        const MONTHS: [&str; 12] = ["janeiro", "fevereiro", "março", "abril", "maio", "junho", "julho", "agosto", "setembro", "outubro", "novembro", "dezembro"];
        let known = self.date.split_once('-').and_then(|(year, month)| Some((year, MONTHS.get(month.parse::<usize>().ok()?.checked_sub(1)?)?)));
        known.map_or_else(|| self.date.clone(), |(year, month)| format!("{month} de {year}"))
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Entry {
    #[serde(default)]
    pub ge: Vec<Tweak>,
    /// The first GE-Proton that is good for the game.
    pub since: Option<String>,
    pub report: Option<Report>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Linux {
    /// The GE-Proton that was read.
    pub ge_proton: String,
    /// By appid.
    games: HashMap<String, Entry>,
}

impl Linux {
    pub fn load(path: &Path) -> Result<Linux, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("Não foi possível ler {}: {e}", path.display()))?;
        serde_json::from_str(&text).map_err(|e| format!("{} está danificado: {e}", path.display()))
    }

    pub fn get(&self, appid: &str) -> Option<&Entry> {
        self.games.get(appid)
    }
}

/// Whether a Proton takes the triggers and the haptics to a game.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fit {
    /// Yes, on the cable and on Bluetooth.
    Good,
    /// Yes, on the cable or with the dongle.
    GoodByCable,
    /// A newer one of the same does.
    Old,
    /// Valve's: reports differ.
    Unsure,
}

/// GE-Proton that takes the haptics over Bluetooth too.
const GE_GOOD: (u32, u32) = (11, 13);
/// Proton-CachyOS went without the DualSense's patches from April to July.
const CACHYOS_GOOD: u32 = 20260702;

/// `since`: the first GE-Proton that is good for the game, if one is known.
pub fn fit(version: &str, since: Option<&str>) -> Fit {
    if let Some(ge) = version.strip_prefix("GE-Proton").and_then(ge_number) {
        let least = since.and_then(ge_number).map_or(GE_GOOD, |s| s.max(GE_GOOD));
        return if ge >= least { Fit::Good } else { Fit::Old };
    }
    if version.contains("cachyos") {
        let date = version.split('-').find_map(|p| p.parse::<u32>().ok().filter(|n| *n > 20_000_000));
        return if date.is_none_or(|d| d >= CACHYOS_GOOD) { Fit::GoodByCable } else { Fit::Old };
    }
    Fit::Unsure
}

/// `"11-19"` -> `(11, 19)`.
fn ge_number(text: &str) -> Option<(u32, u32)> {
    let (major, minor) = text.split_once('-')?;
    Some((major.parse().ok()?, minor.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()?))
}

/// A Proton as people call it: `"Proton-CachyOS 11.0 (20261204)"`.
pub fn proton_name(version: &str) -> String {
    let mut parts = version.split('-');
    match (parts.next(), parts.next(), parts.next()) {
        (Some("cachyos"), Some(v), Some(date)) => format!("Proton-CachyOS {v} ({date})"),
        (Some("experimental"), Some(v), _) => format!("Proton Experimental {v}"),
        (Some("proton"), Some(v), _) => format!("Proton {v}"),
        _ => version.replace("GE-Proton", "GE-Proton "),
    }
}

/// The page with what players say about the game.
pub fn reports_page(appid: &str) -> Option<String> {
    (!appid.is_empty() && appid.bytes().all(|b| b.is_ascii_digit())).then(|| format!("{REPORTS}{appid}"))
}

pub fn is_reports_page(url: &str) -> bool {
    url.starts_with(REPORTS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_that_comes_with_the_app_is_good() {
        let l = Linux::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/linux/games.json")).unwrap();
        assert!(l.ge_proton.starts_with("11-") && l.games.len() > 50);
        // Every entry says something, and every date can be read.
        for (appid, e) in &l.games {
            assert!(reports_page(appid).is_some());
            assert!(!e.ge.is_empty() || e.report.is_some(), "{appid}");
            assert!(e.report.as_ref().is_none_or(|r| r.when().contains(" de 20") && r.text.ends_with('.')), "{appid}");
        }
        let horizon = l.get("2420110").unwrap();
        assert_eq!((horizon.ge.as_slice(), horizon.since.as_deref()), ([Tweak::Haptics].as_slice(), Some("11-12")));
        assert_eq!(l.get("1174180").unwrap().ge, [Tweak::DualShock4]);
    }

    #[test]
    fn a_proton_is_judged_by_its_name() {
        assert_eq!((fit("GE-Proton11-19", None), fit("GE-Proton11-3", None), fit("GE-Proton12-1", None)), (Fit::Good, Fit::Old, Fit::Good));
        assert_eq!((fit("GE-Proton11-18", Some("11-19")), fit("GE-Proton11-13", Some("11-6"))), (Fit::Old, Fit::Good), "the game may ask for more, not for less");
        assert_eq!((fit("cachyos-11.0-20261204-slr", None), fit("cachyos-11.0-20260601", None)), (Fit::GoodByCable, Fit::Old));
        assert_eq!((fit("experimental-11.0-20261209-x86_64", None), fit("proton-11.0-1", None), fit("GE-Proton9-x", None)), (Fit::Unsure, Fit::Unsure, Fit::Unsure));
        let names = ["cachyos-11.0-20261204-slr", "GE-Proton11-19", "experimental-11.0-20261209", "proton-11.0-1", "meu"].map(proton_name);
        assert_eq!(names, ["Proton-CachyOS 11.0 (20261204)", "GE-Proton 11-19", "Proton Experimental 11.0", "Proton 11.0", "meu"]);
    }

    #[test]
    fn a_strange_date_is_shown_as_it_is() {
        let when = |date: &str| Report { date: date.into(), proton: None, text: String::new() }.when();
        assert_eq!(when("2026-08"), "agosto de 2026");
        assert_eq!((when("2026-13"), when("2026-00"), when("2026")), ("2026-13".into(), "2026-00".into(), "2026".into()));
        assert!(reports_page("1/../x").is_none());
    }
}
