//! DS5 Haptics Manager service layer: everything except raw HID (crate
//! `ds5`) and the window (crate `ds5-app`).

pub mod audio_setup;
pub mod auto_profile;
pub mod bridge;
pub mod bt_haptics;
pub mod covers;
pub mod dongle_copies;
pub mod dsp;
pub mod dsx;
pub mod events;
pub mod games;
pub mod gate;
pub mod hide;
pub mod linux;
pub mod notify;
pub mod paths;
pub mod pipewire;
pub mod profiles;
pub mod service;
pub mod settings;
pub mod steam;
pub mod virtual_mode;

pub use service::{AudioInfo, AudioStatus, DongleInfo, Service, Snapshot};
pub use settings::Settings;
