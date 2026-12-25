//! The service the UI talks to directly (no IPC): owns the controller
//! writer, settings, profiles, events, notifications, and a monitor thread
//! for connection and battery.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::Duration;

use ds5::device::InputReader;
use ds5::dongle::{Config, Dongle, Layout};
use ds5::{DualSense, InputState, Link, Node, Output, Side, presets};

use crate::bridge::Bridge;
use crate::dongle_copies as copies;
use crate::dsp::engine::Engine;
use crate::dsp::haptics::HapticGain;
use crate::dsp::{engine, haptics, triggers};
use crate::bt_haptics::BtHaptics;
use crate::events::{Event, EventLog};
use crate::gate::Blocked;
use crate::hide::HideInfo;
use crate::notify::{BatteryAlert, Notifier, Power};
use crate::pipewire::{PipeWire, Role, Sink};
use crate::profiles::{AudioTriggers, Light, ProfileStore};
use crate::settings::{Settings, SettingsStore};
use crate::virtual_mode::{Mode, Virtual};
use crate::gate;

use analysis::AudioHost;
use dongle_config::dongle_lock;
use links::{Links, keeps_motors, look};

mod analysis;
mod bluetooth;
mod dongle_config;
mod links;
mod profiles;
mod routing;
mod state;
mod udp;
mod virtual_pad;

#[cfg(test)]
mod tests;

const MONITOR_EVERY: Duration = Duration::from_millis(1500);
/// Monitor turns between searches for the dongle while the analysis is
/// listening to the computer's own output.
const LOOK_FOR_DONGLE: u32 = 3;

/// How long a trigger test holds: time to reach for the pad.
const TEST_LASTS: Duration = Duration::from_secs(3);

/// What the UI shows. Cheap to clone.
#[derive(Debug, Clone, Default)]
pub struct Snapshot {
    pub connected: bool,
    /// How the connected pad reaches the PC.
    pub link: Option<Link>,
    /// A dongle is plugged in and waiting for its pad.
    pub dongle_idle: bool,
    pub battery: Option<u8>,
    pub charging: bool,
    pub settings: Settings,
    /// Preset ids applied by hand (the "rest" state of each trigger).
    pub left_preset: String,
    pub right_preset: String,
    pub active_profile: Option<String>,
    pub profiles_error: Option<String>,
    pub last_event_seq: u64,
    pub virtual_mode: Mode,
    pub virtual_running: bool,
    pub virtual_error: Option<String>,
    /// The node is there but does not open.
    pub blocked: Option<Blocked>,
    pub hide: HideInfo,
    /// The dongle's settings went back to the factory's: when the copy of
    /// the user's was made.
    pub dongle_lost: Option<String>,
    /// The open game that has the triggers to itself.
    pub triggers_of_game: Option<String>,
}

/// The analysis is starting or stopping; ask again later.
#[derive(Debug)]
pub struct Busy;

/// The audio analysis as the UI shows it.
#[derive(Debug, Clone)]
pub struct AudioStatus {
    pub engine: engine::Status,
    /// `None` while the automatic gain is off or cannot act.
    pub gain: Option<haptics::Status>,
}

/// Audio routing as the UI shows it.
#[derive(Debug, Clone)]
pub struct AudioInfo {
    pub sinks: Vec<Sink>,
    pub current: Option<Sink>,
    pub apps: Vec<String>,
    pub role: Role,
}

/// Dongle state as read for the UI.
#[derive(Debug, Clone)]
pub struct DongleInfo {
    pub layout: Layout,
    pub config: Config,
    pub firmware: Option<String>,
    pub path: PathBuf,
}

