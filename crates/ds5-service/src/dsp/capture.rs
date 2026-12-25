//! Blocks of audio from the sink that feeds the controller, through
//! `pw-cat --record`.
//!
//! What was learned the hard way, here and in the Python app:
//! - without `stream.capture.sink` PipeWire hands over the **microphone**;
//! - without the sink's own channel map the four AUX channels come out as
//!   zeros;
//! - `object.serial` changes every time the dongle re-enumerates, and a
//!   stale one falls back to the default sink in silence. `dont-fallback`
//!   and `dont-reconnect` make `pw-cat` exit instead, and the target is
//!   looked up again before each restart.

use std::collections::VecDeque;
use std::io::{ErrorKind, Read};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use super::{BLOCK, BLOCK_SECONDS, RATE};
use crate::pipewire::{Role, Sink};

/// Audio older than this is dropped: an effect that is late is worse than
/// one that is missing.
const MAX_LATENCY: f64 = 0.0854;
const QUEUE: usize = (MAX_LATENCY / BLOCK_SECONDS) as usize;
const RETRY: Duration = Duration::from_secs(1);

/// What to record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    /// `None` = whatever the default output is.
    pub serial: Option<String>,
    pub label: String,
    /// Channel names in the order the sink has them.
    pub positions: Vec<String>,
    speaker: (usize, usize),
    haptics: (usize, usize),
    /// What the recording is called in PipeWire.
    node: &'static str,
    /// Linked to nothing: someone else links an app to it.
    apart: bool,
}

/// The analysis' own recording.
const ANALYSIS_NODE: &str = "ds5-haptics-analysis";

impl Target {
    /// The dongle's sink, with **all** its channels: which pair is analysed
    /// can then change without restarting anything.
    pub fn dongle(sink: &Sink) -> Option<Target> {
        let positions = if sink.positions.is_empty() {
            ["AUX0", "AUX1", "AUX2", "AUX3"].map(String::from).to_vec()
        } else {
            sink.positions.clone()
        };
        let pair = |role| {
            let (l, r) = sink.pair(role);
            let at = |name: &str| positions.iter().position(|p| p == name);
            Some((at(l)?, at(r)?))
        };
        Some(Target {
            serial: Some(sink.serial.clone()?),
            label: sink.description.clone(),
            speaker: pair(Role::Speaker)?,
            haptics: pair(Role::Haptics).or_else(|| pair(Role::Speaker))?,
            positions,
            node: ANALYSIS_NODE,
            apart: false,
        })
    }

    /// No dongle: the computer's own output.
    pub fn default_output() -> Target {
        Target::output(ANALYSIS_NODE)
    }

    /// The same, recorded under another name.
    pub fn output(node: &'static str) -> Target {
        Target { serial: None, label: "Saída de áudio do computador".into(), positions: vec!["FL".into(), "FR".into()], speaker: (0, 1), haptics: (0, 1), node, apart: false }
    }

    /// Records nothing by itself: an app is linked to `node`.
    pub fn apart(node: &'static str) -> Target {
        Target { label: "Um app".into(), apart: true, ..Target::output(node) }
    }

    pub fn is_dongle(&self) -> bool {
        self.serial.is_some()
    }

    pub fn pair(&self, role: Role) -> (usize, usize) {
        if role == Role::Haptics { self.haptics } else { self.speaker }
    }

    /// "AUX2/AUX3"
    pub fn pair_label(&self, role: Role) -> String {
        let (l, r) = self.pair(role);
        format!("{}/{}", self.positions[l], self.positions[r])
    }

    pub fn args(&self) -> Vec<String> {
        let mut properties = format!("{{ node.passive=true node.name={}", self.node);
        properties.push_str(if self.apart { " node.autoconnect=false" } else { " stream.capture.sink=true" });
        if self.is_dongle() {
            properties.push_str(" node.dont-reconnect=true node.dont-fallback=true");
        }
        properties.push_str(" }");
        let mut args: Vec<String> = ["--record", "--raw", "--format", "f32", "--rate"].map(String::from).to_vec();
        args.extend([RATE.to_string(), "--channels".into(), self.positions.len().to_string()]);
        args.extend(["--channel-map".into(), self.positions.join(","), "--latency".into(), BLOCK.to_string()]);
        if let Some(serial) = &self.serial {
            args.extend(["--target".into(), serial.clone()]);
        } else if self.apart {
            args.extend(["--target".into(), "0".into()]);
        }
        args.extend(["-P".into(), properties, "-".into()]);
        args
    }
}

/// One block, interleaved, with the target it came from.
pub struct Block {
    pub samples: Vec<f32>,
    pub target: Arc<Target>,
    /// Audio was lost right before this block.
    pub gap: bool,
}

impl Block {
    /// The mean of one pair: an effect panned to one side still counts.
    pub fn mono(&self, role: Role) -> Vec<f32> {
        let (l, r) = self.target.pair(role);
        self.samples.chunks_exact(self.target.positions.len()).map(|f| 0.5 * (f[l] + f[r])).collect()
    }
}

