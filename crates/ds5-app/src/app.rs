//! The window: sidebar, nine pages and settings, over `ds5-service`
//! (called directly, no IPC). Slow calls (dongle, tone, PipeWire, Steam)
//! run on blocking tasks so the window never freezes.
//!
//! Here is what every page needs: the state of the controller, the toast,
//! what is running. Each page draws itself in a file of its own, as methods
//! of [`App`]; those with a lot to remember also have a `State`, their own
//! messages and an `update_*`.

mod audio;
mod capas;
mod configuracoes;
mod controle;
mod diagnostico;
mod dongle_page;
mod eventos;
mod inicio;
mod jogos;
mod perfis;
mod teste;
mod widgets;

use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ds5::{InputState, Side};
use ds5_service::audio_setup;
use ds5_service::bridge::Stats;
use ds5_service::events::Event;
use ds5_service::notify::BatteryAlert;
use ds5_service::pipewire::{self, Role};
use ds5_service::virtual_mode::Mode;
use ds5_service::{steam, AudioInfo, AudioStatus, Service, Snapshot};
use iced::widget::{button, canvas, column, container, image, mouse_area, opaque, row, scrollable, stack, text, Column, Space};
use iced::{time, window, Alignment, Color, Element, Length, Subscription, Task, Theme};

use crate::blur;
use crate::splash::Splash;
use crate::meters::Meters;
use crate::motion::{Motion, Ring};
use crate::style::{self, Tokens};
use crate::system::{Signal, TrayHandle, TrayState, MODES};
use audio::AudioChoice;
use capas::CoversMessage;
use configuracoes::Notice;
use controle::Tab;
use diagnostico::{Diagnostics, diagnostics};
use dongle_page::DongleMessage;
use jogos::{GameRef, GamesMessage};
use perfis::ProfilesMessage;
use widgets::ButtonKind;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Dashboard,
    Audio,
    Controle,
    Teste,
    Diagnostico,
    Perfis,
    Jogos,
    Dongle,
    Eventos,
    Configuracoes,
}

impl Page {
    /// The sidebar: what is used to play, and what is used to find out why
    /// something does not work. The app's own settings are at its foot.
    const NAV: [&'static [Page]; 2] = [
        &[Page::Dashboard, Page::Controle, Page::Perfis, Page::Jogos, Page::Audio, Page::Dongle],
        &[Page::Teste, Page::Diagnostico, Page::Eventos],
    ];

    fn title(self) -> &'static str {
        match self {
            Page::Dashboard => "Início",
            Page::Audio => "Áudio",
            Page::Controle => "Controle",
            Page::Teste => "Teste",
            Page::Diagnostico => "Diagnóstico",
            Page::Perfis => "Perfis",
            Page::Jogos => "Jogos",
            Page::Dongle => "Dongle",
            Page::Eventos => "Eventos",
            Page::Configuracoes => "Configurações",
        }
    }

    fn description(self) -> &'static str {
        match self {
            Page::Dashboard => "Estado do controle e os ajustes mais usados.",
            Page::Audio => "O som que vira vibração, e para onde ele vai.",
            Page::Controle => "Modo, gatilhos e luzes.",
            Page::Teste => "Botões, eixos, touchpad e sensores, ao vivo.",
            Page::Diagnostico => "Leitura técnica de cada subsistema.",
            Page::Perfis => "Ajustes por jogo, aplicados sozinhos quando ele abre.",
            Page::Jogos => "Quais jogos usam o DualSense, e o que usam dele.",
            Page::Dongle => "Ajustes guardados no próprio dongle.",
            Page::Eventos => "O que a ponte DSX recebe e o histórico do app.",
            Page::Configuracoes => "Ponte UDP, aparência, capas, notificações e versão.",
        }
    }

    /// Sidebar icon: the Lucide set the old app used (`assets/icons/ui`).
    fn icon(self) -> &'static str {
        match self {
            Page::Dashboard => "layout-dashboard",
            Page::Audio => "audio-lines",
            Page::Controle => "gamepad-2",
            Page::Teste => "test-tube-diagonal",
            Page::Diagnostico => "activity",
            Page::Perfis => "layers",
            Page::Jogos => "joystick",
            Page::Dongle => "usb",
            Page::Eventos => "list",
            Page::Configuracoes => "settings-2",
        }
    }

    /// Pages that show live input.
    fn wants_input(self) -> bool {
        matches!(self, Page::Dashboard | Page::Teste)
    }

    /// Pages that show the audio analysis moving.
    fn wants_meters(self) -> bool {
        matches!(self, Page::Audio | Page::Controle | Page::Diagnostico)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub id: String,
    pub label: String,
}

impl std::fmt::Display for Choice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.label)
    }
}

