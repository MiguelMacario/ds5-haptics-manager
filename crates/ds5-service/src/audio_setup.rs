//! Is PipeWire set up to carry sound to the controller, and setting it up.
//!
//! The pieces are the ones of `./install.sh --audio` (the `audio/` folder,
//! built into the binary): a WirePlumber rule that names the controller's
//! output, and the systemd user units that copy the PC's sound into it.
//! Everything goes in `$HOME`, without root.
//!
//! [`Setup::check`] only reads. [`Setup::repair`] changes just what the check
//! found wrong: restarting WirePlumber interrupts all sound for a moment, so
//! it is not done on a setup that is already right.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use crate::paths;
use crate::pipewire::{Card, Graph, PipeWire, Profile, RunOutput, Runner, SystemRunner, DONGLE_SINK, LOOPBACK_UNIT, WATCHDOG_TIMER};

/// The first WirePlumber that reads `wireplumber.conf.d`; 0.4 takes Lua.
const WIREPLUMBER_MIN: (u32, u32) = (0, 5);
const TOOLS: [&str; 9] = ["systemctl", "wireplumber", "pw-dump", "pw-link", "pw-loopback", "pw-cat", "pw-cli", "pactl", "lsusb"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Rule,
    Unit,
    Script,
}

struct Piece {
    name: &'static str,
    kind: Kind,
    contents: &'static str,
}

macro_rules! piece {
    ($kind:ident, $name:literal) => {
        Piece { name: $name, kind: Kind::$kind, contents: include_str!(concat!("../../../audio/", $name)) }
    };
}

const PIECES: [Piece; 6] = [
    piece!(Rule, "51-ds5dongle.conf"),
    piece!(Script, "ds5-haptics-sources"),
    piece!(Script, "ds5-haptics-ensure"),
    piece!(Unit, "ds5-haptics-loopback.service"),
    piece!(Unit, "ds5-haptics-watchdog.service"),
    piece!(Unit, "ds5-haptics-watchdog.timer"),
];

impl Piece {
    fn path(&self, home: &Path) -> PathBuf {
        home.join(match self.kind {
            Kind::Rule => ".config/wireplumber/wireplumber.conf.d",
            Kind::Unit => ".config/systemd/user",
            Kind::Script => ".local/lib/ds5dongle",
        })
        .join(self.name)
    }

    fn mode(&self) -> u32 {
        if self.kind == Kind::Script { 0o755 } else { 0o644 }
    }

