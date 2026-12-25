//! `ds5-hide-helper <hide|show|status>`: hides the DualSense from other
//! programs, and brings it back. Runs as root, through `pkexec`.
//!
//! Three verbs and no path: the only nodes it touches are the ones it finds
//! itself in sysfs, by Sony's vendor/product ids. That is what keeps small
//! a program the polkit policy lets the active user run without a password.
//!
//! The two directions are not symmetric. Failing to hide leaves things as
//! they were; failing to show leaves the user without a controller. So a
//! hide that does not complete is undone, and showing does not depend on
//! udev doing its part.
//!
//! Permissions only stop who opens the pad from now on. A program that holds
//! it already (Steam, always) loses it when the kernel lets the pad go and
//! takes it again: see [`replug`].

use std::ffi::CString;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{chown, MetadataExt, PermissionsExt};
use std::path::Path;
use std::process::{Command, ExitCode, Stdio};
use std::thread;
use std::time::Duration;

use ds5::hide::{self, PadNode};

/// Compiled in: nothing this program obeys can be edited by the user.
const RULE_TEXT: &str = include_str!("../../../../udev/72-ds5-hide.rules");
const ACL: &[u8] = b"system.posix_acl_access\0";

/// The first one that exists, run with a clean environment.
fn run(programs: &[&str], args: &[&std::ffi::OsStr]) -> bool {
    let Some(program) = programs.iter().find(|p| Path::new(p).is_file()) else { return false };
    Command::new(program)
        .args(args)
        .env_clear()
        .env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

fn udevadm(args: &[&std::ffi::OsStr]) -> bool {
    run(&["/usr/bin/udevadm", "/bin/udevadm", "/sbin/udevadm"], args)
}

/// Re-applies the rules to exactly these devices. By path: the hidraw and
/// input devices have no `idVendor` attribute of their own to match on.
/// `add` makes the programs that wait for controllers look at them again,
/// `change` does not.
fn reapply_rules(nodes: &[PadNode], action: &str) {
    udevadm(&["control".as_ref(), "--reload".as_ref()]);
    if nodes.is_empty() {
        return;
    }
    let action = format!("--action={action}");
    let mut args: Vec<&std::ffi::OsStr> = vec!["trigger".as_ref(), action.as_ref()];
    args.extend(nodes.iter().map(|n| n.sys.as_os_str()));
    udevadm(&args);
    udevadm(&["settle".as_ref(), "--timeout=5".as_ref()]);
}

/// Has the kernel's driver let go of the pad and take it again, as if it had
/// been unplugged for a moment: every program holding it loses it. The link
/// itself (cable, dongle, Bluetooth) stays up. About a second.
fn replug(device: &Path) -> Result<(), String> {
    let gone = |e: std::io::Error| format!("religar o controle: {e}");
    let driver = device.join("driver").canonicalize().map_err(gone)?;
    let name = device.file_name().ok_or("religar o controle: sem nome")?;
    fs::write(driver.join("unbind"), name.as_bytes()).map_err(gone)?;
    // The driver asks the pad who it is, which may fail over the radio.
    for _ in 0..8 {
        if fs::write(driver.join("bind"), name.as_bytes()).is_ok() || device.join("driver").exists() {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(250));
    }
    Err("o controle não voltou depois de religado — desconecte-o e conecte de novo".into())
}

/// Takes the pads from the programs that hold them, except the one that
/// asked for this.
fn take_back() -> Result<(), String> {
    let ours = hide::lineage(std::process::id());
    let held = hide::pads().into_iter().filter(|(_, nodes)| !hide::holders(nodes, &ours).is_empty());
    let failed: Vec<String> = held.filter_map(|(device, _)| replug(&device).err()).collect();
    udevadm(&["settle".as_ref(), "--timeout=5".as_ref()]);
    if failed.is_empty() { Ok(()) } else { Err(failed.join("; ")) }
}

fn c_path(path: &Path) -> CString {
    CString::new(path.as_os_str().as_bytes()).expect("caminho sem NUL")
}

fn has_acl(path: &Path) -> bool {
    // SAFETY: two NUL-terminated strings; a null buffer asks for the size.
    unsafe { libc::getxattr(c_path(path).as_ptr(), ACL.as_ptr().cast(), std::ptr::null_mut(), 0) > 0 }
}

/// Owner, mode and no ACL. The ACL goes first: with one in place, `chmod`
/// would change its mask instead of the group's permissions.
fn set_access(path: &Path, gid: u32, mode: u32) -> std::io::Result<()> {
    // SAFETY: two NUL-terminated strings. Failing (no ACL) is fine.
    unsafe { libc::removexattr(c_path(path).as_ptr(), ACL.as_ptr().cast()) };
    chown(path, Some(0), Some(gid))?;
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
}

fn in_group(node: &PadNode, gid: u32) -> bool {
    fs::metadata(&node.dev).is_ok_and(|m| m.gid() == gid)
}

fn hide_pad() -> Result<(), String> {
    let gid = hide::group_gid().ok_or_else(|| format!("o grupo {} não existe — rode ./install.sh --hide", hide::GROUP))?;
    let rule = Path::new(hide::RULE);
    let write_rule = || -> std::io::Result<()> {
        fs::create_dir_all(rule.parent().expect("caminho absoluto"))?;
        fs::write(rule, RULE_TEXT)?;
        fs::set_permissions(rule, fs::Permissions::from_mode(0o644))
    };
    write_rule().map_err(|e| format!("{}: {e}", rule.display()))?;
    // The rule covers the pad when it reconnects. The nodes there now are
    // also changed by hand, so that does not depend on udev's timing.
    reapply_rules(&hide::pad_nodes(), "change");
    // With the rule in place the new nodes are born hidden.
    let taken = take_back();
    let mut failed: Vec<String> = hide::pad_nodes()
        .iter()
        .filter_map(|n| match set_access(&n.dev, gid, 0o660) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Some(format!("{}: {e}", n.dev.display())),
            _ => None,
        })
        .collect();
    failed.extend(taken.err());
    if failed.is_empty() {
        return Ok(());
    }
    let undone = if show_pad().is_ok() { "desfeito" } else { "e não foi possível desfazer" };
    Err(format!("não foi possível esconder ({undone}): {}", failed.join("; ")))
}