#[derive(Debug, Clone)]
pub enum Message {
    Tick,
    InputTick,
    MeterTick,
    /// One step of the bars towards their newest reading.
    MeterFrame,
    Signal,
    WindowOpened(window::Id),
    /// The opening moves on, or is clicked away.
    SplashFrame(Instant),
    /// Something in the window moves on.
    MotionFrame(Instant),
    SkipSplash,
    /// Whether there is one, from the settings.
    Opening(bool),
    /// Whether the desktop blurs behind the window now.
    Glass(bool),
    WindowBlur(bool),
    CloseRequested(window::Id),
    Go(Page),
    /// Controle, open on one of its tabs.
    GoTab(Tab),
    Done(Result<String, String>),
    DismissToast,
    // Controle
    LightbarEnabled(bool),
    ColorLive(usize, u8),
    BrightnessLive(u8),
    LightbarCommit,
    PickColor([u8; 3]),
    PlayerLeds(bool),
    Trigger(Side, Choice),
    TestTrigger(Side),
    VirtualMode(Mode),
    Hide(bool),
    AudioSet(AudioChoice),
    /// (sensitivity, intensity) while a slider is dragged.
    LevelsLive(u8, u8),
    /// The strength over Bluetooth, while its slider is dragged.
    BtStrength(u8),
    Udp(bool),
    // Configurações
    PortInput(String),
    SavePort,
    Notify(Notice, bool),
    // Áudio
    AudioLoaded(Box<AudioInfo>),
    RefreshAudio,
    SetupLoaded(Box<audio_setup::Report>),
    RepairAudio,
    PickSink(Choice),
    PickRole(Choice),
    PickApp(String),
    Isolate,
    RestoreAudio,
    Tone(Option<pipewire::Channel>),
    // Eventos
    CopyEvents,
    CopyText(String),
    ClearEvents,
    // Background reads
    ActiveGame(Option<(String, String)>),
    DiagnosticsLoaded(Box<Diagnostics>),
    // Pages with messages of their own
    Dongle(DongleMessage),
    Profiles(ProfilesMessage),
    Covers(CoversMessage),
    Games(GamesMessage),
}

/// A passing message about the last action.
struct Toast {
    ok: bool,
    message: String,
    /// `None` = until closed or replaced.
    until: Option<Instant>,
}

impl Toast {
    /// A confirmation stays long enough to read; an error stays until it
    /// was seen.
    fn new(ok: bool, message: String, now: Instant) -> Toast {
        let reading = Duration::from_millis(50 * message.chars().count() as u64);
        Toast { ok, message, until: ok.then(|| now + Duration::from_secs(3) + reading) }
    }

    fn over(&self, now: Instant) -> bool {
        self.until.is_some_and(|t| now >= t)
    }
}

pub struct App {
    service: Arc<Service>,
    signals: Arc<Mutex<Receiver<Signal>>>,
    assets: PathBuf,
    window: Option<window::Id>,
    page: Page,
    tab: Tab,
    tray: TrayHandle,
    t: Tokens,
    glass: bool,
    snapshot: Snapshot,
    events: Vec<Event>,
    last_seq: u64,
    udp: Stats,
    input: Option<InputState>,
    holding_input: bool,
    toast: Option<Toast>,
    busy: bool,
    /// What is running, and since when.
    working: Option<(&'static str, Instant)>,
    // Controle (live values while a slider is dragged)
    color: [u8; 3],
    brightness: u8,
    editing_light: bool,
    port_text: String,
    levels: Option<(u8, u8)>,
    bt_strength: Option<u8>,
    // Áudio
    analysis: Option<AudioStatus>,
    meters: Meters,
    /// The desktop asks for less motion.
    still: bool,
    /// The opening, until it is over: only the first window has one.
    splash: Option<Splash>,
    motion: Motion,
    /// The profile in use the last time it was looked at, for the card of its
    /// game to glow when it changes.
    last_profile: Option<String>,
    audio: Option<AudioInfo>,
    app_choice: Option<String>,
    setup: Option<audio_setup::Report>,
    last_setup: Option<Instant>,
    // Pages with a state of their own
    profiles: perfis::State,
    games: jogos::State,
    covers: capas::State,
    dongle: dongle_page::State,
    // More than one page
    /// The games Steam has installed.
    installed: Vec<GameRef>,
    /// `(appid, name)` of the one that is running.
    active_game: Option<(String, String)>,
    last_game_check: Option<Instant>,
    diagnostics: Option<Diagnostics>,
    last_diag: Option<Instant>,
}

/// Runs `f` on a blocking thread and maps its result to a message.
fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static, map: impl Fn(T) -> Message + Send + 'static) -> Task<Message> {
    Task::perform(async move { tokio::task::spawn_blocking(f).await.expect("tarefa") }, map)
}

fn window_settings() -> window::Settings {
    window::Settings {
        size: iced::Size::new(1220.0, 860.0),
        min_size: Some(iced::Size::new(900.0, 620.0)),
        exit_on_close_request: false,
        // Painted opaque until the desktop agrees to blur what is behind.
        transparent: true,
        platform_specific: window::settings::PlatformSpecific {
            // Must match the .desktop file name, or the taskbar shows a
            // generic icon (Wayland matches windows by app_id).
            application_id: "ds5-haptics-manager".into(),
            ..Default::default()
        },
        ..Default::default()
    }
}

impl App {
    pub fn new(service: Arc<Service>, signals: Receiver<Signal>, tray: TrayHandle, assets: PathBuf, hidden: bool) -> (App, Task<Message>) {
        let snapshot = service.snapshot();
        let t = Tokens::new(true);
        let s = &snapshot.settings;
        let app = App {
            color: s.lightbar_color,
            brightness: s.lightbar_brightness,
            port_text: s.udp_port.to_string(),
            last_profile: snapshot.active_profile.clone(),
            motion: { let mut m = Motion::default(); m.pad(snapshot.connected, false); m },
            splash: s.opening.then(Splash::default),
            service,
            signals: Arc::new(Mutex::new(signals)),
            assets,
            window: None,
            page: start_page(),
            tab: start_tab(),
            tray,
            t,
            glass: false,
            snapshot,
            events: Vec::new(),
            last_seq: 0,
            udp: Stats::default(),
            input: None,
            holding_input: false,
            toast: None,
            busy: false,
            working: None,
            editing_light: false,
            levels: None,
            bt_strength: None,
            analysis: None,
            meters: Meters::default(),
            still: false,
            audio: None,
            app_choice: None,
            setup: None,
            last_setup: None,
            profiles: perfis::State::default(),
            games: jogos::State::default(),
            covers: capas::State::load(),
            dongle: dongle_page::State::default(),
            installed: Vec::new(),
            active_game: None,
            last_game_check: None,
            diagnostics: None,
            last_diag: None,
        };
        let task = if hidden { Task::none() } else { open_window() };
        (app, task)
    }

