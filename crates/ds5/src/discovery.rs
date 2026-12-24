//! Finding the controller's hidraw node.
//!
//! Matched by vendor/product id from `HID_ID` in sysfs, never by name: the
//! real pad and the DS5Dongle announce the same name.

use std::fs;
use std::path::{Path, PathBuf};

use crate::{DS5_PID, EDGE_PID, SONY_VID};

pub const SYSFS: &str = "/sys/class/hidraw";
pub const DEV: &str = "/dev";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bus {
    Usb,
    Bluetooth,
    Other(u16),
}

/// A hidraw node that belongs to a DualSense (or the dongle).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    /// `/dev/hidrawN`.
    pub path: PathBuf,
    pub bus: Bus,
    pub product: u16,
    /// `HID_NAME`.
    pub name: String,
    /// `HID_PHYS`: `usb-...` for a cable or the dongle, a MAC for Bluetooth.
    pub phys: String,
    /// `HID_UNIQ`: stable identity (the pad's MAC when there is one).
    pub uniq: String,
}

impl Node {
    pub fn is_edge(&self) -> bool {
        self.product == EDGE_PID
    }

    /// The USB device it is part of, as in sysfs but without `/sys`:
    /// `/devices/.../usb1/1-9`. Its sound card is under the same one.
    pub fn usb_device(&self) -> Option<String> {
        let real = fs::canonicalize(Path::new(SYSFS).join(self.path.file_name()?)).ok()?;
        usb_device_of(real.to_str()?).map(str::to_string)
    }
}

/// Up to the first interface (`1-9:1.3`), which it leaves out. The PCI
/// addresses before it have a `:` too, but no `-` before that.
fn usb_device_of(path: &str) -> Option<&str> {
    let mut at = 0;
    for part in path.split('/') {
        if part.split_once(':').is_some_and(|(device, _)| device.contains('-')) {
            return Some(path[..at - 1].strip_prefix("/sys").unwrap_or(&path[..at - 1]));
        }
        at += part.len() + 1;
    }
    None
}

/// Parses `HID_ID=0003:0000054C:00000CE6` into `(bus, vendor, product)`.
fn parse_hid_id(value: &str) -> Option<(u16, u16, u16)> {
    let mut parts = value.split(':');
    let bus = u32::from_str_radix(parts.next()?, 16).ok()? as u16;
    let vendor = u32::from_str_radix(parts.next()?, 16).ok()? as u16;
    let product = u32::from_str_radix(parts.next()?, 16).ok()? as u16;
    Some((bus, vendor, product))
}

/// Reads one node's uevent. `None` if it is not a DualSense.
pub fn node_from_uevent(uevent: &str, dev_path: PathBuf) -> Option<Node> {
    let mut id = None;
    let (mut name, mut phys, mut uniq) = (String::new(), String::new(), String::new());
    for line in uevent.lines() {
        if let Some((key, value)) = line.split_once('=') {
            match key {
                "HID_ID" => id = parse_hid_id(value),
                "HID_NAME" => name = value.to_string(),
                "HID_PHYS" => phys = value.to_string(),
                "HID_UNIQ" => uniq = value.to_string(),
                _ => {}
            }
        }
    }
    let (bus, vendor, product) = id?;
    if vendor != SONY_VID || (product != DS5_PID && product != EDGE_PID) {
        return None;
    }
    let bus = match bus {
        0x0003 => Bus::Usb,
        0x0005 => Bus::Bluetooth,
        other => Bus::Other(other),
    };
    Some(Node { path: dev_path, bus, product, name, phys, uniq })
}

/// Every DualSense node, sorted by path.
pub fn nodes_in(sysfs: &Path, dev: &Path) -> Vec<Node> {
    let Ok(entries) = fs::read_dir(sysfs) else {
        return Vec::new();
    };
    let mut found: Vec<Node> = entries
        .flatten()
        .filter_map(|entry| {
            let uevent = fs::read_to_string(entry.path().join("device/uevent")).ok()?;
            node_from_uevent(&uevent, dev.join(entry.file_name()))
        })
        .collect();
    found.sort_by(|a, b| a.path.cmp(&b.path));
    found
}

pub fn nodes() -> Vec<Node> {
    nodes_in(Path::new(SYSFS), Path::new(DEV))
}

