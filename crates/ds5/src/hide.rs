//! Hiding the DualSense from other programs, and reaching it while hidden.
//!
//! The pad's nodes move to the group [`GROUP`], which the user is **not** a
//! member of: the app and the game run as the same user, so owner and mode
//! cannot tell them apart. The app gets in through `ds5-open`, a small
//! setgid program that opens a hidden hidraw node and passes the descriptor
//! back over a socket (`SCM_RIGHTS`).
//!
//! This hides a device, it is not a security boundary: a program written to
//! defeat it could call `ds5-open` too. It is meant for games, which
//! enumerate devices the usual way.
//!
//! Shared by the root helper, `ds5-open` and the app, so there is a single
//! answer to "which nodes are the pad's".

use std::fs::{self, File};
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::fs::MetadataExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::discovery;

pub const GROUP: &str = "ds5hide";
pub const HELPER: &str = "/usr/local/libexec/ds5-hide-helper";
pub const OPENER: &str = "/usr/local/libexec/ds5-open";
/// In `/run` (tmpfs) on purpose: a reboot always undoes the hiding.
pub const RULE: &str = "/run/udev/rules.d/72-ds5-hide.rules";

const OPEN_TIMEOUT: Duration = Duration::from_secs(2);

/// A device node of the pad that makes a program see a controller.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PadNode {
    /// `/dev/hidraw8`, `/dev/input/event12`, `/dev/input/js0`.
    pub dev: PathBuf,
    /// The same device in sysfs, which is what `udevadm trigger` takes.
    pub sys: PathBuf,
}

impl PadNode {
    pub fn is_hidraw(&self) -> bool {
        self.dev.file_name().is_some_and(|n| n.to_string_lossy().starts_with("hidraw"))
    }
}

/// The hidraw node plus every input device the kernel's joydev considers a
/// controller (it has a `js*` sibling): the gamepad and the motion sensors.
/// Both paths have to go together -- with only one closed, SDL falls back
/// to the other. The touchpad and the headset jack stay visible: neither
/// makes a game see a controller.
pub fn pad_nodes_in(sysfs: &Path, dev: &Path) -> Vec<PadNode> {
    let mut found = Vec::new();
    for node in discovery::nodes_in(sysfs, dev) {
        let Some(name) = node.path.file_name() else { continue };
        let sys = sysfs.join(name);
        let inputs = sys.join("device/input");
        found.push(PadNode { dev: node.path.clone(), sys });
        for folder in sorted_children(&inputs) {
            let children = sorted_children(&folder);
            let named = |p: &Path, prefix: &str| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with(prefix));
            if !children.iter().any(|c| named(c, "js")) {
                continue;
            }
            for child in children.into_iter().filter(|c| named(c, "event") || named(c, "js")) {
                let dev = dev.join("input").join(child.file_name().unwrap_or_default());
                found.push(PadNode { dev, sys: child });
            }
        }
    }
    found
}

pub fn pad_nodes() -> Vec<PadNode> {
    pad_nodes_in(Path::new(discovery::SYSFS), Path::new(discovery::DEV))
}

/// The pads as the kernel's HID devices, each with the nodes it made.
pub fn pads() -> Vec<(PathBuf, Vec<PadNode>)> {
    pads_of(pad_nodes())
}

fn pads_of(nodes: Vec<PadNode>) -> Vec<(PathBuf, Vec<PadNode>)> {
    let mut pads: Vec<(PathBuf, Vec<PadNode>)> = Vec::new();
    for node in nodes {
        // The hidraw node comes first, and the others are under its device.
        if node.is_hidraw() {
            let Ok(device) = node.sys.join("device").canonicalize() else { continue };
            pads.push((device, vec![node]));
        } else if let Some((_, nodes)) = pads.last_mut() {
            nodes.push(node);
        }
    }
    pads
}

/// Other programs holding one of these nodes open, by name. Processes that
/// this one may not look into are not seen: root sees them all.
pub fn holders(nodes: &[PadNode], except: &[u32]) -> Vec<String> {
    holders_in(Path::new("/proc"), nodes, except)
}

fn holders_in(proc: &Path, nodes: &[PadNode], except: &[u32]) -> Vec<String> {
    let mut names = Vec::new();
    for entry in fs::read_dir(proc).into_iter().flatten().flatten() {
        let Some(pid) = entry.file_name().to_string_lossy().parse::<u32>().ok().filter(|p| !except.contains(p)) else { continue };
        let Ok(fds) = fs::read_dir(entry.path().join("fd")) else { continue };
        if fds.flatten().any(|fd| fs::read_link(fd.path()).is_ok_and(|target| nodes.iter().any(|n| n.dev == target))) {
            let name = fs::read_to_string(entry.path().join("comm")).unwrap_or_default().trim().to_string();
            names.push(if name.is_empty() { pid.to_string() } else { name });
        }
    }
    names.sort();
    names.dedup();
    names
}

