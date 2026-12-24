//! Game covers from SteamGridDB (<https://www.steamgriddb.com/api/v2>).
//!
//! Its API wants a key, free and personal: the user makes one on the site
//! and pastes it in the app. It is never part of the project. Without a key
//! the app shows the covers that Steam itself keeps on the disk.
//!
//! What is asked: the Steam appids of the games on the screen. What is kept:
//! a small copy of each cover, so that nothing is asked twice.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use serde_json::Value;

/// Where a user makes the key.
pub const KEY_PAGE: &str = "https://www.steamgriddb.com/profile/preferences";
const API: &str = "https://www.steamgriddb.com/api/v2";
/// Upright covers, nothing animated, adult or meant as a joke.
const WANTED: &str = "dimensions=600x900&types=static&nsfw=false&humor=false&epilepsy=false";
/// Twice the size of the largest one on the screen. The renderer shrinks
/// large pictures badly, and keeps every one of them in memory.
const SIZE: (u32, u32) = (160, 240);
/// How long a game without a cover is left alone.
const NONE_FOR: Duration = Duration::from_secs(30 * 24 * 3600);
/// Games per request.
pub const AT_ONCE: usize = 40;

/// `None` for what cannot be a key; it also goes into a curl file as it is.
fn clean(key: &str) -> Option<&str> {
    let key = key.trim();
    ((16..=128).contains(&key.len()) && key.bytes().all(|b| b.is_ascii_alphanumeric())).then_some(key)
}

pub fn load_key(path: &Path) -> Option<String> {
    clean(&std::fs::read_to_string(path).ok()?).map(str::to_string)
}

/// Only the user can read the file.
pub fn save_key(path: &Path, key: &str) -> Result<(), String> {
    let write = || {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let tmp = path.with_extension("tmp");
        // The mode counts only for a new file.
        let _ = std::fs::remove_file(&tmp);
        std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp)?.write_all(key.trim().as_bytes())?;
        std::fs::rename(&tmp, path)
    };
    write().map_err(|e: std::io::Error| format!("Não foi possível guardar a chave: {e}"))
}

pub fn forget_key(path: &Path) -> Result<(), String> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("Não foi possível apagar a chave: {e}")),
        _ => Ok(()),
    }
}

/// The covers in `dir` by appid, and the games known to have none.
pub fn cached(dir: &Path) -> (BTreeMap<String, PathBuf>, BTreeSet<String>) {
    let (mut covers, mut without) = (BTreeMap::new(), BTreeSet::new());
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        let Some(appid) = path.file_stem().and_then(|s| s.to_str()).filter(|s| is_appid(s)).map(str::to_string) else { continue };
        match path.extension().and_then(|e| e.to_str()) {
            Some("jpg") => {
                covers.insert(appid, path);
            }
            Some("none") if entry.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|age| age < NONE_FOR)) => {
                without.insert(appid);
            }
            _ => {}
        }
    }
    (covers, without)
}

fn is_appid(text: &str) -> bool {
    !text.is_empty() && text.len() <= 10 && text.bytes().all(|b| b.is_ascii_digit())
}

/// Runs curl with `config` on its standard input: arguments can be read by
/// every program of the user, and one of these lines has the key.
fn curl(args: &[&str], config: &str) -> Result<Vec<u8>, String> {
    let run = || {
        let mut child = Command::new("curl")
            .args(["--silent", "--globoff", "--proto", "=https", "--config", "-"])
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        child.stdin.take().expect("piped").write_all(config.as_bytes())?;
        child.wait_with_output()
    };
    run().map(|out| out.stdout).map_err(|e: std::io::Error| format!("Não foi possível usar o curl: {e}"))
}