/// Battery as the kernel's `hid_playstation` reports it, from
/// `/sys/class/power_supply/ps-controller-battery-*`. Only trust it while
/// input reports are flowing: the kernel keeps a stale value after the pad
/// leaves the dongle.
pub fn kernel_battery() -> Option<(u8, String)> {
    battery_in(Path::new("/sys/class/power_supply"))
}

/// The battery behind one node: with a dongle and a cabled pad there are
/// two, and the dongle's may be a leftover.
pub fn battery_of(node: &Node) -> Option<(u8, String)> {
    battery_in(&Path::new(SYSFS).join(node.path.file_name()?).join("device/power_supply"))
}

fn battery_in(folder: &Path) -> Option<(u8, String)> {
    let dir = fs::read_dir(folder).ok()?;
    for entry in dir.flatten() {
        if !entry.file_name().to_string_lossy().starts_with("ps-controller-battery-") {
            continue;
        }
        let capacity = fs::read_to_string(entry.path().join("capacity")).ok()?;
        let status = fs::read_to_string(entry.path().join("status")).unwrap_or_default();
        return Some((capacity.trim().parse().ok()?, status.trim().to_string()));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const USB: &str = "DRIVER=playstation\nHID_ID=0003:0000054C:00000CE6\nHID_NAME=Sony Interactive Entertainment DualSense Wireless Controller\nHID_PHYS=usb-0000:0b:00.3-1/input3\nHID_UNIQ=\n";
    const BT: &str = "HID_ID=0005:0000054C:00000DF2\nHID_NAME=DualSense Edge Wireless Controller\nHID_PHYS=aa:bb:cc:dd:ee:ff\nHID_UNIQ=11:22:33:44:55:66\n";
    const KEYBOARD: &str = "HID_ID=0003:0000046D:0000C52B\nHID_NAME=Logitech USB Receiver\n";

    #[test]
    fn the_usb_device_is_what_the_pad_and_its_card_share() {
        let pad = "/sys/devices/pci0000:00/0000:00:01.3/0000:02:00.0/usb1/1-9/1-9:1.3/0003:054C:0CE6.000E/hidraw/hidraw10";
        let card = "/devices/pci0000:00/0000:00:01.3/0000:02:00.0/usb1/1-9/1-9:1.0/sound/card5";
        assert_eq!(usb_device_of(pad), Some("/devices/pci0000:00/0000:00:01.3/0000:02:00.0/usb1/1-9"));
        assert_eq!(usb_device_of(pad), usb_device_of(card));
        assert_eq!(usb_device_of("/sys/devices/virtual/misc/uhid/0005:054C:0CE6.0001"), None);
    }

    #[test]
    fn usb_dualsense_is_found() {
        let n = node_from_uevent(USB, "/dev/hidraw0".into()).unwrap();
        assert_eq!((n.bus, n.product), (Bus::Usb, DS5_PID));
        assert!(n.phys.starts_with("usb-"));
    }

    #[test]
    fn bluetooth_edge_is_found() {
        let n = node_from_uevent(BT, "/dev/hidraw3".into()).unwrap();
        assert_eq!(n.bus, Bus::Bluetooth);
        assert!(n.is_edge());
        assert_eq!(n.uniq, "11:22:33:44:55:66");
    }

    #[test]
    fn other_devices_are_ignored() {
        assert!(node_from_uevent(KEYBOARD, "/dev/hidraw1".into()).is_none());
        assert!(node_from_uevent("HID_NAME=DualSense\n", "/dev/hidraw2".into()).is_none());
    }

    #[test]
    fn a_fake_sysfs_tree_is_scanned() {
        let root = std::env::temp_dir().join(format!("ds5-sysfs-{}", std::process::id()));
        for (name, uevent) in [("hidraw0", KEYBOARD), ("hidraw4", USB)] {
            let dir = root.join("sys").join(name).join("device");
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("uevent"), uevent).unwrap();
        }
        let found = nodes_in(&root.join("sys"), Path::new("/dev"));
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].path, PathBuf::from("/dev/hidraw4"));
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_missing_sysfs_is_not_an_error() {
        assert!(nodes_in(Path::new("/nao/existe"), Path::new("/dev")).is_empty());
    }
}
