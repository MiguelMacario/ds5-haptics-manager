//! Profiles: applied, saved, undone, and following the games.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread;
use std::time::Duration;

use ds5::dongle::{Config, Dongle};
use ds5::{Output, TriggerEffect};

use crate::auto_profile::{Act, Game, Watch};
use crate::dongle_copies::same_value;
use crate::games::Library;
use crate::profiles::{AudioTriggers, Profile};
use crate::steam;

use super::Service;
use super::dongle_config::{own_config, ProfileLoan, dongle_lock};

/// Between looks for a game that Steam opened: each reads all of `/proc`.
pub(super) const LOOK_FOR_GAME: Duration = Duration::from_secs(3);

impl Service {
    pub fn profile_names(&self) -> Vec<String> {
        self.lock().profiles.names()
    }

    /// What applying a saved profile changes.
    pub fn profile(&self, name: &str) -> Option<Profile> {
        let inner = self.lock();
        inner.profiles.contains(name).then(|| Profile::from_value(&inner.profiles.get(name), inner.settings.get()))
    }

    /// Saved profiles plus every installed Steam game, sorted.
    pub fn catalog(&self) -> Vec<(String, bool)> {
        let mut inner = self.lock();
        inner.profiles.load();
        let mut names = steam::game_names(&steam::default_roots());
        for saved in inner.profiles.names() {
            if !names.contains(&saved) {
                names.push(saved);
            }
        }
        names.sort_by_key(|n| n.to_lowercase());
        names.into_iter().map(|n| { let saved = inner.profiles.contains(&n); (n, saved) }).collect()
    }

    /// Re-reads the file first: the CLI may have created the profile after
    /// the app started.
    pub fn apply_profile(self: &Arc<Self>, name: &str) -> Result<(), String> {
        let mut inner = self.lock();
        inner.profiles.load();
        if !inner.profiles.contains(name) {
            return Err(format!("Este jogo não tem perfil salvo: {name}"));
        }
        let profile = Profile::from_value(&inner.profiles.get(name), inner.settings.get());
        inner.apply(&profile);
        inner.active_profile = Some(name.to_string());
        inner.event(format!("Perfil aplicado: {name}"));
        drop(inner);
        self.follow(&profile);
        Ok(())
    }

    /// What a profile that was just put on the controller changes elsewhere.
    fn follow(self: &Arc<Self>, profile: &Profile) {
        self.sync_audio();
        self.put_virtual(profile.virtual_mode);
        match self.put_profile_on_dongle(profile.dongle.as_ref()) {
            Ok(true) if profile.dongle.is_some() => self.event("Dongle ajustado para o perfil"),
            Ok(true) => self.event("Dongle: ajustes do perfil anterior desfeitos"),
            Ok(false) => {}
            Err(e) => self.event(format!("Dongle: não foi possível aplicar o perfil — {e}")),
        }
        // The profile may have brought its own gain.
        self.refresh_gain();
        self.invalidate_bridge();
        if profile.udp && !self.udp_running() {
            let _ = self.start_udp();
        }
    }

    /// Keeps a profile as given. The one in use changes on the controller too.
    pub fn store_profile(self: &Arc<Self>, name: &str, profile: &Profile) -> Result<(), String> {
        let name = name.trim();
        if name.is_empty() || name.len() > 256 {
            return Err("Nome de perfil inválido".into());
        }
        let mut inner = self.lock();
        let new = !inner.profiles.contains(name);
        inner.profiles.set(name, profile.to_value()).map_err(|e| e.to_string())?;
        if new {
            inner.event(format!("Perfil salvo: {name}"));
        }
        if inner.active_profile.as_deref() == Some(name) {
            inner.apply(profile);
            drop(inner);
            self.follow(profile);
        }
        Ok(())
    }

    /// The user's settings of the dongle, for a profile to keep.
    pub fn dongle_for_profile(&self) -> Result<Config, String> {
        let borrowed = self.borrowed();
        let loan = dongle_lock();
        let mut d = Dongle::open().map_err(|e| format!("Dongle: {e}"))?;
        let (_, config) = d.read_config().map_err(|e| format!("Dongle: {e}"))?;
        Ok(own_config(&loan, &borrowed.undo(&config)))
    }

    /// What is on the controller now, as a profile; not the dongle.
    pub fn profile_now(&self) -> Profile {
        let virtual_mode = Some(self.virtual_now());
        let inner = self.lock();
        let s = inner.effective();
        Profile {
            light: Some(inner.light()),
            triggers: Some((inner.left_preset.clone(), inner.right_preset.clone())),
            player_leds: Some(s.player_leds_enabled),
            audio: Some(AudioTriggers::of(&s)),
            virtual_mode,
            dongle: None,
            udp: true,
        }
    }

    pub fn delete_profile(self: &Arc<Self>, name: &str) -> Result<(), String> {
        let mut inner = self.lock();
        inner.profiles.delete(name).map_err(|e| e.to_string())?;
        inner.event(format!("Perfil excluído: {name}"));
        let active = inner.active_profile.as_deref() == Some(name);
        drop(inner);
        if active {
            // Nothing would be left to undo it with.
            self.restore_defaults();
        }
        Ok(())
    }