/// The status and the body of an answer of the API.
fn ask(key: &str, path: &str) -> Result<(u16, Value), String> {
    let key = clean(key).ok_or("Isso não parece uma chave do SteamGridDB.")?;
    let config = format!("url = \"{API}/{path}\"\nheader = \"Authorization: Bearer {key}\"\n");
    let out = curl(&["--max-time", "20", "--max-filesize", "10000000", "--write-out", "\n%{http_code}"], &config)?;
    let text = String::from_utf8_lossy(&out);
    let (body, status) = text.rsplit_once('\n').unwrap_or_default();
    match status.parse().unwrap_or(0) {
        0 => Err("O SteamGridDB não respondeu. Confira a internet e tente de novo.".into()),
        401 | 403 => Err("O SteamGridDB não aceitou a chave. Confira em Configurações.".into()),
        429 => Err("O SteamGridDB pediu para esperar. Tente de novo mais tarde.".into()),
        status @ (200 | 207 | 404) => Ok((status, serde_json::from_str(body).unwrap_or_default())),
        status => Err(format!("O SteamGridDB respondeu com o erro {status}.")),
    }
}

/// Whether the site takes the key.
pub fn check_key(key: &str) -> Result<(), String> {
    ask(key, "games/steam/620").map(|_| ())
}

/// The address of each game's cover, `None` when it has none. A game that
/// got an error is left out. The answer for several games does not name
/// them: it follows the order they were asked in.
fn addresses(appids: &[String], status: u16, answer: &Value) -> Result<Vec<(String, Option<String>)>, String> {
    let first = |grids: &Value| {
        let url = |g: &Value| g["thumb"].as_str().or(g["url"].as_str()).map(str::to_string);
        // It goes into a curl file, between quotes.
        grids.get(0).and_then(url).filter(|u| u.starts_with("https://") && !u.contains(['"', '\\', '\n', '\r']))
    };
    if let [only] = appids {
        return Ok(vec![(only.clone(), if status == 404 { None } else { first(&answer["data"]) })]);
    }
    let each = answer["data"].as_array().filter(|d| d.len() == appids.len()).ok_or("O SteamGridDB respondeu algo que o app não entende.")?;
    let known = |a: &&Value| a["success"] == true || a["status"] == 404;
    Ok(appids.iter().zip(each).filter(|(_, a)| known(a)).map(|(id, a)| (id.clone(), first(&a["data"]))).collect())
}

/// A downloaded picture becomes the small one that is kept.
fn keep(from: &Path, to: &Path) -> Option<()> {
    let mut reader = image::io::Reader::open(from).ok()?.with_guessed_format().ok()?;
    let mut limits = image::io::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    reader.limits(limits);
    let small = reader.decode().ok()?.resize_to_fill(SIZE.0, SIZE.1, image::imageops::FilterType::Triangle).to_rgb8();
    let tmp = to.with_extension("tmp");
    let mut file = std::fs::File::create(&tmp).ok()?;
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut file, 88).encode_image(&small).ok()?;
    std::fs::rename(&tmp, to).ok()
}

