//! Desktop notifications over D-Bus (`org.freedesktop.Notifications`), and
//! the sounds that go with them.
//!
//! - Each key reuses its last notification id, so a new popup replaces the
//!   old one instead of stacking.
//! - Per-key rate limit: 3 s for connect/disconnect, 120 s otherwise.
//! - Every failure is swallowed: a missing notification daemon must never
//!   break the app.
//! - The sound is played by the app (`pw-play`), and the daemon is asked to
//!   be quiet. Both were measured: cosmic-notifications advertises `sound` but
//!   plays nothing, and Plasma plays the file it is given, so that sending it
//!   made every sound double. It is skipped when the
//!   default sink is the dongle -- the sound would come out as vibration.

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Command;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};

use zbus::zvariant::Value;

pub const KEY_CONNECTED: &str = "controller-here";
pub const KEY_DISCONNECTED: &str = "controller-gone";
pub const KEY_BATTERY: &str = "battery";
pub const KEY_CHARGED: &str = "battery-charged";

pub const URGENCY_NORMAL: u8 = 1;
pub const URGENCY_CRITICAL: u8 = 2;

struct Notice {
    key: String,
    summary: String,
    body: String,
    urgency: u8,
    sound: Option<PathBuf>,
}

/// Decides what to show; a thread of its own shows it. The caller holds the
/// service's state, and a notification daemon that never answers used to
/// freeze the whole app with it.
pub struct Notifier {
    outbox: Sender<Notice>,
    last: HashMap<String, Instant>,
    sounds_dir: PathBuf,
}

impl Notifier {
    pub fn new(sounds_dir: PathBuf) -> Notifier {
        let (outbox, inbox) = channel::<Notice>();
        let (sounds, to_play) = channel();
        let _ = std::thread::Builder::new().name("ds5-sound".into()).spawn(move || play_all(to_play));
        let _ = std::thread::Builder::new().name("ds5-notify".into()).spawn(move || {
            let connection = zbus::blocking::Connection::session().ok();
            let mut ids = HashMap::new();
            for notice in inbox {
                if let Some(path) = &notice.sound {
                    let _ = sounds.send((notice.key.clone(), path.clone()));
                }
                if let Some(connection) = &connection {
                    show(connection, &mut ids, &notice);
                }
            }
        });
        Notifier { outbox, last: HashMap::new(), sounds_dir }
    }

    fn interval(key: &str) -> Duration {
        match key {
            KEY_CONNECTED | KEY_DISCONNECTED => Duration::from_secs(3),
            _ => Duration::from_secs(120),
        }
    }

    /// Queues a notification that shows (or replaces) the one for `key`.
    /// Never waits. Returns whether it was accepted.
    pub fn notify(&mut self, key: &str, summary: &str, body: &str, urgency: u8, sound: Option<&str>) -> bool {
        if self.last.get(key).is_some_and(|t| t.elapsed() < Self::interval(key)) {
            return false;
        }
        // Connected and disconnected cancel each other's rate limit.
        match key {
            KEY_CONNECTED => {
                self.last.remove(KEY_DISCONNECTED);
            }
            KEY_DISCONNECTED => {
                self.last.remove(KEY_CONNECTED);
            }
            _ => {}
        }
        self.last.insert(key.to_string(), Instant::now());
        self.outbox
            .send(Notice {
                key: key.into(),
                summary: summary.into(),
                body: body.into(),
                urgency: urgency.min(URGENCY_CRITICAL),
                sound: sound.map(|s| self.sounds_dir.join(s)),
            })
            .is_ok()
    }

    pub fn normal(&mut self, key: &str, summary: &str, body: &str, sound: Option<&str>) -> bool {
        self.notify(key, summary, body, URGENCY_NORMAL, sound)
    }
}

/// Never the sound's file: Plasma plays it, on top of ours.
fn hints(notice: &Notice) -> HashMap<&'static str, Value<'static>> {
    HashMap::from([("urgency", Value::U8(notice.urgency)), ("suppress-sound", Value::Bool(true))])
}

