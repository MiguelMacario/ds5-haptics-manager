//! Steam library: real game names, which one is running, and cover art.
//!
//! `.acf`/`.vdf` are Valve's key-value text format; only flat
//! `"key" "value"` lines are needed, so they are read with a line scanner
//! rather than a VDF parser.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const NOT_GAMES: [&str; 5] =
    ["steam linux runtime", "proton", "steamworks common", "steam controller configs", "steamvr"];
const COVER_NAMES: [&str; 5] = ["library_600x900.jpg", "library_capsule.jpg", "library_header.jpg", "header.jpg", "library_hero.jpg"];

pub fn default_roots() -> Vec<PathBuf> {
    let home = crate::paths::home();
    vec![home.join(".steam/steam"), home.join(".local/share/Steam"), home.join(".steam/root")]
}

/// Every `"key" "value"` line, in order (libraryfolders.vdf repeats "path").
fn pairs(path: &Path) -> Vec<(String, String)> {
    let Ok(bytes) = std::fs::read(path) else {
        return Vec::new();
    };
    String::from_utf8_lossy(&bytes)
        .lines()
        .filter_map(|line| {
            let mut parts = line.trim().split('"');
            // `"k"  "v"` splits into ["", k, sep, v, ""]
            let (_, key, sep, value, rest) =
                (parts.next()?, parts.next()?, parts.next()?, parts.next()?, parts.next()?);
            (sep.trim().is_empty() && rest.is_empty() && parts.next().is_none())
                .then(|| (key.to_string(), value.to_string()))
        })
        .collect()
}

/// Every steamapps directory Steam knows about, de-duplicated by real path.
pub fn library_paths(roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut seen = Vec::new();
    let mut found = Vec::new();
    let mut add = |dir: PathBuf, found: &mut Vec<PathBuf>| {
        if let Ok(real) = dir.canonicalize() {
            if dir.is_dir() && !seen.contains(&real) {
                seen.push(real);
                found.push(dir);
            }
        }
    };
    for root in roots {
        let steamapps = root.join("steamapps");
        add(steamapps.clone(), &mut found);
        for (key, value) in pairs(&steamapps.join("libraryfolders.vdf")) {
            if key == "path" {
                add(PathBuf::from(value).join("steamapps"), &mut found);
            }
        }
    }
    found
}

/// `{appid: name}` for installed apps that look like games.
pub fn installed_games(roots: &[PathBuf]) -> BTreeMap<String, String> {
    let mut games = BTreeMap::new();
    for steamapps in library_paths(roots) {
        let Ok(entries) = std::fs::read_dir(&steamapps) else { continue };
        let mut manifests: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                let n = p.file_name().unwrap_or_default().to_string_lossy();
                n.starts_with("appmanifest_") && n.ends_with(".acf")
            })
            .collect();
        manifests.sort();
        for manifest in manifests {
            let fields = pairs(&manifest);
            let first = |k: &str| fields.iter().find(|(key, _)| key == k).map(|(_, v)| v.clone());
            let (Some(appid), Some(name)) = (first("appid"), first("name")) else { continue };
            let lower = name.to_lowercase();
            if NOT_GAMES.iter().any(|m| lower.contains(m)) {
                continue;
            }
            games.insert(appid, name);
        }
    }
    games
}

/// The Proton that last ran a game, as it calls itself
/// (`cachyos-11.0-20261204-slr`, `GE-Proton11-19`, `experimental-11.0-...`).
///
/// From the game's prefix: what the user chose in Steam may not be what it
/// used. The `version` there is of the prefix, and the same for several.
pub fn last_proton(appid: &str, roots: &[PathBuf]) -> Option<String> {
    library_paths(roots).iter().find_map(|steamapps| {
        let info = std::fs::read_to_string(steamapps.join("compatdata").join(appid).join("config_info")).ok()?;
        let tool = info.lines().find_map(|l| l.split_once("/files/").or(l.split_once("/dist/")))?.0.trim_end_matches("/.");
        // `1797453517 cachyos-11.0-20261204-slr`
        let version = std::fs::read_to_string(Path::new(tool).join("version")).ok();
        let version = version.as_deref().and_then(|v| v.split_whitespace().last()).map(str::to_string);
        version.or_else(|| Some(Path::new(tool).file_name()?.to_string_lossy().into_owned()))
    })
}

/// Game names sorted case-insensitively.
pub fn game_names(roots: &[PathBuf]) -> Vec<String> {
    let mut names: Vec<String> = installed_games(roots).into_values().collect();
    names.sort_by_key(|n| n.to_lowercase());
    names.dedup();
    names
}

pub fn cover_path(appid: &str, roots: &[PathBuf]) -> Option<PathBuf> {
    for root in roots {
        let base = root.join("appcache/librarycache").join(appid);
        if !base.is_dir() {
            continue;
        }
        // Newer games have each picture in a folder of its own.
        let mut dirs: Vec<PathBuf> = std::fs::read_dir(&base).ok()?.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
        dirs.sort();
        dirs.insert(0, base.clone());
        for name in COVER_NAMES {
            if let Some(found) = dirs.iter().map(|d| d.join(name)).find(|p| p.is_file()) {
                return Some(found);
            }
        }
        // Some installs use hashed names.
        let mut jpgs: Vec<PathBuf> = std::fs::read_dir(&base)
            .ok()?
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "jpg"))
            .collect();
        jpgs.sort();
        if let Some(first) = jpgs.into_iter().next() {
            return Some(first);
        }
    }
    None
}

/// `{game name: cover}` for everything with art in the cache.
pub fn covers_by_name(roots: &[PathBuf]) -> BTreeMap<String, PathBuf> {
    installed_games(roots)
        .into_iter()
        .filter_map(|(appid, name)| cover_path(&appid, roots).map(|p| (name, p)))
        .collect()
}

