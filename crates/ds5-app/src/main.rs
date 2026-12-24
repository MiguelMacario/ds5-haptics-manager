//! DS5 Haptics Manager: the desktop app.
//!
//! - One instance: a second launch asks the first to show its window.
//! - Closing the window keeps the service in the tray; "Sair" quits.
//! - `--hidden` starts in the tray (for autostart).

mod app;
mod blur;
mod controller_view;
mod dongle_form;
mod meters;
mod motion;
mod slide;
mod splash;
mod style;
mod system;

use std::path::PathBuf;

use app::App;

/// Installed (`~/.local/share/ds5-haptics-manager-rs/assets`), or the source
/// tree when run with `cargo run`.
fn assets_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("DS5_ASSETS") {
        return PathBuf::from(dir);
    }
    // `-rs`: the Python app installs to `share/ds5-haptics-manager`, whose
    // assets lack the tray icon -- never pick that one.
    let mut candidates = vec![ds5_service::paths::home().join(".local/share/ds5-haptics-manager-rs/assets")];
    if let Ok(exe) = std::env::current_exe() {
        if let Some(bin) = exe.parent() {
            candidates.push(bin.join("../share/ds5-haptics-manager-rs/assets"));
        }
    }
    candidates.push(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets"));
    candidates
        .into_iter()
        .find(|d| d.join("controller/dualsense-body.svg").is_file())
        .unwrap_or_else(|| PathBuf::from("assets"))
}

fn main() -> iced::Result {
    let hidden = std::env::args().any(|a| a == "--hidden");
    let (tx, rx) = system::channel();

    // Keep the connection alive for the whole run: it owns the bus name.
    let Some(_instance) = system::claim_instance(tx.clone()) else {
        eprintln!("DS5 Haptics Manager já está aberto; mostrando a janela.");
        return Ok(());
    };

    system::install_signal_handlers();
    let assets = assets_dir();
    style::set_assets(&assets);
    let service = ds5_service::Service::start(assets.clone());
    system::watch_appearance(tx.clone());
    let tray = system::start_tray(tx, &assets);

    iced::daemon(App::title, App::update, App::view)
        .subscription(App::subscription)
        .theme(App::theme)
        .style(App::style)
        .default_font(style::FONT)
        .antialiasing(true)
        .run_with(move || App::new(service, rx, tray, assets, hidden))
}