/// This process and the ones that started it, up to the first.
pub fn lineage(pid: u32) -> Vec<u32> {
    let mut line = vec![pid];
    // The name may hold spaces and parentheses: what counts is after it.
    let parent = |pid: u32| {
        let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        stat.rsplit_once(')')?.1.split_whitespace().nth(1)?.parse().ok()
    };
    while let Some(pid) = parent(line[line.len() - 1]).filter(|p| *p > 1 && !line.contains(p)) {
        line.push(pid);
    }
    line
}

fn sorted_children(dir: &Path) -> Vec<PathBuf> {
    let mut children: Vec<PathBuf> = fs::read_dir(dir).map(|d| d.flatten().map(|e| e.path()).collect()).unwrap_or_default();
    children.sort();
    children
}

/// A group's id in the text of `/etc/group`.
pub fn gid_in(group_file: &str, name: &str) -> Option<u32> {
    group_file.lines().find_map(|line| {
        let mut fields = line.split(':');
        (fields.next()? == name).then(|| fields.nth(1)?.parse().ok())?
    })
}

/// The hiding group's id. Read from `/etc/group`: `install.sh` creates it
/// locally, and `getgrnam` is not safe to call from several threads.
pub fn group_gid() -> Option<u32> {
    gid_in(&fs::read_to_string("/etc/group").ok()?, GROUP)
}

/// Whether the group, the helper and the opener are all there. With any of
/// them missing, hiding could leave the app itself without the pad.
pub fn installed() -> bool {
    Path::new(HELPER).is_file() && group_gid().is_some_and(|gid| opener_gid(Path::new(OPENER)) == Some(gid))
}

/// The rule is in place: the pad is (meant to be) hidden, even if it is
/// unplugged right now.
pub fn armed() -> bool {
    Path::new(RULE).exists()
}

/// Are the nodes that exist now really hidden? `None` with no pad there.
pub fn effective() -> Option<bool> {
    let gid = group_gid()?;
    let gids: Vec<u32> = pad_nodes().iter().filter_map(|n| fs::metadata(&n.dev).ok()).map(|m| m.gid()).collect();
    (!gids.is_empty()).then(|| gids.iter().all(|g| *g == gid))
}

/// The group a setgid opener would give access to.
fn opener_gid(opener: &Path) -> Option<u32> {
    let meta = fs::metadata(opener).ok()?;
    (meta.is_file() && meta.mode() & libc::S_ISGID != 0).then(|| meta.gid())
}

/// Opens a hidden hidraw node through `ds5-open`. Fails right away (nothing
/// is run) unless the node belongs to the opener's group: a node closed by
/// someone else is not ours to open.
pub fn open_hidden(path: &Path, write: bool, nonblocking: bool) -> io::Result<File> {
    let denied = || io::Error::from(io::ErrorKind::PermissionDenied);
    if opener_gid(Path::new(OPENER)).ok_or_else(denied)? != fs::metadata(path)?.gid() {
        return Err(denied());
    }
    let name = path.file_name().ok_or_else(denied)?;
    let (ours, theirs) = UnixStream::pair()?;
    ours.set_read_timeout(Some(OPEN_TIMEOUT))?;
    let mut child = Command::new(OPENER)
        .arg(name)
        .arg(if write { "rw" } else { "ro" })
        .arg(if nonblocking { "nonblock" } else { "block" })
        .stdin(Stdio::from(OwnedFd::from(theirs)))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let received = receive_fd(&ours);
    if received.is_err() {
        let _ = child.kill();
    }
    let _ = child.wait();
    received.map(File::from).map_err(|_| denied())
}

const FD_LEN: u32 = std::mem::size_of::<RawFd>() as u32;

/// Aligned room for one `SCM_RIGHTS` message holding one descriptor.
#[repr(C, align(8))]
struct Control([u8; 64]);

