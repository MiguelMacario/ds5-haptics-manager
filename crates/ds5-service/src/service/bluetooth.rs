//! Sound on a pad that is on the computer's own Bluetooth.

use std::path::PathBuf;
use std::sync::{Arc, MutexGuard};
use std::sync::atomic::Ordering;
use std::thread;
use std::time::Duration;

use ds5::haptics::Stream;
use ds5::{Link, Output};

use crate::bt_haptics::BtHaptics;
use crate::pipewire::Channel;

use super::Service;

impl Service {
    pub(super) fn bt_slot(&self) -> MutexGuard<'_, Option<BtHaptics>> {
        self.bt_haptics.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// The node of a pad connected that way.
    fn bluetooth_node(&self) -> Option<PathBuf> {
        let inner = self.lock();
        inner.active.as_ref().filter(|(_, link)| *link == Link::Bluetooth).map(|(n, _)| n.path.clone())
    }

    pub(super) fn on_bluetooth(&self) -> bool {
        self.bluetooth_node().is_some()
    }

    /// Starts, stops and reconfigures it to match the settings, the pad and
    /// the isolated app. Called with no lock held.
    pub(super) fn sync_bt_haptics(self: &Arc<Self>) {
        let mut slot = self.bt_slot();
        if self.stop.load(Ordering::SeqCst) {
            return;
        }
        let (enabled, strength) = {
            let inner = self.lock();
            let s = inner.settings.get();
            (s.bt_haptics_enabled, s.bt_haptics_strength)
        };
        let Some(path) = self.bluetooth_node().filter(|_| enabled) else {
            drop(slot.take());
            return;
        };
        let app = self.isolated_app();
        if let Some(running) = slot.as_ref().filter(|b| b.serves(&path, app.as_deref())) {
            running.set_strength(strength);
            return;
        }
        let fresh = slot.is_none();
        drop(slot.take());
        let weak = Arc::downgrade(self);
        // What drove the motors last keeps the sound from vibrating, until a
        // report that says nothing of them.
        let sounding = move || {
            if let Some(service) = weak.upgrade() {
                let mut inner = service.lock();
                inner.pad.keep_motors(false);
                let _ = inner.pad.send(&Output::default());
            }
        };
        match BtHaptics::start(&path, app, strength, sounding) {
            Ok(b) => {
                *slot = Some(b);
                drop(slot);
                if fresh {
                    self.event("Vibração pelo som ligada no Bluetooth");
                }
            }
            // Gone, or being plugged again: the monitor tries on its next turn.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                drop(slot);
                self.event(format!("Vibração pelo som no Bluetooth: {e}"));
            }
        }
    }

    pub(super) fn isolate_on_bluetooth(self: &Arc<Self>, app: &str) -> Result<(), String> {
        if !self.lock().settings.get().bt_haptics_enabled {
            return Err("Ligue antes a vibração pelo som no Bluetooth".into());
        }
        if !self.audio_lock().plays(app) {
            return Err(format!("Nenhuma saída de áudio encontrada para {app}"));
        }
        self.audio_lock().unlink_all();
        *self.isolated.lock().unwrap_or_else(|p| p.into_inner()) = Some(app.to_string());
        self.sync_bt_haptics();
        // The recording takes a moment to show up.
        for _ in 0..20 {
            thread::sleep(Duration::from_millis(100));
            if self.audio_lock().feed(app).is_some() {
                self.event(format!("Áudio isolado: {app} → controle, pelo Bluetooth"));
                return Ok(());
            }
        }
        let _ = self.restore_on_bluetooth();
        Err(format!("Não foi possível ligar {app} ao controle"))
    }

    pub(super) fn restore_on_bluetooth(self: &Arc<Self>) -> Result<(), String> {
        {
            let mut audio = self.audio_lock();
            *self.isolated.lock().unwrap_or_else(|p| p.into_inner()) = None;
            audio.release();
        }
        self.sync_bt_haptics();
        self.event("Todo o som do PC volta a vibrar");
        Ok(())
    }

    /// Games recreate their stream when they pause or change scenes.
    pub(super) fn keep_on_bluetooth(&self) {
        if self.bt_slot().is_none() {
            return;
        }
        let mut audio = self.audio_lock();
        // Re-checked under the lock: a restore may have happened meanwhile.
        let Some(app) = self.isolated_app() else { return };
        let linked = audio.feed(&app);
        drop(audio);
        if let Some(n) = linked.filter(|n| *n > 0) {
            self.event(format!("Áudio isolado: {app} religado ({n} ligações)"));
        }
    }

    pub(super) fn tone_on_bluetooth(&self, only: Option<Channel>) -> Result<(), String> {
        let (left, right) = (only != Some(Channel::Right), only != Some(Channel::Left));
        {
            let mut inner = self.lock();
            inner.pad.keep_motors(false);
            inner.pad.send(&Output::default()).map_err(|e| e.to_string())?;
        }
        let slot = self.bt_slot();
        let played = match slot.as_ref() {
            Some(running) => running.tone(left, right),
            None => {
                drop(slot);
                let path = self.bluetooth_node().ok_or("O controle saiu do Bluetooth")?;
                Stream::open(&path).and_then(|mut s| s.tone(left, right))
            }
        };
        played.map_err(|e| format!("O controle não aceitou o teste: {e}"))
    }
}
