//! Things the desktop provides: light or dark and whether to reduce motion
//! (XDG desktop portal, live), the single-instance D-Bus name, and the tray.
//!
//! Each runs on its own thread and reports through a channel that the app
//! drains on every tick.

use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

use ds5_service::virtual_mode::Mode;
use zbus::blocking::Connection;
use zbus::fdo::RequestNameFlags;
use zbus::zvariant::{OwnedValue, Value};

/// What the desktop told us.
#[derive(Debug, Clone)]
pub enum Signal {
    /// The desktop went dark or light, or asks for `still`: less motion.
    Appearance { dark: bool, still: bool },
    /// Another launch asked for the window, or the tray's "Abrir".
    Show,
    /// The tray's "Sair".
    Quit,
    /// Chosen in the tray's menu.
    Mode(Mode),
    AudioTriggers(bool),
}

pub const BUS_NAME: &str = "io.ds5.HapticsManager";
const OBJECT_PATH: &str = "/io/ds5/HapticsManager";

// ---------------------------------------------------------------- portal

fn unwrap_variant(value: Value<'_>) -> Value<'_> {
    match value {
        Value::Value(inner) => unwrap_variant(*inner),
        other => other,
    }
}

fn read_setting(connection: &Connection, key: &str) -> Option<OwnedValue> {
    let reply = connection
        .call_method(
            Some("org.freedesktop.portal.Desktop"),
            "/org/freedesktop/portal/desktop",
            Some("org.freedesktop.portal.Settings"),
            "ReadOne",
            &("org.freedesktop.appearance", key),
        )
        .or_else(|_| {
            // Older portals only have Read (which wraps the value twice).
            connection.call_method(
                Some("org.freedesktop.portal.Desktop"),
                "/org/freedesktop/portal/desktop",
                Some("org.freedesktop.portal.Settings"),
                "Read",
                &("org.freedesktop.appearance", key),
            )
        })
        .ok()?;
    reply.body().deserialize::<OwnedValue>().ok()
}

fn dark_from(value: Value<'_>) -> Option<bool> {
    // 0 no preference, 1 dark, 2 light. "No preference" is treated as dark:
    // that is what this app looked like before.
    match unwrap_variant(value) {
        Value::U32(v) => Some(v != 2),
        _ => None,
    }
}

fn still_from(value: Value<'_>) -> Option<bool> {
    // 0 no preference, 1 reduced.
    match unwrap_variant(value) {
        Value::U32(v) => Some(v == 1),
        _ => None,
    }
}

/// Reads the appearance now and keeps watching `SettingChanged`.
pub fn watch_appearance(tx: Sender<Signal>) {
    thread::Builder::new()
        .name("ds5-appearance".into())
        .spawn(move || {
            let Ok(connection) = Connection::session() else { return };
            let dark = read_setting(&connection, "color-scheme").and_then(|v| dark_from(Value::from(v))).unwrap_or(true);
            // Older portals do not have it: motion stays on.
            let still = read_setting(&connection, "reduced-motion").and_then(|v| still_from(Value::from(v))).unwrap_or(false);
            let (mut current_dark, mut current_still) = (dark, still);
            let _ = tx.send(Signal::Appearance { dark, still });
            let Ok(proxy) = zbus::blocking::Proxy::new(
                &connection,
                "org.freedesktop.portal.Desktop",
                "/org/freedesktop/portal/desktop",
                "org.freedesktop.portal.Settings",
            ) else {
                return;
            };
            let Ok(signals) = proxy.receive_signal("SettingChanged") else { return };
            for message in signals {
                let Ok((namespace, key, value)) = message.body().deserialize::<(String, String, OwnedValue)>() else {
                    continue;
                };
                if namespace != "org.freedesktop.appearance" {
                    continue;
                }
                match key.as_str() {
                    "color-scheme" => current_dark = dark_from(Value::from(value)).unwrap_or(current_dark),
                    "reduced-motion" => current_still = still_from(Value::from(value)).unwrap_or(current_still),
                    _ => continue,
                }
                if tx.send(Signal::Appearance { dark: current_dark, still: current_still }).is_err() {
                    return;
                }
            }
        })
        .ok();
}

// ---------------------------------------------------------- single instance

struct Instance {
    tx: Sender<Signal>,
}

#[zbus::interface(name = "io.ds5.HapticsManager")]
impl Instance {
    fn show(&self) {
        let _ = self.tx.send(Signal::Show);
    }
}

/// Claims the bus name. `None` means another instance already runs: it was
/// asked to show its window, and this process should exit.
pub fn claim_instance(tx: Sender<Signal>) -> Option<Connection> {
    let connection = Connection::session().ok()?;
    // Served before the name is claimed, so a "Show" can never arrive early.
    connection.object_server().at(OBJECT_PATH, Instance { tx }).ok()?;
    // Explicit flags: zbus's default includes AllowReplacement and
    // ReplaceExisting, with which a second launch *takes* the name and both
    // copies run, fighting over the controller and the DSX port.
    if connection.request_name_with_flags(BUS_NAME, RequestNameFlags::DoNotQueue.into()).is_err() {
        let _ = connection.call_method(Some(BUS_NAME), OBJECT_PATH, Some(BUS_NAME), "Show", &());
        return None;
    }
    Some(connection)
}

// ---------------------------------------------------------------- tray

/// What the tray shows.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TrayState {
    /// "DualSense · 25%"
    pub summary: String,
    pub mode: Mode,
    /// Same order as [`MODES`].
    pub available: [bool; MODES.len()],
    pub audio_triggers: bool,
}