    pub fn title(&self, _: window::Id) -> String {
        "DS5 · Haptics Manager".into()
    }

    pub fn theme(&self, _: window::Id) -> Theme {
        self.t.theme()
    }

    /// What is drawn under everything: nothing, when the desktop shows.
    pub fn style(&self, theme: &Theme) -> iced::daemon::Appearance {
        let background_color = if self.glass { Color::TRANSPARENT } else { self.t.bg };
        iced::daemon::Appearance { background_color, text_color: theme.palette().text }
    }

    /// Sets in motion what changed since the last time.
    fn follow_changes(&mut self) {
        let window = self.window.is_some() && self.splash.is_none();
        self.motion.pad(self.snapshot.connected, window && self.page == Page::Dashboard);
        if self.last_profile == self.snapshot.active_profile {
            return;
        }
        self.last_profile = self.snapshot.active_profile.clone();
        let Some(name) = self.last_profile.clone() else { return };
        if window && matches!(self.page, Page::Perfis | Page::Jogos) {
            let light = self.service.profile(&name).and_then(|p| p.light).filter(|(_, _, on)| *on);
            self.motion.pulse(&name, light.map_or(self.t.accent, |([r, g, b], ..)| Color::from_rgb8(r, g, b)));
        }
    }

    fn ask_blur(&self) -> Task<Message> {
        let Some(id) = self.window else { return Task::none() };
        let on = self.snapshot.settings.window_blur;
        window::run_with_handle(id, move |handle| blur::set(handle, on)).map(Message::Glass)
    }

    pub fn subscription(&self) -> Subscription<Message> {
        let mut subs = vec![
            time::every(Duration::from_millis(250)).map(|_| Message::Tick),
            window::close_requests().map(Message::CloseRequested),
        ];
        if self.window.is_some() && self.page.wants_input() {
            subs.push(time::every(Duration::from_millis(33)).map(|_| Message::InputTick));
        }
        if self.window.is_some() && self.page.wants_meters() && self.snapshot.settings.audio_dsp_enabled {
            subs.push(time::every(Duration::from_millis(66)).map(|_| Message::MeterTick));
        }
        // Only while a bar is on its way: at rest nothing is redrawn.
        if self.bars_move() && self.meters.moving() {
            subs.push(time::every(Duration::from_millis(16)).map(|_| Message::MeterFrame));
        }
        // Nothing is redrawn while nothing moves.
        if self.motion.moving() && self.window.is_some() && self.splash.is_none() {
            subs.push(window::frames().map(Message::MotionFrame));
        }
        if self.splash.is_some() && self.window.is_some() {
            subs.push(window::frames().map(Message::SplashFrame));
        }
        Subscription::batch(subs)
    }

    fn read_analysis(&mut self) {
        // Busy starting or stopping: what is on screen stays for now.
        if let Ok(status) = self.service.audio_status() {
            self.analysis = status;
        }
        let engine = self.analysis.as_ref().map(|a| &a.engine);
        let reading = engine.and_then(|e| e.reading.as_ref());
        self.meters.aim([
            engine.map_or(0.0, |e| e.triggers.left),
            engine.map_or(0.0, |e| e.triggers.right),
            reading.map_or(0.0, |r| r.absolute),
            reading.map_or(0.0, |r| r.level),
        ]);
        if !self.bars_move() {
            self.meters.jump();
        }
    }

    /// The bars are on screen and may glide.
    fn bars_move(&self) -> bool {
        let shown = self.page == Page::Diagnostico || (self.page == Page::Controle && self.tab == Tab::Gatilhos);
        shown && self.window.is_some() && !self.still && self.snapshot.settings.audio_dsp_enabled
    }

    fn sync_input(&mut self) {
        let want = self.window.is_some() && self.page.wants_input();
        if want && !self.holding_input {
            self.service.acquire_input();
            self.holding_input = true;
        } else if !want && self.holding_input {
            self.service.release_input();
            self.holding_input = false;
            self.input = None;
        }
    }

    fn begin(&mut self, what: &'static str) {
        self.busy = true;
        self.working = Some((what, Instant::now()));
    }

    fn toast_result(&mut self, result: Result<String, String>) {
        let (ok, message) = match result {
            Ok(m) => (true, m),
            Err(e) => (false, e),
        };
        self.toast = Some(Toast::new(ok, message, Instant::now()));
        self.motion.toast(true);
    }

    fn act(&mut self, result: Result<(), String>, ok: &str) {
        self.toast_result(result.map(|()| ok.to_string()));
        self.snapshot = self.service.snapshot();
    }