    /// Installed for every user by DS5Dongle's own package.
    fn in_system(&self, root: &Path) -> bool {
        let dirs: &[&str] = match self.kind {
            Kind::Rule => &["etc/wireplumber/wireplumber.conf.d", "usr/share/wireplumber/wireplumber.conf.d"],
            Kind::Unit => &["etc/systemd/user", "usr/lib/systemd/user"],
            Kind::Script => &["usr/lib/ds5dongle"],
        };
        dirs.iter().any(|d| root.join(d).join(self.name).is_file())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Ok,
    /// Cannot be known yet (no controller).
    Waiting,
    /// Works, or fixes itself shortly.
    Attention,
    Problem,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Item {
    Tools,
    Server,
    Files,
    Timer,
    Output,
    Loopback,
}

impl Item {
    pub fn label(self) -> &'static str {
        match self {
            Item::Tools => "Programas necessários",
            Item::Server => "PipeWire e WirePlumber",
            Item::Files => "Arquivos de configuração",
            Item::Timer => "Conserto automático",
            Item::Output => "Saída de áudio do controle",
            Item::Loopback => "Som do PC no controle",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    pub item: Item,
    pub level: Level,
    pub detail: String,
    /// [`Setup::repair`] can do something about it.
    pub fixable: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    pub checks: Vec<Check>,
    /// The command that installs what is missing; it needs root, so the
    /// user runs it.
    pub install: Option<String>,
}

impl Report {
    /// The worst of the checks.
    pub fn level(&self) -> Level {
        let has = |level| self.checks.iter().any(|c| c.level == level);
        [Level::Problem, Level::Attention, Level::Waiting].into_iter().find(|l| has(*l)).unwrap_or(Level::Ok)
    }

    /// What is most in the way right now.
    pub fn worst(&self) -> Option<&Check> {
        let level = self.level();
        self.checks.iter().find(|c| c.level == level && level != Level::Ok)
    }

    /// Something only the user can solve, and that has to come first.
    fn blocker(&self) -> Option<&Check> {
        self.checks.iter().find(|c| c.level == Level::Problem && !c.fixable)
    }

    pub fn can_repair(&self) -> bool {
        self.blocker().is_none() && self.checks.iter().any(|c| c.fixable)
    }

    pub fn summary(&self) -> &'static str {
        match self.level() {
            Level::Ok => "Tudo certo: o som do PC chega ao controle.",
            Level::Waiting => "Configurado. Conecte o controle pelo cabo ou pelo DS5Dongle para conferir o resto.",
            Level::Attention => "Configurado, com algo a conferir.",
            Level::Problem => "Falta configurar o PipeWire para o som do PC chegar ao controle.",
        }
    }
}

#[derive(Debug, Default, Clone)]
struct Files {
    missing: Vec<&'static str>,
    /// Not what this version of the app installs: older, or edited by hand.
    changed: Vec<&'static str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Pulse {
    PipeWire,
    /// Another sound server answers the apps.
    Other(String),
    Silent,
}

/// What was read from the system, so that judging it needs no system.
#[derive(Debug, Clone)]
struct Facts {
    missing_tools: Vec<&'static str>,
    pipewire: bool,
    wireplumber: bool,
    version: Option<(u32, u32)>,
    pulse: Pulse,
    files: Files,
    timer_enabled: bool,
    timer_active: bool,
    card: Option<Card>,
    /// The controller's 4-channel output is there under its fixed name.
    output: bool,
    linked: bool,
    default_is_controller: bool,
    /// The app whose sound alone goes to the controller: the loopback and
    /// its timer are stopped on purpose.
    isolated: Option<String>,
}

fn judge(f: &Facts) -> Vec<Check> {
    let mut checks = Vec::new();
    let mut add = |item, level, fixable, detail: String| checks.push(Check { item, level, detail, fixable });

    if f.missing_tools.contains(&"systemctl") {
        add(Item::Tools, Level::Problem, false, "Este sistema não usa o systemd, do qual esta integração depende.".into());
    } else if !f.missing_tools.is_empty() {
        add(Item::Tools, Level::Problem, false, format!("Faltam: {}.", f.missing_tools.join(", ")));
    } else {
        add(Item::Tools, Level::Ok, false, "Todos instalados.".into());
    }

    let up = f.pipewire && f.wireplumber && f.pulse == Pulse::PipeWire;
    let stopped: Vec<&str> =
        [(f.pipewire, "PipeWire"), (f.wireplumber, "WirePlumber"), (f.pulse != Pulse::Silent, "pipewire-pulse")].into_iter().filter(|(on, _)| !on).map(|(_, n)| n).collect();
    match (&f.version, &f.pulse) {
        (Some(v), _) if *v < WIREPLUMBER_MIN => add(
            Item::Server,
            Level::Problem,
            false,
            format!("O WirePlumber {}.{} não lê esta configuração; é preciso o {}.{} ou mais novo.", v.0, v.1, WIREPLUMBER_MIN.0, WIREPLUMBER_MIN.1),
        ),
        (_, Pulse::Other(name)) => add(Item::Server, Level::Problem, false, format!("Quem cuida do som neste PC é \"{name}\", não o PipeWire.")),
        _ if !stopped.is_empty() => add(Item::Server, Level::Problem, true, format!("Parado: {}.", stopped.join(", "))),
        _ => add(Item::Server, Level::Ok, false, "Funcionando.".into()),
    }

    let installed = f.files.missing.is_empty();
    if !installed {
        let detail = if f.files.missing.len() == PIECES.len() { "Ainda não instalados.".into() } else { format!("Faltam: {}.", f.files.missing.join(", ")) };
        add(Item::Files, Level::Problem, true, detail);
    } else if !f.files.changed.is_empty() {
        add(
            Item::Files,
            Level::Attention,
            true,
            format!("Diferentes dos desta versão do app: {}. Ao configurar, os atuais ficam guardados como .bak.", f.files.changed.join(", ")),
        );
    } else {
        add(Item::Files, Level::Ok, false, "Instalados e atualizados.".into());
    }

    if !f.timer_enabled {
        add(Item::Timer, Level::Problem, true, "Desligado. Sem ele, a vibração para quando o controle dorme e volta.".into());
    } else if let Some(app) = f.isolated.as_ref().filter(|_| !f.timer_active) {
        add(Item::Timer, Level::Ok, false, format!("Em pausa enquanto só {app} vibra."));
    } else if !f.timer_active {
        add(Item::Timer, Level::Problem, true, "Ligado, mas parado.".into());
    } else {
        add(Item::Timer, Level::Ok, false, "Ligado: confere as ligações a cada 30 s.".into());
    }

    // What the timer mends by itself in up to 30 s is not yet a problem.
    let mending = if installed && f.timer_enabled && f.timer_active { Level::Attention } else { Level::Problem };
    let Some(card) = f.card.as_ref().filter(|_| up) else {
        let why = if up { "Conecte o controle pelo cabo ou pelo DS5Dongle." } else { "Depende do PipeWire funcionando." };
        add(Item::Output, Level::Waiting, false, why.into());
        add(Item::Loopback, Level::Waiting, false, why.into());
        return checks;
    };
    if !f.output {
        let detail = match card.profile.as_deref() {
            Some("pro-audio") => "O controle está aí, mas a regra que dá nome à saída dele ainda não valeu.".to_string(),
            Some(profile) => format!("O controle está no perfil de som \"{profile}\"; a vibração precisa do \"pro-audio\"."),
            None => "O controle está aí, mas sem um perfil de som ativo.".into(),
        };
        add(Item::Output, mending, true, detail);
        add(Item::Loopback, Level::Waiting, false, "Depende da saída de áudio do controle.".into());
        return checks;
    }
    add(Item::Output, Level::Ok, false, "Pronta, com os quatro canais.".into());

    if let Some(app) = &f.isolated {
        add(Item::Loopback, Level::Ok, false, format!("Em pausa: só o som de {app} vibra."));
    } else if f.linked {
        add(Item::Loopback, Level::Ok, false, "Ligado aos canais de vibração.".into());
    } else if f.default_is_controller {
        add(
            Item::Loopback,
            Level::Problem,
            false,
            "A saída de som padrão do PC é o próprio controle. Escolha seus alto-falantes ou fone nas configurações de som do sistema.".into(),
        );
    } else {
        add(Item::Loopback, mending, true, "Ainda não está ligado aos canais de vibração.".into());
    }
    checks
}

/// "Linked with libwireplumber 0.5.21" -> (0, 5)
fn wireplumber_version(text: &str) -> Option<(u32, u32)> {
    let last = text.lines().rev().find_map(|l| l.split("libwireplumber ").nth(1))?;
    let mut numbers = last.trim().split('.').map(|n| n.parse().ok());
    Some((numbers.next()??, numbers.next()??))
}

fn in_path(program: &str) -> bool {
    let executable = |p: PathBuf| std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0);
    std::env::var_os("PATH").is_some_and(|path| std::env::split_paths(&path).any(|dir| executable(dir.join(program))))
}

/// How to install the missing programs on this distro.
fn install_command(has: impl Fn(&str) -> bool) -> Option<String> {
    let (_, packages) = [
        ("pacman", "pacman -S --needed pipewire pipewire-audio pipewire-pulse wireplumber libpulse usbutils"),
        ("apt", "apt install pipewire pipewire-bin pipewire-pulse wireplumber pulseaudio-utils usbutils"),
        ("dnf", "dnf install pipewire pipewire-utils pipewire-pulseaudio wireplumber pulseaudio-utils usbutils"),
        ("zypper", "zypper install pipewire pipewire-tools pipewire-pulseaudio wireplumber pulseaudio-utils usbutils"),
    ]
    .into_iter()
    .find(|(manager, _)| has(manager))?;
    Some(format!("sudo {packages}"))
}

pub struct Setup {
    runner: Arc<dyn Runner>,
    home: PathBuf,
    /// `/`, except in tests.
    root: PathBuf,
    has: fn(&str) -> bool,
    /// Off in tests: each wait looks once and gives up.
    patient: bool,
}

impl Default for Setup {
    fn default() -> Self {
        Setup { runner: Arc::new(SystemRunner), home: paths::home(), root: PathBuf::from("/"), has: in_path, patient: true }
    }
}

impl Setup {
    /// Looks at everything and changes nothing.
    pub fn check(&self, isolated: Option<&str>) -> Report {
        self.report(&self.facts(isolated))
    }

