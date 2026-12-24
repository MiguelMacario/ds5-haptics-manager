//! What the service knows and what it sends to the controller, under one lock.

use std::path::PathBuf;

use ds5::output::scale_color;
use ds5::{DualSense, Link, Node, Output, PlayerLeds, Side, TriggerEffect, presets};

use crate::events::EventLog;
use crate::gate::Blocked;
use crate::notify::{BatteryAlert, BatteryNews, Notifier, Power};
use crate::profiles::{Light, Profile, ProfileStore};
use crate::settings::{Settings, SettingsStore};
use crate::{notify, paths};

use super::{Inner, Overlay, TriggerTest};

impl Inner {
    pub(super) fn new(pad: DualSense, settings: SettingsStore, profiles: ProfileStore, sounds: PathBuf) -> Inner {
        Inner {
            pad,
            left_preset: settings.get().left_trigger.clone(),
            right_preset: settings.get().right_trigger.clone(),
            settings,
            profiles,
            events: EventLog::default(),
            notifier: Notifier::new(sounds),
            alert: BatteryAlert::default(),
            active_profile: None,
            overlay: Overlay::default(),
            connected: false,
            active: None,
            dongle_idle: false,
            battery: None,
            power: Power::default(),
            input: None,
            input_users: 0,
            dongle_layout: None,
            dongle_lost: None,
            dongle_keeps_motors: None,
            connects: 0,
            trigger_epoch: 0,
            left_test: TriggerTest::default(),
            right_test: TriggerTest::default(),
            blocked: None,
            triggers_of_game: None,
            triggers_by_hand: false,
        }
    }

    pub(super) fn trigger_test(&mut self, side: Side) -> &mut TriggerTest {
        if side == Side::Left { &mut self.left_test } else { &mut self.right_test }
    }

    pub(super) fn event(&mut self, message: impl AsRef<str>) {
        let message = message.as_ref();
        self.events.push(message);
        append_log(message);
    }

    /// The user's own light and presets count again. Sends nothing.
    pub(super) fn forget_profile(&mut self) {
        self.active_profile = None;
        self.overlay = Overlay::default();
        let s = self.settings.get();
        (self.left_preset, self.right_preset) = (s.left_trigger.clone(), s.right_trigger.clone());
    }

    /// The lightbar that should be on now, DSX and DS4 games aside.
    pub(super) fn light(&self) -> Light {
        light_in_use(self.overlay.light, self.settings.get())
    }

    pub(super) fn send_lightbar(&mut self) -> Result<(), String> {
        let out = Output { lightbar: Some(light_color(self.light())), ..Default::default() };
        self.pad.send(&out).map_err(|e| e.to_string())
    }

    pub(super) fn send_player_leds(&mut self) -> Result<(), String> {
        let n = self.effective().player_leds_enabled as u8;
        self.pad
            .send(&Output { player_leds: Some(PlayerLeds::Player(n)), ..Default::default() })
            .map_err(|e| e.to_string())
    }

    /// The user wants something of the triggers: they are not the game's
    /// anymore, until it closes.
    pub(super) fn take_triggers(&mut self) {
        self.triggers_by_hand = true;
        self.triggers_of_game = None;
    }

    pub(super) fn may_leave_triggers(&self) -> bool {
        let quiet = [&self.left_preset, &self.right_preset].iter().all(|p| *p == presets::DEFAULT) && !self.effective().audio_triggers_enabled;
        !self.triggers_by_hand && (self.active_profile.is_none() || quiet)
    }

    /// The preset of a trigger at rest.
    pub(super) fn at_rest(&self, side: Side) -> TriggerEffect {
        let preset = if side == Side::Left { &self.left_preset } else { &self.right_preset };
        if self.triggers_of_game.is_some() { TriggerEffect::Off } else { presets::resolve(preset) }
    }

    pub(super) fn send_triggers(&mut self) -> Result<(), String> {
        self.trigger_epoch += 1;
        if self.triggers_of_game.is_some() {
            return Ok(());
        }
        let out = Output {
            left_trigger: Some(presets::resolve(&self.left_preset)),
            right_trigger: Some(presets::resolve(&self.right_preset)),
            ..Default::default()
        };
        self.pad.send(&out).map_err(|e| e.to_string())
    }

    /// Everything a freshly connected pad has lost.
    pub(super) fn reapply(&mut self) {
        let _ = self.send_lightbar();
        // The kernel lights the player LEDs at probe time; re-apply ours.
        let _ = self.send_player_leds();
        let _ = self.send_triggers();
    }

    /// The pad after a game drove it: the motors too, which nobody else
    /// would ever stop.
    pub(super) fn take_back(&mut self) {
        self.pad.keep_motors(false);
        let _ = self.pad.send(&Output { rumble: Some((0, 0)), ..Default::default() });
        self.reapply();
        if self.triggers_of_game.is_some() {
            // Not written by `reapply`: what a mod left there goes anyway.
            let out = Output { left_trigger: Some(TriggerEffect::Off), right_trigger: Some(TriggerEffect::Off), ..Default::default() };
            let _ = self.pad.send(&out);
        }
    }

