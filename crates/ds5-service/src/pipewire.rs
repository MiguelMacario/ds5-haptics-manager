//! PipeWire routing for the DS5Dongle (and a cabled DualSense): which sink,
//! which channel pair, isolating one app's audio, restoring the global
//! loopback, and a test tone.
//!
//! The dongle exposes 4 channels as AUX0..AUX3 (pro-audio profile) or
//! FL/FR/RL/RR (surround). AUX0/1 are the pad's speaker/jack, AUX2/3 the
//! actuators; which pair drives the motors depends on the dongle's
//! `auto_haptics_enable` (2 = derived from AUX0/1, 0/1 = AUX2/3).
//!
//! Everything goes through `pw-dump`/`pw-link`/`pw-cat`/`systemctl --user`
//! behind [`Runner`], so tests can stand in for them. Links use port
//! **ids** resolved right before linking, never cached names.

use std::collections::BTreeMap;
use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::notify;

pub const DONGLE_SINK: &str = "ds5_dongle_sink";
/// The recording that vibrates the pad on the computer's Bluetooth.
pub const BLUETOOTH_NODE: &str = "ds5-haptics-bluetooth";
pub const LOOPBACK_UNIT: &str = "ds5-haptics-loopback.service";
/// DS5Dongle's self-heal timer: re-links the global loopback every 30 s.
pub const WATCHDOG_TIMER: &str = "ds5-haptics-watchdog.timer";
/// What the loopback unit calls its playback nodes (`_game`, `_output`).
const LOOPBACK_NODE: &str = "ds5_haptics_playback_";
const NODE_BLOCKLIST: [&str; 4] = ["ds5_", "alsa_input", "midi", "pulseaudio"];

