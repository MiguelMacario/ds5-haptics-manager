//! Adjusts the dongle's auto-haptics gain to how loud the game is.
//!
//! The firmware already makes the vibration waveform, with its own
//! millisecond envelope. What it lacks is the long memory: that *this game*
//! is quiet and the last one was loud. So this learns the loudness over
//! [`LEARN_SECONDS`], decides **once**, and holds still until the game
//! changes. Deciding on every block made constant sounds fade away.
//!
//! The gain belongs to the user. Changing it is a *loan*: written down
//! before the first write, kept in the dongle's RAM only, and paid back --
//! and checked -- on stop, or on the next start if the app was killed. The
//! Python app once took its own leftovers for the user's choice on every
//! start, and the gain ratcheted 198 → 124 → 20.
//!
//! Only the signal derived from AUX0/1 goes through this gain in the
//! firmware (`haptics_proc`); on the AUX2/3 pair it would change nothing.
//!
//! Ported from `core/dsp/haptics.py`.

use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use ds5::dongle::Config;

use super::envelope::SILENCE;
use super::{Reading, BLOCK_SECONDS};

pub const GAIN: &str = "auto_haptics_gain";
pub const CUTOFF: &str = "auto_haptics_lowpass_hz";
const GAIN_RANGE: (f64, f64) = (20.0, 200.0);
const CUTOFF_RANGE: (f64, f64) = (150.0, 400.0);
/// Share of the energy between 250 Hz and 2 kHz (voices) from which the
/// cutoff starts to narrow, and at which it is narrowest.
const MID: (f64, f64) = (0.25, 0.55);
/// Smaller changes are not felt and are not worth a 39 ms round trip.
const GAIN_DEADBAND: f64 = 15.0;
const CUTOFF_DEADBAND: f64 = 25.0;
pub const LEARN_SECONDS: f64 = 45.0;
const LEARN_BLOCKS: usize = (LEARN_SECONDS / BLOCK_SECONDS) as usize;
/// "How loud it gets when something is happening": the maximum would be one
/// explosion, the mean would be pulled down by a quiet menu.
const LOUDNESS_PERCENTILE: f64 = 0.75;
/// Never below this fraction of the user's gain: an anchor learned in near
/// silence must not turn the vibration off.
const GAIN_FLOOR: f64 = 0.5;
/// This much silence means another game, or a loading screen.
const IDLE_SECONDS: f64 = 20.0;
const MIN_INTERVAL: Duration = Duration::from_millis(500);

/// Read-modify-write of the dongle's RAM. `change` returns the new
/// configuration, or `None` to leave it; nobody else may write in between.
pub trait DongleIo: Send + Sync {
    fn update(&self, change: &mut dyn FnMut(&Config) -> Option<Config>) -> Result<(), String>;
}

/// The two values this module borrows, as a pair.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Values {
    pub gain: f64,
    pub cutoff: f64,
}

impl Values {
    fn of(config: &Config) -> Option<Values> {
        Some(Values { gain: *config.get(GAIN)?, cutoff: *config.get(CUTOFF)? })
    }

    fn put(self, config: &Config) -> Config {
        let mut config = config.clone();
        config.insert(GAIN.into(), self.gain);
        config.insert(CUTOFF.into(), self.cutoff);
        config
    }
}

/// The firmware stores whole numbers.
fn same(a: f64, b: f64) -> bool {
    (a - b).abs() < 0.5
}

/// What the user had, and what this module wrote over it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Loan {
    pub user: Values,
    pub ours: Values,
}

impl Loan {
    /// `config` as the user knows it: where our value is, theirs goes back.
    pub fn undo(&self, config: &Config) -> Config {
        let Some(now) = Values::of(config) else { return config.clone() };
        // Each on its own: whatever is not ours any more was chosen by the
        // user after us, and stays.
        Values {
            gain: if same(now.gain, self.ours.gain) { self.user.gain } else { now.gain },
            cutoff: if same(now.cutoff, self.ours.cutoff) { self.user.cutoff } else { now.cutoff },
        }
        .put(config)
    }
}

/// The loudness of one game and the gain the user picked by feel in it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Anchor {
    pub loudness: f64,
    pub gain: f64,
}

/// What must survive the app.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Memory {
    pub anchor: Option<Anchor>,
    pub loan: Option<Loan>,
}

