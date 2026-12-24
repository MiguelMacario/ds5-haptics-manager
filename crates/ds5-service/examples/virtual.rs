//! Runs a virtual controller for a while.
//! `cargo run -p ds5-service --example virtual [xbox360|ds4] [segundos]`

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use ds5_service::virtual_mode::{Mode, Virtual};

fn main() {
    let mode = Mode::parse(&std::env::args().nth(1).unwrap_or_else(|| "xbox360".into()));
    let seconds: u64 = std::env::args().nth(2).and_then(|s| s.parse().ok()).unwrap_or(20);
    let assets = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    if let Some(reason) = ds5_service::virtual_mode::unavailable(mode, &assets) {
        eprintln!("{reason}");
        std::process::exit(1);
    }
    let v = Virtual::start(mode, assets, Arc::new(|out| println!("do jogo: {out:?}")));
    for _ in 0..seconds {
        std::thread::sleep(Duration::from_secs(1));
        eprintln!("{:?}", v.status());
    }
    v.stop();
}