    fn report(&self, facts: &Facts) -> Report {
        let install = (!facts.missing_tools.is_empty() && !facts.missing_tools.contains(&"systemctl")).then(|| install_command(self.has)).flatten();
        Report { checks: judge(facts), install }
    }

    fn run(&self, args: &[&str]) -> Option<RunOutput> {
        self.runner.run(args, None)
    }

    fn ok(&self, args: &[&str]) -> bool {
        self.run(args).is_some_and(|o| o.code == 0)
    }

    /// A step that has to work; the error says what was being done.
    fn step(&self, what: &str, args: &[&str]) -> Result<(), String> {
        match self.run(args) {
            Some(o) if o.code == 0 => Ok(()),
            Some(o) => Err(match o.stderr.trim().lines().next() {
                Some(line) => format!("{what}: {line}"),
                None => format!("{what}: {} não funcionou", args[0]),
            }),
            None => Err(format!("{what}: {} não abriu", args[0])),
        }
    }

    fn graph(&self) -> Option<Graph> {
        PipeWire::new(self.runner.clone()).try_graph()
    }

    fn facts(&self, isolated: Option<&str>) -> Facts {
        let graph = self.graph();
        let pulse = match self.run(&["pactl", "info"]).filter(|o| o.code == 0) {
            Some(o) => match o.stdout.lines().find_map(|l| l.strip_prefix("Server Name: ")) {
                Some(name) if !name.contains("PipeWire") => Pulse::Other(name.trim().to_string()),
                _ => Pulse::PipeWire,
            },
            None => Pulse::Silent,
        };
        let pipewire = graph.is_some();
        let graph = graph.unwrap_or_default();
        let sinks = graph.dongle_sinks();
        Facts {
            missing_tools: TOOLS.into_iter().filter(|t| !(self.has)(t)).collect(),
            pipewire,
            wireplumber: self.ok(&["systemctl", "--user", "is-active", "--quiet", "wireplumber.service"]),
            version: self.run(&["wireplumber", "--version"]).and_then(|o| wireplumber_version(&o.stdout)),
            pulse,
            files: self.files(),
            timer_enabled: self.ok(&["systemctl", "--user", "is-enabled", "--quiet", WATCHDOG_TIMER]),
            timer_active: self.ok(&["systemctl", "--user", "is-active", "--quiet", WATCHDOG_TIMER]),
            output: sinks.iter().any(|s| s.profile == Profile::Aux && s.channels >= 4),
            linked: sinks.iter().any(|s| graph.loopback_linked(s)),
            default_is_controller: graph.default_sink.as_deref() == Some(DONGLE_SINK),
            // A card already on the right profile first: with the cable and
            // the dongle both in, one of them is enough.
            card: graph.cards.iter().find(|c| c.profile.as_deref() == Some("pro-audio")).or(graph.cards.first()).cloned(),
            isolated: isolated.map(str::to_string),
        }
    }