/// Pays a loan back and checks that it arrived, trying twice.
pub fn pay_back(io: &dyn DongleIo, loan: &Loan) -> Result<(), String> {
    for _ in 0..2 {
        io.update(&mut |now| Some(loan.undo(now)).filter(|new| new != now))?;
        let mut done = false;
        io.update(&mut |now| {
            done = loan.undo(now) == *now;
            None
        })?;
        if done {
            return Ok(());
        }
    }
    Err(format!("o dongle não aceitou de volta o ganho {} — confira na página Dongle", loan.user.gain))
}

fn percentile(values: &mut [f64], fraction: f64) -> Option<f64> {
    values.sort_by(f64::total_cmp);
    values.get((fraction * values.len().saturating_sub(1) as f64) as usize).copied()
}

/// The part of the firmware's formula that depends on the signal:
/// `lp * (1 + 3*env) * gain`.
fn drive(loudness: f64) -> f64 {
    loudness * (1.0 + 3.0 * loudness)
}

/// The gain that feels, at this loudness, like the user's did at the anchor.
fn target_gain(loudness: f64, anchor: Anchor, user: f64) -> f64 {
    let floor = (user * GAIN_FLOOR).round().max(GAIN_RANGE.0);
    (anchor.gain * drive(anchor.loudness) / drive(loudness)).clamp(GAIN_RANGE.0, GAIN_RANGE.1).round().max(floor.min(GAIN_RANGE.1))
}

/// Narrower the more voice there is, and **never above the user's own**: a
/// dongle set to 80 Hz must not be opened to 400 Hz.
fn target_cutoff(mid: f64, user: f64) -> f64 {
    let share = ((mid - MID.0) / (MID.1 - MID.0)).clamp(0.0, 1.0);
    (CUTOFF_RANGE.1 - share * (CUTOFF_RANGE.1 - CUTOFF_RANGE.0)).round().min(user)
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Decision {
    loudness: f64,
    mid: f64,
}

#[derive(Default)]
struct State {
    memory: Memory,
    /// What `save` last got.
    saved: Memory,
    /// The user's values; known after the first successful read.
    user: Option<Values>,
    loudness: Vec<f64>,
    mids: Vec<f64>,
    silent: f64,
    /// Made once per game.
    decision: Option<Decision>,
    /// The worker has something to do.
    pending: bool,
    stop: bool,
    error: Option<String>,
}

impl State {
    fn forget_game(&mut self) {
        self.loudness.clear();
        self.mids.clear();
        self.decision = None;
        self.silent = 0.0;
    }
}

/// For the UI.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Status {
    /// 0..1 of the learning window.
    pub learning: f64,
    pub decided: bool,
    pub user: Option<Values>,
    /// What is on the dongle instead of the user's values, if anything.
    pub applied: Option<Values>,
    pub error: Option<String>,
}

struct Shared {
    io: Arc<dyn DongleIo>,
    /// Called with no lock held.
    save: Box<dyn Fn(Memory) + Send + Sync>,
    state: Mutex<State>,
    wake: Condvar,
}

pub struct HapticGain {
    shared: Arc<Shared>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

impl HapticGain {
    pub fn start(io: Arc<dyn DongleIo>, memory: Memory, save: impl Fn(Memory) + Send + Sync + 'static) -> HapticGain {
        let shared = Arc::new(Shared {
            io,
            save: Box::new(save),
            state: Mutex::new(State { memory, saved: memory, pending: true, ..Default::default() }),
            wake: Condvar::new(),
        });
        let worker = shared.clone();
        let thread = thread::Builder::new().name("ds5-haptic-gain".into()).spawn(move || worker.run()).expect("spawn ds5-haptic-gain");
        HapticGain { shared, thread: Mutex::new(Some(thread)) }
    }

    /// Called by the DSP thread for every block; only takes notes.
    /// `seconds` is how much time the reading stands for.
    pub fn feed(&self, reading: &Reading, seconds: f64) {
        let mut s = lock(&self.shared.state);
        // Before calibration the ceiling still chases the signal.
        if !reading.calibrated || reading.ceiling <= SILENCE || reading.absolute <= 0.0 {
            s.silent += seconds;
            if s.silent >= IDLE_SECONDS && (s.decision.is_some() || !s.loudness.is_empty()) {
                // What is written stays: the next decision corrects it.
                s.forget_game();
            }
            return;
        }
        s.silent = 0.0;
        if s.decision.is_some() {
            return;
        }
        s.loudness.push(reading.ceiling);
        let total = reading.low + reading.mid + reading.high;
        if total > 0.0 {
            s.mids.push(reading.mid / total);
        }
        if s.loudness.len() < LEARN_BLOCKS {
            return;
        }
        let loudness = percentile(&mut s.loudness, LOUDNESS_PERCENTILE).unwrap_or(0.0);
        let mid = percentile(&mut s.mids, 0.5).unwrap_or(0.0);
        s.loudness.clear();
        s.mids.clear();
        s.decision = Some(Decision { loudness, mid });
        s.pending = true;
        drop(s);
        self.shared.wake.notify_one();
    }