    fn load_page(&mut self) -> Task<Message> {
        match self.page {
            Page::Audio => {
                let s = self.service.clone();
                let info = blocking(move || s.audio_info(), |a| Message::AudioLoaded(Box::new(a)));
                Task::batch([info, self.check_setup()])
            }
            Page::Perfis => self.update_profiles(ProfilesMessage::Refresh),
            Page::Jogos => self.update_games(GamesMessage::Refresh),
            Page::Dongle if self.dongle.info.is_none() => self.update_dongle(DongleMessage::Read),
            _ => Task::none(),
        }
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Tick => {
                self.snapshot = self.service.snapshot();
                self.follow_changes();
                if self.toast.as_ref().is_some_and(|t| t.over(Instant::now())) {
                    self.motion.toast(false);
                }
                self.motion.ring(self.awaited().is_some());
                if self.motion.toast_gone() {
                    self.toast = None;
                }
                if !self.editing_light {
                    self.color = self.snapshot.settings.lightbar_color;
                    self.brightness = self.snapshot.settings.lightbar_brightness;
                }
                self.tray.show(tray_state(&self.service, &self.snapshot));
                for e in self.service.events_since(self.last_seq) {
                    self.last_seq = e.seq;
                    self.events.push(e);
                }
                if self.events.len() > 500 {
                    let excess = self.events.len() - 500;
                    self.events.drain(..excess);
                }
                self.udp = self.service.udp_stats();
                self.read_analysis();
                let mut tasks = vec![self.update(Message::Signal)];
                if self.window.is_some() {
                    let now = Instant::now();
                    if self.page == Page::Dashboard && self.last_game_check.is_none_or(|t| now - t > Duration::from_secs(5)) {
                        self.last_game_check = Some(now);
                        tasks.push(blocking(active_game, Message::ActiveGame));
                    }
                    if self.page == Page::Diagnostico && self.last_diag.is_none_or(|t| now - t > Duration::from_secs(3)) {
                        self.last_diag = Some(now);
                        let s = self.service.clone();
                        tasks.push(blocking(move || diagnostics(&s), |d| Message::DiagnosticsLoaded(Box::new(d))));
                    }
                    // Not while something runs: a setup being changed would
                    // read as a broken one.
                    let shown = matches!(self.page, Page::Dashboard | Page::Audio | Page::Diagnostico);
                    if shown && !self.busy && self.last_setup.is_none_or(|t| now - t > Duration::from_secs(10)) {
                        tasks.push(self.check_setup());
                    }
                    tasks.push(self.ask_covers());
                }
                Task::batch(tasks)
            }
            Message::InputTick => {
                self.input = self.service.input();
                // At the pace of this page, which is redrawn for the triggers.
                let s = &self.snapshot;
                self.motion.charge(s.connected && s.charging && s.battery.is_some_and(|b| b < 100), Instant::now());
                Task::none()
            }
            Message::MeterTick => {
                self.read_analysis();
                Task::none()
            }
            Message::MeterFrame => {
                self.meters.step(Instant::now());
                Task::none()
            }
            Message::Signal => {
                let signals: Vec<Signal> = self.signals.lock().map(|rx| rx.try_iter().collect()).unwrap_or_default();
                let mut signals = signals;
                if crate::system::quit_requested() {
                    signals.push(Signal::Quit);
                }
                let mut tasks = Vec::new();
                for signal in signals {
                    match signal {
                        Signal::Appearance { dark, still } => {
                            self.still = still;
                            self.motion.still = still;
                            if still {
                                self.motion.jump();
                                self.splash = None;
                            }
                            self.t = Tokens::new(dark).with_glass(self.glass);
                        }
                        Signal::Show => match self.window {
                            Some(id) => tasks.push(window::gain_focus(id)),
                            None => tasks.push(open_window()),
                        },
                        Signal::Mode(mode) => tasks.push(self.update(Message::VirtualMode(mode))),
                        Signal::AudioTriggers(on) => tasks.push(self.update(Message::AudioSet(AudioChoice::Triggers(on)))),
                        Signal::Quit => {
                            self.service.shutdown();
                            tasks.push(iced::exit());
                        }
                    }
                }
                Task::batch(tasks)
            }
            Message::WindowOpened(id) => {
                self.window = Some(id);
                self.sync_input();
                // The desktop's colours and its wish for less motion, which
                // the opening needs from its first frame.
                let signals = self.update(Message::Signal);
                Task::batch([signals, self.ask_blur(), self.load_page()])
            }
            Message::SplashFrame(now) => {
                if self.splash.as_mut().is_some_and(|s| !s.step(now)) {
                    self.splash = None;
                }
                Task::none()
            }
            Message::SkipSplash => {
                if let Some(splash) = &mut self.splash {
                    splash.skip();
                }
                Task::none()
            }
            Message::Opening(on) => {
                let r = self.service.update_settings(|s| s.opening = on);
                self.act(r, if on { "O app abre com a animação." } else { "O app abre direto." });
                Task::none()
            }
            Message::Glass(on) => {
                self.glass = on;
                self.t = Tokens::new(self.t.dark).with_glass(on);
                Task::none()
            }
            Message::WindowBlur(on) => {
                let r = self.service.update_settings(|s| s.window_blur = on);
                self.act(r, if on { "Fundo com desfoque ligado." } else { "Fundo sólido." });
                self.ask_blur()
            }
            Message::CloseRequested(id) => {
                // Close hides to the tray: the service keeps running.
                self.window = None;
                self.splash = None;
                self.motion.jump();
                self.sync_input();
                window::close(id)
            }
            Message::Go(page) => {
                if page != self.page {
                    self.motion.page();
                }
                self.page = page;
                self.profiles.ask = None;
                self.dongle.ask = None;
                self.sync_input();
                Task::batch([self.load_page(), to_top()])
            }
            Message::GoTab(tab) => {
                self.tab = tab;
                if self.page == Page::Controle { to_top() } else { self.update(Message::Go(Page::Controle)) }
            }
            Message::Done(result) => {
                self.busy = false;
                self.working = None;
                self.last_setup = None;
                // Asked from the tray: nobody would see why it failed.
                let show = if result.is_err() && self.window.is_none() { open_window() } else { Task::none() };
                self.toast_result(result);
                self.snapshot = self.service.snapshot();
                if self.page == Page::Audio {
                    return Task::batch([show, self.load_page()]);
                }
                show
            }
            Message::MotionFrame(now) => {
                self.motion.step(now);
                if self.motion.toast_gone() {
                    self.toast = None;
                }
                Task::none()
            }
            Message::DismissToast => {
                self.motion.toast(false);
                if self.motion.toast_gone() {
                    self.toast = None;
                }
                Task::none()
            }
            Message::LightbarEnabled(on) => {
                let r = self.service.set_lightbar(self.color, self.brightness, on);
                self.act(r, "Barra de luz atualizada.");
                Task::none()
            }
            Message::ColorLive(i, v) => {
                self.editing_light = true;
                self.color[i] = v;
                Task::none()
            }
            Message::BrightnessLive(v) => {
                self.editing_light = true;
                self.brightness = v;
                Task::none()
            }
            Message::LightbarCommit => {
                self.editing_light = false;
                let enabled = self.snapshot.settings.lightbar_enabled;
                let r = self.service.set_lightbar(self.color, self.brightness, enabled);
                self.act(r, "Barra de luz atualizada.");
                Task::none()
            }
            Message::PickColor(color) => {
                self.color = color;
                self.update(Message::LightbarCommit)
            }
            Message::PlayerLeds(on) => {
                let r = self.service.set_player_leds(on);
                self.act(r, "LEDs de jogador atualizados.");
                Task::none()
            }
            Message::Trigger(side, choice) => {
                let r = self.service.set_trigger(side, &choice.id);
                self.act(r, &format!("{}: {}", if side == Side::Left { "L2" } else { "R2" }, choice.label));
                Task::none()
            }
            Message::TestTrigger(side) => {
                let r = self.service.test_trigger(side);
                self.act(r, "Aperte o gatilho agora: ele fica firme por 3 segundos.");
                Task::none()
            }
            // The tray and the dashboard can ask while another change runs,
            // and a list of choices stays open.
            Message::VirtualMode(_) | Message::AudioSet(_) | Message::Hide(_) | Message::Udp(_) | Message::SavePort | Message::PickSink(_) if self.busy => Task::none(),
            Message::VirtualMode(mode) => {
                let s = self.service.clone();
                self.begin("Trocando o modo do controle…");
                blocking(move || s.set_virtual_mode(mode).map(|()| format!("Modo do controle: {}", mode.label())), Message::Done)
            }
            Message::Hide(on) => {
                let s = self.service.clone();
                self.begin("Mudando a visibilidade do DualSense…");
                let message = if on { "O DualSense fica escondido enquanto o controle virtual estiver ativo." } else { "O DualSense fica visível para todos os programas." };
                blocking(move || s.set_hide(on).map(|()| message.to_string()), Message::Done)
            }
            Message::LevelsLive(sensitivity, intensity) => {
                self.levels = Some((sensitivity, intensity));
                Task::none()
            }
            Message::BtStrength(strength) => {
                self.bt_strength = Some(strength);
                Task::none()
            }
            Message::AudioSet(choice) => {
                self.levels = None;
                self.bt_strength = None;
                let s = self.service.clone();
                self.begin("Aplicando…");
                let done = choice.done();
                blocking(move || s.change_audio(|settings| choice.apply(settings)).map(|()| done.to_string()), Message::Done)
            }
            Message::Udp(on) => {
                // Its threads take up to half a second to stop.
                let s = self.service.clone();
                let (doing, done) = if on { ("Ligando a ponte…", "Ponte UDP ligada.") } else { ("Desligando a ponte…", "Ponte UDP desligada.") };
                self.begin(doing);
                blocking(move || s.set_udp(on).map(|()| done.to_string()), Message::Done)
            }
            Message::PortInput(t) => {
                self.port_text = t.chars().filter(char::is_ascii_digit).take(5).collect();
                Task::none()
            }
            Message::SavePort => {
                let Some(port) = self.port_text.parse::<u16>().ok().filter(|p| *p > 0) else {
                    self.toast_result(Err("Porta inválida (1-65535)".into()));
                    return Task::none();
                };
                let s = self.service.clone();
                self.begin("Trocando a porta…");
                blocking(move || s.set_udp_port(port).map(|()| "Porta salva.".to_string()), Message::Done)
            }
            Message::Notify(notice, on) => {
                let r = self.service.update_settings(|s| match notice {
                    Notice::Connect => s.notify_connect = on,
                    Notice::Disconnect => s.notify_disconnect = on,
                    Notice::Battery => s.notify_battery_on_connect = on,
                    Notice::Charge => s.notify_battery = on,
                    Notice::Sound => s.notify_sound = on,
                });
                self.act(r, "Notificações atualizadas.");
                Task::none()
            }
            Message::AudioLoaded(info) => {
                self.audio = Some(*info);
                Task::none()
            }
            Message::RefreshAudio => self.load_page(),
            Message::SetupLoaded(report) => {
                // Read before the repair that is running now.
                if !self.busy {
                    self.setup = Some(*report);
                }
                Task::none()
            }
            Message::RepairAudio => {
                let s = self.service.clone();
                self.begin("Configurando o PipeWire… pode levar até um minuto, e o som para por um instante.");
                blocking(move || s.repair_audio_setup(), Message::Done)
            }
            Message::PickSink(c) => {
                // Asks PipeWire, and waits if the dongle is coming back.
                let s = self.service.clone();
                self.begin("Trocando o dispositivo…");
                let set = move || s.set_sink(c.id.parse().map_err(|_| "Dispositivo inválido")?).map(|()| "Dispositivo escolhido.".to_string());
                blocking(set, Message::Done)
            }
            Message::PickRole(c) => {
                let role = Role::parse(&c.id).unwrap_or(Role::Speaker);
                let s = self.service.clone();
                self.begin("Trocando os canais…");
                blocking(move || s.set_role(role).map(|()| "Canais escolhidos.".to_string()), Message::Done)
            }
            Message::PickApp(a) => {
                self.app_choice = Some(a);
                Task::none()
            }
            Message::Isolate => {
                let Some(app) = self.app_choice.clone() else { return Task::none() };
                let s = self.service.clone();
                self.begin("Isolando o app…");
                blocking(move || s.isolate_app(&app).map(|()| format!("Só o áudio de {app} vai para o controle.")), Message::Done)
            }
            Message::RestoreAudio => {
                let s = self.service.clone();
                self.begin("Religando o som do PC…");
                blocking(move || s.restore_audio().map(|()| "Todo o som do PC volta a vibrar.".to_string()), Message::Done)
            }
            Message::Tone(only) => {
                let s = self.service.clone();
                self.begin("Tocando o teste…");
                blocking(move || s.test_tone(only).map(|()| "Tom de teste tocado.".to_string()), Message::Done)
            }
            Message::CopyEvents => {
                let all = self.events.iter().map(|e| e.line.clone()).collect::<Vec<_>>().join("\n");
                self.toast_result(Ok("Eventos copiados.".into()));
                iced::clipboard::write(all)
            }
            Message::CopyText(value) => {
                self.toast_result(Ok("Copiado.".into()));
                iced::clipboard::write(value)
            }
            Message::ClearEvents => {
                self.service.clear_events();
                self.events.clear();
                Task::none()
            }
            Message::ActiveGame(g) => {
                self.active_game = g;
                Task::none()
            }
            Message::DiagnosticsLoaded(d) => {
                self.diagnostics = Some(*d);
                Task::none()
            }
            Message::Dongle(m) => self.update_dongle(m),
            Message::Profiles(m) => self.update_profiles(m),
            Message::Covers(m) => self.update_covers(m),
            Message::Games(m) => self.update_games(m),
        }
    }

    // ------------------------------------------------------------------ view

    pub fn view(&self, _: window::Id) -> Element<'_, Message> {
        let Some(splash) = &self.splash else { return self.page_view() };
        let t = self.t;
        let solid = splash.solid();
        let cover = container(canvas(splash.picture(t.text, t.accent)).width(Length::Fill).height(Length::Fill))
            .style(move |_: &Theme| container::Style { background: Some(Color { a: solid, ..t.bg }.into()), ..Default::default() });
        // Nothing under it takes the click that sends it away.
        let cover = opaque(mouse_area(cover).on_press(Message::SkipSplash));
        // The page is only drawn once it can be seen.
        if splash.leaving() { stack![self.page_view(), cover].into() } else { cover }
    }

    fn page_view(&self) -> Element<'_, Message> {
        let t = self.t;
        let badge = container(style::icon(self.page.icon(), 22.0, t.accent))
            .padding(11)
            .style(move |_: &Theme| container::Style { background: Some(t.accent_soft.into()), border: iced::border::rounded(12), ..Default::default() });
        let header = row![
            badge,
            column![
                text(self.page.title()).size(26).font(style::SEMIBOLD),
                text(self.page.description()).size(14).color(t.muted),
            ]
            .spacing(2)
            .width(Length::Fill),
            self.header_actions(),
        ]
        .spacing(16)
        .align_y(Alignment::Center);
        let body: Element<'_, Message> = match self.page {
            Page::Dashboard => self.dashboard(),
            Page::Audio => self.audio_page(),
            Page::Controle => self.controle(),
            Page::Teste => self.teste(),
            Page::Diagnostico => self.diagnostico(),
            Page::Perfis => self.perfis(),
            Page::Jogos => self.jogos(),
            Page::Dongle => self.dongle_page(),
            Page::Eventos => self.eventos(),
            Page::Configuracoes => self.configuracoes(),
        };
        let pending = self.pending_dongle();
        // Room for the bar that floats over the end of the page.
        let main = column![header, body].push_maybe(pending.is_some().then(|| Space::with_height(80))).spacing(20);
        // A new page comes up into its place, out of the background. The same
        // height all along, or a scrollbar would come and go.
        let to_go = self.motion.page_to_go();
        let around = iced::Padding { top: 28.0 + 12.0 * to_go, right: 32.0, bottom: 28.0 - 12.0 * to_go, left: 32.0 };
        let content = container(container(main).max_width(1040).padding(around)).width(Length::Fill).center_x(Length::Fill);
        // The desktop shows through a window of glass: there, less of a cover.
        let solid = to_go * if self.glass { 0.6 } else { 1.0 };
        let cover = (to_go > 0.0).then(|| container(Space::new(Length::Fill, Length::Fill)).style(move |_: &Theme| container::Style { background: Some(Color { a: solid, ..t.bg }.into()), ..Default::default() }));
        // Over the page, not in it: the action may be far down the scroll.
        let page = stack![scrollable(content).id(page_scroll()).height(Length::Fill)].push_maybe(cover).push_maybe(self.overlay(pending));
        container(row![self.sidebar(), page]).style(t.page()).into()
    }

    /// Along the edge of the window, a hairline away from the page: the
    /// controller, the pages, and the settings at the foot.
    fn sidebar(&self) -> Element<'_, Message> {
        let t = self.t;
        let entry = |page: Page| -> Element<'_, Message> {
            let active = page == self.page;
            let label = text(page.title()).size(14).font(if active { style::SEMIBOLD } else { style::FONT });
            let content = row![style::icon(page.icon(), 18.0, if active { t.on_fill } else { t.muted }), label].spacing(12).align_y(Alignment::Center);
            button(content).width(Length::Fill).padding([8, 12]).style(t.nav(active)).on_press(Message::Go(page)).into()
        };
        let line = || container(container(Space::with_height(1)).width(Length::Fill).height(1).style(t.divider())).padding([8, 12]);
        let mut nav = Column::new().spacing(2);
        for (i, pages) in Page::NAV.iter().enumerate() {
            nav = nav.push_maybe((i > 0).then(line));
            nav = pages.iter().fold(nav, |col, &page| col.push(entry(page)));
        }
        let brand = row![
            image(image::Handle::from_path(self.assets.join("icons/hicolor/128x128/apps/ds5-haptics-manager.png"))).width(30).height(30),
            text("DS5 Haptics").size(16).font(style::SEMIBOLD),
        ]
        .spacing(10)
        .align_y(Alignment::Center);
        let panel = column![
            container(brand).padding(iced::Padding { top: 6.0, right: 8.0, bottom: 2.0, left: 8.0 }),
            self.controller_card(),
            nav,
            Space::with_height(Length::Fill),
            entry(Page::Configuracoes),
        ]
        .spacing(12);
        let panel = container(panel).padding([16, 12]).width(228).height(Length::Fill).style(t.sidebar());
        row![panel, container(Space::with_width(1)).height(Length::Fill).style(t.divider())].into()
    }

    /// The controller at a glance, on every page; it leads to Início.
    fn controller_card(&self) -> Element<'_, Message> {
        let t = self.t;
        let s = &self.snapshot;
        let (color, state) = match s.link {
            Some(link) => (t.success, link.label()),
            None if s.connected => (t.success, "Conectado"),
            None if s.blocked.is_some() => (t.warning, "Bloqueado"),
            None if s.dongle_idle => (t.accent, "Dongle pronto"),
            None => (t.muted, "Desconectado"),
        };
        let battery = s.battery.filter(|_| s.connected);
        let ink = if low_battery(s) { t.warning } else { t.text };
        // The dot is drawn: Open Sans has no "●".
        let dot = container(Space::new(8, 8))
            .style(move |_: &Theme| container::Style { background: Some(color.into()), border: iced::border::rounded(4), ..Default::default() });
        let name = row![text("DualSense").size(14).font(style::SEMIBOLD).width(Length::Fill)]
            .push_maybe(battery.map(|b| text(format!("{b}%")).size(12).font(style::SEMIBOLD).color(ink)))
            .align_y(Alignment::Center);
        let state = row![dot, text(state).size(12).color(t.muted)].spacing(7).align_y(Alignment::Center);
        let content = row![style::icon("gamepad-2", 24.0, color), column![name, state].spacing(3).width(Length::Fill)].spacing(12).align_y(Alignment::Center);
        button(content).width(Length::Fill).padding([10, 12]).style(t.secondary()).on_press(Message::Go(Page::Dashboard)).into()
    }

    /// What floats over the bottom of the page.
    fn overlay<'a>(&'a self, pending: Option<Element<'a, Message>>) -> Option<Element<'a, Message>> {
        let toast = self.working_view().or_else(|| self.toast_view());
        (toast.is_some() || pending.is_some()).then(|| {
            let items = column![].push_maybe(toast).push_maybe(pending).spacing(10).align_x(Alignment::Center);
            container(items).width(Length::Fill).height(Length::Fill).padding(24).center_x(Length::Fill).align_bottom(Length::Fill).into()
        })
    }

    /// Says what the app is doing once it takes long enough to wonder.
    /// What has been running for long enough to say so.
    fn awaited(&self) -> Option<&'static str> {
        self.working.filter(|(_, since)| since.elapsed() > Duration::from_millis(250)).map(|(what, _)| what)
    }

    fn working_view(&self) -> Option<Element<'_, Message>> {
        let t = self.t;
        let what = self.awaited()?;
        let ring = canvas(Ring { at: self.motion.ring_at(), track: Color { a: 0.14, ..t.text }, piece: t.accent }).width(18).height(18);
        let body = row![ring, text(what).size(14)].spacing(12).align_y(Alignment::Center);
        Some(container(body).padding([13, 16]).style(t.toast(t.accent, 1.0)).into())
    }

    fn toast_view(&self) -> Option<Element<'_, Message>> {
        let t = self.t;
        let toast = self.toast.as_ref()?;
        let there = self.motion.toast_there()?;
        let faded = |c: Color| Color { a: c.a * there, ..c };
        let (color, icon) = if toast.ok { (t.accent, "circle-check") } else { (t.danger, "circle-alert") };
        let body = row![
            style::icon(icon, 18.0, faded(color)),
            text(toast.message.clone()).size(14).width(Length::Fill),
            button(style::icon("x", 16.0, faded(t.muted))).padding(6).style(t.ghost()).on_press(Message::DismissToast),
        ]
        .spacing(12)
        .align_y(Alignment::Center);
        let body = container(body).max_width(640).padding([10, 14]).style(t.toast(color, there));
        // Comes up from the edge, in room of its own: nothing else moves.
        Some(container(body).padding(iced::Padding { top: 18.0 * (1.0 - there), ..iced::Padding::ZERO }).into())
    }


    /// Buttons that belong to the whole page, at the right of its title.
    fn header_actions(&self) -> Element<'_, Message> {
        let busy = self.busy;
        let actions: Vec<Element<'_, Message>> = match self.page {
            Page::Audio => vec![self.btn("Atualizar", Some("refresh-cw"), ButtonKind::Secondary, Some(Message::RefreshAudio))],
            Page::Perfis => vec![self.btn("Atualizar", Some("refresh-cw"), ButtonKind::Secondary, Some(Message::Profiles(ProfilesMessage::Refresh)))],
            Page::Dongle => vec![self.btn("Reler do dongle", Some("refresh-cw"), ButtonKind::Secondary, (!busy).then_some(Message::Dongle(DongleMessage::AskRead)))],
            Page::Eventos => vec![
                self.btn("Copiar", Some("copy"), ButtonKind::Secondary, Some(Message::CopyEvents)),
                self.btn("Limpar", Some("trash-2"), ButtonKind::Ghost, Some(Message::ClearEvents)),
            ],
            _ => vec![],
        };
        row(actions).spacing(8).into()
    }
}