    fn files(&self) -> Files {
        let mut files = Files::default();
        // The app's own units run the scripts in $HOME; only the system's
        // units can do with the system's scripts.
        let own_units = PIECES.iter().any(|p| p.kind == Kind::Unit && (p.path(&self.home).exists() || !p.in_system(&self.root)));
        for piece in &PIECES {
            let path = piece.path(&self.home);
            match std::fs::read(&path) {
                Ok(bytes) => {
                    let executable = piece.kind != Kind::Script || std::fs::metadata(&path).is_ok_and(|m| m.permissions().mode() & 0o100 != 0);
                    if bytes != piece.contents.as_bytes() || !executable {
                        files.changed.push(piece.name);
                    }
                }
                Err(_) => {
                    let system_will_do = piece.in_system(&self.root) && !(piece.kind == Kind::Script && own_units);
                    if !system_will_do {
                        files.missing.push(piece.name);
                    }
                }
            }
        }
        files
    }

    /// Writes one piece, keeping what was there under another name.
    fn install(&self, piece: &Piece) -> Result<(), String> {
        let path = piece.path(&self.home);
        let write = || -> std::io::Result<()> {
            if path.exists() && std::fs::read(&path)? != piece.contents.as_bytes() {
                // Not ending in .conf/.service/.timer, so nothing loads it.
                let backup = path.with_file_name(format!("{}.{}.bak", piece.name, paths::stamp()));
                std::fs::copy(&path, backup)?;
            }
            paths::write_atomic(&path, piece.contents)?;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(piece.mode()))
        };
        write().map_err(|e| format!("Não foi possível gravar {}: {e}", path.display()))
    }