    /// The dongle may have changed (it reconnected, or the user saved
    /// another value): compare again.
    pub fn refresh(&self) {
        lock(&self.shared.state).pending = true;
        self.shared.wake.notify_one();
    }

    pub fn status(&self) -> Status {
        let s = lock(&self.shared.state);
        Status {
            learning: s.loudness.len() as f64 / LEARN_BLOCKS as f64,
            decided: s.decision.is_some(),
            user: s.user,
            applied: s.memory.loan.map(|l| l.ours),
            error: s.error.clone(),
        }
    }

    /// What is borrowed right now.
    pub fn loan(&self) -> Option<Loan> {
        lock(&self.shared.state).memory.loan
    }

    /// Gives the user's values back. Takes a dongle round trip.
    pub fn stop(&self) -> Result<(), String> {
        lock(&self.shared.state).stop = true;
        self.shared.wake.notify_one();
        if let Some(t) = lock(&self.thread).take() {
            let _ = t.join();
        }
        self.shared.give_back()
    }
}

impl Drop for HapticGain {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

impl Shared {
    fn run(&self) {
        // A loan left by an app that was killed is paid now, not 45 s later.
        if let Err(e) = self.give_back() {
            lock(&self.state).error = Some(e);
        }
        let mut last_write: Option<Instant> = None;
        loop {
            {
                let mut s = lock(&self.state);
                while !s.stop && !s.pending {
                    s = self.wake.wait(s).unwrap_or_else(|p| p.into_inner());
                }
                if let Some(rest) = last_write.and_then(|t| MIN_INTERVAL.checked_sub(t.elapsed())).filter(|_| !s.stop) {
                    s = self.wake.wait_timeout(s, rest).unwrap_or_else(|p| p.into_inner()).0;
                    if !s.stop && last_write.is_some_and(|t| t.elapsed() < MIN_INTERVAL) {
                        continue;
                    }
                }
                if s.stop {
                    return;
                }
                s.pending = false;
            }
            let result = self.step();
            last_write = Some(Instant::now());
            lock(&self.state).error = result.err();
        }
    }

    fn remember(&self, change: impl FnOnce(&mut Memory)) {
        let (before, after) = {
            let mut s = lock(&self.state);
            change(&mut s.memory);
            let after = s.memory;
            (std::mem::replace(&mut s.saved, after), after)
        };
        if before != after {
            (self.save)(after);
        }
    }

    fn give_back(&self) -> Result<(), String> {
        let Some(loan) = lock(&self.state).memory.loan else { return Ok(()) };
        pay_back(&*self.io, &loan)?;
        self.remember(|m| m.loan = None);
        Ok(())
    }