/// The appid of a running Steam game. Steam exports `SteamAppId` into the
/// game's environment, which finds it even under Proton, where the process
/// name is the `.exe`.
pub fn running_appid(proc: &Path) -> Option<String> {
    let mut pids: Vec<u64> = std::fs::read_dir(proc)
        .ok()?
        .flatten()
        .filter_map(|e| e.file_name().to_string_lossy().parse().ok())
        .collect();
    pids.sort_unstable();
    for pid in pids {
        let Ok(environ) = std::fs::read(proc.join(pid.to_string()).join("environ")) else { continue };
        for var in environ.split(|&b| b == 0) {
            if let Some(value) = var.strip_prefix(b"SteamAppId=") {
                let id = String::from_utf8_lossy(value);
                if !id.is_empty() && id != "0" && id.bytes().all(|b| b.is_ascii_digit()) {
                    return Some(id.into_owned());
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("ds5-steam-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        root
    }

    fn manifest(dir: &Path, appid: &str, name: &str) {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(
            dir.join(format!("appmanifest_{appid}.acf")),
            format!("\"AppState\"\n{{\n\t\"appid\"\t\t\"{appid}\"\n\t\"name\"\t\t\"{name}\"\n}}\n"),
        )
        .unwrap();
    }

    #[test]
    fn the_proton_of_a_game_is_the_one_that_ran_it() {
        let root = std::env::temp_dir().join(format!("ds5-proton-{}", std::process::id()));
        let (tool, gone) = (root.join("tools/cachy"), root.join("tools/GE-Proton11-19"));
        for (appid, line) in [("1", format!("{}/./files/lib/", tool.display())), ("2", format!("{}/files/lib/", gone.display()))] {
            let prefix = root.join("steamapps/compatdata").join(appid);
            std::fs::create_dir_all(&prefix).unwrap();
            std::fs::write(prefix.join("config_info"), format!("11.0-100\n{line}\n")).unwrap();
        }
        std::fs::create_dir_all(&tool).unwrap();
        std::fs::write(tool.join("version"), "1797453517 cachyos-11.0-20261204-slr\n").unwrap();
        let of = |appid| last_proton(appid, std::slice::from_ref(&root));
        assert_eq!(of("1").as_deref(), Some("cachyos-11.0-20261204-slr"));
        assert_eq!(of("2").as_deref(), Some("GE-Proton11-19"), "removed since: its folder still says it");
        assert_eq!(of("3"), None, "never run");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn games_come_from_every_library_and_tools_are_skipped() {
        let root = tree("libs");
        let main = root.join("steam");
        let extra = root.join("disk2");
        manifest(&main.join("steamapps"), "2050650", "Resident Evil 4");
        manifest(&main.join("steamapps"), "1628350", "Steam Linux Runtime 3.0 (sniper)");
        manifest(&extra.join("steamapps"), "10", "Counter-Strike");
        std::fs::write(
            main.join("steamapps/libraryfolders.vdf"),
            format!("\"libraryfolders\"\n{{\n\"0\"\n{{\n\"path\"\t\t\"{}\"\n}}\n\"1\"\n{{\n\"path\"\t\t\"{}\"\n}}\n}}\n",
                main.display(), extra.display()),
        )
        .unwrap();
        let games = installed_games(&[main]);
        assert_eq!(games.len(), 2);
        assert_eq!(games["2050650"], "Resident Evil 4");
        assert_eq!(games["10"], "Counter-Strike");
    }

    #[test]
    fn covers_follow_the_preference_order() {
        let root = tree("covers");
        let base = root.join("appcache/librarycache/99");
        std::fs::create_dir_all(&base).unwrap();
        std::fs::write(base.join("abc123.jpg"), b"x").unwrap();
        assert_eq!(cover_path("99", std::slice::from_ref(&root)).unwrap().file_name().unwrap(), "abc123.jpg");
        std::fs::write(base.join("header.jpg"), b"x").unwrap();
        assert_eq!(cover_path("99", std::slice::from_ref(&root)).unwrap().file_name().unwrap(), "header.jpg");
        std::fs::create_dir_all(base.join("def456")).unwrap();
        std::fs::write(base.join("def456/library_capsule.jpg"), b"x").unwrap();
        assert_eq!(cover_path("99", std::slice::from_ref(&root)).unwrap().file_name().unwrap(), "library_capsule.jpg");
        std::fs::write(base.join("library_600x900.jpg"), b"x").unwrap();
        assert_eq!(cover_path("99", &[root]).unwrap().file_name().unwrap(), "library_600x900.jpg");
    }

    #[test]
    fn the_running_game_comes_from_the_environment() {
        let proc = tree("proc");
        for (pid, env) in [("100", "PATH=/bin\0SteamAppId=0\0"), ("200", "HOME=/h\0SteamAppId=2050650\0"), ("self", "x")] {
            std::fs::create_dir_all(proc.join(pid)).unwrap();
            std::fs::write(proc.join(pid).join("environ"), env).unwrap();
        }
        assert_eq!(running_appid(&proc).as_deref(), Some("2050650"));
    }

    #[test]
    fn pairs_ignore_nested_blocks_and_odd_lines() {
        let root = tree("pairs");
        std::fs::create_dir_all(&root).unwrap();
        let f = root.join("x.acf");
        std::fs::write(&f, "\"a\"\t\"1\"\n\"b\"\n{\n  \"c\"  \"two words\"\n\"bad\" x \"y\"\n").unwrap();
        assert_eq!(pairs(&f), vec![("a".into(), "1".into()), ("c".into(), "two words".into())]);
    }
}
