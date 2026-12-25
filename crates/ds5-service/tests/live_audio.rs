//! The capture against a real PipeWire, on a virtual 4-channel sink: nothing
//! is played on the controller.
//!
//!     cargo test -p ds5-service --test live_audio -- --ignored --nocapture

use std::collections::BTreeMap;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::thread::sleep;
use std::time::{Duration, Instant};

use ds5::{Side, TriggerEffect};
use ds5_service::dsp::capture::Target;
use ds5_service::dsp::engine::{Config, Engine, Host, Status};
use ds5_service::dsp::triggers::{Outcome, Pad};
use ds5_service::bt_haptics::BtHaptics;
use ds5_service::pipewire::{PipeWire, Profile, Role, Sink};
use serde_json::Value;

const NAME: &str = "ds5_test_sink";
const APP: &str = "teste-tom";

struct NoPad;

impl Pad for NoPad {
    fn write(&self, _: Side, _: Option<TriggerEffect>) -> Outcome {
        panic!("the analysis alone must not write to the controller");
    }
    fn yielding(&self, _: Side) -> bool {
        false
    }
    fn generation(&self) -> u64 {
        0
    }
}

fn serial() -> Option<String> {
    let out = Command::new("pw-dump").output().ok()?;
    let objects: Value = serde_json::from_slice(&out.stdout).ok()?;
    let props = objects.as_array()?.iter().map(|o| &o["info"]["props"]).find(|p| p["node.name"] == NAME)?;
    Some(props["object.serial"].to_string())
}

impl Host for NoPad {
    fn target(&self) -> Target {
        let sink = Sink {
            id: 0,
            // Never the default output: that could be anything playing now.
            serial: Some(serial().unwrap_or_else(|| "999999999".into())),
            description: "teste".into(),
            channels: 4,
            positions: ["AUX0", "AUX1", "AUX2", "AUX3"].map(String::from).to_vec(),
            profile: Profile::Aux,
            ports: BTreeMap::new(),
        };
        Target::dongle(&sink).unwrap()
    }
}

/// The virtual sink, removed at the end even if the test fails.
struct Module(String);

impl Module {
    fn load() -> Module {
        let out = Command::new("pactl")
            .args(["load-module", "module-null-sink", &format!("sink_name={NAME}"), "channels=4", "channel_map=aux0,aux1,aux2,aux3", "rate=48000"])
            .output()
            .expect("pactl");
        assert!(out.status.success());
        sleep(Duration::from_millis(500));
        Module(String::from_utf8_lossy(&out.stdout).trim().into())
    }
}

impl Drop for Module {
    fn drop(&mut self) {
        let _ = Command::new("pactl").args(["unload-module", &self.0]).status();
    }
}

/// A 60 Hz tone on one pair only.
struct Tone(Child);

impl Tone {
    fn play(first: usize) -> Tone {
        let mut child = Command::new("pw-cat")
            .args(["--playback", "--raw", "--format", "f32", "--rate", "48000", "--channels", "4", "--channel-map", "AUX0,AUX1,AUX2,AUX3", "--target", &serial().unwrap(), "-P", "{ node.dont-fallback=true node.name=teste-tom }", "-"])
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        let mut pipe = child.stdin.take().unwrap();
        std::thread::spawn(move || {
            for i in 0..48_000 * 30 {
                let x = 0.3 * (i as f32 * 60.0 * std::f32::consts::TAU / 48_000.0).sin();
                let frame: Vec<u8> = (0..4).flat_map(|c| if c / 2 * 2 == first { x } else { 0.0f32 }.to_le_bytes()).collect();
                if std::io::Write::write_all(&mut pipe, &frame).is_err() {
                    return;
                }
            }
        });
        Tone(child)
    }
}

impl Drop for Tone {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn until(engine: &Engine, what: &str, check: impl Fn(&Status) -> bool) -> Status {
    let start = Instant::now();
    loop {
        let status = engine.status();
        if check(&status) {
            println!("{what}: {:.1} s", start.elapsed().as_secs_f64());
            return status;
        }
        assert!(start.elapsed() < Duration::from_secs(10), "{what}: {status:?}");
        sleep(Duration::from_millis(50));
    }
}

#[test]
#[ignore = "needs a running PipeWire"]
fn both_pairs_move_and_it_comes_back_after_a_reconnection() {
    let loud = |s: &Status| s.reading.as_ref().is_some_and(|r| (r.rms_wide - 0.212).abs() < 0.01);
    let quiet = |s: &Status| s.reading.as_ref().is_none_or(|r| r.rms_wide < 1e-4);
    let config = |role| Config { role, triggers: None, gain: None };

    let module = Module::load();
    let engine = Engine::start(Arc::new(NoPad), config(Role::Haptics));
    let tone = Tone::play(2);
    until(&engine, "tom em AUX2/3, papel vibração", loud);
    engine.configure(config(Role::Speaker));
    until(&engine, "tom em AUX2/3, papel alto-falante", quiet);
    drop(tone);
    let tone = Tone::play(0);
    until(&engine, "tom em AUX0/1, papel alto-falante", loud);
    drop(tone);
    until(&engine, "sem som", |s| s.reading.is_none() || quiet(s));

    let before = engine.status().restarts;
    drop(module);
    until(&engine, "dispositivo sumiu", |s| s.restarts > before && s.error.is_some());
    let _module = Module::load();
    let _tone = Tone::play(0);
    let status = until(&engine, "voltou sozinho", loud);
    sleep(Duration::from_secs(2));
    let end = engine.status();
    println!("blocos {} · perdidos {} · custo {:.1} µs ({:.2}% do bloco)", end.blocks, end.dropped, end.cost * 1e6, end.load() * 100.0);
    assert!(end.blocks - status.blocks > 150, "o ritmo é de ~94 blocos por segundo");
    let stopping = Instant::now();
    drop(engine);
    println!("parou em {:.0} ms", stopping.elapsed().as_secs_f64() * 1000.0);
}

/// One app to a pad on Bluetooth, with a file for the pad.
#[test]
#[ignore = "needs a running PipeWire"]
fn an_app_alone_reaches_the_bluetooth_pad() {
    let _module = Module::load();
    let _tone = Tone::play(0);
    let path = std::env::temp_dir().join(format!("ds5-bt-{}", std::process::id()));
    std::fs::write(&path, []).unwrap();
    let mut pipewire = PipeWire::default();
    // Its node takes a moment.
    let start = Instant::now();
    while !pipewire.plays(APP) {
        assert!(start.elapsed() < Duration::from_secs(5));
        sleep(Duration::from_millis(50));
    }
    let bt = BtHaptics::start(&path, Some(APP.into()), 100, || println!("som")).unwrap();
    let start = Instant::now();
    while pipewire.feed(APP).is_none() {
        assert!(start.elapsed() < Duration::from_secs(5));
        sleep(Duration::from_millis(50));
    }
    println!("ligado em {:.0} ms", start.elapsed().as_secs_f64() * 1000.0);
    let size = || std::fs::metadata(&path).unwrap().len() / 142;
    sleep(Duration::from_secs(1));
    let before = size();
    sleep(Duration::from_secs(4));
    let rate = (size() - before) as f64 / 4.0;
    drop(bt);
    pipewire.release();
    let sent = std::fs::read(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    let peak = sent.chunks(142).flat_map(|r| &r[13..77]).map(|s| (*s as i8 as i32).abs()).max().unwrap();
    println!("{rate:.1} pacotes por segundo, pico {peak}");
    assert!((rate - 93.75).abs() < 3.0);
    assert!(peak > 20);
}