    /// Repeats `ready` until it says yes or `limit` has passed.
    fn wait(&self, limit: Duration, ready: impl Fn() -> bool) -> bool {
        let deadline = Instant::now() + limit;
        loop {
            if ready() {
                return true;
            }
            if !self.patient || Instant::now() >= deadline {
                return false;
            }
            thread::sleep(Duration::from_millis(400));
        }
    }

    /// Sets up whatever [`check`](Self::check) finds wrong. Blocks for up to
    /// a minute. `Err` only when a step failed; the report says whether
    /// everything works now.
    pub fn repair(&self, isolated: Option<&str>) -> Result<Report, String> {
        let before = self.facts(isolated);
        let report = self.report(&before);
        if let Some(blocker) = report.blocker() {
            return Err(blocker.detail.clone());
        }
        if !report.can_repair() {
            return Ok(report);
        }

        let wrong: Vec<&Piece> = PIECES.iter().filter(|p| before.files.missing.contains(&p.name) || before.files.changed.contains(&p.name)).collect();
        for piece in &wrong {
            self.install(piece)?;
        }
        self.step("Recarregar o systemd", &["systemctl", "--user", "daemon-reload"])?;

        if !(before.pipewire && before.wireplumber && before.pulse == Pulse::PipeWire) {
            self.step("Iniciar o PipeWire", &["systemctl", "--user", "start", "pipewire.service", "wireplumber.service", "pipewire-pulse.service"])?;
            if !self.wait(Duration::from_secs(10), || self.graph().is_some()) {
                return Err("O PipeWire não respondeu depois de iniciado".into());
            }
        }

        // The rules are only read when WirePlumber starts.
        let mut restarted = false;
        if before.wireplumber && wrong.iter().any(|p| p.kind == Kind::Rule) {
            self.restart_wireplumber(before.card.is_some())?;
            restarted = true;
        }

        let mut now = self.facts(isolated);
        if now.card.is_some() && !now.output {
            now = self.bring_output(isolated, &now);
            if !now.output && !restarted {
                self.restart_wireplumber(true)?;
                now = self.bring_output(isolated, &self.facts(isolated));
            }
        }

        if isolated.is_some() {
            // Only for the next login: running now, the timer would bring
            // the whole PC's sound back over the isolated app.
            self.step("Ligar o conserto automático", &["systemctl", "--user", "enable", WATCHDOG_TIMER])?;
            return Ok(self.check(isolated));
        }
        if now.output && !now.linked && !now.default_is_controller {
            // The timer takes a loopback that is still starting for a broken
            // one and restarts it.
            self.ok(&["systemctl", "--user", "stop", WATCHDOG_TIMER]);
            self.ok(&["systemctl", "--user", "reset-failed", LOOPBACK_UNIT]);
            self.ok(&["systemctl", "--user", "restart", "--no-block", LOOPBACK_UNIT]);
            // It looks for another program's outputs for 15 s before linking.
            self.wait(Duration::from_secs(25), || self.facts(None).linked);
        }
        self.step("Ligar o conserto automático", &["systemctl", "--user", "enable", "--now", WATCHDOG_TIMER])?;
        Ok(self.check(None))
    }

    /// Restarts it and waits for the controller's card to come back.
    fn restart_wireplumber(&self, card: bool) -> Result<(), String> {
        self.step("Reiniciar o WirePlumber", &["systemctl", "--user", "restart", "wireplumber.service"])?;
        self.wait(Duration::from_secs(10), || self.graph().is_some_and(|g| !card || !g.cards.is_empty()));
        Ok(())
    }

