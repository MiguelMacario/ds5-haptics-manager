//! The service with a file as its controller, and its rules.

use std::path::PathBuf;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use ds5::dongle::{Config, Layout};
use ds5::hidraw::NodeState;
use ds5::output::scale_color;
use ds5::{DualSense, Link, Node, Output, PlayerLeds, Side, TriggerEffect, presets};

use crate::bridge::Bridge;
use crate::dsp::haptics::{Anchor, Loan, Memory, Values};
use crate::pipewire::Role;
use crate::profiles::{AudioTriggers, Profile, ProfileStore};
use crate::settings::{Settings, SettingsStore};

use super::analysis::{memory_of, store_memory, trigger_config};
use super::dongle_config::ProfileLoan;
use super::links::{keeps_motors, look};
use super::routing::needs_mix;
use super::state::{light_color, light_in_use};
use super::udp::BridgeTarget;
use super::{Inner, Service};

#[test]
fn the_gain_memory_survives_the_settings() {
    let loan = Loan { user: Values { gain: 130.0, cutoff: 80.0 }, ours: Values { gain: 180.0, cutoff: 80.0 } };
    let memory = Memory { anchor: Some(Anchor { loudness: 0.1, gain: 130.0 }), loan: Some(loan) };
    let mut s = Settings::default();
    store_memory(&mut s, memory);
    assert_eq!(memory_of(&Settings::from_value(&s.to_value())), memory);
    // The Python app saves no cutoff: that is not a loan of ours.
    s.haptic_user_cutoff = None;
    assert_eq!(memory_of(&s).loan, None);
}

fn node(path: &str) -> Node {
    Node { path: path.into(), bus: ds5::Bus::Usb, product: ds5::DS5_PID, name: String::new(), phys: String::new(), uniq: String::new() }
}

