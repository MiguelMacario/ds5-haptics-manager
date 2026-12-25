//! The audio analysis: triggers that react to sound and the automatic gain.

use std::sync::atomic::Ordering;
use std::sync::{Arc, MutexGuard, TryLockError, Weak};

use ds5::dongle::Config;
use ds5::{Output, Side, TriggerEffect};

use crate::dsp::capture::Target;
use crate::dsp::engine::Engine;
use crate::dsp::haptics::{Anchor, HapticGain, Loan, Memory, Values};
use crate::dsp::triggers::Outcome;
use crate::dsp::{engine, haptics, triggers};
use crate::pipewire::Role;
use crate::profiles::AudioTriggers;
use crate::settings::Settings;

use super::dongle_config::DongleRam;
use super::{AudioStatus, Busy, Service};

impl Service {
    /// Starts, stops and reconfigures the analysis to match the settings.
    pub(super) fn sync_audio(self: &Arc<Self>) {
        let mut slot = self.engine.lock().unwrap_or_else(|p| p.into_inner());
        if self.stop.load(Ordering::SeqCst) {
            return;
        }
        let s = self.lock().effective();
        let role = Role::parse(&s.audio_role).unwrap_or(Role::Speaker);
        let gain = self.sync_gain(&s, role);
        if !s.audio_dsp_enabled {
            // Dropped with no other lock held: its threads call back here.
            drop(slot.take());
            return;
        }
        let config = engine::Config { role, triggers: trigger_config(&s), gain };
        match slot.as_ref() {
            Some(engine) => engine.configure(config),
            None => *slot = Some(Engine::start(Arc::new(AudioHost(Arc::downgrade(self))), config)),
        }
    }

    pub(super) fn gain_slot(&self) -> MutexGuard<'_, Option<Arc<HapticGain>>> {
        self.gain.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub(super) fn sync_gain(self: &Arc<Self>, s: &Settings, role: Role) -> Option<Arc<HapticGain>> {
        // The firmware applies this gain only to what comes from AUX0/1.
        if s.audio_dsp_enabled && s.auto_haptic_gain_enabled && role == Role::Speaker {
            let mut slot = self.gain_slot();
            let weak = Arc::downgrade(self);
            let save = move |memory: Memory| {
                if let Some(service) = weak.upgrade() {
                    let saved = service.lock().settings.update(|s| store_memory(s, memory));
                    if let Err(e) = saved {
                        service.event(format!("Ganho automático: não foi possível salvar — {e}"));
                    }
                }
            };
            return Some(slot.get_or_insert_with(|| Arc::new(HapticGain::start(Arc::new(DongleRam), memory_of(s), save))).clone());
        }
        self.stop_gain();
        None
    }

    pub(super) fn stop_gain(&self) {
        let taken = self.gain_slot().take();
        if let Some(gain) = taken {
            match gain.stop() {
                Ok(()) => self.event("Ganho automático desligado · os valores do dongle são os seus"),
                Err(e) => self.event(format!("Ganho automático: {e}")),
            }
        }
    }

    pub(super) fn refresh_gain(&self) {
        let gain = self.gain_slot().clone();
        if let Some(gain) = gain {
            gain.refresh();
        }
    }

    /// Gives back the gain a killed run left on the dongle. Quiet when the
    /// dongle is away: tried again when it connects.
    pub(super) fn settle_loan(&self) {
        if self.gain_slot().is_some() {
            return; // it settles its own
        }
        let Some(loan) = memory_of(self.lock().settings.get()).loan else { return };
        if haptics::pay_back(&DongleRam, &loan).is_ok() {
            let _ = self.lock().settings.update(|s| store_memory(s, Memory { loan: None, ..memory_of(s) }));
            self.event("Dongle: ganho da sessão anterior devolvido");
        }
    }

    /// What the automatic gain has on the dongle, to keep it out of
    /// anything the user reads or saves. Get it **before** [`DONGLE`].
    pub(super) fn borrowed(&self) -> Borrowed {
        match self.gain_slot().clone() {
            Some(gain) => Borrowed::Live(gain),
            None => Borrowed::Left(memory_of(self.lock().settings.get()).loan),
        }
    }

    /// The dongle showed up while the analysis was on the computer's output.
    pub(super) fn follow_dongle(&self) {
        let waiting = self.engine.try_lock().is_ok_and(|e| e.as_ref().is_some_and(|e| !e.from_dongle()));
        if waiting && self.current_sink().is_ok() {
            self.restart_capture();
        }
    }

    pub(super) fn restart_capture(&self) {
        if let Some(engine) = self.engine.lock().unwrap_or_else(|p| p.into_inner()).as_ref() {
            engine.restart_capture();
        }
    }

    /// `None` with the analysis off. Never waits: the UI thread asks.
    pub fn audio_status(&self) -> Result<Option<AudioStatus>, Busy> {
        let slot = match self.engine.try_lock() {
            Ok(slot) => slot,
            Err(TryLockError::Poisoned(p)) => p.into_inner(),
            Err(TryLockError::WouldBlock) => return Err(Busy),
        };
        let gain = self.gain_slot().clone();
        Ok(slot.as_ref().map(|e| AudioStatus { engine: e.status(), gain: gain.map(|g| g.status()) }))
    }