struct Inner {
    pad: DualSense,
    settings: SettingsStore,
    profiles: ProfileStore,
    events: EventLog,
    notifier: Notifier,
    alert: BatteryAlert,
    left_preset: String,
    right_preset: String,
    active_profile: Option<String>,
    /// The active profile's part in the settings.
    overlay: Overlay,
    connected: bool,
    /// The node the pad is on, and how it got there.
    active: Option<(Node, Link)>,
    dongle_idle: bool,
    battery: Option<u8>,
    power: Power,
    input: Option<InputReader>,
    input_users: usize,
    dongle_layout: Option<Layout>,
    /// The copy of the settings that the dongle lost.
    dongle_lost: Option<PathBuf>,
    /// Whether the dongle in use can leave a game's motors on; `None` until
    /// it was asked.
    dongle_keeps_motors: Option<bool>,
    /// Pad (re)connections: with the dongle the node stays open while the
    /// pad comes and goes, so the writer's generation alone misses them.
    connects: u64,
    /// Times the triggers were set by anyone but the audio engine.
    trigger_epoch: u64,
    left_test: TriggerTest,
    right_test: TriggerTest,
    blocked: Option<Blocked>,
    /// The open game drives the triggers by itself: nothing is written to
    /// them, but for DSX. Its name.
    triggers_of_game: Option<String>,
    /// The user chose a trigger while that game was open.
    triggers_by_hand: bool,
}

#[derive(Default, Clone, Copy)]
struct TriggerTest {
    /// Number of the latest one.
    latest: u64,
    running: bool,
}

/// What a profile puts over the user's settings, each until the user changes
/// that same thing by hand.
#[derive(Default)]
struct Overlay {
    light: Option<Light>,
    player_leds: Option<bool>,
    audio: Option<AudioTriggers>,
}

#[derive(Default)]
struct HideState {
    error: Option<String>,
    gave_up: bool,
}

pub struct Service {
    inner: Mutex<Inner>,
    audio: Mutex<PipeWire>,
    /// The app whose audio alone goes to the controller, if any.
    isolated: Mutex<Option<String>>,
    bridge: Mutex<Option<Bridge>>,
    virtual_pad: Mutex<Option<Virtual>>,
    bridge_error: Mutex<Option<String>>,
    engine: Mutex<Option<Engine>>,
    gain: Mutex<Option<Arc<HapticGain>>>,
    /// The sound going to a pad on the computer's Bluetooth.
    bt_haptics: Mutex<Option<BtHaptics>>,
    /// Held while the DualSense is being hidden or shown (the helper may
    /// take seconds). Taken before every other lock.
    hiding: Mutex<()>,
    hide_state: Mutex<HideState>,
    stop: AtomicBool,
    pub assets: PathBuf,
}

impl Service {
    /// Nothing is started or read yet.
    fn around(inner: Inner, assets: PathBuf) -> Service {
        Service {
            inner: Mutex::new(inner),
            audio: Mutex::new(PipeWire::default()),
            isolated: Mutex::new(None),
            bridge: Mutex::new(None),
            virtual_pad: Mutex::new(None),
            bridge_error: Mutex::new(None),
            engine: Mutex::new(None),
            gain: Mutex::new(None),
            bt_haptics: Mutex::new(None),
            hiding: Mutex::new(()),
            hide_state: Mutex::new(HideState::default()),
            stop: AtomicBool::new(false),
            assets,
        }
    }