fn show_pad() -> Result<(), String> {
    let rule = Path::new(hide::RULE);
    match fs::remove_file(rule) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(format!("{}: {e}", rule.display())),
        _ => {}
    }
    let hidden = |gid: Option<u32>| -> Vec<PadNode> {
        hide::pad_nodes().into_iter().filter(|n| gid.is_some_and(|g| in_group(n, g))).collect()
    };
    let gid = hide::group_gid();
    let nodes = hidden(gid);
    // udev only sets a group a rule names, so nothing would take the node
    // out of ours: put the kernel's defaults back, then let the system's
    // own rules grant the user access again.
    let input = group("input");
    let mut failed = Vec::new();
    for node in &nodes {
        let (group, mode) = if node.is_hidraw() { (0, 0o600) } else { (input, 0o660) };
        if let Err(e) = set_access(&node.dev, group, mode) {
            failed.push(format!("{}: {e}", node.dev.display()));
        }
    }
    reapply_rules(&hide::pad_nodes(), "add");
    // And if they did not, the person who asked still gets their pad.
    if let Some(uid) = std::env::var("PKEXEC_UID").ok().and_then(|u| u.parse::<u32>().ok()).filter(|u| *u != 0) {
        for node in nodes.iter().filter(|n| !has_acl(&n.dev)) {
            let entry = format!("u:{uid}:rw");
            run(&["/usr/bin/setfacl", "/bin/setfacl"], &["-m".as_ref(), entry.as_ref(), node.dev.as_os_str()]);
        }
    }
    failed.extend(hidden(gid).iter().map(|n| format!("{} continua escondido", n.dev.display())));
    if failed.is_empty() { Ok(()) } else { Err(failed.join("; ")) }
}

fn group(name: &str) -> u32 {
    fs::read_to_string("/etc/group").ok().and_then(|text| hide::gid_in(&text, name)).unwrap_or(0)
}

fn status() {
    println!("regra: {}", if hide::armed() { "posta" } else { "ausente" });
    let gid = hide::group_gid();
    for node in hide::pad_nodes().into_iter().filter(|n| n.dev.exists()) {
        let state = if gid.is_some_and(|g| in_group(&node, g)) { "escondido" } else { "visível" };
        println!("  {}: {state}", node.dev.display());
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let verb = match args.as_slice() {
        [verb] if matches!(verb.as_str(), "hide" | "show" | "status") => verb.as_str(),
        _ => {
            eprintln!("uso: ds5-hide-helper <hide|show|status>");
            return ExitCode::from(2);
        }
    };
    if verb == "status" {
        status();
        return ExitCode::SUCCESS;
    }
    // SAFETY: only reads this process's credentials.
    if unsafe { libc::geteuid() } != 0 {
        eprintln!("precisa de root — este programa é chamado pelo pkexec");
        return ExitCode::FAILURE;
    }
    match if verb == "hide" { hide_pad() } else { show_pad() } {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rule_uses_the_group_the_code_checks() {
        assert!(RULE_TEXT.contains(&format!("GROUP=\"{}\"", hide::GROUP)));
    }
}