/// Asks for the covers of up to `AT_ONCE` games and keeps them in `dir`.
/// Returns those that came; the others have none or can be asked later.
pub fn fetch(key: &str, appids: &[String], dir: &Path) -> Result<BTreeMap<String, PathBuf>, String> {
    let appids: Vec<String> = appids.iter().filter(|a| is_appid(a)).take(AT_ONCE).cloned().collect();
    if appids.is_empty() {
        return Ok(BTreeMap::new());
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("Não foi possível criar {}: {e}", dir.display()))?;
    let (status, answer) = ask(key, &format!("grids/steam/{}?{WANTED}", appids.join(",")))?;
    let found = addresses(&appids, status, &answer)?;

    let mut config = String::new();
    for (appid, url) in &found {
        match url {
            // In the folder of the covers: curl gets only the name.
            Some(url) => config += &format!("url = \"{url}\"\noutput = \"{appid}.part\"\n"),
            None => drop(std::fs::write(dir.join(format!("{appid}.none")), "")),
        }
    }
    if !config.is_empty() {
        let dir = dir.to_string_lossy();
        // Without the key: the pictures are public.
        curl(&["--fail", "--parallel", "--parallel-max", "6", "--max-time", "30", "--max-filesize", "10000000", "--output-dir", &dir], &config)?;
    }
    let mut covers = BTreeMap::new();
    for (appid, _) in found.into_iter().filter(|(_, url)| url.is_some()) {
        let (part, cover) = (dir.join(format!("{appid}.part")), dir.join(format!("{appid}.jpg")));
        if keep(&part, &cover).is_some() {
            covers.insert(appid, cover);
        }
        let _ = std::fs::remove_file(part);
    }
    Ok(covers)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ids(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ds5-covers-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn each_game_gets_its_own_address() {
        let answer = json!({"success": true, "data": [
            {"success": true, "status": 200, "data": [{"thumb": "https://a/1.jpg", "url": "https://a/big.png"}]},
            {"success": false, "status": 404, "errors": ["x"]},
            {"success": true, "status": 200, "data": []},
            {"success": false, "status": 500},
            {"success": true, "status": 200, "data": [{"url": "https://a/5.png"}]},
            {"success": true, "status": 200, "data": [{"url": "https://a/6\"\noutput = \"x"}]},
        ]});
        let got = addresses(&ids(&["1", "2", "3", "4", "5", "6"]), 207, &answer).unwrap();
        let got: Vec<_> = got.iter().map(|(id, url)| (id.as_str(), url.as_deref())).collect();
        assert_eq!(got, [("1", Some("https://a/1.jpg")), ("2", None), ("3", None), ("5", Some("https://a/5.png")), ("6", None)]);
        // One missing would give a game the cover of another.
        assert!(addresses(&ids(&["1", "2"]), 207, &answer).is_err());
        // A single game has another shape.
        let one = json!({"success": true, "data": [{"thumb": "https://a/1.jpg"}, {"thumb": "https://a/2.jpg"}]});
        assert_eq!(addresses(&ids(&["1"]), 200, &one).unwrap(), [("1".to_string(), Some("https://a/1.jpg".to_string()))]);
        assert_eq!(addresses(&ids(&["1"]), 404, &json!({"success": false})).unwrap(), [("1".to_string(), None)]);
    }

    #[test]
    fn the_key_is_private_and_can_be_forgotten() {
        use std::os::unix::fs::PermissionsExt;
        let path = folder("key").join("key");
        assert_eq!(load_key(&path), None);
        save_key(&path, " 0123456789abcdef0123456789abcdef\n").unwrap();
        assert_eq!(load_key(&path).as_deref(), Some("0123456789abcdef0123456789abcdef"));
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        forget_key(&path).unwrap();
        forget_key(&path).unwrap();
        assert_eq!(load_key(&path), None);
        // Nothing that could end the line of the curl file gets through.
        assert!(clean("0123456789abcdef\"\nurl = \"x").is_none() && clean("curta").is_none());
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_picture_is_made_small_and_found_again() {
        let dir = folder("keep");
        image::RgbImage::from_pixel(600, 900, image::Rgb([200, 30, 30])).save(dir.join("a.png")).unwrap();
        std::fs::rename(dir.join("a.png"), dir.join("10.part")).unwrap();
        keep(&dir.join("10.part"), &dir.join("10.jpg")).unwrap();
        assert_eq!(image::image_dimensions(dir.join("10.jpg")).unwrap(), SIZE);
        std::fs::write(dir.join("11.part"), "<html>").unwrap();
        assert!(keep(&dir.join("11.part"), &dir.join("11.jpg")).is_none());
        std::fs::write(dir.join("12.none"), "").unwrap();
        std::fs::write(dir.join("outro.jpg"), "").unwrap();
        let (covers, without) = cached(&dir);
        assert_eq!(covers.keys().collect::<Vec<_>>(), ["10"]);
        assert_eq!(without.iter().collect::<Vec<_>>(), ["12"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
