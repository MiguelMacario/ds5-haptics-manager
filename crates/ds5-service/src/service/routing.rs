//! Where the sound goes: outputs, channels and isolated apps.

use std::sync::{Arc, MutexGuard};

use ds5::dongle::{Config, Dongle};
use ds5::dongle;

use crate::audio_setup::{Level, Setup};
use crate::dongle_copies::AUTO_HAPTICS;
use crate::pipewire::{PipeWire, Role, Sink};
use crate::{audio_setup, pipewire};

use super::dongle_config::dongle_lock;
use super::{AudioInfo, Service};

impl Service {
    pub(super) fn audio_lock(&self) -> MutexGuard<'_, PipeWire> {
        self.audio.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Dongle sinks, the one in use, the apps producing audio, and the role.
    pub fn audio_info(&self) -> AudioInfo {
        let (preferred, role) = {
            let inner = self.lock();
            let s = inner.settings.get();
            (s.dongle_sink_id, Role::parse(&s.audio_role).unwrap_or(Role::Speaker))
        };
        let pw = self.audio_lock();
        let sinks = pw.dongle_sinks();
        let current = pw.pick_sink(preferred);
        AudioInfo { sinks, current, apps: pw.audio_nodes(), role }
    }

    /// Whether PipeWire is set up to carry sound to the controller. Only
    /// looks; runs a handful of commands.
    pub fn audio_setup(&self) -> audio_setup::Report {
        Setup::default().check(self.isolated_app().as_deref())
    }

    /// Sets up what [`audio_setup`](Self::audio_setup) finds wrong. Blocks
    /// for up to a minute, so it does not hold the audio lock: the monitor
    /// thread needs it to keep an isolated app linked.
    pub fn repair_audio_setup(&self) -> Result<String, String> {
        self.event("Configurando o PipeWire para o controle");
        let report = Setup::default().repair(self.isolated_app().as_deref()).inspect_err(|e| self.event(format!("PipeWire: {e}")))?;
        // The outputs are new nodes, and the loopback's presence decides how
        // the dongle has to be set.
        self.restart_capture();
        self.align_dongle_with_role();
        let done = report.summary().to_string();
        let result = match report.worst().filter(|_| matches!(report.level(), Level::Attention | Level::Problem)) {
            Some(check) => Err(format!("{}: {}", check.item.label(), check.detail)),
            None => Ok(done),
        };
        self.event(format!("PipeWire: {}", result.as_ref().unwrap_or_else(|e| e)));
        result
    }

    pub fn set_sink(&self, id: u32) -> Result<(), String> {
        if !self.audio_lock().dongle_sinks().iter().any(|s| s.id == id) {
            return Err("Esse dispositivo não está mais presente".into());
        }
        self.lock().settings.update(|s| s.dongle_sink_id = Some(id as i64)).map_err(|e| e.to_string())?;
        self.restart_capture();
        Ok(())
    }

    pub fn set_role(self: &Arc<Self>, role: Role) -> Result<(), String> {
        self.lock()
            .settings
            .update(|s| {
                s.audio_role = role.as_str().into();
                s.settle_analysis();
            })
            .map_err(|e| e.to_string())?;
        self.event(format!("Canais do dongle: {}", if role == Role::Haptics { "AUX2/AUX3 (vibração)" } else { "AUX0/AUX1 (alto-falante)" }));
        // First: the gain must be back to the user's before the dongle's
        // configuration is written to flash.
        self.sync_audio();
        self.align_dongle_with_role();
        // An isolated app keeps its links on the old pair otherwise (the
        // speaker pair kept playing out loud after switching to haptics).
        if let Some(app) = self.isolated_app() {
            self.isolate_app(&app)?;
        }
        Ok(())
    }

    pub(super) fn current_sink(&self) -> Result<(Sink, Role), String> {
        let (preferred, role) = {
            let inner = self.lock();
            let s = inner.settings.get();
            (s.dongle_sink_id, Role::parse(&s.audio_role).unwrap_or(Role::Speaker))
        };
        let sink = self.audio_lock().pick_sink(preferred).ok_or("Nenhum dongle de áudio encontrado (ds5_dongle_sink)")?;
        Ok((sink, role))
    }

    /// Only this app's audio goes to the controller.
    pub fn isolate_app(self: &Arc<Self>, app: &str) -> Result<(), String> {
        if self.on_bluetooth() {
            return self.isolate_on_bluetooth(app);
        }
        let (sink, role) = self.current_sink()?;
        let linked = {
            let mut audio = self.audio_lock();
            let linked = audio.isolate(app, &sink, role);
            if linked.is_ok() {
                *self.isolated.lock().unwrap_or_else(|p| p.into_inner()) = Some(app.to_string());
            }
            linked
        }
        .inspect_err(|e| self.event(format!("Isolar {app}: {e}")))?;
        let pair = sink.pair(role);
        self.event(format!("Áudio isolado: {app} → {}/{} ({linked} ligações)", pair.0, pair.1));
        Ok(())
    }

