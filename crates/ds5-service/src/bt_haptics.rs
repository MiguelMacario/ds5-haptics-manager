//! Vibration by sound on the computer's own Bluetooth: what the DS5Dongle's
//! firmware (by loteran and awalol) does with the sound it gets, done here.
//! See [`ds5::haptics`].

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use ds5::haptics::{Stream, Wave, FRAMES, PERIOD, RATE as PAD_RATE};

use crate::dsp::capture::{Capture, Target};
use crate::dsp::{BLOCK, RATE};
use crate::pipewire::{Role, BLUETOOTH_NODE};

const READ_TIMEOUT: Duration = Duration::from_millis(50);
/// Silent packets sent before going quiet: about half a second.
const QUIET: u32 = 48;
/// A little under [`PERIOD`]: this only spreads out blocks that arrive
/// together. The rate is the sound's own.
const PACE: Duration = Duration::from_millis(10);
/// Samples of sound for each one of the pad.
const RATIO: usize = (RATE / PAD_RATE) as usize;
const _: () = assert!(BLOCK == RATIO * FRAMES, "a block of sound is a packet");

// As in the firmware, with its default cutoff.
const CUTOFF: f32 = 80.0;
const ATTACK: f32 = 0.40;
const RELEASE: f32 = 0.025;

#[derive(Default, Clone, Copy)]
struct Side {
    low: f32,
    envelope: f32,
}

impl Side {
    /// The bass, with its hits standing out, softly held under 1.
    fn feed(&mut self, x: f32, smooth: f32, gain: f32) -> f32 {
        self.low += smooth * (x - self.low);
        let size = self.low.abs();
        let follow = if size > self.envelope { ATTACK } else { RELEASE };
        self.envelope += follow * (size - self.envelope);
        let y = self.low * (1.0 + 3.0 * self.envelope) * gain;
        y / (1.0 + y.abs())
    }
}

/// Sound into what the actuators play.
#[derive(Default)]
struct Shaper {
    sides: [Side; 2],
}

impl Shaper {
    /// One block of `channels` interleaved, of which `pair` is left and right.
    fn feed(&mut self, samples: &[f32], channels: usize, pair: (usize, usize), strength: u8) -> Wave {
        let smooth = 1.0 - (-std::f32::consts::TAU * CUTOFF / RATE as f32).exp();
        let gain = strength as f32 / 100.0;
        let mut wave = [0i8; 2 * FRAMES];
        for (out, frames) in wave.chunks_exact_mut(2).zip(samples.chunks_exact(RATIO * channels)) {
            let mut sum = [0.0f32; 2];
            for frame in frames.chunks_exact(channels) {
                sum[0] += self.sides[0].feed(frame[pair.0], smooth, gain);
                sum[1] += self.sides[1].feed(frame[pair.1], smooth, gain);
            }
            for (o, s) in out.iter_mut().zip(sum) {
                *o = (s / RATIO as f32 * 127.0) as i8;
            }
        }
        wave
    }
}

struct Shared {
    stream: Mutex<Stream>,
    strength: AtomicU8,
    stop: AtomicBool,
    /// The pad did not take a packet: it is gone.
    failed: AtomicBool,
}

impl Shared {
    fn stream(&self) -> MutexGuard<'_, Stream> {
        self.stream.lock().unwrap_or_else(|p| p.into_inner())
    }
}

