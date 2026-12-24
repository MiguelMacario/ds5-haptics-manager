//! Checks the PipeWire setup, lists what PipeWire sees and plays the test
//! tone. `check` stops after the first part, and nothing is ever changed.
//! `cargo run -p ds5-service --example audio [check|speaker|haptics]`

use ds5_service::audio_setup::Setup;
use ds5_service::pipewire::{PipeWire, Role};

fn main() {
    let arg = std::env::args().nth(1).unwrap_or_default();
    let report = Setup::default().check(None);
    println!("{}", report.summary());
    for c in &report.checks {
        println!("  {:?} · {} · {}", c.level, c.item.label(), c.detail);
    }
    if arg == "check" {
        return;
    }
    let role = Role::parse(&arg).unwrap_or(Role::Haptics);
    let pw = PipeWire::default();
    for s in pw.dongle_sinks() {
        println!("sink {} serial={:?} {:?} {} canais {:?} portas={:?}", s.id, s.serial, s.profile, s.channels, s.positions, s.ports);
    }
    println!("apps com áudio: {:?}", pw.audio_nodes());
    let Some(sink) = pw.pick_sink(None) else {
        eprintln!("nenhum ds5_dongle_sink");
        std::process::exit(1);
    };
    println!("tocando 60 Hz em {:?} do sink {}…", sink.pair(role), sink.id);
    println!("ok: {}", pw.play_tone(&sink, role, None));
}
