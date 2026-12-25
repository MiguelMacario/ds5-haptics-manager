//! DualSense (and DS5Dongle) over Linux `hidraw`.
//!
//! Everything goes through `/dev/hidraw*` with plain `read`/`write` and the
//! `HIDIOCGFEATURE`/`HIDIOCSFEATURE` ioctls. Never libusb/hidapi-libusb:
//! opening the pad that way detaches the kernel's `hid_playstation` driver
//! and every game holding the controller loses it.
//!
//! Layout:
//! - [`discovery`]: find the controller's node by vendor/product id.
//! - [`hide`]: hiding the pad from other programs, and opening it anyway.
//! - [`hidraw`]: open, read, write, feature reports, node probing.
//! - [`link`]: cable, dongle or Bluetooth.
//! - [`input`]: parse input reports (USB 0x01, Bluetooth 0x31).
//! - [`output`]: build the 47-byte state block and the USB/BT reports.
//! - [`trigger`]: adaptive-trigger effects, clamps and encoder.
//! - [`presets`]: the named trigger presets the app offers.
//! - [`device`]: a writer that keeps track of the node and its bus.

pub mod device;
pub mod discovery;
pub mod dongle;
pub mod hide;
pub mod haptics;
pub mod hidraw;
pub mod input;
pub mod link;
pub mod output;
pub mod presets;
pub mod trigger;
pub mod virtual_pad;

pub use device::DualSense;
pub use discovery::{Bus, Node};
pub use input::InputState;
pub use link::Link;
pub use output::{Output, PlayerLeds};
pub use trigger::{Side, TriggerEffect};

/// Sony's USB vendor id.
pub const SONY_VID: u16 = 0x054C;
/// DualSense (and the DS5Dongle in DualSense mode).
pub const DS5_PID: u16 = 0x0CE6;
/// DualSense Edge (and the dongle in Edge mode).
pub const EDGE_PID: u16 = 0x0DF2;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("nenhum DualSense encontrado")]
    NotFound,
    #[error("sem permissão para abrir {0} (escondido ou bloqueado)")]
    Blocked(String),
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("parâmetros inválidos para o efeito de gatilho")]
    BadTrigger,
}

pub type Result<T> = std::result::Result<T, Error>;