    /// Changes the `audio_*` settings and applies them. The analysis
    /// follows whatever uses it. May take a moment.
    pub fn change_audio(self: &Arc<Self>, change: impl FnOnce(&mut Settings)) -> Result<(), String> {
        {
            let mut inner = self.lock();
            let mut triggers = false;
            let changed = inner.settings.update(|s| {
                let before = AudioTriggers::of(s);
                change(s);
                triggers = before != AudioTriggers::of(s);
                s.settle_analysis();
            });
            changed.map_err(|e| e.to_string())?;
            // Chosen by hand now: it replaces the profile's.
            if triggers || inner.overlay.audio.is_some() {
                inner.overlay.audio = None;
                inner.take_triggers();
            }
        }
        self.sync_audio();
        self.sync_bt_haptics();
        Ok(())
    }
}

pub(super) fn trigger_config(s: &Settings) -> Option<triggers::Config> {
    s.audio_triggers_enabled.then(|| triggers::Config {
        left: s.audio_triggers_target != "r2",
        right: s.audio_triggers_target != "l2",
        mode: if s.audio_triggers_mode == "continuous" { triggers::Mode::Continuous } else { triggers::Mode::Impact },
        sensitivity: s.audio_triggers_sensitivity as f64 / 100.0,
        intensity: s.audio_triggers_intensity as f64 / 100.0,
        shape_by_bands: s.audio_bands_enabled,
    })
}

pub(super) fn memory_of(s: &Settings) -> Memory {
    let values = |gain: Option<f64>, cutoff: Option<f64>| Some(Values { gain: gain?, cutoff: cutoff? });
    Memory {
        anchor: s.haptic_anchor_loudness.zip(s.haptic_anchor_gain).filter(|(l, g)| *l > 0.0 && *g > 0.0).map(|(loudness, gain)| Anchor { loudness, gain }),
        loan: values(s.haptic_user_gain, s.haptic_user_cutoff)
            .zip(values(s.haptic_last_written, s.haptic_last_cutoff))
            .map(|(user, ours)| Loan { user, ours }),
    }
}

pub(super) fn store_memory(s: &mut Settings, memory: Memory) {
    s.haptic_anchor_loudness = memory.anchor.map(|a| a.loudness);
    s.haptic_anchor_gain = memory.anchor.map(|a| a.gain);
    s.haptic_user_gain = memory.loan.map(|l| l.user.gain);
    s.haptic_user_cutoff = memory.loan.map(|l| l.user.cutoff);
    s.haptic_last_written = memory.loan.map(|l| l.ours.gain);
    s.haptic_last_cutoff = memory.loan.map(|l| l.ours.cutoff);
}

pub(super) enum Borrowed {
    Live(Arc<HapticGain>),
    Left(Option<Loan>),
}

impl Borrowed {
    /// The configuration as the user set it.
    pub(super) fn undo(&self, config: &Config) -> Config {
        let loan = match self {
            Borrowed::Live(gain) => gain.loan(),
            Borrowed::Left(loan) => *loan,
        };
        loan.map_or_else(|| config.clone(), |l| l.undo(config))
    }
}

/// The audio engine's view of the service.
pub(super) struct AudioHost(pub(super) Weak<Service>);

impl triggers::Pad for AudioHost {
    fn write(&self, side: Side, effect: Option<TriggerEffect>) -> Outcome {
        let Some(service) = self.0.upgrade() else { return Outcome::Failed };
        // Asked with the writer already ours: anything DSX sends from now
        // on is written after this, never under it.
        let bridge = service.bridge_slot();
        let mut inner = service.lock();
        if bridge.as_ref().is_some_and(|b| b.driving(side)) || inner.trigger_test(side).running {
            return Outcome::Yielded;
        }
        // The game's, but for the end of a test: that is given back.
        if effect.is_some() && inner.triggers_of_game.is_some() {
            return Outcome::Yielded;
        }
        let effect = Some(effect.unwrap_or_else(|| inner.at_rest(side)));
        let out = match side {
            Side::Left => Output { left_trigger: effect, ..Default::default() },
            Side::Right => Output { right_trigger: effect, ..Default::default() },
        };
        if inner.pad.send(&out).is_ok() { Outcome::Written } else { Outcome::Failed }
    }

    fn yielding(&self, side: Side) -> bool {
        // A loud sound must not cut the user's test short either.
        self.0.upgrade().is_none_or(|s| s.udp_driving(side) || { let mut i = s.lock(); i.trigger_test(side).running || i.triggers_of_game.is_some() })
    }

    fn generation(&self) -> u64 {
        self.0.upgrade().map(|s| { let i = s.lock(); i.pad.generation() + i.connects + i.trigger_epoch }).unwrap_or(0)
    }
}

impl engine::Host for AudioHost {
    fn target(&self) -> Target {
        self.0
            .upgrade()
            .and_then(|s| s.current_sink().ok())
            .and_then(|(sink, _)| Target::dongle(&sink))
            .unwrap_or_else(Target::default_output)
    }
}
