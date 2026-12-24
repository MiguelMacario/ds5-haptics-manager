//! Raw access to a `/dev/hidraw*` node: open, read, write, feature reports
//! (`HIDIOCGFEATURE`/`HIDIOCSFEATURE`) and probing whether reports flow.

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::time::{Duration, Instant};

const IOC_READ_WRITE: u64 = 3;

/// `_IOC(_IOC_READ|_IOC_WRITE, 'H', nr, len)` from `<linux/hidraw.h>`.
pub const fn hid_ioc(nr: u64, len: u64) -> u64 {
    (IOC_READ_WRITE << 30) | (len << 16) | ((b'H' as u64) << 8) | nr
}
pub const HIDIOCSFEATURE_NR: u64 = 0x06;
pub const HIDIOCGFEATURE_NR: u64 = 0x07;

/// What a node turned out to be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeState {
    /// Input reports are arriving: a controller is really there.
    Flowing,
    /// The node exists but no live reports arrive: nothing at all, or the
    /// same frame repeated (the dongle with the pad off).
    Silent,
    /// Permission denied: hidden or gated by someone else.
    Blocked,
    /// No such node.
    Absent,
}

impl NodeState {
    /// "Present" means a controller is there, even if we cannot read it.
    pub fn present(self) -> bool {
        matches!(self, NodeState::Flowing | NodeState::Blocked)
    }
}

pub struct HidRaw {
    file: File,
}

/// An open file in place of a node, so that tests can read what is written.
impl From<File> for HidRaw {
    fn from(file: File) -> HidRaw {
        HidRaw { file }
    }
}

impl HidRaw {
    /// The single place nodes are opened, so a pad hidden by this app
    /// ([`crate::hide`]) is reachable by everything: reading, triggers, the
    /// dongle and `ds5ctl`.
    pub fn open(path: &Path, write: bool, nonblocking: bool) -> io::Result<HidRaw> {
        let mut options = OpenOptions::new();
        options.read(true).write(write);
        if nonblocking {
            options.custom_flags(libc::O_NONBLOCK);
        }
        let file = match options.open(path) {
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
                crate::hide::open_hidden(path, write, nonblocking).map_err(|_| e)?
            }
            other => other?,
        };
        Ok(HidRaw { file })
    }

    pub fn write_report(&mut self, report: &[u8]) -> io::Result<()> {
        let written = self.file.write(report)?;
        if written != report.len() {
            return Err(io::Error::new(io::ErrorKind::WriteZero, "relatório escrito pela metade"));
        }
        Ok(())
    }

    /// Reads one input report. With a non-blocking node, `Ok(None)` when
    /// nothing is waiting.
    pub fn read_report(&mut self, buffer: &mut [u8]) -> io::Result<Option<usize>> {
        match self.file.read(buffer) {
            Ok(n) => Ok(Some(n)),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Waits up to `timeout` for the node to become readable.
    pub fn wait_readable(&self, timeout: Duration) -> io::Result<bool> {
        let mut fd = libc::pollfd { fd: self.file.as_raw_fd(), events: libc::POLLIN, revents: 0 };
        let ms = timeout.as_millis().min(i32::MAX as u128) as i32;
        // SAFETY: one valid pollfd for the duration of the call.
        let n = unsafe { libc::poll(&mut fd, 1, ms) };
        if n < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(n > 0 && fd.revents & libc::POLLIN != 0)
    }

    /// Feature report `id`, up to `len` bytes including the id. The kernel
    /// returns how many bytes the device actually sent.
    pub fn get_feature(&self, id: u8, len: usize) -> io::Result<Vec<u8>> {
        let mut buffer = vec![0u8; len.max(1)];
        buffer[0] = id;
        let request = hid_ioc(HIDIOCGFEATURE_NR, buffer.len() as u64);
        // SAFETY: the kernel writes at most `buffer.len()` bytes into it.
        let n = unsafe { libc::ioctl(self.file.as_raw_fd(), request as _, buffer.as_mut_ptr()) };
        if n < 0 {
            return Err(io::Error::last_os_error());
        }
        buffer.truncate(n as usize);
        Ok(buffer)
    }

    /// Sends a feature report; `payload[0]` is the report id.
    pub fn send_feature(&self, payload: &[u8]) -> io::Result<()> {
        let mut buffer = payload.to_vec();
        let request = hid_ioc(HIDIOCSFEATURE_NR, buffer.len() as u64);
        // SAFETY: the kernel reads `buffer.len()` bytes from it.
        let n = unsafe { libc::ioctl(self.file.as_raw_fd(), request as _, buffer.as_mut_ptr()) };
        if n < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

/// Opens the node and watches it for `window`. Presence is "live reports
/// are flowing", not "the node exists" and not even "reports arrive":
///
/// - with the dongle plugged in, the node stays there with the pad off;
/// - DS5Dongle firmware v0.7.2 keeps sending input reports with the pad
///   off, repeating the last frame byte for byte (measured: 751 identical
///   reports in 1.5 s off, 694 distinct ones on -- the motion timestamp
///   advances on every live report).
///
/// So the node counts as flowing only when two reports differ.
pub fn probe(path: &Path, window: Duration) -> NodeState {
    let mut node = match HidRaw::open(path, false, true) {
        Ok(node) => node,
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => return NodeState::Blocked,
        Err(_) => return NodeState::Absent,
    };
    let deadline = Instant::now() + window;
    let mut buffer = [0u8; 128];
    let mut first: Option<Vec<u8>> = None;
    loop {
        loop {
            match node.read_report(&mut buffer) {
                Ok(Some(n)) if n > 0 => {
                    let report = &buffer[..n];
                    match &first {
                        None => first = Some(report.to_vec()),
                        Some(seen) if seen.as_slice() != report => return NodeState::Flowing,
                        Some(_) => {}
                    }
                }
                Ok(_) => break,
                Err(_) => return NodeState::Absent,
            }
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() || !node.wait_readable(left).unwrap_or(false) {
            return NodeState::Silent;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ioctl_numbers_match_linux_hidraw_h() {
        // Values of HIDIOCGFEATURE(64) / HIDIOCSFEATURE(64).
        assert_eq!(hid_ioc(HIDIOCGFEATURE_NR, 64), 0xC040_4807);
        assert_eq!(hid_ioc(HIDIOCSFEATURE_NR, 64), 0xC040_4806);
    }

    #[test]
    fn a_missing_node_is_absent() {
        assert_eq!(probe(Path::new("/dev/hidraw-nao-existe"), Duration::from_millis(10)), NodeState::Absent);
    }

    #[test]
    fn present_counts_blocked_but_not_silent() {
        assert!(NodeState::Flowing.present());
        assert!(NodeState::Blocked.present());
        assert!(!NodeState::Silent.present());
        assert!(!NodeState::Absent.present());
    }
}