/// Sends `fd` over a connected unix socket.
pub fn send_fd(socket: RawFd, fd: RawFd) -> io::Result<()> {
    let mut byte = [1u8];
    let mut iov = libc::iovec { iov_base: byte.as_mut_ptr().cast(), iov_len: 1 };
    let mut control = Control([0; 64]);
    // SAFETY: msghdr is plain data; every pointer put in it outlives the
    // call, and the control buffer is larger than CMSG_SPACE(one fd).
    let sent = unsafe {
        let mut message: libc::msghdr = std::mem::zeroed();
        message.msg_iov = &mut iov;
        message.msg_iovlen = 1;
        message.msg_control = control.0.as_mut_ptr().cast();
        message.msg_controllen = libc::CMSG_SPACE(FD_LEN) as _;
        let header = libc::CMSG_FIRSTHDR(&message);
        (*header).cmsg_level = libc::SOL_SOCKET;
        (*header).cmsg_type = libc::SCM_RIGHTS;
        (*header).cmsg_len = libc::CMSG_LEN(FD_LEN) as _;
        libc::CMSG_DATA(header).cast::<RawFd>().write_unaligned(fd);
        libc::sendmsg(socket, &message, libc::MSG_NOSIGNAL)
    };
    if sent < 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

/// Receives one descriptor, or fails if the other side sent none.
fn receive_fd(socket: &UnixStream) -> io::Result<OwnedFd> {
    let deadline = Instant::now() + OPEN_TIMEOUT;
    loop {
        let mut byte = [0u8];
        let mut iov = libc::iovec { iov_base: byte.as_mut_ptr().cast(), iov_len: 1 };
        let mut control = Control([0; 64]);
        // SAFETY: as in `send_fd`; the header is only read when the kernel
        // filled one in, and the received descriptor is owned by nobody else.
        unsafe {
            let mut message: libc::msghdr = std::mem::zeroed();
            message.msg_iov = &mut iov;
            message.msg_iovlen = 1;
            message.msg_control = control.0.as_mut_ptr().cast();
            message.msg_controllen = libc::CMSG_SPACE(FD_LEN) as _;
            if libc::recvmsg(socket.as_raw_fd(), &mut message, libc::MSG_CMSG_CLOEXEC) < 0 {
                let error = io::Error::last_os_error();
                if error.kind() == io::ErrorKind::Interrupted && Instant::now() < deadline {
                    continue;
                }
                return Err(error);
            }
            let header = libc::CMSG_FIRSTHDR(&message);
            if header.is_null() || (*header).cmsg_level != libc::SOL_SOCKET || (*header).cmsg_type != libc::SCM_RIGHTS {
                return Err(io::Error::from(io::ErrorKind::UnexpectedEof));
            }
            return Ok(OwnedFd::from_raw_fd(libc::CMSG_DATA(header).cast::<RawFd>().read_unaligned()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    #[test]
    fn a_descriptor_travels_over_the_socket() {
        let (a, b) = UnixStream::pair().unwrap();
        let (mut reader, writer) = UnixStream::pair().unwrap();
        send_fd(a.as_raw_fd(), writer.as_raw_fd()).unwrap();
        drop(writer);
        let mut received = File::from(receive_fd(&b).unwrap());
        received.write_all(b"oi").unwrap();
        drop(received);
        let mut text = String::new();
        reader.read_to_string(&mut text).unwrap();
        assert_eq!(text, "oi");
    }

    #[test]
    fn a_closed_socket_is_an_error_not_a_hang() {
        let (a, b) = UnixStream::pair().unwrap();
        drop(a);
        assert!(receive_fd(&b).is_err());
    }

    #[test]
    fn the_programs_holding_the_pad_are_named() {
        let root = std::env::temp_dir().join(format!("ds5-holders-{}", std::process::id()));
        let node = PadNode { dev: "/dev/hidraw8".into(), sys: PathBuf::new() };
        for (pid, name, target) in [(10, "steam", "/dev/hidraw8"), (11, "bash", "/dev/null"), (12, "ds5-app", "/dev/hidraw8")] {
            let dir = root.join(pid.to_string());
            fs::create_dir_all(dir.join("fd")).unwrap();
            fs::write(dir.join("comm"), format!("{name}\n")).unwrap();
            std::os::unix::fs::symlink(target, dir.join("fd/3")).unwrap();
        }
        assert_eq!(holders_in(&root, &[node], &[12]), ["steam"]);
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn the_lineage_goes_up_to_who_started_it() {
        let line = lineage(std::process::id());
        assert_eq!(line[..2], [std::process::id(), std::os::unix::process::parent_id()]);
    }

    #[test]
    fn the_group_is_found_by_exact_name() {
        let file = "root:x:0:\nds5hide2:x:7:\nds5hide:x:951:\n";
        assert_eq!(gid_in(file, "ds5hide"), Some(951));
        assert_eq!(gid_in(file, "ds5"), None);
    }

    #[test]
    fn gamepad_and_sensors_are_covered_touchpad_and_jack_are_not() {
        let root = std::env::temp_dir().join(format!("ds5-hide-{}", std::process::id()));
        let hidraw = root.join("hidraw8/device");
        for (input, children) in [
            ("input12", vec!["event12", "js0"]),
            ("input13", vec!["event13", "js1"]),
            ("input14", vec!["event14", "mouse1"]),
            ("input15", vec!["event15"]),
        ] {
            for child in children {
                fs::create_dir_all(hidraw.join("input").join(input).join(child)).unwrap();
            }
        }
        fs::write(hidraw.join("uevent"), "HID_ID=0003:0000054C:00000CE6\n").unwrap();
        // Someone else's keyboard is never touched.
        fs::create_dir_all(root.join("hidraw1/device/input/input1/js9")).unwrap();
        fs::write(root.join("hidraw1/device/uevent"), "HID_ID=0003:0000046D:0000C52B\n").unwrap();
        let nodes = pad_nodes_in(&root, Path::new("/dev"));
        let devs: Vec<String> = nodes.iter().map(|n| n.dev.display().to_string()).collect();
        assert_eq!(devs, ["/dev/hidraw8", "/dev/input/event12", "/dev/input/js0", "/dev/input/event13", "/dev/input/js1"]);
        assert!(nodes[0].is_hidraw() && !nodes[1].is_hidraw());
        let pads = pads_of(nodes.clone());
        assert_eq!((pads.len(), pads[0].1.len()), (1, 5));
        assert_eq!(pads[0].0, hidraw.canonicalize().unwrap());
        assert_eq!(nodes[2].sys, hidraw.join("input/input12/js0"));
        fs::remove_dir_all(&root).ok();
    }
}
