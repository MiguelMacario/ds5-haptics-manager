//! Runs the service without a window and prints its events.
//! `cargo run -p ds5-service --example headless [segundos]`

use std::path::PathBuf;
use std::time::{Duration, Instant};

fn main() {
    let seconds: u64 = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(30);
    let assets = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    let service = ds5_service::Service::start(assets);
    let mut seen = 0;
    let deadline = Instant::now() + Duration::from_secs(seconds);
    while Instant::now() < deadline {
        for e in service.events_since(seen) {
            println!("{}", e.line);
            seen = e.seq;
        }
        let s = service.snapshot();
        eprint!(
            "\rconectado={} conexão={:?} bateria={:?}{}   ",
            s.connected,
            s.link.map(|l| l.label()),
            s.battery,
            if s.charging { " carregando" } else { "" }
        );
        std::thread::sleep(Duration::from_millis(500));
    }
    eprintln!();
    service.shutdown();
}