pub const MODES: [(Mode, &str); 3] = [(Mode::None, "DualSense"), (Mode::Xbox360, "Xbox 360"), (Mode::Ds4, "DualShock 4")];

struct Tray {
    tx: Sender<Signal>,
    state: TrayState,
    /// Folder holding `ds5-tray-symbolic.png`: the panel loads
    /// `<IconThemePath>/<IconName>.png` (what libayatana does too).
    theme_path: String,
}

impl ksni::Tray for Tray {
    fn id(&self) -> String {
        "ds5-haptics-manager".into()
    }

    fn title(&self) -> String {
        "DS5 Haptics Manager".into()
    }

    fn icon_name(&self) -> String {
        "ds5-tray-symbolic".into()
    }

    fn icon_theme_path(&self) -> String {
        self.theme_path.clone()
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip { title: "DS5 Haptics Manager".into(), description: self.state.summary.clone(), ..Default::default() }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        let _ = self.tx.send(Signal::Show);
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::{CheckmarkItem, MenuItem, RadioGroup, RadioItem, StandardItem};
        // Always the same number of items: only their state changes.
        vec![
            StandardItem { label: self.state.summary.clone(), enabled: false, ..Default::default() }.into(),
            MenuItem::Separator,
            RadioGroup {
                selected: MODES.iter().position(|(m, _)| *m == self.state.mode).unwrap_or(0),
                select: Box::new(|t: &mut Self, i| {
                    if let Some((mode, _)) = MODES.get(i) {
                        let _ = t.tx.send(Signal::Mode(*mode));
                    }
                }),
                options: MODES
                    .iter()
                    .zip(self.state.available)
                    .map(|((_, label), enabled)| RadioItem { label: label.to_string(), enabled, ..Default::default() })
                    .collect(),
            }
            .into(),
            MenuItem::Separator,
            CheckmarkItem {
                label: "Gatilhos por áudio".into(),
                checked: self.state.audio_triggers,
                activate: Box::new(|t: &mut Self| {
                    let _ = t.tx.send(Signal::AudioTriggers(!t.state.audio_triggers));
                }),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: "Abrir DS5".into(),
                activate: Box::new(|t: &mut Self| {
                    let _ = t.tx.send(Signal::Show);
                }),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "Sair".into(),
                activate: Box::new(|t: &mut Self| {
                    let _ = t.tx.send(Signal::Quit);
                }),
                ..Default::default()
            }
            .into(),
        ]
    }
}

/// Starts the tray icon (StatusNotifierItem); `assets` holds `icons/tray`.
pub fn start_tray(tx: Sender<Signal>, assets: &std::path::Path) -> TrayHandle {
    let theme_path = assets.join("icons/tray").display().to_string();
    let service = ksni::TrayService::new(Tray { tx, state: TrayState::default(), theme_path });
    let handle = service.handle();
    service.spawn();
    TrayHandle { handle, shown: TrayState::default() }
}

/// Keeps the tray's menu in step with the app.
pub struct TrayHandle {
    handle: ksni::Handle<Tray>,
    shown: TrayState,
}

impl TrayHandle {
    /// Talks to the panel only when something changed.
    pub fn show(&mut self, state: TrayState) {
        if state != self.shown {
            self.shown = state.clone();
            self.handle.update(|t| t.state = state.clone());
        }
    }
}

pub fn channel() -> (Sender<Signal>, Receiver<Signal>) {
    mpsc::channel()
}

// ---------------------------------------------------------------- signals

static QUIT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

extern "C" fn on_signal(_: libc::c_int) {
    QUIT.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// SIGTERM (logout, `kill`) and SIGINT (Ctrl+C) quit like the tray's
/// "Sair": the service restores the controller and the audio first.
pub fn install_signal_handlers() {
    // SAFETY: the handler only stores to an atomic.
    unsafe {
        libc::signal(libc::SIGTERM, on_signal as *const () as libc::sighandler_t);
        libc::signal(libc::SIGINT, on_signal as *const () as libc::sighandler_t);
    }
}

pub fn quit_requested() -> bool {
    QUIT.load(std::sync::atomic::Ordering::Relaxed)
}