#[derive(Default)]
struct Queue {
    blocks: VecDeque<Block>,
    gap: bool,
}

#[derive(Default)]
struct Shared {
    queue: Mutex<Queue>,
    ready: Condvar,
    child: Mutex<Option<Child>>,
    target: Mutex<Option<Arc<Target>>>,
    error: Mutex<Option<String>>,
    dropped: AtomicU64,
    restarts: AtomicU64,
    stop: AtomicBool,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

impl Shared {
    fn push(&self, mut block: Block) {
        let mut q = lock(&self.queue);
        while q.blocks.len() >= QUEUE {
            q.blocks.pop_front();
            self.dropped.fetch_add(1, Ordering::Relaxed);
            // What follows the hole is now the oldest block left.
            match q.blocks.front_mut() {
                Some(next) => next.gap = true,
                None => block.gap = true,
            }
        }
        block.gap |= std::mem::take(&mut q.gap);
        q.blocks.push_back(block);
        drop(q);
        self.ready.notify_one();
    }

    fn kill(&self) {
        if let Some(child) = lock(&self.child).as_mut() {
            let _ = child.kill();
        }
    }
}

pub struct Capture {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl Capture {
    /// `resolve` is asked again before every (re)start of `pw-cat`.
    pub fn start(resolve: impl Fn() -> Target + Send + 'static) -> Capture {
        Capture::with_program("pw-cat".into(), resolve)
    }

    fn with_program(program: String, resolve: impl Fn() -> Target + Send + 'static) -> Capture {
        let shared = Arc::new(Shared::default());
        let worker = shared.clone();
        let thread = thread::Builder::new()
            .name("ds5-capture".into())
            .spawn(move || run(&program, &worker, resolve))
            .expect("spawn ds5-capture");
        Capture { shared, thread: Some(thread) }
    }

    pub fn read(&self, timeout: Duration) -> Option<Block> {
        let q = lock(&self.shared.queue);
        let (mut q, _) = self.shared.ready.wait_timeout_while(q, timeout, |q| q.blocks.is_empty()).unwrap_or_else(|p| p.into_inner());
        q.blocks.pop_front()
    }

    pub fn target(&self) -> Option<Arc<Target>> {
        lock(&self.shared.target).clone()
    }

    pub fn error(&self) -> Option<String> {
        lock(&self.shared.error).clone()
    }

    pub fn dropped(&self) -> u64 {
        self.shared.dropped.load(Ordering::Relaxed)
    }

    pub fn restarts(&self) -> u64 {
        self.shared.restarts.load(Ordering::Relaxed)
    }