    /// Back to the global loopback.
    pub fn restore_audio(self: &Arc<Self>) -> Result<(), String> {
        if self.on_bluetooth() {
            return self.restore_on_bluetooth();
        }
        // Under the audio lock, like `keep_isolation`: otherwise a check
        // that read "isolated" a moment earlier stopped the loopback right
        // after it was restored.
        let ok = {
            let mut audio = self.audio_lock();
            *self.isolated.lock().unwrap_or_else(|p| p.into_inner()) = None;
            audio.restore_global()
        };
        self.event(if ok { "Todo o som do PC volta a vibrar" } else { "Não foi possível religar o som do PC no controle" });
        if ok { Ok(()) } else { Err("O serviço ds5-haptics-loopback não iniciou".into()) }
    }

    /// A 60 Hz tone straight into the role's pair (blocks ~1.2 s).
    pub fn test_tone(&self, only: Option<pipewire::Channel>) -> Result<(), String> {
        if self.on_bluetooth() {
            return self.tone_on_bluetooth(only);
        }
        let (sink, role) = self.current_sink()?;
        if self.audio_lock().play_tone(&sink, role, only) {
            Ok(())
        } else {
            Err("pw-cat não conseguiu tocar o tom".into())
        }
    }

    /// The dongle must derive vibration from the pair the audio goes to:
    /// `speaker` (AUX0/1) needs mode 1 or 2, `haptics` (AUX2/3) needs 0 or 1
    /// -- and the global DS5Dongle loopback always feeds AUX2/3. A firmware
    /// reflash resets the dongle to mode 2, which silences that loopback
    /// whatever the role. Mode 1 (Mix) satisfies every case, so that is
    /// what a mismatch is set to, with an event saying so.
    pub fn align_dongle_with_role(&self) {
        let role = Role::parse(&self.lock().settings.get().audio_role).unwrap_or(Role::Speaker);
        let loopback = self.audio_lock().loopback_unit_present();
        let borrowed = self.borrowed();
        let suggest = 1.0;
        let (mode, written) = {
            let mut loan = dongle_lock();
            let Ok(mut d) = Dongle::open() else { return };
            let Ok((layout, config)) = d.read_config() else { return };
            let mode_of = |c: &Config| c.get(AUTO_HAPTICS).copied().unwrap_or(2.0) as u8;
            let mode = mode_of(&config);
            if !needs_mix(mode, role, loopback) {
                return;
            }
            let mut now = borrowed.undo(&config);
            now.insert(AUTO_HAPTICS.into(), suggest);
            // The flash gets the user's configuration, never a profile's:
            // that one goes back to the RAM afterwards.
            let mut own = loan.as_ref().map_or_else(|| now.clone(), |l| l.undo(&borrowed.undo(&config)));
            let own_too = needs_mix(mode_of(&own), role, loopback);
            let mut written = Ok(());
            if own_too || loan.is_none() {
                own.insert(AUTO_HAPTICS.into(), suggest);
                written = d.write_config(&dongle::clamp(&own, layout), true, false);
            }
            if loan.is_some() && written.is_ok() {
                written = d.write_config(&dongle::clamp(&now, layout), false, false);
            }
            if let Some(l) = loan.as_mut().filter(|_| written.is_ok()) {
                l.note(AUTO_HAPTICS, own.get(AUTO_HAPTICS).copied().unwrap_or(suggest), suggest);
            }
            (mode, written)
        };
        self.refresh_gain();
        match written {
            Ok(()) => self.event(format!(
                "Dongle: vibração pelo som mudou de \"{}\" para \"Mista\", para funcionar com os canais em uso",
                if mode == 0 { "Desligada" } else { "Só pelo som" }
            )),
            Err(e) => self.event(format!("Dongle: não foi possível ajustar a vibração pelo som — {e}")),
        }
    }

    /// The app currently isolated, if any.
    pub fn isolated_app(&self) -> Option<String> {
        self.isolated.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    /// Re-links an isolated app whose stream was recreated and keeps the
    /// global loopback off while the isolation lasts.
    pub(super) fn keep_isolation(&self) {
        if self.isolated_app().is_none() {
            return;
        }
        if self.on_bluetooth() {
            return self.keep_on_bluetooth();
        }
        let Ok((sink, role)) = self.current_sink() else { return };
        let mut audio = self.audio_lock();
        // Re-checked under the lock: a restore may have happened meanwhile.
        let Some(app) = self.isolated_app() else { return };
        let relinked = audio.keep_isolated(&app, &sink, role);
        drop(audio);
        if let Some(n) = relinked {
            if n > 0 {
                self.event(format!("Áudio isolado: {app} religado ({n} ligações)"));
            }
        }
    }
}

/// Whether `auto_haptics_enable` must change to Mix (1) for the audio to
/// reach the actuators.
pub(super) fn needs_mix(mode: u8, role: Role, loopback_installed: bool) -> bool {
    match mode {
        2 => loopback_installed || role == Role::Haptics,
        0 => role == Role::Speaker,
        _ => false,
    }
}