    /// Reads the dongle, notices what the user changed, and writes the
    /// decision if there is one worth writing.
    fn step(&self) -> Result<(), String> {
        let mut now = None;
        self.io.update(&mut |config| {
            now = Values::of(config);
            None
        })?;
        let now = now.ok_or("este firmware não tem o ganho de auto haptics")?;
        let (wanted, user) = {
            let mut s = lock(&self.state);
            let loan = s.memory.loan;
            let user = match loan {
                None => now,
                // Field by field, like `undo`.
                Some(l) => Values {
                    gain: if same(now.gain, l.ours.gain) { l.user.gain } else { now.gain },
                    cutoff: if same(now.cutoff, l.ours.cutoff) { l.user.cutoff } else { now.cutoff },
                },
            };
            let regained = s.user.is_some_and(|u| !same(u.gain, user.gain));
            s.user = Some(user);
            if regained {
                // A new choice by feel: it becomes the reference for the
                // loudness it was made at, and stays where the user put it.
                s.memory.anchor = s.decision.map(|d| Anchor { loudness: d.loudness, gain: user.gain });
                s.forget_game();
                (None, user)
            } else if let Some(d) = s.decision {
                // The first game ever is the reference: nothing to correct.
                let anchor = *s.memory.anchor.get_or_insert(Anchor { loudness: d.loudness, gain: user.gain });
                let wanted = Values { gain: target_gain(d.loudness, anchor, user.gain), cutoff: target_cutoff(d.mid, user.cutoff) };
                (Some(wanted), user)
            } else {
                (None, user)
            }
        };
        self.remember(|_| {}); // a new anchor
        let Some(wanted) = wanted else {
            // Nothing of ours is left on the dongle: the loan is over.
            self.remember(|m| m.loan = m.loan.filter(|l| same(now.gain, l.ours.gain) || same(now.cutoff, l.ours.cutoff)));
            return Ok(());
        };
        let ours = Values {
            gain: if (wanted.gain - now.gain).abs() >= GAIN_DEADBAND { wanted.gain } else { now.gain },
            cutoff: if (wanted.cutoff - now.cutoff).abs() >= CUTOFF_DEADBAND { wanted.cutoff } else { now.cutoff },
        };
        if ours == now {
            return Ok(());
        }
        // Written down first: killed right after the write, the next start
        // still knows what to give back.
        self.remember(|m| m.loan = Some(Loan { user, ours }));
        self.io.update(&mut |config| {
            // Changed by someone since the read above: leave it, look again.
            (Values::of(config) == Some(now)).then(|| ours.put(config))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake {
        config: Mutex<Config>,
        writes: Mutex<u32>,
        /// Accepts writes and keeps nothing.
        deaf: Mutex<bool>,
    }

    impl Fake {
        fn new(gain: f64, cutoff: f64) -> Arc<Fake> {
            let mut config = ds5::dongle::Layout::V3.defaults();
            config.insert(GAIN.into(), gain);
            config.insert(CUTOFF.into(), cutoff);
            Arc::new(Fake { config: Mutex::new(config), writes: Mutex::new(0), deaf: Mutex::new(false) })
        }
        fn values(&self) -> (f64, f64) {
            let v = Values::of(&lock(&self.config)).unwrap();
            (v.gain, v.cutoff)
        }
        fn set(&self, key: &str, value: f64) {
            lock(&self.config).insert(key.into(), value);
        }
    }

    impl DongleIo for Fake {
        fn update(&self, change: &mut dyn FnMut(&Config) -> Option<Config>) -> Result<(), String> {
            let mut config = lock(&self.config);
            if let Some(new) = change(&config) {
                *lock(&self.writes) += 1;
                if !*lock(&self.deaf) {
                    *config = new;
                }
            }
            Ok(())
        }
    }

    type Saved = Arc<Mutex<Memory>>;

    fn start(io: &Arc<Fake>, memory: Memory) -> (HapticGain, Saved) {
        let saved = Arc::new(Mutex::new(memory));
        let sink = saved.clone();
        (HapticGain::start(io.clone(), memory, move |m| *lock(&sink) = m), saved)
    }

    fn until(what: &str, check: impl Fn() -> bool) {
        let limit = Instant::now() + Duration::from_secs(5);
        while !check() {
            assert!(Instant::now() < limit, "{what}");
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn sound(ceiling: f64, mid: f64) -> Reading {
        Reading { calibrated: true, ceiling, absolute: 0.5, low: 1.0 - mid, mid, ..Default::default() }
    }

    fn play(gain: &HapticGain, reading: &Reading) {
        for _ in 0..LEARN_BLOCKS {
            gain.feed(reading, BLOCK_SECONDS);
        }
    }

    const ANCHOR: Memory = Memory { anchor: Some(Anchor { loudness: 0.1, gain: 100.0 }), loan: None };

    fn ready(gain: &HapticGain) {
        until("first read", || gain.status().user.is_some());
    }

    #[test]
    fn the_first_game_is_the_reference_and_changes_nothing() {
        let io = Fake::new(130.0, 80.0);
        let (gain, saved) = start(&io, Memory::default());
        ready(&gain);
        play(&gain, &sound(0.1, 0.1));
        until("anchor", || lock(&saved).anchor.is_some());
        gain.stop().unwrap();
        assert_eq!(lock(&saved).anchor.unwrap().gain, 130.0);
        assert_eq!((io.values(), *lock(&io.writes)), ((130.0, 80.0), 0));
    }

    #[test]
    fn a_quieter_game_gets_more_and_stopping_gives_everything_back() {
        let io = Fake::new(100.0, 300.0);
        let before = lock(&io.config).clone();
        let (gain, saved) = start(&io, ANCHOR);
        ready(&gain);
        play(&gain, &sound(0.06, 0.6));
        until("written", || io.values().0 > 100.0);
        assert_eq!(io.values().1, 150.0);
        assert!(lock(&saved).loan.is_some());
        gain.stop().unwrap();
        assert_eq!(*lock(&io.config), before);
        assert_eq!(lock(&saved).loan, None);
    }

    #[test]
    fn the_cutoff_never_goes_above_the_users() {
        assert_eq!(target_cutoff(0.0, 80.0), 80.0);
        assert_eq!(target_cutoff(0.9, 80.0), 80.0);
        assert_eq!(target_cutoff(0.0, 400.0), 400.0);
        assert_eq!(target_cutoff(0.9, 400.0), 150.0);
    }

    #[test]
    fn the_gain_never_sinks_below_half_the_users() {
        let silence = Anchor { loudness: 0.0068, gain: 130.0 };
        assert_eq!(target_gain(0.4, silence, 130.0), 65.0);
        assert!(target_gain(0.0005, silence, 130.0) <= 200.0);
    }

    #[test]
    fn it_decides_once_per_game() {
        let io = Fake::new(100.0, 80.0);
        let (gain, _) = start(&io, ANCHOR);
        ready(&gain);
        play(&gain, &sound(0.06, 0.1));
        until("written", || io.values().0 != 100.0);
        let decided = io.values();
        play(&gain, &sound(0.4, 0.1));
        assert!(gain.status().decided);
        assert_eq!(io.values(), decided);
        // A long silence is another game.
        gain.feed(&Reading::default(), IDLE_SECONDS);
        assert!(!gain.status().decided);
    }

    #[test]
    fn the_leftover_of_a_killed_app_is_not_the_users_choice() {
        let loan = Loan { user: Values { gain: 198.0, cutoff: 300.0 }, ours: Values { gain: 124.0, cutoff: 150.0 } };
        let io = Fake::new(124.0, 150.0);
        let (gain, saved) = start(&io, Memory { loan: Some(loan), ..ANCHOR });
        ready(&gain);
        assert_eq!(io.values(), (198.0, 300.0));
        assert_eq!(gain.status().user.unwrap().gain, 198.0);
        assert_eq!(lock(&saved).loan, None);
    }

    #[test]
    fn a_gain_the_user_changed_meanwhile_is_kept() {
        let io = Fake::new(100.0, 300.0);
        let (gain, _) = start(&io, ANCHOR);
        ready(&gain);
        play(&gain, &sound(0.06, 0.6));
        until("written", || io.values().0 != 100.0);
        io.set(GAIN, 42.0);
        gain.stop().unwrap();
        assert_eq!(io.values(), (42.0, 300.0));
    }

    #[test]
    fn a_new_choice_by_feel_becomes_the_reference() {
        let io = Fake::new(100.0, 80.0);
        let (gain, saved) = start(&io, ANCHOR);
        ready(&gain);
        play(&gain, &sound(0.06, 0.1));
        until("written", || io.values().0 != 100.0);
        io.set(GAIN, 55.0);
        gain.refresh();
        until("new anchor", || lock(&saved).anchor.is_some_and(|a| a.gain == 55.0));
        assert_eq!(io.values().0, 55.0);
        gain.stop().unwrap();
        assert_eq!(io.values().0, 55.0);
    }

    #[test]
    fn a_replugged_dongle_gets_the_decision_again() {
        let io = Fake::new(100.0, 80.0);
        let (gain, _) = start(&io, ANCHOR);
        ready(&gain);
        play(&gain, &sound(0.06, 0.1));
        until("written", || io.values().0 != 100.0);
        let decided = io.values();
        // RAM lost, flash value back.
        io.set(GAIN, 100.0);
        gain.refresh();
        until("again", || io.values() == decided);
    }

    #[test]
    fn a_return_that_did_not_arrive_is_reported_and_kept() {
        let io = Fake::new(100.0, 80.0);
        let (gain, saved) = start(&io, ANCHOR);
        ready(&gain);
        play(&gain, &sound(0.06, 0.1));
        until("written", || io.values().0 != 100.0);
        *lock(&io.deaf) = true;
        assert!(gain.stop().unwrap_err().contains("100"));
        assert!(lock(&saved).loan.is_some(), "the next start tries again");
    }

    #[test]
    fn the_flash_copy_never_carries_our_values() {
        let loan = Loan { user: Values { gain: 100.0, cutoff: 80.0 }, ours: Values { gain: 180.0, cutoff: 80.0 } };
        let mut config = ds5::dongle::Layout::V3.defaults();
        config.insert(GAIN.into(), 180.0);
        assert_eq!(loan.undo(&config)[GAIN], 100.0);
        config.insert(GAIN.into(), 60.0);
        assert_eq!(loan.undo(&config)[GAIN], 60.0);
    }
}