/// Debug builds can open on a page (`DS5_PAGE=audio`), to look at it
/// without clicking.
fn start_page() -> Page {
    if cfg!(debug_assertions) {
        if let Ok(name) = std::env::var("DS5_PAGE") {
            let fold = |s: &str| s.to_lowercase().replace('á', "a").replace('ó', "o").replace('í', "i").replace('ç', "c").replace('õ', "o");
            if let Some(page) = Page::NAV.iter().flat_map(|pages| pages.iter().copied()).chain([Page::Configuracoes]).find(|p| fold(p.title()).starts_with(&fold(&name))) {
                return page;
            }
        }
    }
    Page::Dashboard
}

/// Same for the tabs of Controle (`DS5_TAB=luzes`).
fn start_tab() -> Tab {
    match std::env::var("DS5_TAB").as_deref() {
        Ok("gatilhos") if cfg!(debug_assertions) => Tab::Gatilhos,
        Ok("luzes") if cfg!(debug_assertions) => Tab::Luzes,
        _ => Tab::Modo,
    }
}

/// Opens an address in the browser.
fn open_page(url: String) {
    // On a thread that waits for it, or it would stay as a zombie.
    std::thread::spawn(move || std::process::Command::new("xdg-open").arg(&url).status());
}

fn page_scroll() -> scrollable::Id {
    scrollable::Id::new("page")
}