#[derive(Debug, Clone, Default)]
pub struct RunOutput {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

/// Runs external commands. The real one forces the C locale (so error
/// strings like "File exists" can be matched) and an 8 s timeout.
pub trait Runner: Send + Sync {
    fn run(&self, args: &[&str], stdin: Option<&[u8]>) -> Option<RunOutput>;
}

pub struct SystemRunner;

impl Runner for SystemRunner {
    fn run(&self, args: &[&str], stdin: Option<&[u8]>) -> Option<RunOutput> {
        let (program, rest) = args.split_first()?;
        let mut child = Command::new(program)
            .args(rest)
            .env("LC_ALL", "C")
            .env("LANGUAGE", "C")
            .stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .ok()?;
        if let (Some(data), Some(mut pipe)) = (stdin, child.stdin.take()) {
            let data = data.to_vec();
            thread::spawn(move || {
                let _ = pipe.write_all(&data);
            });
        }
        // Drain stdout/stderr while waiting: `pw-dump` prints far more than
        // a pipe buffer holds, and a child blocked on a full pipe never
        // exits (it would be killed by the timeout with its output cut).
        let drain = |pipe: Option<Box<dyn std::io::Read + Send>>| {
            thread::spawn(move || {
                let mut buffer = Vec::new();
                if let Some(mut pipe) = pipe {
                    let _ = pipe.read_to_end(&mut buffer);
                }
                buffer
            })
        };
        let stdout = drain(child.stdout.take().map(|p| Box::new(p) as Box<dyn std::io::Read + Send>));
        let stderr = drain(child.stderr.take().map(|p| Box::new(p) as Box<dyn std::io::Read + Send>));
        let deadline = Instant::now() + Duration::from_secs(8);
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status.code().unwrap_or(-1),
                Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(5)),
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break -1;
                }
            }
        };
        Some(RunOutput {
            code: status,
            stdout: String::from_utf8_lossy(&stdout.join().unwrap_or_default()).into_owned(),
            stderr: String::from_utf8_lossy(&stderr.join().unwrap_or_default()).into_owned(),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Profile {
    Aux,
    Surround,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// AUX0/AUX1 (FL/FR): the pad's speaker pair.
    Speaker,
    /// AUX2/AUX3 (RL/RR): the actuators' own channels.
    Haptics,
}

impl Role {
    pub fn parse(text: &str) -> Option<Role> {
        match text {
            "speaker" => Some(Role::Speaker),
            "haptics" => Some(Role::Haptics),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Role::Speaker => "speaker",
            Role::Haptics => "haptics",
        }
    }

    /// The pair that reaches the motors under a dongle `auto_haptics_enable`.
    pub fn for_auto_haptics(mode: u8) -> Role {
        if mode == 2 { Role::Speaker } else { Role::Haptics }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Sink {
    pub id: u32,
    pub serial: Option<String>,
    pub description: String,
    pub channels: usize,
    pub positions: Vec<String>,
    pub profile: Profile,
    /// channel name (AUX2, RL...) -> input port id
    pub ports: BTreeMap<String, u32>,
}

impl Sink {
    pub fn pair(&self, role: Role) -> (&'static str, &'static str) {
        match (self.profile, role) {
            (Profile::Aux, Role::Speaker) => ("AUX0", "AUX1"),
            (Profile::Aux, Role::Haptics) => ("AUX2", "AUX3"),
            (Profile::Surround, Role::Speaker) => ("FL", "FR"),
            (Profile::Surround, Role::Haptics) => ("RL", "RR"),
        }
    }

    fn pair_ports(&self, role: Role) -> Option<(u32, u32)> {
        let (l, r) = self.pair(role);
        Some((*self.ports.get(l)?, *self.ports.get(r)?))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Channel {
    Left,
    Right,
    Center,
    RearLeft,
    RearRight,
}

/// Port or channel name -> channel, after stripping the usual prefixes.
pub fn channel_of(name: &str) -> Option<Channel> {
    let mut n = name.trim().to_lowercase();
    for prefix in ["output_", "playback_", "monitor_", "capture_", "send_"] {
        if let Some(rest) = n.strip_prefix(prefix) {
            n = rest.to_string();
            break;
        }
    }
    Some(match n.as_str() {
        "fl" | "l" | "left" | "aux0" | "0" => Channel::Left,
        "fr" | "r" | "right" | "aux1" | "1" => Channel::Right,
        "fc" | "c" | "center" | "lfe" | "sw" | "subwoofer" => Channel::Center,
        "rl" | "sl" | "bl" | "rear-left" | "side-left" => Channel::RearLeft,
        "rr" | "sr" | "br" | "rear-right" | "side-right" => Channel::RearRight,
        _ => return None,
    })
}

/// A DualSense (or the dongle posing as one) as a sound card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
    pub name: String,
    /// The active profile's name ("pro-audio", "off"...).
    pub profile: Option<String>,
}

#[derive(Default)]
pub(crate) struct Graph {
    nodes: BTreeMap<u32, Value>,
    ports: Vec<(u32, Value)>,
    /// `(output node, input port)` of every link.
    links: Vec<(u32, u32)>,
    /// `(output port, input port)` of every link.
    port_links: Vec<(u32, u32)>,
    /// Input ports that sound is going into now.
    playing: Vec<u32>,
    /// Where each device is in sysfs.
    devices: BTreeMap<u32, String>,
    pub(crate) cards: Vec<Card>,
    pub(crate) default_sink: Option<String>,
}

impl Graph {
    fn parse(dump: &str) -> Option<Graph> {
        let dump: Value = serde_json::from_str(dump).ok()?;
        let mut graph = Graph { default_sink: notify::default_sink_from(&dump), ..Default::default() };
        for obj in dump.as_array()? {
            let Some(id) = obj["id"].as_u64().map(|i| i as u32) else { continue };
            let info = &obj["info"];
            let kind = obj["type"].as_str().unwrap_or_default();
            if kind.ends_with("Node") {
                graph.nodes.insert(id, info["props"].clone());
            } else if kind.ends_with("Port") {
                graph.ports.push((id, info["props"].clone()));
            } else if kind.ends_with("Link") {
                if let (Some(node), Some(port)) = (info["output-node-id"].as_u64(), info["input-port-id"].as_u64()) {
                    graph.links.push((node as u32, port as u32));
                }
                if let (Some(out), Some(inp)) = (info["output-port-id"].as_u64(), info["input-port-id"].as_u64()) {
                    graph.port_links.push((out as u32, inp as u32));
                    if info["state"] == "active" {
                        graph.playing.push(inp as u32);
                    }
                }
            } else if kind.ends_with("Device") {
                graph.cards.extend(Card::of(info));
                if let Some(path) = info["props"]["device.sysfs.path"].as_str() {
                    graph.devices.insert(id, path.to_string());
                }
            }
        }
        Some(graph)
    }

    /// Every node named `ds5_dongle_sink` (the dongle and a cabled pad can
    /// both be there), sorted by id.
    pub(crate) fn dongle_sinks(&self) -> Vec<Sink> {
        self.inputs_of(DONGLE_SINK)
    }

    /// Every node with this name that takes sound in.
    fn inputs_of(&self, name: &str) -> Vec<Sink> {
        let mut sinks = Vec::new();
        for (&id, props) in &self.nodes {
            if props["node.name"] != name {
                continue;
            }
            let positions: Vec<String> = match &props["audio.position"] {
                Value::Array(a) => a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect(),
                Value::String(s) => s.trim_matches(|c| c == '[' || c == ']' || c == ' ').split(',').map(|p| p.trim().to_string()).filter(|p| !p.is_empty()).collect(),
                _ => Vec::new(),
            };
            let ports: BTreeMap<String, u32> = self
                .ports
                .iter()
                .filter(|(_, p)| p["node.id"].as_u64() == Some(id as u64) && p["port.direction"] == "in")
                .filter_map(|(pid, p)| p["audio.channel"].as_str().map(|c| (c.to_string(), *pid)))
                .collect();
            let profile = if positions.iter().any(|p| p.starts_with("AUX")) { Profile::Aux } else { Profile::Surround };
            sinks.push(Sink {
                id,
                serial: match &props["object.serial"] {
                    Value::Number(n) => Some(n.to_string()),
                    Value::String(s) => Some(s.clone()),
                    _ => None,
                },
                description: props["node.description"].as_str().unwrap_or(DONGLE_SINK).to_string(),
                channels: props["audio.channels"].as_u64().map(|c| c as usize).filter(|&c| c > 0).unwrap_or(if ports.is_empty() { 4 } else { ports.len() }),
                positions,
                profile,
                ports,
            });
        }
        sinks
    }

    /// Whether something plays into the actuators' channels of the card that
    /// is part of this USB device, whatever its nodes are called.
    fn sound_in_actuators(&self, usb: &str) -> bool {
        let ours = |node: u64| {
            let device = self.nodes.get(&(node as u32)).and_then(|n| n["device.id"].as_u64());
            device.and_then(|d| self.devices.get(&(d as u32))).and_then(|path| path.strip_prefix(usb)).is_some_and(|rest| rest.starts_with('/'))
        };
        self.ports.iter().any(|(id, p)| {
            matches!(p["audio.channel"].as_str(), Some("AUX2" | "AUX3" | "RL" | "RR")) && self.playing.contains(id) && p["node.id"].as_u64().is_some_and(ours)
        })
    }

    /// Whether the global loopback reaches the actuators' own channels of
    /// `sink` (a loopback on AUX0/1 only feeds the headphone jack).
    pub(crate) fn loopback_linked(&self, sink: &Sink) -> bool {
        let Some((left, right)) = sink.pair_ports(Role::Haptics) else { return false };
        self.links.iter().any(|(node, port)| {
            (*port == left || *port == right)
                && self.nodes.get(node).and_then(|n| n["node.name"].as_str()).is_some_and(|n| n.starts_with(LOOPBACK_NODE))
        })
    }
}

impl Card {
    fn of(info: &Value) -> Option<Card> {
        let props = &info["props"];
        let hex = |key: &str| props[key].as_str().map(|v| v.trim_start_matches("0x").to_lowercase());
        let ours = hex("device.vendor.id")? == "054c" && matches!(hex("device.product.id")?.as_str(), "0ce6" | "0df2");
        (ours && props["device.api"] == "alsa").then(|| Card {
            name: props["device.name"].as_str().unwrap_or_default().to_string(),
            profile: info["params"]["Profile"][0]["name"].as_str().map(str::to_string),
        })
    }
}

pub struct PipeWire {
    runner: Arc<dyn Runner>,
    /// `(output port, input port)` pairs this app created.
    links: Vec<(u32, u32)>,
    /// This app stopped the global loopback.
    stopped_global: bool,
}

impl Default for PipeWire {
    fn default() -> Self {
        PipeWire::new(Arc::new(SystemRunner))
    }
}

impl PipeWire {
    pub fn new(runner: Arc<dyn Runner>) -> PipeWire {
        PipeWire { runner, links: Vec::new(), stopped_global: false }
    }

    fn ok(&self, args: &[&str]) -> bool {
        match self.runner.run(args, None) {
            Some(out) if out.code == 0 => true,
            // pw-link on an existing link: that is success.
            Some(out) => out.stderr.to_lowercase().contains("file exists"),
            None => false,
        }
    }

    /// `None` when PipeWire does not answer.
    pub(crate) fn try_graph(&self) -> Option<Graph> {
        let out = self.runner.run(&["pw-dump"], None).filter(|o| o.code == 0)?;
        Graph::parse(&out.stdout)
    }

    fn graph(&self) -> Graph {
        self.try_graph().unwrap_or_default()
    }

    /// See [`Graph::dongle_sinks`].
    pub fn dongle_sinks(&self) -> Vec<Sink> {
        self.graph().dongle_sinks()
    }

    /// Whether sound is making the pad on this USB device vibrate (see
    /// [`ds5::Node::usb_device`]). `None` when PipeWire does not answer.
    pub fn sound_in_actuators(&self, usb: &str) -> Option<bool> {
        self.try_graph().map(|graph| graph.sound_in_actuators(usb))
    }

    /// The chosen sink, else the first AUX one, else the first.
    pub fn pick_sink(&self, preferred: Option<i64>) -> Option<Sink> {
        let sinks = self.dongle_sinks();
        if let Some(p) = preferred {
            if let Some(s) = sinks.iter().find(|s| s.id as i64 == p) {
                return Some(s.clone());
            }
        }
        sinks.iter().find(|s| s.profile == Profile::Aux).or(sinks.first()).cloned()
    }

    /// Applications currently producing audio.
    pub fn audio_nodes(&self) -> Vec<String> {
        let graph = self.graph();
        let mut found: Vec<String> = graph
            .ports
            .iter()
            .filter(|(_, p)| p["port.direction"] == "out" && p["port.name"].as_str().unwrap_or_default().starts_with("output_"))
            .filter_map(|(_, p)| graph.nodes.get(&(p["node.id"].as_u64()? as u32))?["node.name"].as_str().map(str::to_string))
            .filter(|name| !NODE_BLOCKLIST.iter().any(|b| name.to_lowercase().contains(b)))
            .collect();
        found.sort();
        found.dedup();
        found
    }

    fn app_ports(graph: &Graph, app: &str) -> Vec<(u32, Option<Channel>)> {
        graph
            .ports
            .iter()
            .filter(|(_, p)| p["port.direction"] == "out")
            .filter(|(_, p)| {
                p["node.id"].as_u64().and_then(|n| graph.nodes.get(&(n as u32))).map(|n| n["node.name"] == app).unwrap_or(false)
            })
            .map(|(id, p)| {
                let name = p["audio.channel"].as_str().or(p["port.name"].as_str()).unwrap_or_default();
                (*id, channel_of(name))
            })
            .collect()
    }

    /// `(app output port, dongle input port)` pairs for `app` -> `role`.
    /// Surround is folded down; LFE is kept on purpose: it is exactly the
    /// band the actuators reproduce.
    fn targets(graph: &Graph, app: &str, sink: &Sink, role: Role) -> Result<Vec<(u32, u32)>, String> {
        let (left, right) = sink.pair_ports(role).ok_or_else(|| format!("O dongle não expõe o par {:?}", sink.pair(role)))?;
        let ports = Self::app_ports(graph, app);
        if ports.is_empty() {
            return Err(format!("Nenhuma saída de áudio encontrada para {app}"));
        }
        let known: Vec<(u32, Channel)> = ports.iter().filter_map(|(id, c)| c.map(|c| (*id, c))).collect();
        let mut targets = Vec::new();
        if !known.is_empty() {
            for (port, channel) in known {
                match channel {
                    Channel::Left | Channel::RearLeft => targets.push((port, left)),
                    Channel::Right | Channel::RearRight => targets.push((port, right)),
                    Channel::Center => targets.extend([(port, left), (port, right)]),
                }
            }
        } else if ports.len() == 1 {
            targets.extend([(ports[0].0, left), (ports[0].0, right)]);
        } else {
            return Err(format!("As saídas de {app} não têm canal reconhecível"));
        }
        Ok(targets)
    }

    fn link_all(&mut self, targets: Vec<(u32, u32)>) -> usize {
        let mut linked = 0;
        for (out, inp) in targets {
            if self.ok(&["pw-link", &out.to_string(), &inp.to_string()]) {
                if !self.links.contains(&(out, inp)) {
                    self.links.push((out, inp));
                }
                linked += 1;
            }
        }
        linked
    }

    /// Stops the global loopback **and** the DS5Dongle self-heal timer: the
    /// timer re-links the loopback every 30 s, which silently undid an
    /// isolation (the pad went back to vibrating with every sound).
    fn stop_global(&mut self) {
        self.stopped_global = true;
        self.ok(&["systemctl", "--user", "stop", WATCHDOG_TIMER]);
        self.ok(&["systemctl", "--user", "stop", LOOPBACK_UNIT]);
    }

    fn start_global(&mut self) -> bool {
        self.stopped_global = false;
        let started = self.ok(&["systemctl", "--user", "start", LOOPBACK_UNIT]);
        self.ok(&["systemctl", "--user", "start", WATCHDOG_TIMER]);
        started
    }

    pub fn loopback_active(&self) -> bool {
        self.ok(&["systemctl", "--user", "is-active", "--quiet", LOOPBACK_UNIT])
    }

    /// Sends one app's audio straight into the dongle pair for `role`.
    ///
    /// Everything is validated **before** the global loopback is stopped,
    /// and the loopback is started again if no link could be made -- the
    /// Python version stopped it first and could leave the dongle silent.
    pub fn isolate(&mut self, app: &str, sink: &Sink, role: Role) -> Result<usize, String> {
        let targets = Self::targets(&self.graph(), app, sink, role)?;
        self.unlink_all();
        self.stop_global();
        let linked = self.link_all(targets);
        if linked == 0 {
            self.start_global();
            return Err(format!("Nenhuma ligação criada para {app}; áudio global restaurado"));
        }
        Ok(linked)
    }

    /// Keeps an isolation alive: games (Proton especially) recreate their
    /// audio stream on pause or scene changes, which drops links made by
    /// port id; and something (udev, the watchdog) may bring the global
    /// loopback back. Returns how many links were (re)made, `None` when the
    /// app has no audio right now (kept waiting, not an error).
    ///
    /// What is linked is asked of PipeWire, never remembered: it reuses ids,
    /// so a recreated stream may come back with the very same ports and no
    /// links.
    pub fn keep_isolated(&mut self, app: &str, sink: &Sink, role: Role) -> Option<usize> {
        if self.loopback_active() {
            self.stop_global();
        }
        let graph = self.try_graph()?;
        // Links from a dead stream are gone with it; forget them.
        self.links.retain(|link| graph.port_links.contains(link));
        let targets = Self::targets(&graph, app, sink, role).ok()?;
        let missing: Vec<(u32, u32)> = targets.into_iter().filter(|t| !graph.port_links.contains(t)).collect();
        Some(self.link_all(missing))
    }

    /// Links one app's sound to [`BLUETOOTH_NODE`], and again whatever it
    /// recreated since. It goes on playing where it was. Returns how many
    /// links were made, `None` when the app or the recording is not there.
    pub fn feed(&mut self, app: &str) -> Option<usize> {
        let graph = self.try_graph()?;
        self.links.retain(|link| graph.port_links.contains(link));
        let input = graph.inputs_of(BLUETOOTH_NODE).into_iter().next()?;
        let targets = Self::targets(&graph, app, &input, Role::Speaker).ok()?;
        let missing: Vec<(u32, u32)> = targets.into_iter().filter(|t| !graph.port_links.contains(t)).collect();
        Some(self.link_all(missing))
    }

    /// Whether this app has an audio output now.
    pub fn plays(&self, app: &str) -> bool {
        !Self::app_ports(&self.graph(), app).is_empty()
    }

    /// Undoes an isolation: our links, and the loopback if it was stopped.
    pub fn release(&mut self) -> bool {
        self.unlink_all();
        !self.stopped_global || self.start_global()
    }

    pub fn unlink_all(&mut self) {
        for (out, inp) in std::mem::take(&mut self.links) {
            self.ok(&["pw-link", "-d", &out.to_string(), &inp.to_string()]);
        }
    }

    /// Removes our links and starts the global loopback unit again.
    pub fn restore_global(&mut self) -> bool {
        self.unlink_all();
        self.start_global()
    }

    pub fn loopback_unit_present(&self) -> bool {
        self.ok(&["systemctl", "--user", "cat", LOOPBACK_UNIT])
    }

    /// After a USB re-enumeration the dongle comes back as a new node and
    /// the loopback (with `node.dont-reconnect=true`, on purpose) stays
    /// `active` but disconnected. Waits for the sink, then restarts the
    /// unit -- restarting earlier would burn one of its 20 start attempts.
    pub fn relink_loopback(&self, timeout: Duration) -> bool {
        if !self.loopback_unit_present() {
            return false;
        }
        let deadline = Instant::now() + timeout;
        while self.dongle_sinks().is_empty() {
            if Instant::now() >= deadline {
                return false;
            }
            thread::sleep(Duration::from_millis(500));
        }
        self.ok(&["systemctl", "--user", "restart", LOOPBACK_UNIT])
    }

    /// A 60 Hz tone straight into one pair of the sink, bypassing the
    /// loopback: separates "the dongle and motors work" from "the routing
    /// works". Targets the sink by serial (the Python version passed the
    /// node id, which `pw-cat` silently replaced with the default sink).
    pub fn play_tone(&self, sink: &Sink, role: Role, only: Option<Channel>) -> bool {
        let channels = sink.channels.max(2);
        let (left_name, _) = sink.pair(role);
        let first = sink.positions.iter().position(|p| p == left_name).unwrap_or(if role == Role::Speaker { 0 } else { 2 });
        let data = tone(channels, first, only, 1.2, 60.0, 0.35);
        let target = sink.serial.clone().unwrap_or_else(|| sink.id.to_string());
        let channel_map = if sink.positions.len() == channels { sink.positions.join(",") } else { String::new() };
        let channels_text = channels.to_string();
        let mut args = vec!["pw-cat", "--playback", "--target", &target, "--rate", "48000", "--channels", &channels_text, "--format", "s16", "--raw"];
        if !channel_map.is_empty() {
            args.extend(["--channel-map", &channel_map]);
        }
        args.push("-");
        matches!(self.runner.run(&args, Some(&data)), Some(out) if out.code == 0)
    }
}

/// Interleaved s16le frames: a faded sine in `first`/`first+1`.
fn tone(channels: usize, first: usize, only: Option<Channel>, seconds: f32, freq: f32, amplitude: f32) -> Vec<u8> {
    let frames = (48000.0 * seconds) as usize;
    let fade = 2400.0; // ~50 ms, so the motor is not slapped with a step
    let mut data = Vec::with_capacity(frames * channels * 2);
    for i in 0..frames {
        let envelope = (i as f32 / fade).min((frames - i) as f32 / fade).min(1.0);
        let v = (amplitude * envelope * 32767.0 * (2.0 * std::f32::consts::PI * freq * i as f32 / 48000.0).sin()) as i16;
        for c in 0..channels {
            let on = (c == first && only != Some(Channel::Right)) || (c == first + 1 && only != Some(Channel::Left));
            data.extend_from_slice(&(if on { v } else { 0 }).to_le_bytes());
        }
    }
    data
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::Mutex;

    struct Fake {
        graph: Value,
        calls: Mutex<Vec<String>>,
        /// What `pw-link` made: it shows in the next `pw-dump`.
        links: Mutex<Vec<(u32, u32)>>,
        fail_links: bool,
    }

    impl Runner for Fake {
        fn run(&self, args: &[&str], _stdin: Option<&[u8]>) -> Option<RunOutput> {
            self.calls.lock().unwrap().push(args.join(" "));
            match args[0] {
                "pw-dump" => {
                    let mut graph = self.graph.clone();
                    graph.as_array_mut().unwrap().extend(self.links.lock().unwrap().iter().enumerate().map(|(i, (out, inp))| {
                        json!({"id": 900 + i, "type": "PipeWire:Interface:Link", "info": {"output-port-id": out, "input-port-id": inp}})
                    }));
                    Some(RunOutput { code: 0, stdout: graph.to_string(), ..Default::default() })
                }
                "pw-link" if self.fail_links => Some(RunOutput { code: 1, stderr: "failed to link ports".into(), ..Default::default() }),
                "pw-link" => {
                    let id = |i: usize| args[i].parse::<u32>().unwrap();
                    let mut links = self.links.lock().unwrap();
                    if args[1] == "-d" {
                        links.retain(|l| *l != (id(2), id(3)));
                    } else {
                        links.push((id(1), id(2)));
                    }
                    Some(RunOutput::default())
                }
                _ => Some(RunOutput::default()),
            }
        }
    }

    fn port(id: u32, node: u32, dir: &str, name: &str, channel: &str) -> Value {
        json!({"id": id, "type": "PipeWire:Interface:Port", "info": {"props": {
            "node.id": node, "port.direction": dir, "port.name": name, "audio.channel": channel}}})
    }

    fn graph() -> Value {
        json!([
            {"id": 50, "type": "PipeWire:Interface:Node", "info": {"props": {
                "node.name": "ds5_dongle_sink", "object.serial": 3389, "node.description": "DualSense (PS5) Pro",
                "audio.channels": 4, "audio.position": ["AUX0", "AUX1", "AUX2", "AUX3"]}}},
            port(51, 50, "in", "playback_AUX0", "AUX0"), port(52, 50, "in", "playback_AUX1", "AUX1"),
            port(53, 50, "in", "playback_AUX2", "AUX2"), port(54, 50, "in", "playback_AUX3", "AUX3"),
            {"id": 60, "type": "PipeWire:Interface:Node", "info": {"props": {"node.name": "re4.exe"}}},
            port(61, 60, "out", "output_FL", "FL"), port(62, 60, "out", "output_FR", "FR"), port(63, 60, "out", "output_LFE", "LFE"),
            {"id": 70, "type": "PipeWire:Interface:Node", "info": {"props": {"node.name": "ds5_haptics_playback_game"}}},
            port(71, 70, "out", "output_AUX2", "AUX2"),
            {"id": 80, "type": "PipeWire:Interface:Node", "info": {"props": {"node.name": "mono-app"}}},
            port(81, 80, "out", "output_MONO", "MONO"),
        ])
    }

    fn pw(fail_links: bool) -> (PipeWire, Arc<Fake>) {
        let fake = Arc::new(Fake { graph: graph(), calls: Mutex::new(vec![]), links: Mutex::new(vec![]), fail_links });
        (PipeWire::new(fake.clone()), fake)
    }

    #[test]
    fn sound_counts_only_in_the_actuators_of_that_pad() {
        // Two pads: the dongle on 3-1, one on the cable on 1-9. `state` is
        // of the link into `port`.
        let heard = |port: u32, state: &str, usb: &str| {
            let card = |id: u32, path: &str| serde_json::json!({"id": id, "type": "PipeWire:Interface:Device", "info": {"props": {"device.sysfs.path": path}}});
            let sink = |id: u32, device: u32| serde_json::json!({"id": id, "type": "PipeWire:Interface:Node", "info": {"props": {"device.id": device}}});
            let input = |id: u32, node: u32, channel: &str| serde_json::json!({"id": id, "type": "PipeWire:Interface:Port", "info": {"props": {"node.id": node, "port.direction": "in", "audio.channel": channel}}});
            let dump = serde_json::json!([
                card(1, "/devices/usb3/3-1/3-1:1.0/sound/card2"), card(2, "/devices/usb1/1-9/1-9:1.0/sound/card5"),
                sink(10, 1), sink(20, 2), input(12, 10, "AUX2"), input(201, 20, "FL"), input(203, 20, "RL"),
                {"id": 99, "type": "PipeWire:Interface:Link", "info": {"output-node-id": 50, "output-port-id": 51, "input-port-id": port, "state": state}},
            ]);
            Graph::parse(&dump.to_string()).unwrap().sound_in_actuators(usb)
        };
        assert!(heard(203, "active", "/devices/usb1/1-9"));
        assert!(!heard(203, "paused", "/devices/usb1/1-9"), "linked, but nothing plays");
        assert!(!heard(201, "active", "/devices/usb1/1-9"), "the speaker does not vibrate");
        assert!(!heard(12, "active", "/devices/usb1/1-9"), "that is the dongle");
        assert!(heard(12, "active", "/devices/usb3/3-1"));
        assert!(!heard(203, "active", "/devices/usb1/1"), "another port with a name that starts the same");
    }

    #[test]
    fn dongle_sink_is_found_with_its_ports() {
        let (pw, _) = pw(false);
        let sinks = pw.dongle_sinks();
        assert_eq!(sinks.len(), 1);
        let s = &sinks[0];
        assert_eq!((s.id, s.profile, s.channels, s.serial.as_deref()), (50, Profile::Aux, 4, Some("3389")));
        assert_eq!(s.pair_ports(Role::Haptics), Some((53, 54)));
        assert_eq!(s.pair_ports(Role::Speaker), Some((51, 52)));
    }

    #[test]
    fn apps_exclude_our_own_nodes() {
        let (pw, _) = pw(false);
        assert_eq!(pw.audio_nodes(), vec!["mono-app".to_string(), "re4.exe".to_string()]);
    }

    #[test]
    fn isolate_folds_surround_and_keeps_lfe() {
        let (mut pw, fake) = pw(false);
        let sink = pw.pick_sink(None).unwrap();
        assert_eq!(pw.isolate("re4.exe", &sink, Role::Haptics), Ok(4));
        let calls = fake.calls.lock().unwrap().join("\n");
        for link in ["pw-link 61 53", "pw-link 62 54", "pw-link 63 53", "pw-link 63 54"] {
            assert!(calls.contains(link), "{link}\n{calls}");
        }
        assert!(calls.contains("systemctl --user stop"));
    }

    #[test]
    fn over_bluetooth_an_app_feeds_the_recording_and_the_loopback_is_left_alone() {
        let (_, fake) = pw(false);
        let mut with_recording = fake.graph.clone();
        with_recording.as_array_mut().unwrap().extend([
            json!({"id": 90, "type": "PipeWire:Interface:Node", "info": {"props": {"node.name": BLUETOOTH_NODE}}}),
            port(91, 90, "in", "input_FL", "FL"),
            port(92, 90, "in", "input_FR", "FR"),
            port(93, 90, "out", "monitor_FL", "FL"),
        ]);
        let fake = Arc::new(Fake { graph: with_recording, calls: Mutex::default(), links: Mutex::default(), fail_links: false });
        let mut pw = PipeWire::new(fake.clone());
        assert!(pw.plays("re4.exe") && !pw.plays("nao-existe"));
        assert_eq!(pw.feed("re4.exe"), Some(4));
        assert_eq!(pw.feed("re4.exe"), Some(0), "nothing was missing");
        assert_eq!(pw.feed("nao-existe"), None);
        assert!(pw.release());
        let calls = fake.calls.lock().unwrap().join("\n");
        for link in ["pw-link 61 91", "pw-link 62 92", "pw-link 63 91", "pw-link 63 92", "pw-link -d 61 91"] {
            assert!(calls.contains(link), "{link}\n{calls}");
        }
        assert!(!calls.contains("systemctl"));
    }

    #[test]
    fn a_mono_app_feeds_both_sides() {
        let (mut pw, _) = pw(false);
        let sink = pw.pick_sink(None).unwrap();
        assert_eq!(pw.isolate("mono-app", &sink, Role::Speaker), Ok(2));
    }

    #[test]
    fn validation_happens_before_stopping_the_loopback() {
        let (mut pw, fake) = pw(false);
        let sink = pw.pick_sink(None).unwrap();
        assert!(pw.isolate("nao-existe", &sink, Role::Haptics).is_err());
        assert!(!fake.calls.lock().unwrap().iter().any(|c| c.contains("systemctl")));
    }

    #[test]
    fn a_failed_isolate_brings_the_loopback_back() {
        let (mut pw, fake) = pw(true);
        let sink = pw.pick_sink(None).unwrap();
        assert!(pw.isolate("re4.exe", &sink, Role::Haptics).is_err());
        assert!(fake.calls.lock().unwrap().last().unwrap().contains("systemctl --user start"));
    }

    #[test]
    fn restore_removes_our_links_and_starts_the_unit() {
        let (mut pw, fake) = pw(false);
        let sink = pw.pick_sink(None).unwrap();
        pw.isolate("mono-app", &sink, Role::Speaker).unwrap();
        assert!(pw.restore_global());
        let calls = fake.calls.lock().unwrap().join("\n");
        assert!(calls.contains("pw-link -d 81 51") && calls.contains("pw-link -d 81 52"));
        assert!(calls.contains(&format!("systemctl --user start {LOOPBACK_UNIT}")));
        assert!(calls.ends_with(&format!("systemctl --user start {WATCHDOG_TIMER}")));
    }

    #[test]
    fn isolating_also_pauses_the_dongle_watchdog() {
        let (mut pw, fake) = pw(false);
        let sink = pw.pick_sink(None).unwrap();
        pw.isolate("re4.exe", &sink, Role::Haptics).unwrap();
        let calls = fake.calls.lock().unwrap().join("\n");
        let timer = calls.find(&format!("stop {WATCHDOG_TIMER}")).expect("watchdog stopped");
        let unit = calls.find(&format!("stop {LOOPBACK_UNIT}")).expect("loopback stopped");
        assert!(timer < unit, "the timer must stop first or it restarts the loopback");
    }

    #[test]
    fn keeping_an_isolation_relinks_only_what_is_missing() {
        let (mut pw, fake) = pw(false);
        let sink = pw.pick_sink(None).unwrap();
        pw.isolate("re4.exe", &sink, Role::Haptics).unwrap();
        fake.calls.lock().unwrap().clear();
        assert_eq!(pw.keep_isolated("re4.exe", &sink, Role::Haptics), Some(0));
        // The global loopback came back (the fake reports it active): stopped again.
        assert!(fake.calls.lock().unwrap().iter().any(|c| c.contains(&format!("stop {LOOPBACK_UNIT}"))));
        assert!(!fake.calls.lock().unwrap().iter().any(|c| c.starts_with("pw-link 6")));
        // An app with no audio right now is not an error.
        assert_eq!(pw.keep_isolated("nao-existe", &sink, Role::Haptics), None);
    }

    #[test]
    fn a_stream_recreated_with_the_same_ids_is_linked_again() {
        let (mut pw, fake) = pw(false);
        let sink = pw.pick_sink(None).unwrap();
        let made = pw.isolate("re4.exe", &sink, Role::Haptics).unwrap();
        fake.links.lock().unwrap().clear();
        assert_eq!(pw.keep_isolated("re4.exe", &sink, Role::Haptics), Some(made));
        assert_eq!(pw.keep_isolated("re4.exe", &sink, Role::Haptics), Some(0));
        // One link of the two an LFE port has: only that one comes back.
        fake.links.lock().unwrap().retain(|l| *l != (63, 54));
        assert_eq!(pw.keep_isolated("re4.exe", &sink, Role::Haptics), Some(1));
        assert_eq!(pw.keep_isolated("re4.exe", &sink, Role::Haptics), Some(0));
    }

    #[test]
    fn links_of_a_stream_that_is_gone_are_forgotten() {
        let (mut pw, fake) = pw(false);
        let sink = pw.pick_sink(None).unwrap();
        pw.isolate("re4.exe", &sink, Role::Haptics).unwrap();
        fake.links.lock().unwrap().clear();
        assert_eq!(pw.keep_isolated("nao-existe", &sink, Role::Haptics), None);
        // Its ids may belong to someone else by now.
        pw.unlink_all();
        assert!(!fake.calls.lock().unwrap().iter().any(|c| c.starts_with("pw-link -d")));
    }

    #[test]
    fn the_tone_targets_the_serial_with_the_channel_map() {
        let (pw, fake) = pw(false);
        let sink = pw.pick_sink(None).unwrap();
        assert!(pw.play_tone(&sink, Role::Haptics, None));
        let call = fake.calls.lock().unwrap().last().unwrap().clone();
        assert!(call.contains("--target 3389") && call.contains("--channel-map AUX0,AUX1,AUX2,AUX3"), "{call}");
    }

    #[test]
    fn the_tone_lands_on_the_right_pair() {
        let data = tone(4, 2, Some(Channel::Left), 0.01, 60.0, 0.5);
        let samples: Vec<i16> = data.chunks(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
        let peak = |ch: usize| samples.iter().skip(ch).step_by(4).map(|v| v.unsigned_abs()).max().unwrap();
        assert!(peak(2) > 0);
        assert_eq!((peak(0), peak(1), peak(3)), (0, 0, 0));
    }

    #[test]
    fn channel_names() {
        assert_eq!(channel_of("output_FL"), Some(Channel::Left));
        assert_eq!(channel_of("AUX1"), Some(Channel::Right));
        assert_eq!(channel_of("LFE"), Some(Channel::Center));
        assert_eq!(channel_of("playback_SR"), Some(Channel::RearRight));
        assert_eq!(channel_of("MONO"), None);
    }

    #[test]
    fn auto_haptics_mode_picks_the_pair() {
        assert_eq!(Role::for_auto_haptics(2), Role::Speaker);
        assert_eq!(Role::for_auto_haptics(1), Role::Haptics);
        assert_eq!(Role::for_auto_haptics(0), Role::Haptics);
    }
}