    /// Loads settings and profiles, restores the saved lightbar and LEDs and
    /// starts the monitor thread.
    pub fn start(assets: PathBuf) -> Arc<Service> {
        let profiles = ProfileStore::open();
        let profiles_error = profiles.load_error.clone();
        let settings = SettingsStore::open();
        let inner = Inner::new(DualSense::new(), settings, profiles, assets.join("sounds"));
        let service = Arc::new(Service::around(inner, assets));
        let mut links = Links::default();
        // Left hidden by a run that was killed. Shown before anything else:
        // it is hidden again once a virtual pad is really running.
        if ds5::hide::armed() {
            service.set_hidden(false);
        }
        {
            let mut inner = service.lock();
            if let Some(error) = profiles_error {
                inner.event(error);
            }
            // The first reading decides the starting state without notifying.
            let nodes = DualSense::probe_all();
            let seen = look(&nodes, None, |n| links.of(n));
            inner.connected = seen.active.is_some();
            inner.dongle_idle = seen.dongle_idle;
            inner.set_blocked(gate::explain(&nodes));
            let state = match seen.active {
                Some((node, link)) => {
                    inner.settle_on(node, link);
                    inner.reapply();
                    format!("Serviço iniciado · controle conectado ({})", link.label())
                }
                None => "Serviço iniciado · aguardando o controle".into(),
            };
            inner.event(state);
        }
        let monitor = service.clone();
        thread::Builder::new()
            .name("ds5-monitor".into())
            .spawn(move || monitor.monitor_loop(links))
            .expect("spawn ds5-monitor");
        let games = service.clone();
        thread::Builder::new()
            .name("ds5-games".into())
            .spawn(move || games.games_loop())
            .expect("spawn ds5-games");
        // The bridge is up at launch: games and `ds5-profile` expect it.
        let _ = service.start_udp();
        // The machine's mode, restored without saving back: a refusal now
        // (no uinput, no uhid) must not become the default.
        let saved = Mode::parse(&service.lock().settings.get().virtual_mode);
        if saved != Mode::None {
            if let Err(e) = service.start_virtual(saved) {
                service.event(e);
            }
        }
        service.settle_loan();
        if service.lock().settings.get().clone().settle_analysis() {
            let _ = service.update_settings(|s| {
                s.settle_analysis();
            });
        }
        service.sync_audio();
        service.sync_bt_haptics();
        service
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn monitor_loop(self: Arc<Self>, mut links: Links) {
        let mut turn = 0u32;
        // A pad that was here before the app has its dongle looked after too.
        let mut first = true;
        while !self.stop.load(Ordering::Relaxed) {
            thread::sleep(MONITOR_EVERY);
            turn = turn.wrapping_add(1);
            // Hiding may take the pad away for a second: that is not a
            // disconnection.
            let still = self.hiding.lock().unwrap_or_else(|p| p.into_inner());
            // Probing opens the node for ~80 ms: done outside the lock.
            let nodes = DualSense::probe_all();
            let current = self.lock().active.as_ref().map(|(n, _)| n.path.clone());
            let seen = look(&nodes, current.as_deref(), |n| links.of(n));
            let present = seen.active.is_some();
            let blocked = gate::explain(&nodes);
            let kernel = match &seen.active {
                Some((node, _)) => ds5::discovery::battery_of(node),
                None => ds5::discovery::kernel_battery(),
            };
            let mut inner = self.lock();
            let was = std::mem::replace(&mut inner.connected, present);
            inner.dongle_idle = seen.dongle_idle;
            let mut connected_now = false;
            match seen.active {
                Some((node, link)) if !was => {
                    inner.settle_on(node, link);
                    inner.on_connect();
                    connected_now = true;
                }
                // Unplugged from the cable and back on the dongle (or the
                // other way round) between two looks.
                Some((node, link)) if inner.active.as_ref() != Some(&(node.clone(), link)) => {
                    let moved = inner.active.as_ref().is_none_or(|(n, _)| *n != node);
                    inner.settle_on(node, link);
                    if moved {
                        inner.connects += 1;
                        inner.reapply();
                        connected_now = true;
                        inner.event(format!("DualSense agora em: {}", link.label()));
                    }
                }
                None if was => inner.on_disconnect(),
                _ => {}
            }
            if present || blocked.is_some() {
                inner.update_battery(kernel);
            } else {
                inner.battery = None;
            }
            inner.set_blocked(blocked);
            drop(inner);
            drop(still);
            if connected_now || (std::mem::take(&mut first) && present) {
                if self.lock().active_profile.is_none() {
                    // The dongle may have been away when it was undone.
                    let _ = self.put_profile_on_dongle(None);
                }
                self.guard_dongle();
                self.align_dongle_with_role();
                self.settle_loan();
                self.refresh_gain();
            }
            self.sync_bt_haptics();
            self.keep_isolation();
            self.settle_motors();
            self.reconcile_hiding();
            if turn % LOOK_FOR_DONGLE == 0 {
                self.follow_dongle();
            }
        }
    }

    /// Whether what this app sends may cut the vibration that a game asks
    /// for by itself, or leaves it on. See [`keeps_motors`].
    fn settle_motors(&self) {
        let (node, link, dongle, triggers) = {
            let inner = self.lock();
            let Some((node, link)) = inner.active.clone() else { return };
            (node, link, inner.dongle_keeps_motors, inner.effective().audio_triggers_enabled)
        };
        let dongle = match (link, dongle) {
            (Link::Dongle, None) => {
                // With no other lock held. Away for a moment: asked again.
                let _io = dongle_lock();
                Dongle::open().ok().map(|d| d.link().is_some_and(|l| l.keeps_motors))
            }
            (_, known) => known,
        };
        let writing = triggers || self.bridge_slot().as_ref().is_some_and(Bridge::holding);
        let sound = || node.usb_device().and_then(|usb| PipeWire::default().sound_in_actuators(&usb));
        // Over Bluetooth the sound only vibrates when this app sends it.
        let sent = link == Link::Bluetooth && self.bt_slot().is_some();
        let keep = !sent && keeps_motors(link, dongle, writing, sound);
        let mut inner = self.lock();
        // It may have moved meanwhile: decided again on the next turn.
        if inner.active.as_ref().is_some_and(|(n, _)| *n == node) {
            inner.dongle_keeps_motors = dongle;
            inner.pad.keep_motors(keep);
        }
    }

    pub fn snapshot(&self) -> Snapshot {
        let (status, virtual_mode) = self.virtual_slot().as_ref().map(|v| (v.status(), v.mode())).unwrap_or_default();
        let hide_error = self.hide_state().error.clone();
        let inner = self.lock();
        Snapshot {
            connected: inner.connected,
            link: inner.active.as_ref().map(|(_, link)| *link),
            dongle_idle: inner.dongle_idle,
            battery: inner.battery,
            charging: inner.power.plugged(),
            settings: inner.effective(),
            left_preset: inner.left_preset.clone(),
            right_preset: inner.right_preset.clone(),
            active_profile: inner.active_profile.clone(),
            profiles_error: inner.profiles.load_error.clone(),
            last_event_seq: inner.events.last_seq(),
            virtual_mode,
            virtual_running: status.running,
            virtual_error: status.error,
            blocked: inner.blocked.clone(),
            triggers_of_game: inner.triggers_of_game.clone(),
            dongle_lost: inner.dongle_lost.as_deref().map(|p| copies::when(p).unwrap_or_else(|| "data desconhecida".into())),
            hide: HideInfo {
                enabled: inner.settings.get().hide_global,
                installed: ds5::hide::installed(),
                armed: ds5::hide::armed(),
                error: hide_error,
            },
        }
    }

    pub fn events_since(&self, seq: u64) -> Vec<Event> {
        self.lock().events.since(seq)
    }

    pub fn clear_events(&self) {
        self.lock().events.clear();
    }

    pub fn event(&self, message: impl AsRef<str>) {
        self.lock().event(message);
    }

    /// Changes settings that need no action on the controller (e.g. the
    /// notification switches).
    pub fn update_settings(&self, change: impl FnOnce(&mut Settings)) -> Result<(), String> {
        self.lock().settings.update(change).map_err(|e| e.to_string())
    }

    // ---- live input (only while a page shows it) -----------------------

    pub fn acquire_input(&self) {
        let mut inner = self.lock();
        inner.input_users += 1;
        if inner.input.is_none() {
            inner.input = Some(InputReader::start());
        }
    }

    pub fn release_input(&self) {
        let reader = {
            let mut inner = self.lock();
            inner.input_users = inner.input_users.saturating_sub(1);
            if inner.input_users > 0 {
                return;
            }
            inner.input.take()
        };
        // Its thread may be in the middle of a probe. The UI thread calls
        // this, and must not wait for it.
        if let Some(reader) = reader {
            thread::spawn(move || drop(reader));
        }
    }

    pub fn input(&self) -> Option<InputState> {
        self.lock().input.as_ref().and_then(InputReader::latest)
    }

    // ---- controller -------------------------------------------------------

    /// Sets and saves the lightbar. `brightness` is 0..=100. The choice is
    /// saved even if the controller is not there.
    pub fn set_lightbar(&self, color: [u8; 3], brightness: u8, enabled: bool) -> Result<(), String> {
        let mut inner = self.lock();
        inner
            .settings
            .update(|s| {
                s.lightbar_color = color;
                s.lightbar_brightness = brightness.min(100);
                s.lightbar_enabled = enabled;
            })
            .map_err(|e| e.to_string())?;
        // Chosen by hand now: it replaces the profile's.
        inner.overlay.light = None;
        inner.send_lightbar()
    }

    pub fn set_player_leds(&self, enabled: bool) -> Result<(), String> {
        let mut inner = self.lock();
        inner.settings.update(|s| s.player_leds_enabled = enabled).map_err(|e| e.to_string())?;
        inner.overlay.player_leds = None;
        inner.send_player_leds()
    }

    pub fn set_trigger(&self, side: Side, preset_id: &str) -> Result<(), String> {
        let mut inner = self.lock();
        let id = if presets::get(preset_id).is_some() { preset_id } else { presets::DEFAULT };
        inner.take_triggers();
        match side {
            Side::Left => inner.left_preset = id.to_string(),
            Side::Right => inner.right_preset = id.to_string(),
        }
        // Saved even with the controller away, like the lightbar.
        let saved = inner.settings.update(|s| match side {
            Side::Left => s.left_trigger = id.to_string(),
            Side::Right => s.right_trigger = id.to_string(),
        });
        let result = inner.send_triggers().and(saved.map_err(|e| e.to_string()));
        drop(inner);
        self.invalidate_bridge();
        result
    }

    /// Test of a trigger: firm from rest for [`TEST_LASTS`], then back to
    /// the user's preset.
    pub fn test_trigger(self: &Arc<Self>, side: Side) -> Result<(), String> {
        let effect = ds5::TriggerEffect::Feedback { position: 0, strength: 7 };
        let out = match side {
            Side::Left => Output { left_trigger: Some(effect), ..Default::default() },
            Side::Right => Output { right_trigger: Some(effect), ..Default::default() },
        };
        let test = {
            let mut inner = self.lock();
            inner.pad.send(&out).map_err(|e| e.to_string())?;
            let slot = inner.trigger_test(side);
            *slot = TriggerTest { latest: slot.latest + 1, running: true };
            slot.latest
        };
        let weak = Arc::downgrade(self);
        thread::Builder::new()
            .name("ds5-trigger-test".into())
            .spawn(move || {
                thread::sleep(TEST_LASTS);
                if let Some(service) = weak.upgrade() {
                    service.end_trigger_test(side, test);
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    fn end_trigger_test(self: &Arc<Self>, side: Side, test: u64) {
        {
            let mut inner = self.lock();
            let slot = inner.trigger_test(side);
            // A newer test of this trigger is still running.
            if test != slot.latest {
                return;
            }
            slot.running = false;
        }
        triggers::Pad::write(&AudioHost(Arc::downgrade(self)), side, None);
        self.lock().trigger_epoch += 1;
        // A trigger DSX drives was left as it is above; the bridge writes
        // its own effect again.
        self.invalidate_bridge();
    }

    /// Triggers back to the hand-picked presets, motors stopped.
    pub fn release(&self) {
        let mut inner = self.lock();
        let _ = inner.pad.send(&Output { rumble: Some((0, 0)), ..Default::default() });
        let _ = inner.send_triggers();
    }

    /// Releases the controller on quit: visible to everyone, the user's own
    /// gain on the dongle and the user's own presets on the triggers.
    pub fn shutdown(&self) {
        self.stop.store(true, Ordering::SeqCst);
        {
            let _busy = self.hiding.lock().unwrap_or_else(|p| p.into_inner());
            if ds5::hide::armed() {
                self.set_hidden(false);
            }
        }
        let pad = self.virtual_slot().take();
        if let Some(v) = pad {
            v.stop();
        }
        // Before the bridge: while it runs, DSX's triggers are not touched.
        let engine = self.engine.lock().unwrap_or_else(|p| p.into_inner()).take();
        drop(engine);
        let bt = self.bt_slot().take();
        drop(bt);
        self.stop_gain();
        // Nobody would be left to undo it.
        let _ = self.put_profile_on_dongle(None);
        // Taken out first: its threads may be waiting for this same lock.
        let bridge = self.bridge_slot().take();
        if let Some(b) = bridge {
            b.stop();
        }
        // An isolation must not outlive the app: global audio back on.
        self.isolated.lock().unwrap_or_else(|p| p.into_inner()).take();
        self.audio_lock().release();
        let mut inner = self.lock();
        inner.input = None;
        inner.pad.keep_motors(false);
        let _ = inner.pad.send(&Output { rumble: Some((0, 0)), ..Default::default() });
        // A profile must not stay on the controller with no app to undo it.
        inner.forget_profile();
        let _ = inner.send_lightbar();
        let _ = inner.send_triggers();
    }
}