/// A service whose controller is a file, with a game driving it through
/// a real bridge: motors on, second player's LEDs, a held trigger.
/// Returns what `hand_back` writes, one report after the other.
fn written_by(name: &str, hand_back: impl FnOnce(&Arc<Service>)) -> Vec<Vec<u8>> {
    let dir = std::env::temp_dir().join(format!("ds5-service-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let reports = dir.join("hidraw");
    let pad = DualSense::attached(node("/dev/hidraw9"), std::fs::File::create(&reports).unwrap().into());
    let inner = Inner::new(pad, SettingsStore::at(dir.join("settings.json")), ProfileStore::at(dir.join("rules.json")), dir.clone());
    let service = Arc::new(Service::around(inner, dir.clone()));
    let port = std::net::UdpSocket::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    *service.bridge_slot() = Some(Bridge::start("127.0.0.1", port, Arc::new(BridgeTarget(Arc::downgrade(&service)))).unwrap());
    let game = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let packet = br#"{"instructions":[{"type":5,"parameters":[0,200,10]},{"type":3,"parameters":[0,2]},{"type":1,"parameters":[0,2,13,0,8]}]}"#;
    game.send_to(packet, ("127.0.0.1", port)).unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    while service.udp_stats().applied < 3 && std::time::Instant::now() < deadline {
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(service.udp_stats().applied, 3);
    let before = std::fs::metadata(&reports).unwrap().len() as usize;
    hand_back(&service);
    let written = std::fs::read(&reports).unwrap()[before..].to_vec();
    drop(service);
    std::fs::remove_dir_all(&dir).unwrap();
    written.chunks(Output::default().usb_report().len()).map(<[u8]>::to_vec).collect()
}

#[test]
fn nothing_a_dsx_game_set_outlives_it() {
    let s = Settings::default();
    let trigger = Some(presets::resolve(presets::DEFAULT));
    let expected: Vec<Vec<u8>> = [
        Output { rumble: Some((0, 0)), ..Default::default() },
        Output { lightbar: Some(light_color(light_in_use(None, &s))), ..Default::default() },
        Output { player_leds: Some(PlayerLeds::Player(1)), ..Default::default() },
        Output { left_trigger: trigger.clone(), right_trigger: trigger, ..Default::default() },
    ]
    .iter()
    .map(|o| o.usb_report().to_vec())
    .collect();
    assert!(written_by("reset", |s| s.take_back_from_dsx()) == expected, "DSX reset");
    assert!(written_by("restore", |s| s.restore_defaults()) == expected, "profile undone");
    assert!(written_by("off", |s| s.stop_udp()) == expected, "bridge turned off");
}

#[test]
fn the_motors_are_left_on_only_where_that_silences_nothing() {
    let cable = |writing, sound| keeps_motors(Link::Cable, None, writing, || sound);
    assert!(cable(true, Some(false)));
    assert!(!cable(true, Some(true)), "a game with haptics of its own");
    assert!(!cable(true, None), "PipeWire did not say");
    assert!(!keeps_motors(Link::Cable, None, false, || panic!("not worth asking")));
    let other = |link, dongle| keeps_motors(link, dongle, true, || panic!("not worth asking"));
    assert!(other(Link::Bluetooth, None) && other(Link::Dongle, Some(true)));
    assert!(!other(Link::Dongle, Some(false)) && !other(Link::Dongle, None));
}

#[test]
fn the_live_pad_decides_the_link() {
    let link = |n: &Node| if n.path.ends_with("hidraw1") { Link::Dongle } else { Link::Cable };
    let (dongle, cable) = (node("/dev/hidraw1"), node("/dev/hidraw2"));
    let seen = |a, b, current: Option<&str>| look(&[(dongle.clone(), a), (cable.clone(), b)], current.map(std::path::Path::new), link);

    // Dongle plugged in, pad on the cable: it is the cable that counts.
    let s = seen(NodeState::Silent, NodeState::Flowing, Some("/dev/hidraw1"));
    assert_eq!((s.active.unwrap().1, s.dongle_idle), (Link::Cable, false));
    let s = seen(NodeState::Flowing, NodeState::Absent, None);
    assert_eq!(s.active.unwrap().1, Link::Dongle);
    // Two live pads: no jumping between them.
    let s = seen(NodeState::Flowing, NodeState::Flowing, Some("/dev/hidraw2"));
    assert_eq!(s.active.unwrap().1, Link::Cable);
    // Nobody home, but the dongle is there.
    let s = seen(NodeState::Silent, NodeState::Absent, None);
    assert!(s.active.is_none() && s.dongle_idle);
    let s = look(&[(cable.clone(), NodeState::Silent)], None, link);
    assert!(!s.dongle_idle);
}

#[test]
fn the_profile_colour_survives_a_reconnection() {
    let s = Settings { lightbar_color: [1, 2, 3], ..Default::default() };
    assert_eq!(light_in_use(None, &s).0, [1, 2, 3]);
    let profile = light_in_use(Some(([200, 100, 0], 50, true)), &s);
    assert_eq!(light_color(profile), scale_color((200, 100, 0), 127));
    assert_eq!(light_color((profile.0, 50, false)), (0, 0, 0));
}

fn dongle_with(changes: &[(&str, f64)]) -> Config {
    let mut c = Layout::V3.defaults();
    c.extend(changes.iter().map(|(k, v)| (k.to_string(), *v)));
    c
}

#[test]
fn a_profile_gives_back_only_what_it_changed_on_the_dongle() {
    let own = dongle_with(&[("haptics_gain", 1.3), ("trigger_reduce", 2.0)]);
    let a = dongle_with(&[("haptics_gain", 1.8), ("trigger_reduce", 2.0)]);
    let (with_a, loan) = ProfileLoan::swap(&own, None, Some(&a), Layout::V3);
    assert_eq!(with_a["haptics_gain"], 1.8);
    let loan = loan.unwrap();
    assert_eq!(loan.ours.len(), 1);
    // The gain comes back from the dongle as an f32.
    let mut read = with_a.clone();
    read.insert("haptics_gain".into(), 1.8f32 as f64);
    read.insert("trigger_reduce".into(), 5.0); // changed meanwhile
    let back = ProfileLoan::swap(&read, Some(&loan), None, Layout::V3);
    assert_eq!(back, (dongle_with(&[("haptics_gain", 1.3), ("trigger_reduce", 5.0)]), None));
    // Straight to another profile: what it borrows is still the user's.
    let b = dongle_with(&[("haptics_gain", 1.5), ("trigger_reduce", 2.0)]);
    let (_, next) = ProfileLoan::swap(&with_a, Some(&loan), Some(&b), Layout::V3);
    assert_eq!(next.unwrap().before["haptics_gain"], 1.3);
    // The same as the user has: nothing to give back.
    assert_eq!(ProfileLoan::swap(&own, None, Some(&own), Layout::V3).1, None);
}

#[test]
fn a_dongle_that_restarted_owes_nothing() {
    let own = dongle_with(&[("haptics_gain", 1.3)]);
    let (_, loan) = ProfileLoan::swap(&own, None, Some(&dongle_with(&[("haptics_gain", 1.8)])), Layout::V3);
    assert_eq!(loan.unwrap().undo(&own), own);
}

fn inner(name: &str) -> (Inner, PathBuf) {
    let dir = std::env::temp_dir().join(format!("ds5-inner-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let pad = DualSense::attached(node("/dev/hidraw9"), std::fs::File::create(dir.join("hidraw")).unwrap().into());
    (Inner::new(pad, SettingsStore::at(dir.join("settings.json")), ProfileStore::at(dir.join("rules.json")), dir.clone()), dir)
}

#[test]
fn a_profile_lies_over_the_settings_and_leaves_them_as_they_were() {
    let (mut inner, dir) = inner("overlay");
    inner.settings.update(|s| s.left_trigger = "soft".into()).unwrap();
    inner.forget_profile();
    let own = inner.settings.get().clone();
    let audio = AudioTriggers { enabled: true, target: "r2".into(), ..AudioTriggers::of(&own) };
    inner.apply(&Profile { player_leds: Some(false), audio: Some(audio), triggers: Some(("off".into(), "hard".into())), ..Default::default() });
    let now = inner.effective();
    assert!(now.audio_triggers_enabled && now.audio_dsp_enabled && !now.player_leds_enabled);
    assert_eq!((now.audio_triggers_target.as_str(), inner.right_preset.as_str()), ("r2", "hard"));
    assert_eq!(inner.settings.get(), &own);
    inner.forget_profile();
    assert_eq!((inner.effective(), inner.left_preset.as_str()), (own, "soft"));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_game_has_the_triggers_until_someone_wants_them() {
    let (mut inner, dir) = inner("triggers");
    inner.left_preset = "hard".into();
    assert!(inner.may_leave_triggers(), "the user's presets wait");
    inner.triggers_of_game = Some("Jogo".into());
    assert_eq!(inner.at_rest(Side::Left), TriggerEffect::Off);
    // A profile that asks something of them counts more than the game.
    inner.active_profile = Some("Jogo".into());
    assert!(!inner.may_leave_triggers());
    inner.left_preset = "off".into();
    assert!(inner.may_leave_triggers(), "it asks nothing");
    inner.take_triggers();
    assert!(inner.triggers_of_game.is_none() && !inner.may_leave_triggers());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_profile_in_use_changes_on_the_controller_when_edited() {
    let (inner, dir) = inner("edit");
    let service = Arc::new(Service::around(inner, dir.clone()));
    let reports = || std::fs::metadata(dir.join("hidraw")).unwrap().len();
    let own = service.lock().settings.get().clone();
    let mut p = Profile { light: Some(([1, 2, 3], 50, true)), ..Profile::default() };
    service.store_profile("Jogo", &p).unwrap();
    assert_eq!((reports(), service.profile("Jogo").unwrap().light), (0, p.light), "only kept: it is not in use");
    service.apply_profile("Jogo").unwrap();
    let applied = reports();
    p.light = Some(([9, 9, 9], 50, true));
    p.triggers = Some(("off".into(), "hard".into()));
    service.store_profile("Jogo", &p).unwrap();
    assert!(reports() > applied);
    let inner = service.lock();
    assert_eq!((inner.light(), inner.right_preset.as_str()), (([9, 9, 9], 50, true), "hard"));
    assert_eq!(inner.settings.get(), &own, "the user's own stay");
    drop(inner);
    assert!(service.store_profile("  ", &p).is_err());
    drop(service);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_battery_is_followed_from_low_to_charged() {
    let (mut inner, dir) = inner("battery");
    // No popups on the desktop of whoever runs the tests.
    inner.settings.update(|s| s.notify_battery = false).unwrap();
    for (level, status) in [(35, "Discharging"), (25, "Discharging"), (15, "Discharging"), (15, "Charging"), (100, "Full"), (100, "Full")] {
        inner.update_battery(Some((level, status.into())));
    }
    let said: Vec<String> = inner.events.since(0).into_iter().map(|e| e.line.split_once("] ").unwrap().1.to_string()).collect();
    assert_eq!(said, ["Bateria baixa: 25%", "Bateria baixa: 15%", "Bateria carregada"]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_target_setting_picks_the_triggers() {
    let on = |target: &str| trigger_config(&Settings { audio_triggers_enabled: true, audio_triggers_target: target.into(), ..Default::default() }).map(|c| (c.left, c.right));
    assert_eq!((on("l2"), on("r2"), on("both")), (Some((true, false)), Some((false, true)), Some((true, true))));
    assert!(trigger_config(&Settings::default()).is_none());
}

#[test]
fn mix_fixes_every_mismatch_and_nothing_else() {
    // A reflash leaves mode 2: the AUX2/3 loopback is silent whatever the role.
    assert!(needs_mix(2, Role::Speaker, true));
    assert!(needs_mix(2, Role::Haptics, false));
    assert!(!needs_mix(2, Role::Speaker, false));
    // Mode 0 ignores AUX0/1.
    assert!(needs_mix(0, Role::Speaker, false));
    assert!(!needs_mix(0, Role::Haptics, true));
    // Mix works for everything.
    assert!(!needs_mix(1, Role::Speaker, true));
    assert!(!needs_mix(1, Role::Haptics, true));
}