    /// Ends the current `pw-cat`; the target is looked up again.
    pub fn restart(&self) {
        self.shared.kill();
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        self.shared.kill();
        if let Some(t) = self.thread.take() {
            t.thread().unpark();
            let _ = t.join();
        }
    }
}

fn run(program: &str, shared: &Shared, resolve: impl Fn() -> Target) {
    while !shared.stop.load(Ordering::SeqCst) {
        let target = Arc::new(resolve());
        *lock(&shared.target) = Some(target.clone());
        match record(program, shared, target) {
            Ok(()) => {}
            Err(e) => *lock(&shared.error) = Some(e),
        }
        if !shared.stop.load(Ordering::SeqCst) {
            shared.restarts.fetch_add(1, Ordering::Relaxed);
            lock(&shared.queue).gap = true;
            thread::park_timeout(RETRY);
        }
    }
}

/// Runs one `pw-cat` to its end.
fn record(program: &str, shared: &Shared, target: Arc<Target>) -> Result<(), String> {
    let mut command = Command::new(program);
    command.args(target.args()).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    // SAFETY: prctl is async-signal-safe. A suspended sink sends nothing,
    // so an orphaned pw-cat would never notice that its reader is gone.
    unsafe {
        command.pre_exec(|| {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
            Ok(())
        });
    }
    let mut child = command.spawn().map_err(|e| format!("Não foi possível iniciar o {program}: {e}"))?;
    let mut pipe = child.stdout.take().expect("piped stdout");
    *lock(&shared.child) = Some(child);
    if shared.stop.load(Ordering::SeqCst) {
        shared.kill();
    }
    let channels = target.positions.len();
    let mut bytes = vec![0u8; BLOCK * channels * 4];
    let result = loop {
        match pipe.read_exact(&mut bytes) {
            Ok(()) => {
                let samples = bytes
                    .chunks_exact(4)
                    .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                    // One NaN would stay in every filter forever.
                    .map(|x| if x.is_finite() { x } else { 0.0 })
                    .collect();
                shared.push(Block { samples, target: target.clone(), gap: false });
                let mut error = lock(&shared.error);
                if error.is_some() {
                    *error = None;
                }
            }
            Err(e) if e.kind() == ErrorKind::UnexpectedEof => break Err("A captura do áudio parou; procurando o dispositivo de novo".to_string()),
            Err(e) => break Err(format!("Leitura do áudio: {e}")),
        }
    };
    let child = lock(&shared.child).take();
    if let Some(mut child) = child {
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pipewire::Profile;
    use std::collections::BTreeMap;
    use std::time::Instant;

    fn sink(positions: &[&str], profile: Profile) -> Sink {
        Sink {
            id: 70,
            serial: Some("1234".into()),
            description: "DualSense".into(),
            channels: positions.len(),
            positions: positions.iter().map(|p| p.to_string()).collect(),
            profile,
            ports: BTreeMap::new(),
        }
    }

    fn block(value: f32, target: &Arc<Target>) -> Block {
        Block { samples: vec![value; 4], target: target.clone(), gap: false }
    }

    #[test]
    fn all_four_channels_are_recorded_and_the_role_picks_the_pair() {
        let target = Arc::new(Target::dongle(&sink(&["AUX0", "AUX1", "AUX2", "AUX3"], Profile::Aux)).unwrap());
        assert_eq!(target.positions.len(), 4);
        let b = Block { samples: vec![0.1, 0.3, 0.6, 1.0], target: target.clone(), gap: false };
        assert!((b.mono(Role::Speaker)[0] - 0.2).abs() < 1e-6);
        assert!((b.mono(Role::Haptics)[0] - 0.8).abs() < 1e-6);
        assert_eq!(target.pair_label(Role::Haptics), "AUX2/AUX3");
    }

    #[test]
    fn the_pair_follows_the_sinks_own_order() {
        let target = Target::dongle(&sink(&["FL", "FR", "FC", "LFE", "RL", "RR"], Profile::Surround)).unwrap();
        assert_eq!(target.pair(Role::Haptics), (4, 5));
    }

    #[test]
    fn a_sink_without_the_actuator_pair_uses_the_one_it_has() {
        let target = Target::dongle(&sink(&["FL", "FR"], Profile::Surround)).unwrap();
        assert_eq!(target.pair(Role::Haptics), (0, 1));
    }

    #[test]
    fn the_command_never_records_the_microphone_or_another_sink() {
        let dongle = Target::dongle(&sink(&["AUX0", "AUX1", "AUX2", "AUX3"], Profile::Aux)).unwrap().args().join(" ");
        for part in ["--raw", "--target 1234", "stream.capture.sink=true", "node.dont-fallback=true", "node.dont-reconnect=true", "--channel-map AUX0,AUX1,AUX2,AUX3"] {
            assert!(dongle.contains(part), "{part}: {dongle}");
        }
        let default = Target::default_output().args().join(" ");
        assert!(default.contains("stream.capture.sink=true") && !default.contains("--target"));
    }

    #[test]
    fn the_queue_holds_85_ms_and_drops_the_oldest() {
        assert_eq!(QUEUE, 8);
        let (shared, target) = (Shared::default(), Arc::new(Target::default_output()));
        for i in 0..QUEUE + 2 {
            shared.push(block(i as f32, &target));
        }
        assert_eq!(shared.dropped.load(Ordering::Relaxed), 2);
        let q = lock(&shared.queue);
        assert_eq!(q.blocks.len(), QUEUE);
        assert_eq!(q.blocks[0].samples[0], 2.0);
        // The hole is announced exactly where it is.
        assert!(q.blocks[0].gap && q.blocks.iter().skip(1).all(|b| !b.gap));
    }

    #[test]
    fn the_target_is_looked_up_again_after_each_end() {
        let asked = Arc::new(AtomicU64::new(0));
        let counter = asked.clone();
        // `true` exits at once, like pw-cat when its sink is gone.
        let capture = Capture::with_program("true".into(), move || {
            counter.fetch_add(1, Ordering::Relaxed);
            Target::default_output()
        });
        let limit = Instant::now() + Duration::from_secs(5);
        while asked.load(Ordering::Relaxed) < 2 && Instant::now() < limit {
            thread::sleep(Duration::from_millis(20));
        }
        assert!(asked.load(Ordering::Relaxed) >= 2);
        assert!(capture.error().is_some());
    }

    #[test]
    fn stopping_does_not_wait_for_audio() {
        use std::os::unix::fs::PermissionsExt;
        let script = std::env::temp_dir().join(format!("ds5-endless-{}.sh", std::process::id()));
        std::fs::write(&script, "#!/bin/sh\nhead -c 8192 /dev/zero\nexec sleep 60\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let capture = Capture::with_program(script.to_string_lossy().into_owned(), Target::default_output);
        assert!(capture.read(Duration::from_secs(3)).is_some());
        let before = Instant::now();
        drop(capture);
        assert!(before.elapsed() < Duration::from_millis(900));
        let _ = std::fs::remove_file(script);
    }
}
