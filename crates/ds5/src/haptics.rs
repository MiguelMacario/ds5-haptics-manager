//! Sound straight into the actuators over Bluetooth: output report `0x32`.
//!
//! On the cable (and on the DS5Dongle) the pad is a sound card. Over
//! Bluetooth it takes the same waveform in packets of 32 frames, stereo,
//! 8 bits, at 3 kHz, one every 10.7 ms. The format was found by Sdore
//! (<https://apps.sdore.me/SAxense>); the DS5Dongle's firmware by awalol
//! (MIT) sends the same to the pad.

use std::io;
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use crate::hidraw::HidRaw;
use crate::output::bt_crc;

pub const RATE: u32 = 3000;
pub const FRAMES: usize = 32;
/// How long one packet lasts.
pub const PERIOD: Duration = Duration::from_nanos(1_000_000_000 * FRAMES as u64 / RATE as u64);

const REPORT_ID: u8 = 0x32;
const REPORT_SIZE: usize = 142;
/// A packet inside the report carries its own length.
const SIZED: u8 = 1 << 7;
const CONTROL: u8 = 0x11;
const WAVE: u8 = 0x12;
/// Everything but the microphone (bit 0).
const STREAMS: u8 = 0xFE;
/// How much the pad keeps ahead; the dongle's default.
const BUFFER: u8 = 64;

/// Left and right, interleaved.
pub type Wave = [i8; 2 * FRAMES];

pub fn report(sequence: u8, counter: u8, wave: &Wave) -> [u8; REPORT_SIZE] {
    let mut r = [0u8; REPORT_SIZE];
    r[0] = REPORT_ID;
    r[1] = (sequence & 0x0F) << 4;
    r[2] = CONTROL | SIZED;
    r[3] = 7;
    r[4] = STREAMS;
    r[5..10].fill(BUFFER);
    r[10] = counter;
    r[11] = WAVE | SIZED;
    r[12] = wave.len() as u8;
    for (byte, sample) in r[13..].iter_mut().zip(wave) {
        *byte = *sample as u8;
    }
    let crc = bt_crc(&r[..REPORT_SIZE - 4]);
    r[REPORT_SIZE - 4..].copy_from_slice(&crc.to_le_bytes());
    r
}

/// The pad's actuators, over Bluetooth.
pub struct Stream {
    raw: HidRaw,
    sequence: u8,
    counter: u8,
}

impl Stream {
    pub fn open(path: &Path) -> io::Result<Stream> {
        HidRaw::open(path, true, true).map(Stream::from)
    }

    /// One packet. The caller keeps the pace: see [`PERIOD`].
    pub fn send(&mut self, wave: &Wave) -> io::Result<()> {
        self.raw.write_report(&report(self.sequence, self.counter, wave))?;
        self.sequence = (self.sequence + 1) & 0x0F;
        self.counter = self.counter.wrapping_add(1);
        Ok(())
    }

    /// A 60 Hz tone of 1.2 s on the chosen sides. Blocks until it ends.
    pub fn tone(&mut self, left: bool, right: bool) -> io::Result<()> {
        let mut due = Instant::now();
        for wave in tone(left, right) {
            thread::sleep(due.saturating_duration_since(Instant::now()));
            self.send(&wave)?;
            due += PERIOD;
        }
        self.send(&[0; 2 * FRAMES])
    }
}

impl From<HidRaw> for Stream {
    fn from(raw: HidRaw) -> Stream {
        Stream { raw, sequence: 0, counter: 0 }
    }
}

fn tone(left: bool, right: bool) -> Vec<Wave> {
    const PACKETS: usize = 112;
    let total = PACKETS * FRAMES;
    // ~50 ms, so that the motor is not slapped with a step.
    let fade = RATE as f32 * 0.05;
    let sample = |i: usize| {
        let envelope = (i as f32 / fade).min((total - i) as f32 / fade).min(1.0);
        (0.35 * 127.0 * envelope * (std::f32::consts::TAU * 60.0 * i as f32 / RATE as f32).sin()) as i8
    };
    (0..PACKETS)
        .map(|p| std::array::from_fn(|k| if [left, right][k % 2] { sample(p * FRAMES + k / 2) } else { 0 }))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_packet_is_laid_out_as_the_pad_expects() {
        let mut wave = [0i8; 64];
        (wave[0], wave[1], wave[63]) = (-1, 127, -128);
        let r = report(0x1F, 200, &wave);
        assert_eq!(r[..13], [0x32, 0xF0, 0x91, 7, 0xFE, 64, 64, 64, 64, 64, 200, 0x92, 64]);
        assert_eq!((r[13], r[14], r[76]), (0xFF, 0x7F, 0x80));
        assert!(r[77..138].iter().all(|b| *b == 0));
        assert_eq!(r[138..], bt_crc(&r[..138]).to_le_bytes());
    }

    #[test]
    fn packets_are_numbered() {
        let path = std::env::temp_dir().join(format!("ds5-haptics-{}", std::process::id()));
        let mut stream = Stream::from(HidRaw::from(std::fs::File::create(&path).unwrap()));
        for _ in 0..17 {
            stream.send(&[0; 64]).unwrap();
        }
        let sent = std::fs::read(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        let numbers: Vec<_> = sent.chunks(142).map(|r| (r[1] >> 4, r[10])).collect();
        assert_eq!((numbers[0], numbers[15], numbers[16]), ((0, 0), (15, 15), (0, 16)));
    }

    #[test]
    fn the_tone_stays_on_its_side() {
        let waves = tone(true, false);
        assert!(waves.iter().any(|w| w.iter().step_by(2).any(|s| *s > 40)));
        assert!(waves.iter().all(|w| w.iter().skip(1).step_by(2).all(|s| *s == 0)));
        assert_eq!(waves[0][0], 0);
    }
}