    /// Puts the card on the profile that has the four channels.
    fn bring_output(&self, isolated: Option<&str>, now: &Facts) -> Facts {
        if let Some(card) = now.card.as_ref().filter(|c| c.profile.as_deref() != Some("pro-audio")) {
            self.ok(&["pactl", "set-card-profile", &card.name, "pro-audio"]);
        }
        self.wait(Duration::from_secs(6), || self.facts(isolated).output);
        self.facts(isolated)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::Mutex;

    /// A pretend PC: what each command changes shows in the next reading.
    #[derive(Debug, Clone, Default)]
    struct World {
        pipewire: bool,
        wireplumber: bool,
        old_wireplumber: bool,
        pulseaudio: bool,
        controller: bool,
        profile: String,
        default_is_controller: bool,
        /// WirePlumber started with the rule in place.
        rule_loaded: bool,
        timer_enabled: bool,
        timer_active: bool,
        loopback: bool,
        restart_fails: bool,
    }

    struct Fake {
        home: PathBuf,
        world: Mutex<World>,
        calls: Mutex<Vec<String>>,
    }

    impl Fake {
        fn exists(&self, piece: usize) -> bool {
            PIECES[piece].path(&self.home).exists()
        }

        fn dump(&self, w: &World) -> Value {
            let mut graph = vec![];
            if w.controller && w.wireplumber {
                graph.push(json!({"id": 51, "type": "PipeWire:Interface:Device", "info": {
                    "props": {"device.api": "alsa", "device.name": "alsa_card.ds5", "device.vendor.id": "0x054c", "device.product.id": "0x0ce6"},
                    "params": {"Profile": [{"index": 6, "name": w.profile}]}}}));
                if w.profile == "pro-audio" {
                    let name = if w.rule_loaded { DONGLE_SINK } else { "alsa_output.usb-Sony.pro-output-0" };
                    graph.push(json!({"id": 63, "type": "PipeWire:Interface:Node", "info": {"props": {
                        "node.name": name, "audio.channels": 4, "audio.position": "[ AUX0, AUX1, AUX2, AUX3 ]"}}}));
                    for i in 0..4 {
                        graph.push(json!({"id": 70 + i, "type": "PipeWire:Interface:Port", "info": {"props": {
                            "node.id": 63, "port.direction": "in", "audio.channel": format!("AUX{i}")}}}));
                    }
                    if w.loopback && w.rule_loaded {
                        graph.push(json!({"id": 99, "type": "PipeWire:Interface:Node", "info": {"props": {"node.name": "ds5_haptics_playback_game"}}}));
                        graph.push(json!({"id": 120, "type": "PipeWire:Interface:Link", "info": {"output-node-id": 99, "input-node-id": 63, "input-port-id": 72}}));
                    }
                }
            }
            let default = if w.default_is_controller { DONGLE_SINK } else { "speakers" };
            graph.push(json!({"id": 40, "type": "PipeWire:Interface:Metadata", "metadata": [{"key": "default.audio.sink", "value": {"name": default}}]}));
            Value::Array(graph)
        }
    }

    impl Runner for Fake {
        fn run(&self, args: &[&str], _: Option<&[u8]>) -> Option<RunOutput> {
            let line = args.join(" ");
            self.calls.lock().unwrap().push(line.clone());
            let mut w = self.world.lock().unwrap();
            let say = |ok: bool, stdout: String| Some(RunOutput { code: i32::from(!ok), stdout, stderr: String::new() });
            let line = line.replace("systemctl --user ", "");
            match line.as_str() {
                "pw-dump" => return say(w.pipewire, self.dump(&w).to_string()),
                "pactl info" => {
                    let name = if w.pulseaudio { "pulseaudio" } else { "PulseAudio (on PipeWire 1.6.12)" };
                    return say(w.pulseaudio || w.pipewire, format!("Server String: x\nServer Name: {name}\n"));
                }
                "wireplumber --version" => {
                    let v = if w.old_wireplumber { "0.4.17" } else { "0.5.21" };
                    return say(true, format!("wireplumber\nCompiled with libwireplumber {v}\nLinked with libwireplumber {v}\n"));
                }
                "is-active --quiet wireplumber.service" => return say(w.wireplumber, String::new()),
                "is-active --quiet ds5-haptics-watchdog.timer" => return say(w.timer_active, String::new()),
                "is-enabled --quiet ds5-haptics-watchdog.timer" => return say(w.timer_enabled, String::new()),
                "restart wireplumber.service" if w.restart_fails => {
                    return Some(RunOutput { code: 1, stdout: String::new(), stderr: "Job for wireplumber.service failed.\nSee more".into() });
                }
                "restart wireplumber.service" => (w.wireplumber, w.rule_loaded) = (true, self.exists(0)),
                "start pipewire.service wireplumber.service pipewire-pulse.service" => {
                    (w.pipewire, w.wireplumber, w.rule_loaded) = (true, true, self.exists(0));
                }
                "pactl set-card-profile alsa_card.ds5 pro-audio" => w.profile = "pro-audio".into(),
                "stop ds5-haptics-watchdog.timer" => w.timer_active = false,
                "enable ds5-haptics-watchdog.timer" => w.timer_enabled = self.exists(5),
                "enable --now ds5-haptics-watchdog.timer" => (w.timer_enabled, w.timer_active) = (self.exists(5), self.exists(5)),
                "restart --no-block ds5-haptics-loopback.service" => w.loopback = self.exists(1) && self.exists(3),
                "daemon-reload" | "reset-failed ds5-haptics-loopback.service" => {}
                other => panic!("comando inesperado: {other}"),
            }
            say(true, String::new())
        }
    }

    struct Pc {
        setup: Setup,
        fake: Arc<Fake>,
        dir: PathBuf,
    }

    impl Drop for Pc {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.dir).ok();
        }
    }

    impl Pc {
        fn new(world: World) -> Pc {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let dir = std::env::temp_dir().join(format!("ds5-setup-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
            let (home, root) = (dir.join("home"), dir.join("root"));
            std::fs::create_dir_all(&home).unwrap();
            let fake = Arc::new(Fake { home: home.clone(), world: Mutex::new(world), calls: Mutex::default() });
            Pc { setup: Setup { runner: fake.clone(), home, root, has: |_| true, patient: false }, fake, dir }
        }

        /// Set up by the app, controller in.
        fn ready() -> Pc {
            let pc = Pc::new(fresh());
            pc.setup.repair(None).unwrap();
            pc.fake.calls.lock().unwrap().clear();
            pc
        }

        fn level(&self, item: Item) -> Level {
            self.setup.check(None).checks.iter().find(|c| c.item == item).unwrap().level
        }

        fn did(&self, what: &str) -> bool {
            self.fake.calls.lock().unwrap().iter().any(|c| c.contains(what))
        }
    }

    /// PipeWire running, the controller in, nothing of ours installed.
    fn fresh() -> World {
        World { pipewire: true, wireplumber: true, controller: true, profile: "Default".into(), ..Default::default() }
    }

    #[test]
    fn a_fresh_pc_is_set_up_in_one_go() {
        let pc = Pc::new(fresh());
        let before = pc.setup.check(None);
        assert_eq!(before.level(), Level::Problem);
        assert!(before.can_repair());
        assert!(!pc.setup.home.join(".config").exists(), "looking must not write");

        let after = pc.setup.repair(None).unwrap();
        assert_eq!(after.level(), Level::Ok, "{after:#?}");
        for piece in &PIECES {
            let path = piece.path(&pc.setup.home);
            assert_eq!(std::fs::read_to_string(&path).unwrap(), piece.contents);
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, piece.mode());
        }
    }

    #[test]
    fn a_good_setup_is_left_alone() {
        let pc = Pc::ready();
        assert_eq!(pc.setup.repair(None).unwrap().level(), Level::Ok);
        for change in ["restart", "start ", "stop", "enable ", "daemon-reload", "set-card-profile"] {
            assert!(!pc.did(change), "{change}");
        }
    }

    #[test]
    fn without_a_controller_the_rest_is_still_set_up() {
        let pc = Pc::new(World { controller: false, ..fresh() });
        let after = pc.setup.repair(None).unwrap();
        assert_eq!(after.level(), Level::Waiting, "{after:#?}");
        assert!(!after.can_repair(), "nothing left for the button to do");
        assert!(pc.fake.world.lock().unwrap().timer_active);
        assert!(!pc.did("ds5-haptics-loopback"));
    }

    #[test]
    fn a_lost_profile_is_put_back_without_cutting_the_sound() {
        let pc = Pc::ready();
        pc.fake.world.lock().unwrap().profile = "off".into();
        // The timer would do it by itself.
        assert_eq!(pc.level(Item::Output), Level::Attention);
        pc.fake.world.lock().unwrap().timer_active = false;
        assert_eq!(pc.level(Item::Output), Level::Problem);
        assert_eq!(pc.setup.repair(None).unwrap().level(), Level::Ok);
        assert!(!pc.did("restart wireplumber"));
    }

    #[test]
    fn a_rule_not_yet_read_restarts_wireplumber() {
        let pc = Pc::ready();
        pc.fake.world.lock().unwrap().rule_loaded = false;
        assert_eq!(pc.setup.repair(None).unwrap().level(), Level::Ok);
        assert!(pc.did("restart wireplumber"));
    }

    #[test]
    fn edited_files_are_kept_as_a_backup() {
        let pc = Pc::ready();
        let unit = PIECES[3].path(&pc.setup.home);
        std::fs::write(&unit, "# meu\n").unwrap();
        assert_eq!(pc.level(Item::Files), Level::Attention);
        assert_eq!(pc.setup.repair(None).unwrap().level(), Level::Ok);
        let kept = std::fs::read_dir(unit.parent().unwrap()).unwrap().flatten().find(|e| e.path().extension().is_some_and(|x| x == "bak")).unwrap();
        assert_eq!(std::fs::read_to_string(kept.path()).unwrap(), "# meu\n");
        assert!(!pc.did("restart wireplumber"), "only the rule needs it");
    }

    #[test]
    fn a_script_that_cannot_run_is_noticed() {
        let pc = Pc::ready();
        let script = PIECES[2].path(&pc.setup.home);
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(pc.level(Item::Files), Level::Attention);
        assert_eq!(pc.setup.repair(None).unwrap().level(), Level::Ok);
    }

    #[test]
    fn an_isolated_app_keeps_the_loopback_off() {
        let pc = Pc::new(fresh());
        let after = pc.setup.repair(Some("jogo")).unwrap();
        assert_eq!(after.level(), Level::Ok, "{after:#?}");
        assert!(!pc.did("ds5-haptics-loopback") && !pc.did("enable --now"));
        assert!(pc.fake.world.lock().unwrap().timer_enabled);
    }

    #[test]
    fn stopped_services_are_started() {
        let pc = Pc::new(World { pipewire: false, wireplumber: false, ..fresh() });
        assert_eq!(pc.level(Item::Server), Level::Problem);
        assert_eq!(pc.level(Item::Output), Level::Waiting);
        assert_eq!(pc.setup.repair(None).unwrap().level(), Level::Ok);
    }

    #[test]
    fn what_only_the_user_can_solve_changes_nothing() {
        for world in [World { old_wireplumber: true, ..fresh() }, World { pulseaudio: true, ..fresh() }] {
            let pc = Pc::new(world);
            assert!(!pc.setup.check(None).can_repair());
            assert!(pc.setup.repair(None).is_err());
            assert!(!pc.setup.home.join(".config").exists());
        }
        let mut pc = Pc::new(fresh());
        pc.setup.has = |p| p != "pw-loopback" && p != "apt";
        let report = pc.setup.check(None);
        assert!(report.worst().unwrap().detail.contains("pw-loopback"));
        assert!(report.install.unwrap().starts_with("sudo pacman"));
        assert!(pc.setup.repair(None).is_err());
    }

    #[test]
    fn the_controller_as_the_default_output_is_explained() {
        let pc = Pc::ready();
        {
            let mut w = pc.fake.world.lock().unwrap();
            (w.default_is_controller, w.loopback) = (true, false);
        }
        let report = pc.setup.check(None);
        assert_eq!(report.worst().unwrap().item, Item::Loopback);
        assert!(!report.can_repair());
    }

    #[test]
    fn a_step_that_fails_says_which() {
        let pc = Pc::new(World { restart_fails: true, ..fresh() });
        assert_eq!(pc.setup.repair(None).unwrap_err(), "Reiniciar o WirePlumber: Job for wireplumber.service failed.");
    }

    #[test]
    fn the_dongles_own_package_counts() {
        let pc = Pc::new(fresh());
        for (dir, piece) in [("usr/share/wireplumber/wireplumber.conf.d", 0), ("usr/lib/ds5dongle", 1), ("usr/lib/ds5dongle", 2), ("usr/lib/systemd/user", 3), ("usr/lib/systemd/user", 4), ("usr/lib/systemd/user", 5)] {
            let dir = pc.setup.root.join(dir);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join(PIECES[piece].name), "do pacote").unwrap();
        }
        assert_eq!(pc.level(Item::Files), Level::Ok);
        // Our own unit runs the scripts in $HOME.
        pc.setup.install(&PIECES[3]).unwrap();
        assert_eq!(pc.setup.files().missing, ["ds5-haptics-sources", "ds5-haptics-ensure"]);
    }

    #[test]
    fn versions() {
        assert_eq!(wireplumber_version("wireplumber\nCompiled with libwireplumber 0.5.2\nLinked with libwireplumber 0.4.17\n"), Some((0, 4)));
        assert_eq!(wireplumber_version("outra coisa"), None);
    }
}