fn show(connection: &zbus::blocking::Connection, ids: &mut HashMap<String, u32>, notice: &Notice) {
    let hints = hints(notice);
    let replaces = ids.get(&notice.key).copied().unwrap_or(0);
    let reply = connection.call_method(
        Some("org.freedesktop.Notifications"),
        "/org/freedesktop/Notifications",
        Some("org.freedesktop.Notifications"),
        "Notify",
        &("DS5 Haptics Manager", replaces, "ds5-haptics-manager", notice.summary.as_str(), notice.body.as_str(), Vec::<&str>::new(), hints, -1i32),
    );
    if let Ok(id) = reply.and_then(|m| m.body().deserialize::<u32>()) {
        ids.insert(notice.key.clone(), id);
    }
}

/// Plays what comes in, one after the other: a pad that connects with the
/// battery low has two things to say.
fn play_all(inbox: Receiver<(String, PathBuf)>) {
    let mut last: HashMap<String, Instant> = HashMap::new();
    for (key, path) in inbox {
        if last.get(&key).is_some_and(|t| t.elapsed() < Duration::from_secs(2)) {
            continue;
        }
        if !path.is_file() || default_sink().as_deref() == Some(DONGLE_SINK) {
            continue;
        }
        last.insert(key, Instant::now());
        let _ = Command::new("pw-play")
            .env(
                "PIPEWIRE_PROPS",
                r#"{ media.role = Notification media.category = Playback application.name = "DS5 Haptics Manager" }"#,
            )
            .arg(path)
            .status();
    }
}

pub const DONGLE_SINK: &str = "ds5_dongle_sink";

/// The default sink's node name, from the PipeWire metadata.
pub fn default_sink() -> Option<String> {
    let out = Command::new("pw-dump").env("LC_ALL", "C").output().ok()?;
    let graph: serde_json::Value = serde_json::from_slice(&out.stdout).ok()?;
    default_sink_from(&graph)
}

pub fn default_sink_from(graph: &serde_json::Value) -> Option<String> {
    for node in graph.as_array()? {
        if !node["type"].as_str().unwrap_or_default().ends_with("Metadata") {
            continue;
        }
        for entry in node["metadata"].as_array().into_iter().flatten() {
            if entry["key"] == "default.audio.sink" {
                let value = &entry["value"];
                let name = value["name"].as_str().map(str::to_string).or_else(|| {
                    // Sometimes the value is a JSON string holding an object.
                    value.as_str().and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok())
                        .and_then(|v| v["name"].as_str().map(str::to_string))
                });
                if name.is_some() {
                    return name;
                }
            }
        }
    }
    None
}

/// What the pad says of its power, in the kernel's words.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Power {
    Discharging,
    Charging,
    Full,
    /// Too hot, too cold or a fault: the level that comes along means nothing.
    #[default]
    Unknown,
}

impl Power {
    pub fn parse(status: &str) -> Power {
        match status.to_lowercase().as_str() {
            "discharging" => Power::Discharging,
            "charging" => Power::Charging,
            "full" => Power::Full,
            _ => Power::Unknown,
        }
    }

