//! The analysis running: one thread records, one computes and acts.
//!
//! The computing thread consumes every block from the queue (polling "the
//! latest" lost half of them in the Python app) and never waits on the
//! dongle: a configuration read and write takes four blocks' worth of time
//! and lives in its own thread, in `haptics`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use super::capture::{Capture, Target};
use super::haptics::HapticGain;
use super::triggers::{self, Pad, TriggerEngine};
use super::{Analyzer, Reading, BLOCK_SECONDS};
use crate::pipewire::Role;

const READ_TIMEOUT: Duration = Duration::from_millis(50);
/// With no block for this long, the sound has stopped (a sink with nothing
/// playing is suspended and sends nothing at all).
const STALE: Duration = Duration::from_millis(300);

/// What the engine needs from the service.
pub trait Host: Pad + Send + Sync + 'static {
    /// What to record now. Asked again whenever the recording ends.
    fn target(&self) -> Target;
}

/// Everything that can change while it runs.
#[derive(Clone)]
pub struct Config {
    pub role: Role,
    pub triggers: Option<triggers::Config>,
    pub gain: Option<Arc<HapticGain>>,
}

/// For the UI.
#[derive(Debug, Clone, Default)]
pub struct Status {
    /// `None` while no audio is arriving.
    pub reading: Option<Reading>,
    pub source: Option<String>,
    /// Recording the dongle, not the computer's own output.
    pub from_dongle: bool,
    pub error: Option<String>,
    pub blocks: u64,
    pub dropped: u64,
    pub restarts: u64,
    /// Seconds of processing per block, averaged over about a second.
    pub cost: f64,
    pub triggers: triggers::Status,
}

impl Status {
    /// Fraction of the time available per block.
    pub fn load(&self) -> f64 {
        self.cost / BLOCK_SECONDS
    }
}

pub struct Engine {
    capture: Arc<Capture>,
    config: Arc<Mutex<Config>>,
    status: Arc<Mutex<Status>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

impl Engine {
    pub fn start(host: Arc<dyn Host>, config: Config) -> Engine {
        let resolver = host.clone();
        let capture = Arc::new(Capture::start(move || resolver.target()));
        let config = Arc::new(Mutex::new(config));
        let status = Arc::new(Mutex::new(Status::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let (capture, config, status, stop) = (capture.clone(), config.clone(), status.clone(), stop.clone());
            thread::Builder::new()
                .name("ds5-dsp".into())
                .spawn(move || run(&*host, &capture, &config, &status, &stop))
                .expect("spawn ds5-dsp")
        };
        Engine { capture, config, status, stop, thread: Some(thread) }
    }

    pub fn configure(&self, config: Config) {
        *lock(&self.config) = config;
    }

    pub fn status(&self) -> Status {
        let mut status = lock(&self.status).clone();
        if let Some(target) = self.capture.target() {
            let role = lock(&self.config).role;
            status.from_dongle = target.is_dongle();
            status.source = Some(format!("{} · {}", target.label, target.pair_label(role)));
        }
        status.error = self.capture.error();
        status.dropped = self.capture.dropped();
        status.restarts = self.capture.restarts();
        status
    }

    pub fn from_dongle(&self) -> bool {
        self.capture.target().is_some_and(|t| t.is_dongle())
    }

    /// Looks for the device again (a better one showed up).
    pub fn restart_capture(&self) {
        self.capture.restart();
    }
}

/// Stopping gives the triggers back. Both threads call into the host: the
/// caller must hold none of its locks.
impl Drop for Engine {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn run(host: &dyn Host, capture: &Capture, config: &Mutex<Config>, status: &Mutex<Status>, stop: &AtomicBool) {
    let mut analyzer = Analyzer::default();
    let mut triggers = TriggerEngine::default();
    // What the analyser has been learning from.
    let mut source: Option<(Arc<Target>, Role)> = None;
    let mut last_block = Instant::now();
    let mut last_turn = Instant::now();
    let mut blocks = 0u64;
    let mut cost = 0.0;
    while !stop.load(Ordering::SeqCst) {
        let block = capture.read(READ_TIMEOUT);
        let now = Instant::now();
        let elapsed = now.duration_since(std::mem::replace(&mut last_turn, now)).as_secs_f64();
        let Config { role, triggers: wanted, gain } = lock(config).clone();
        let (reading, seconds) = match block {
            Some(block) => {
                let same = source.as_ref().is_some_and(|(t, r)| *r == role && **t == *block.target);
                if !same {
                    // Another pair or device: its levels say nothing about
                    // the ones learned so far.
                    analyzer = Analyzer::default();
                    source = Some((block.target.clone(), role));
                }
                if block.gap {
                    analyzer.discontinuity();
                }
                let reading = analyzer.feed(&block.mono(role));
                last_block = now;
                blocks += 1;
                cost += 0.01 * (now.elapsed().as_secs_f64() - cost);
                (Some(reading), BLOCK_SECONDS)
            }
            None if now.duration_since(last_block) > STALE => (None, elapsed),
            None => continue,
        };
        // Published before acting: a failed write must not hide it.
        {
            let mut s = lock(status);
            s.reading = reading.clone();
            s.blocks = blocks;
            s.cost = cost;
        }
        let acting = reading.unwrap_or_default();
        match &wanted {
            Some(t) => triggers.feed(&acting, t, host, now),
            None => triggers.release(host),
        }
        lock(status).triggers = triggers.status;
        if let Some(gain) = &gain {
            gain.feed(&acting, seconds);
        }
    }
    triggers.release(host);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::triggers::Outcome;
    use ds5::{Side, TriggerEffect};

    struct Quiet;
    impl Pad for Quiet {
        fn write(&self, _: Side, _: Option<TriggerEffect>) -> Outcome {
            Outcome::Written
        }
        fn yielding(&self, _: Side) -> bool {
            false
        }
        fn generation(&self) -> u64 {
            0
        }
    }

    #[test]
    fn load_is_the_cost_over_the_block() {
        let status = Status { cost: BLOCK_SECONDS / 4.0, ..Default::default() };
        assert!((status.load() - 0.25).abs() < 1e-9);
    }

    #[test]
    fn releasing_an_idle_engine_writes_nothing() {
        let mut t = TriggerEngine::default();
        t.release(&Quiet);
        assert_eq!(t.status.writes, 0);
    }
}
