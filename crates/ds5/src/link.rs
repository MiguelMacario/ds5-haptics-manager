//! How the controller reaches the PC: cable, DS5Dongle or Bluetooth.
//!
//! The dongle shows itself as a DualSense on USB, so the bus alone does not
//! tell it from a cable. It answers a report of its own (0xF7, its
//! configuration); a real pad refuses it.

use std::io;

use crate::dongle::{Layout, REPORT_READ_CONFIG};
use crate::hidraw::HidRaw;
use crate::{Bus, Node};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Link {
    Cable,
    Dongle,
    Bluetooth,
}

impl Link {
    pub fn label(self) -> &'static str {
        match self {
            Link::Cable => "Cabo USB",
            Link::Dongle => "Dongle",
            Link::Bluetooth => "Bluetooth",
        }
    }
}

/// `None` while it cannot be told: no access, or the device did not answer
/// in time. Takes ~30 ms on the dongle, so keep the result.
pub fn identify(node: &Node) -> Option<Link> {
    if node.bus == Bus::Bluetooth {
        return Some(Link::Bluetooth);
    }
    judge(HidRaw::open(&node.path, true, true).ok()?.get_feature(REPORT_READ_CONFIG, 64))
}

fn judge(answer: io::Result<Vec<u8>>) -> Option<Link> {
    match answer {
        Ok(raw) => {
            let body = raw.get(1..).unwrap_or_default();
            let config = Layout::for_body(body.len()).is_some() && body.iter().any(|b| *b != 0);
            Some(if config { Link::Dongle } else { Link::Cable })
        }
        // A pad stalls the request for a report it does not have.
        Err(e) if e.raw_os_error() == Some(libc::EPIPE) => Some(Link::Cable),
        // Busy or leaving: ask again later instead of guessing for good.
        Err(_) => None,
    }
}

/// What to say until [`identify`] knows: the dongle has no address of its
/// own, a pad on the cable does.
pub fn guess(node: &Node) -> Link {
    let no_address = node.uniq.chars().all(|c| matches!(c, '0' | ':'));
    match node.bus {
        Bus::Bluetooth => Link::Bluetooth,
        _ if no_address => Link::Dongle,
        _ => Link::Cable,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(bus: Bus, uniq: &str) -> Node {
        Node { path: "/dev/hidraw-nao-existe".into(), bus, product: crate::DS5_PID, name: String::new(), phys: String::new(), uniq: uniq.into() }
    }

    #[test]
    fn only_the_dongle_answers_its_own_report() {
        let mut config = vec![REPORT_READ_CONFIG];
        config.extend([1u8; 30]);
        assert_eq!(judge(Ok(config)), Some(Link::Dongle));
        assert_eq!(judge(Err(io::Error::from_raw_os_error(libc::EPIPE))), Some(Link::Cable));
        // An empty or short answer is not a configuration.
        assert_eq!(judge(Ok(vec![0; 64])), Some(Link::Cable));
        assert_eq!(judge(Ok(vec![REPORT_READ_CONFIG, 1, 2])), Some(Link::Cable));
    }

    #[test]
    fn a_device_that_is_busy_is_asked_again() {
        for code in [libc::EIO, libc::ETIMEDOUT, libc::ENODEV] {
            assert_eq!(judge(Err(io::Error::from_raw_os_error(code))), None);
        }
        assert_eq!(identify(&node(Bus::Usb, "")), None, "no node, no answer");
    }

    #[test]
    fn bluetooth_needs_no_question() {
        assert_eq!(identify(&node(Bus::Bluetooth, "")), Some(Link::Bluetooth));
    }

    #[test]
    fn the_first_guess_goes_by_the_address() {
        assert_eq!(guess(&node(Bus::Usb, "00:00:00:00:00:00")), Link::Dongle);
        assert_eq!(guess(&node(Bus::Usb, "")), Link::Dongle);
        assert_eq!(guess(&node(Bus::Usb, "aa:bb:cc:dd:ee:ff")), Link::Cable);
    }
}