/// A page opens at its top, not where the last one was scrolled to.
fn to_top() -> Task<Message> {
    scrollable::scroll_to(page_scroll(), scrollable::AbsoluteOffset::default())
}

fn low_battery(s: &Snapshot) -> bool {
    !s.charging && s.battery.is_some_and(|b| b <= BatteryAlert::LOW)
}

fn tray_state(service: &Service, s: &Snapshot) -> TrayState {
    let state = if s.blocked.is_some() {
        "bloqueado".to_string()
    } else if !s.connected {
        if s.dongle_idle { "desligado, dongle pronto".into() } else { "desconectado".into() }
    } else {
        match s.battery {
            Some(b) if s.charging => format!("{b}%, carregando"),
            Some(b) if low_battery(s) => format!("{b}%, bateria baixa"),
            Some(b) => format!("{b}%"),
            None => "conectado".into(),
        }
    };
    TrayState {
        summary: match s.link {
            Some(link) => format!("DualSense · {} · {state}", link.label()),
            None => format!("DualSense · {state}"),
        },
        mode: s.virtual_mode,
        available: MODES.map(|(m, _)| service.virtual_unavailable(m).is_none()),
        audio_triggers: s.settings.audio_triggers_enabled,
    }
}

fn open_window() -> Task<Message> {
    let (_, task) = window::open(window_settings());
    task.map(Message::WindowOpened)
}

fn active_game() -> Option<(String, String)> {
    let appid = steam::running_appid(std::path::Path::new("/proc"))?;
    let roots = steam::default_roots();
    let name = steam::installed_games(&roots).get(&appid).cloned().unwrap_or_else(|| format!("Jogo Steam {appid}"));
    Some((appid, name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_confirmation_goes_away_and_an_error_stays() {
        let now = Instant::now();
        let over = |ok, text: &str, secs| Toast::new(ok, text.into(), now).over(now + Duration::from_secs(secs));
        assert!(!over(true, "Porta salva.", 2) && over(true, "Porta salva.", 5));
        assert!(!over(true, &"x".repeat(200), 10), "a long one needs time to read");
        assert!(!over(false, "Porta inválida", 3600));
    }

    #[test]
    fn the_battery_is_low_only_when_it_is_running_out() {
        let with = |battery, charging| low_battery(&Snapshot { battery, charging, ..Default::default() });
        assert!(with(Some(15), false) && with(Some(5), false));
        assert!(with(Some(25), false));
        assert!(!with(Some(15), true) && !with(Some(35), false) && !with(None, false));
    }
}
