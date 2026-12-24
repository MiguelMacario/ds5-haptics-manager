//! Why the controller's node exists but does not open, and what to do.
//!
//! Three known causes, with different fixes:
//! - **controller-manager's gate**: its daemon closes the node on purpose
//!   and leaves a marker per pad in `/run/controller-manager/gated`, named
//!   after `HID_UNIQ`;
//! - **this app** hid the pad and cannot get back in through `ds5-open`;
//! - otherwise, no udev rule gives the user access to the node.

use std::io::ErrorKind;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use ds5::hidraw::NodeState;
use ds5::{hide, Node};

pub const MARKER_DIR: &str = "/run/controller-manager/gated";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    ExternalGate,
    HiddenByUs,
    NoUdevRule,
}

/// A node that exists but does not open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Blocked {
    pub path: PathBuf,
    pub reason: Reason,
}

impl Blocked {
    pub fn cause(&self) -> &'static str {
        match self.reason {
            Reason::ExternalGate => "O gate do controller-manager está ligado e fechou o controle para os outros programas.",
            Reason::HiddenByUs => "O DualSense está escondido e este app não conseguiu abri-lo pelo ds5-open.",
            Reason::NoUdevRule => "Nenhuma regra udev dá ao seu usuário acesso ao controle.",
        }
    }

    pub fn fix(&self) -> &'static str {
        match self.reason {
            Reason::ExternalGate => "Desligue o gate no ícone do controller-manager. O modo Xbox 360 deste app não precisa dele.",
            Reason::HiddenByUs => "Desligue \"Esconder o DualSense\" em Controle, ou rode ./install.sh --hide de novo. Reiniciar o PC também desfaz.",
            Reason::NoUdevRule => "Instale o pacote steam-devices (ou game-devices-udev) e reconecte o controle.",
        }
    }
}

/// `None` = could not tell (the directory belongs to root).
fn marked(uniq: &str, marker_dir: &Path) -> Option<bool> {
    // It becomes a file name: never let a device choose a path.
    if uniq.is_empty() || uniq.contains('/') || uniq.starts_with('.') {
        return Some(false);
    }
    match std::fs::symlink_metadata(marker_dir.join(uniq)) {
        Ok(_) => Some(true),
        Err(e) if e.kind() == ErrorKind::PermissionDenied => None,
        Err(_) => Some(false),
    }
}

fn reason(uniq: &str, marker_dir: &Path, hidden_by_us: bool) -> Reason {
    if hidden_by_us {
        return Reason::HiddenByUs;
    }
    match marked(uniq, marker_dir) {
        // Unreadable is the normal case while the gate is in use, and the
        // node *is* closed: together they mean the gate.
        Some(true) | None => Reason::ExternalGate,
        Some(false) => Reason::NoUdevRule,
    }
}

/// The first blocked node of a probe, explained. Nothing while another
/// node of the pad works.
pub fn explain(nodes: &[(Node, NodeState)]) -> Option<Blocked> {
    if nodes.iter().any(|(_, s)| *s == NodeState::Flowing) {
        return None;
    }
    let (node, _) = nodes.iter().find(|(_, s)| *s == NodeState::Blocked)?;
    let group = hide::group_gid();
    let ours = group.is_some() && std::fs::metadata(&node.path).ok().map(|m| m.gid()) == group;
    Some(Blocked { path: node.path.clone(), reason: reason(&node.uniq, Path::new(MARKER_DIR), ours) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    const UNIQ: &str = "aa:bb:cc:dd:ee:ff";

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ds5-gate-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn a_marker_for_this_pad_means_the_external_gate() {
        let d = dir("marker");
        std::fs::write(d.join(UNIQ), "").unwrap();
        assert_eq!(reason(UNIQ, &d, false), Reason::ExternalGate);
        // Another pad's marker says nothing about this one.
        assert_eq!(reason("11:22:33:44:55:66", &d, false), Reason::NoUdevRule);
    }

    #[test]
    fn no_gate_installed_means_a_missing_rule() {
        assert_eq!(reason(UNIQ, Path::new("/nao/existe"), false), Reason::NoUdevRule);
    }

    #[test]
    fn an_unreadable_marker_dir_counts_as_the_gate() {
        // SAFETY: only reads the credentials. Root reads everything.
        if unsafe { libc::geteuid() } == 0 {
            return;
        }
        let d = dir("closed");
        std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o000)).unwrap();
        assert_eq!(reason(UNIQ, &d, false), Reason::ExternalGate);
        std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o700)).unwrap();
    }

    #[test]
    fn our_own_hiding_comes_first() {
        assert_eq!(reason(UNIQ, Path::new("/nao/existe"), true), Reason::HiddenByUs);
    }

    #[test]
    fn a_uniq_never_escapes_the_marker_dir() {
        let d = dir("escape");
        assert_eq!(marked("../../etc/passwd", &d), Some(false));
        assert_eq!(marked("", &d), Some(false));
    }

    #[test]
    fn a_working_node_needs_no_explanation() {
        let node = |p: &str| Node { path: p.into(), bus: ds5::Bus::Usb, product: ds5::DS5_PID, name: String::new(), phys: String::new(), uniq: UNIQ.into() };
        let blocked = (node("/dev/nao-existe-1"), NodeState::Blocked);
        assert!(explain(&[blocked.clone(), (node("/dev/nao-existe-2"), NodeState::Flowing)]).is_none());
        assert!(explain(&[(node("/dev/nao-existe-2"), NodeState::Silent)]).is_none());
        assert_eq!(explain(&[blocked]).unwrap().path, PathBuf::from("/dev/nao-existe-1"));
    }
}