/// The sound going to a pad, until dropped.
pub struct BtHaptics {
    path: PathBuf,
    app: Option<String>,
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl BtHaptics {
    /// The computer's output, or only what `app` plays: that one has to be
    /// linked to [`BLUETOOTH_NODE`], by [`crate::pipewire::PipeWire::feed`].
    ///
    /// `sounding` is called, with no lock of this held, whenever sound starts
    /// after a silence.
    pub fn start(path: &Path, app: Option<String>, strength: u8, sounding: impl Fn() + Send + 'static) -> io::Result<BtHaptics> {
        let shared = Arc::new(Shared {
            stream: Mutex::new(Stream::open(path)?),
            strength: AtomicU8::new(strength),
            stop: AtomicBool::new(false),
            failed: AtomicBool::new(false),
        });
        let apart = app.is_some();
        let thread = {
            let shared = shared.clone();
            thread::Builder::new().name("ds5-bt-haptics".into()).spawn(move || {
                let capture = Capture::start(move || if apart { Target::apart(BLUETOOTH_NODE) } else { Target::output(BLUETOOTH_NODE) });
                run(&shared, &capture, sounding);
            })?
        };
        Ok(BtHaptics { path: path.into(), app, shared, thread: Some(thread) })
    }

    /// Whether it is still sending this to that pad.
    pub fn serves(&self, path: &Path, app: Option<&str>) -> bool {
        self.path == path && self.app.as_deref() == app && !self.shared.failed.load(Ordering::Relaxed)
    }

    pub fn set_strength(&self, strength: u8) {
        self.shared.strength.store(strength, Ordering::Relaxed);
    }

    /// See [`Stream::tone`]. The sound waits.
    pub fn tone(&self, left: bool, right: bool) -> io::Result<()> {
        self.shared.stream().tone(left, right)
    }
}

/// Its thread may be calling `sounding`: the caller must hold no lock that
/// it takes.
impl Drop for BtHaptics {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn run(shared: &Shared, capture: &Capture, sounding: impl Fn()) {
    let mut shaper = Shaper::default();
    let mut quiet = QUIET;
    let mut due = Instant::now();
    while !shared.stop.load(Ordering::SeqCst) {
        let wave = match capture.read(READ_TIMEOUT) {
            Some(block) => {
                if block.gap {
                    shaper = Shaper::default();
                }
                shaper.feed(&block.samples, block.target.positions.len(), block.target.pair(Role::Speaker), shared.strength.load(Ordering::Relaxed))
            }
            // An output with nothing playing sends nothing at all.
            None => {
                shaper = Shaper::default();
                [0; 2 * FRAMES]
            }
        };
        if wave.iter().any(|s| *s != 0) {
            if quiet >= QUIET {
                sounding();
            }
            quiet = 0;
        } else if quiet >= QUIET {
            continue; // the radio and the battery rest
        } else {
            quiet += 1;
        }
        let now = Instant::now();
        if now > due + 2 * PERIOD {
            due = now;
        }
        thread::sleep(due.saturating_duration_since(now));
        due += PACE;
        if shared.stream().send(&wave).is_err() {
            shared.failed.store(true, Ordering::Relaxed);
            return;
        }
    }
    let _ = shared.stream().send(&[0; 2 * FRAMES]);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A second of a tone on the left only.
    fn play(freq: f32, amplitude: f32, strength: u8) -> Vec<Wave> {
        let sound: Vec<f32> = (0..RATE).flat_map(|i| [amplitude * (std::f32::consts::TAU * freq * i as f32 / RATE as f32).sin(), 0.0]).collect();
        let mut shaper = Shaper::default();
        sound.chunks_exact(2 * BLOCK).map(|b| shaper.feed(b, 2, (0, 1), strength)).collect()
    }

    fn peak(waves: &[Wave], side: usize) -> i32 {
        waves.iter().flat_map(|w| w.iter().skip(side).step_by(2)).map(|s| (*s as i32).abs()).max().unwrap()
    }

    #[test]
    fn bass_vibrates_and_treble_does_not() {
        let bass = play(50.0, 0.5, 100);
        assert!(peak(&bass, 0) > 40, "{}", peak(&bass, 0));
        assert_eq!(peak(&bass, 1), 0);
        assert!(peak(&play(4000.0, 0.5, 100), 0) <= 2);
    }

    #[test]
    fn strength_scales_and_never_wraps() {
        let at = |s| peak(&play(50.0, 1.0, s), 0);
        assert_eq!(at(0), 0);
        assert!(at(50) < at(100) && at(100) < at(200) && at(200) <= 127);
    }

    #[test]
    fn silence_is_silence() {
        assert!(play(50.0, 0.0, 200).iter().all(|w| w.iter().all(|s| *s == 0)));
    }
}