    /// Back to the user's own settings (the `restore` command). A profile
    /// that changed the dongle makes this take a dongle round trip.
    pub fn restore_defaults(self: &Arc<Self>) {
        if let Some(b) = self.bridge_slot().as_ref() {
            b.clear();
        }
        let mut inner = self.lock();
        inner.forget_profile();
        inner.take_back();
        inner.event("Perfil desfeito · valem os seus ajustes");
        drop(inner);
        self.sync_audio();
        self.put_virtual(None);
        match self.put_profile_on_dongle(None) {
            Ok(true) => {
                self.event("Dongle: ajustes do perfil desfeitos");
                self.refresh_gain();
            }
            Ok(false) => {}
            // Unplugged: its RAM went with it. Tried again on connection.
            Err(e) => self.event(format!("Dongle: os ajustes do perfil não foram desfeitos — {e}")),
        }
    }

    /// Swaps what the last profile changed in the dongle's RAM for
    /// `settings` (`None`: nothing). RAM only: a per-game profile must not
    /// wear the flash. Returns whether anything changed. Refresh the gain
    /// afterwards.
    pub(super) fn put_profile_on_dongle(&self, settings: Option<&Config>) -> Result<bool, String> {
        let borrowed = self.borrowed();
        let mut loan = dongle_lock();
        if settings.is_none() && loan.is_none() {
            return Ok(false);
        }
        let mut d = Dongle::open().map_err(|e| e.to_string())?;
        let (layout, config) = d.read_config().map_err(|e| e.to_string())?;
        let now = borrowed.undo(&config);
        let (wanted, next) = ProfileLoan::swap(&now, loan.as_ref(), settings, layout);
        let changed = wanted.iter().any(|(k, v)| !now.get(k).is_some_and(|n| same_value(*n, *v)));
        if changed {
            d.write_config(&wanted, false, false).map_err(|e| e.to_string())?;
        }
        *loan = next;
        Ok(changed)
    }

    /// What a game set through DSX is over: the profile's or the user's own
    /// lights and triggers again, motors stopped.
    pub(super) fn take_back_from_dsx(&self) {
        self.lock().take_back();
    }

    /// Follows the games that Steam opens and closes.
    pub(super) fn games_loop(self: Arc<Self>) {
        let own_triggers = Library::load(&self.assets.join("pcgamingwiki/games.json")).map(|l| l.with_own_triggers()).unwrap_or_default();
        let mut watch = Watch::default();
        loop {
            thread::sleep(LOOK_FOR_GAME);
            if self.stop.load(Ordering::SeqCst) {
                return; // nothing is applied while the app closes
            }
            // Turned off, a game that is open is let go as if it had closed.
            let on = self.lock().settings.get().auto_profiles;
            if !on && watch.game().is_none() {
                continue;
            }
            let running = on.then(|| self.game_now(watch.game())).flatten();
            let act = {
                let inner = self.lock();
                watch.look(running, inner.active_profile.as_deref(), |name| inner.profiles.contains(name))
            };
            match act {
                Act::Nothing => {}
                Act::Apply(name) => {
                    if let Err(e) = self.apply_profile(&name) {
                        self.event(e);
                    }
                }
                Act::Undo => self.restore_defaults(),
            }
            let owner = watch.game().filter(|g| g.appid.parse().is_ok_and(|id| own_triggers.contains(&id)));
            self.leave_triggers(watch.game().is_some(), owner);
        }
    }

    /// `known` spares reading Steam's files again for the same game.
    pub(super) fn game_now(&self, known: Option<&Game>) -> Option<Game> {
        let appid = steam::running_appid(std::path::Path::new("/proc"))?;
        if let Some(game) = known.filter(|g| g.appid == appid) {
            return Some(game.clone());
        }
        let name = steam::installed_games(&steam::default_roots()).remove(&appid)?;
        Some(Game { appid, name })
    }

    /// The triggers are the game's while it is open, unless a profile or the
    /// user says what they want of them.
    pub(super) fn leave_triggers(&self, playing: bool, owner: Option<&Game>) {
        let mut inner = self.lock();
        inner.triggers_by_hand &= playing;
        let wanted = owner.filter(|_| inner.may_leave_triggers()).map(|g| g.name.clone());
        if inner.triggers_of_game == wanted {
            return;
        }
        let given = wanted.is_some();
        if let Some(name) = &wanted {
            inner.event(format!("{name} controla os gatilhos; os seus voltam quando ele fechar"));
            // Nothing of ours stays under what the game does.
            let off = || Some(TriggerEffect::Off);
            let _ = inner.pad.send(&Output { left_trigger: off(), right_trigger: off(), ..Default::default() });
        }
        inner.triggers_of_game = wanted;
        if !given {
            let _ = inner.send_triggers();
        }
        drop(inner);
        self.invalidate_bridge();
    }
}