    pub fn plugged(self) -> bool {
        matches!(self, Power::Charging | Power::Full)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BatteryNews {
    Low,
    /// The last call.
    Critical,
    Charged,
}

/// Says each thing once: low, about to end, and charged. The pad reports in
/// steps of ten (5, 15, 25, 35...), so 30 % is heard of at 25 %.
#[derive(Debug, Default)]
pub struct BatteryAlert {
    /// The lowest mark already told of.
    told: Option<u8>,
    /// Seen charging: a pad that shows up full is no news.
    filling: bool,
}

impl BatteryAlert {
    pub const LOW: u8 = 30;
    pub const CRITICAL: u8 = 15;
    /// Two steps over [`Self::LOW`]: a level on the edge would tell it again and again.
    pub const REARM: u8 = 40;

    pub fn update(&mut self, level: Option<u8>, power: Power) -> Option<BatteryNews> {
        let level = level?;
        match power {
            Power::Unknown => None,
            Power::Charging => {
                *self = BatteryAlert { told: None, filling: true };
                None
            }
            Power::Full => {
                self.told = None;
                std::mem::take(&mut self.filling).then_some(BatteryNews::Charged)
            }
            Power::Discharging => {
                self.filling = false;
                if level > Self::REARM {
                    self.told = None;
                }
                let (mark, news) = if level <= Self::CRITICAL {
                    (Self::CRITICAL, BatteryNews::Critical)
                } else if level <= Self::LOW {
                    (Self::LOW, BatteryNews::Low)
                } else {
                    return None;
                };
                if self.told.is_some_and(|t| t <= mark) {
                    return None;
                }
                self.told = Some(mark);
                Some(news)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_battery_that_runs_out_is_told_of_twice() {
        let mut a = BatteryAlert::default();
        let mut at = |level| a.update(Some(level), Power::Discharging);
        assert_eq!([at(45), at(35)], [None; 2]);
        assert_eq!([at(25), at(25), at(35), at(25)], [Some(BatteryNews::Low), None, None, None], "once, also on the edge");
        assert_eq!([at(15), at(5), at(25), at(15)], [Some(BatteryNews::Critical), None, None, None]);
        assert_eq!([at(45), at(25)], [None, Some(BatteryNews::Low)], "re-armed");
        // Found almost empty: only the last call.
        assert_eq!(BatteryAlert::default().update(Some(5), Power::Discharging), Some(BatteryNews::Critical));
    }

    #[test]
    fn charged_is_news_only_to_who_saw_it_charge() {
        let mut a = BatteryAlert::default();
        assert_eq!(a.update(Some(100), Power::Full), None, "it showed up full");
        a.update(Some(15), Power::Discharging);
        assert_eq!(a.update(Some(15), Power::Charging), None);
        assert_eq!(a.update(Some(100), Power::Full), Some(BatteryNews::Charged));
        assert_eq!(a.update(Some(100), Power::Full), None);
        assert_eq!(a.update(Some(15), Power::Discharging), Some(BatteryNews::Critical), "charging re-arms");
        // Unplugged before the end.
        a.update(Some(55), Power::Charging);
        a.update(Some(55), Power::Discharging);
        assert_eq!(a.update(Some(100), Power::Full), None);
    }

    #[test]
    fn a_reading_that_means_nothing_tells_nothing() {
        // Out of its temperature range the kernel gives 0 % and "Not charging".
        assert_eq!(BatteryAlert::default().update(Some(0), Power::parse("Not charging")), None);
        assert_eq!(BatteryAlert::default().update(None, Power::Discharging), None);
        assert_eq!(["Discharging", "Charging", "Full"].map(|s| Power::parse(s).plugged()), [false, true, true]);
    }

    #[test]
    fn the_default_sink_comes_from_metadata() {
        let graph = json!([
            {"type": "PipeWire:Interface:Node", "info": {}},
            {"type": "PipeWire:Interface:Metadata", "metadata": [
                {"key": "default.audio.sink", "value": {"name": "ds5_dongle_sink"}}
            ]}
        ]);
        assert_eq!(default_sink_from(&graph).as_deref(), Some(DONGLE_SINK));
        let as_string = json!([{"type": "PipeWire:Interface:Metadata", "metadata": [
            {"key": "default.audio.sink", "value": "{\"name\":\"alsa_output.x\"}"}
        ]}]);
        assert_eq!(default_sink_from(&as_string).as_deref(), Some("alsa_output.x"));
    }

    #[test]
    fn the_daemon_is_not_given_the_sound() {
        let notice = Notice { key: KEY_CONNECTED.into(), summary: String::new(), body: String::new(), urgency: 1, sound: Some("/a.ogg".into()) };
        let hints = hints(&notice);
        assert!(!hints.contains_key("sound-file") && !hints.contains_key("sound-name"));
        assert_eq!(hints["suppress-sound"], Value::Bool(true));
    }

    #[test]
    fn rate_limit_and_mutual_reset() {
        // Nobody reads the inbox: deciding never waits for the delivery.
        let (outbox, _inbox) = channel();
        let mut n = Notifier { outbox, last: HashMap::new(), sounds_dir: PathBuf::from("/nao/existe") };
        n.notify(KEY_CONNECTED, "a", "", 1, None);
        assert!(n.last.contains_key(KEY_CONNECTED));
        n.notify(KEY_DISCONNECTED, "b", "", 1, None);
        assert!(!n.last.contains_key(KEY_CONNECTED));
        n.notify(KEY_BATTERY, "c", "", 2, None);
        let first = n.last[KEY_BATTERY];
        n.notify(KEY_BATTERY, "c", "", 2, None);
        assert_eq!(n.last[KEY_BATTERY], first, "second battery alert was rate-limited");
    }
}