    /// Kept apart, not saved: a game's profile does not overwrite the
    /// user's own settings, and a pad that reconnects gets it again.
    pub(super) fn apply(&mut self, profile: &Profile) {
        self.overlay = Overlay { light: profile.light, player_leds: profile.player_leds, audio: profile.audio.clone() };
        let own = self.settings.get();
        (self.left_preset, self.right_preset) = profile.triggers.clone().unwrap_or_else(|| (own.left_trigger.clone(), own.right_trigger.clone()));
        self.reapply();
    }

    /// The settings as they count now, with the active profile's.
    pub(super) fn effective(&self) -> Settings {
        let mut s = self.settings.get().clone();
        s.player_leds_enabled = self.overlay.player_leds.unwrap_or(s.player_leds_enabled);
        if let Some(audio) = &self.overlay.audio {
            audio.put_on(&mut s);
            s.settle_analysis();
        }
        s
    }

    pub(super) fn set_blocked(&mut self, blocked: Option<Blocked>) {
        if blocked != self.blocked {
            if let Some(b) = &blocked {
                self.event(format!("{} não abre: {} {}", b.path.display(), b.cause(), b.fix()));
            }
            self.blocked = blocked;
        }
    }

    /// The pad is on this node: what is sent goes there.
    pub(super) fn settle_on(&mut self, node: Node, link: Link) {
        self.pad.follow(&node.path);
        self.dongle_keeps_motors = None;
        self.active = Some((node, link));
    }

    pub(super) fn on_connect(&mut self) {
        self.connects += 1;
        self.reapply();
        let kernel = self.active.as_ref().and_then(|(node, _)| ds5::discovery::battery_of(node));
        self.read_battery(kernel);
        let link = self.active.as_ref().map(|(_, link)| *link);
        self.event(format!("DualSense conectado{}", link.map(|l| format!(" · {}", l.label())).unwrap_or_default()));
        let s = self.settings.get().clone();
        if s.notify_connect {
            let mut body = Vec::new();
            if s.notify_battery_on_connect {
                if let Some(b) = self.battery {
                    body.push(format!("Bateria: {b}%{}", if self.power.plugged() { " · carregando" } else { "" }));
                }
            }
            if let Some(link) = link {
                body.push(format!("Conexão: {}", link.label()));
            }
            let sound = s.notify_sound.then_some("connected.ogg");
            self.notifier.normal(notify::KEY_CONNECTED, "🎮 DualSense conectado", &body.join("\n"), sound);
        }
        // After it, in this order also to the ear.
        self.update_battery(None);
    }

    pub(super) fn on_disconnect(&mut self) {
        self.active = None;
        self.battery = None;
        self.event("DualSense desconectado");
        let s = self.settings.get();
        if s.notify_disconnect {
            let sound = s.notify_sound.then_some("disconnected.ogg");
            self.notifier.normal(notify::KEY_DISCONNECTED, "🔌 DualSense desconectado", "", sound);
        }
    }

    fn read_battery(&mut self, kernel: Option<(u8, String)>) {
        if let Some((level, status)) = kernel {
            self.battery = Some(level.min(100));
            self.power = Power::parse(&status);
        }
    }

    pub(super) fn update_battery(&mut self, kernel: Option<(u8, String)>) {
        self.read_battery(kernel);
        let Some(news) = self.alert.update(self.battery, self.power) else { return };
        let level = self.battery.unwrap_or(0);
        let low = (notify::KEY_BATTERY, format!("Bateria baixa: {level}%"), "Conecte o controle para carregar.", "battery-low.ogg");
        let (urgency, (key, summary, body, sound)) = match news {
            BatteryNews::Low => (notify::URGENCY_NORMAL, low),
            BatteryNews::Critical => (notify::URGENCY_CRITICAL, low),
            BatteryNews::Charged => (notify::URGENCY_NORMAL, (notify::KEY_CHARGED, "Bateria carregada".to_string(), "Já pode tirar o controle do cabo.", "charged.ogg")),
        };
        self.event(&summary);
        let s = self.settings.get();
        if s.notify_battery {
            let sound = s.notify_sound.then_some(sound);
            self.notifier.notify(key, &summary, body, urgency, sound);
        }
    }
}

pub(super) fn light_in_use(profile: Option<Light>, s: &Settings) -> Light {
    profile.unwrap_or((s.lightbar_color, s.lightbar_brightness, s.lightbar_enabled))
}

pub(super) fn light_color(([r, g, b], brightness, enabled): Light) -> (u8, u8, u8) {
    if enabled { scale_color((r, g, b), (brightness as u32 * 255 / 100) as u8) } else { (0, 0, 0) }
}

/// Appends to the log file, rotating at 512 KB (3 backups), like the
/// Python app.
pub(super) fn append_log(message: &str) {
    use std::io::Write;
    if cfg!(test) {
        return; // it is the user's own file
    }
    let path = paths::log_file();
    if std::fs::metadata(&path).map(|m| m.len() > 512 * 1024).unwrap_or(false) {
        for i in (1..3).rev() {
            let _ = std::fs::rename(format!("{}.{i}", path.display()), format!("{}.{}", path.display(), i + 1));
        }
        let _ = std::fs::rename(&path, format!("{}.1", path.display()));
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(f, "{} [INFO] [rust] {message}", paths::stamp());
    }
}
