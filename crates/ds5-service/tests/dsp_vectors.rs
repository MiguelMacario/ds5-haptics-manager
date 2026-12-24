//! The audio analysis against the Python app's, on the same signals.
//! The expected values come from `tools/dsp_vectors.py`.

use std::f64::consts::PI;

use ds5_service::dsp::{Analyzer, Reading, BLOCK, RATE};
use serde_json::Value;

fn shots(t: f64, noise: f64, first: f64, step: f64, count: i64) -> f64 {
    let mut dt = t - first;
    let n = ((dt / step) as i64).clamp(0, count - 1);
    dt -= n as f64 * step;
    0.01 * noise + if dt >= 0.0 { 0.6 * noise * (-dt / 0.03).exp() } else { 0.0 }
}

fn scene(name: &str, t: f64, noise: f64) -> f64 {
    match name {
        "tone" => 0.3 * (2.0 * PI * 60.0 * t).sin(),
        "noise" => 0.2 * noise,
        "shots" => shots(t, noise, 2.0, 0.5, 6),
        "quiet_shots" => shots(t, noise, 2.0, 0.5, 6) / 40.0,
        "burst" => shots(t, noise, 2.0, 0.15, 10),
        "explosion" => {
            let dt = t - 3.0;
            0.01 * noise + if dt >= 0.0 { 0.8 * (0.7 * (2.0 * PI * 45.0 * dt).sin() + 0.3 * noise) * (-dt / 0.5).exp() } else { 0.0 }
        }
        "after_silence" if t >= 1.0 => shots(t, noise, 3.0, 0.5, 4),
        "after_silence" => 0.0,
        other => panic!("unknown scene {other}"),
    }
}

/// `(events as (block, strength), every reading)`
fn play(name: &str, seconds: u64) -> (Vec<(u64, f64)>, Vec<Reading>) {
    let mut analyzer = Analyzer::default();
    let (mut seed, mut events, mut readings) = (1u64, Vec::new(), Vec::new());
    for b in 0..seconds * RATE as u64 / BLOCK as u64 {
        let block: Vec<f32> = (0..BLOCK as u64)
            .map(|i| {
                seed = (seed * 1_103_515_245 + 12_345) & 0x7FFF_FFFF;
                scene(name, (b * BLOCK as u64 + i) as f64 / RATE as f64, seed as f64 / (1u64 << 30) as f64 - 1.0) as f32
            })
            .collect();
        let reading = analyzer.feed(&block);
        if reading.events > events.len() as u64 {
            events.push((b, reading.transient));
        }
        readings.push(reading);
    }
    (events, readings)
}

#[test]
fn the_analysis_matches_the_python_app() {
    let expected: Value = serde_json::from_str(include_str!("data/dsp_vectors.json")).unwrap();
    let close = |a: f64, b: f64| (a - b).abs() <= 1e-6 * b.abs().max(1.0);
    for (name, want) in expected.as_object().unwrap() {
        let (events, readings) = play(name, want["seconds"].as_u64().unwrap());
        let want_events: Vec<(u64, f64)> = want["events"].as_array().unwrap().iter().map(|e| (e[0].as_u64().unwrap(), e[1].as_f64().unwrap())).collect();
        assert_eq!(events.iter().map(|e| e.0).collect::<Vec<_>>(), want_events.iter().map(|e| e.0).collect::<Vec<_>>(), "{name}: blocks with events");
        for (got, want) in events.iter().zip(&want_events) {
            assert!(close(got.1, want.1), "{name}: strength {} != {}", got.1, want.1);
        }
        for row in want["samples"].as_array().unwrap() {
            let row: Vec<f64> = row.as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect();
            let r = &readings[row[0] as usize];
            let got = [r.level, r.absolute, r.rms, r.rms_wide, r.floor, r.ceiling, r.confidence, r.baseline, r.duration, r.tilt, r.low, r.mid, r.high];
            for (i, (g, w)) in got.iter().zip(&row[1..]).enumerate() {
                assert!(close(*g, *w), "{name}, block {}, column {i}: {g} != {w}", row[0]);
            }
        }
    }
}

#[test]
fn the_scenes_count_what_is_heard() {
    for (name, seconds, events) in [("tone", 6, 0), ("noise", 6, 0), ("shots", 6, 6), ("quiet_shots", 6, 6), ("burst", 5, 10), ("explosion", 7, 1), ("after_silence", 6, 4)] {
        assert_eq!(play(name, seconds).0.len(), events, "{name}");
    }
}

// ---- properties, from the Python app's tests/unit/test_dsp.py ----

fn tone(hz: f64, amplitude: f64, from: u64, blocks: u64) -> impl Iterator<Item = Vec<f32>> {
    (from..from + blocks).map(move |b| (0..BLOCK as u64).map(|i| (amplitude * (2.0 * PI * hz * (b * BLOCK as u64 + i) as f64 / RATE as f64).sin()) as f32).collect())
}

fn after(blocks: impl Iterator<Item = Vec<f32>>) -> Reading {
    let mut analyzer = Analyzer::default();
    blocks.map(|b| analyzer.feed(&b)).last().unwrap()
}

#[test]
fn a_constant_sound_stops_standing_out_but_keeps_its_level() {
    let r = after(tone(60.0, 0.3, 0, 3000));
    assert!(r.level < 0.05, "{}", r.level);
    assert!(r.absolute > 0.9, "{}", r.absolute);
}

#[test]
fn readings_do_not_depend_on_the_volume() {
    let (loud, quiet) = (play("shots", 6), play("quiet_shots", 6));
    assert_eq!(loud.0.iter().map(|e| e.0).collect::<Vec<_>>(), quiet.0.iter().map(|e| e.0).collect::<Vec<_>>());
    let (a, b) = (loud.1.last().unwrap(), quiet.1.last().unwrap());
    assert!((a.absolute - b.absolute).abs() < 0.05);
}

#[test]
fn silence_reads_as_nothing() {
    let r = after((0..500).map(|_| vec![0.0; BLOCK]));
    assert_eq!((r.level, r.absolute, r.events, r.tilt, r.calibrated), (0.0, 0.0, 0, 0.0, false));
}

#[test]
fn the_tilt_goes_from_bass_to_treble() {
    let tilts: Vec<f64> = [50.0, 200.0, 700.0, 3000.0, 12000.0].iter().map(|&hz| after(tone(hz, 0.3, 0, 200)).tilt).collect();
    assert!(tilts.windows(2).all(|w| w[0] < w[1]), "{tilts:?}");
    assert!(tilts[0] < -0.25 && tilts[4] > 0.25, "{tilts:?}");
}

#[test]
fn a_long_sound_is_one_event_and_lasts_longer_than_a_shot() {
    let duration = |name, seconds| play(name, seconds).1.last().unwrap().duration;
    let (explosion, shot) = (duration("explosion", 7), duration("shots", 6));
    assert!(explosion > 2.0 * shot, "{explosion} {shot}");
}

#[test]
fn a_jump_in_the_capture_is_not_an_event() {
    let jump = |warned: bool| {
        let mut analyzer = Analyzer::default();
        for b in tone(200.0, 0.05, 0, 300) {
            analyzer.feed(&b);
        }
        if warned {
            analyzer.discontinuity();
        }
        tone(200.0, 0.4, 900, 5).map(|b| analyzer.feed(&b).events).last().unwrap()
    };
    assert_eq!((jump(false), jump(true)), (1, 0));
}
