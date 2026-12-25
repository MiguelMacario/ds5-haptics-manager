//! The virtual controller, and the DualSense hidden behind it.

use std::sync::atomic::Ordering;
use std::sync::{Arc, MutexGuard};

use ds5::hidraw::NodeState;
use ds5::{DualSense, Output};

use crate::hide::Situation;
use crate::virtual_mode::{Forward, Mode, Virtual};
use crate::{hide, virtual_mode};

use super::{HideState, Service};

impl Service {
    pub(super) fn virtual_slot(&self) -> MutexGuard<'_, Option<Virtual>> {
        self.virtual_pad.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Why a mode cannot run on this machine, if it cannot.
    pub fn virtual_unavailable(&self, mode: Mode) -> Option<String> {
        virtual_mode::unavailable(mode, &self.assets)
    }

    /// The mode that runs now, whoever chose it.
    pub(super) fn virtual_now(&self) -> Mode {
        self.virtual_slot().as_ref().map_or(Mode::None, |v| v.mode())
    }

    /// A profile's mode, or the user's own again. Not saved.
    pub(super) fn put_virtual(self: &Arc<Self>, wanted: Option<Mode>) {
        let mode = wanted.unwrap_or_else(|| Mode::parse(&self.lock().settings.get().virtual_mode));
        if mode != self.virtual_now() {
            if let Err(e) = self.start_virtual(mode) {
                self.event(e);
            }
        }
    }

    pub(super) fn start_virtual(self: &Arc<Self>, mode: Mode) -> Result<(), String> {
        if self.stop.load(Ordering::SeqCst) {
            return Ok(()); // `shutdown` has the last word
        }
        if let Some(reason) = self.virtual_unavailable(mode) {
            return Err(format!("{}: {reason}", mode.label()));
        }
        if mode == Mode::None && ds5::hide::armed() {
            // Before the virtual pad goes: never a moment with no controller.
            let _busy = self.hiding.lock().unwrap_or_else(|p| p.into_inner());
            self.set_hidden(false);
        }
        let old = self.virtual_slot().take();
        if let Some(old) = old {
            old.stop();
        }
        if mode == Mode::None {
            return Ok(());
        }
        let weak = Arc::downgrade(self);
        let forward = Arc::new(move |forward: Forward| {
            let Some(service) = weak.upgrade() else { return };
            match forward {
                Forward::Game(out) => {
                    let _ = service.lock().pad.send(&Output { rumble: out.rumble, lightbar: out.lightbar, ..Default::default() });
                }
                Forward::Over => {
                    {
                        let mut inner = service.lock();
                        let _ = inner.pad.send(&Output { rumble: Some((0, 0)), ..Default::default() });
                        let _ = inner.send_lightbar();
                    }
                    // A colour held by DSX goes over it again.
                    service.invalidate_bridge();
                }
            }
        });
        *self.virtual_slot() = Some(Virtual::start(mode, self.assets.clone(), forward));
        self.event(format!("Controle virtual: {}", mode.label()));
        Ok(())
    }

    /// Switches the virtual controller and saves the choice.
    pub fn set_virtual_mode(self: &Arc<Self>, mode: Mode) -> Result<(), String> {
        self.start_virtual(mode)?;
        if mode == Mode::None {
            self.event("Controle virtual desligado · DualSense nativo");
        }
        // A new mode is a new chance to hide.
        self.hide_state().gave_up = false;
        self.lock().settings.update(|s| s.virtual_mode = mode.as_str().into()).map_err(|e| e.to_string())
    }

    pub(super) fn hide_state(&self) -> MutexGuard<'_, HideState> {
        self.hide_state.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// The user's switch. May wait for the helper: not for the UI thread.
    pub fn set_hide(&self, enabled: bool) -> Result<(), String> {
        self.lock().settings.update(|s| s.hide_global = enabled).map_err(|e| e.to_string())?;
        *self.hide_state() = HideState::default();
        self.reconcile_hiding();
        match self.hide_state().error.clone() {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }

    /// Brings the hiding in line with the switch and the virtual pad.
    pub(super) fn reconcile_hiding(&self) {
        let _busy = self.hiding.lock().unwrap_or_else(|p| p.into_inner());
        if self.stop.load(Ordering::SeqCst) {
            return; // `shutdown` has the last word
        }
        let pad = self.virtual_slot().as_ref().map(|v| v.status());
        let situation = Situation {
            wanted: self.lock().settings.get().hide_global,
            mode_on: pad.is_some(),
            pad_running: pad.as_ref().is_some_and(|p| p.running),
            pad_failed: pad.as_ref().is_some_and(|p| p.error.is_some()),
            armed: ds5::hide::armed(),
            gave_up: self.hide_state().gave_up,
        };
        if let Some(hidden) = hide::decide(situation) {
            self.set_hidden(hidden);
        }
    }

    /// Runs the helper and checks the result. Call with `hiding` held.
    pub(super) fn set_hidden(&self, hidden: bool) {
        if let Some(v) = self.virtual_slot().as_ref().filter(|_| hidden) {
            v.hold();
        }
        let mut result = hide::set_hidden(hidden);
        // Taken from everyone who had it, this app included.
        self.lock().pad.reopen();
        if hidden && result.is_ok() && DualSense::probe_all().iter().any(|(_, s)| *s == NodeState::Blocked) {
            // Hidden from this app too: the virtual pad would go dead.
            result = match hide::set_hidden(false) {
                Ok(()) => Err("este app também perdeu o acesso ao controle; nada foi escondido".into()),
                Err(e) => Err(format!("este app perdeu o acesso ao controle, e não foi possível mostrá-lo de novo: {e}")),
            };
        }
        let message = match (&result, hidden) {
            (Ok(()), true) => {
                let holders = hide::holders();
                if holders.is_empty() {
                    "DualSense escondido · os outros programas só veem o controle virtual".to_string()
                } else {
                    format!("DualSense escondido, mas ainda aberto em: {} · feche e abra de novo, ou atualize com ./install.sh --hide", holders.join(", "))
                }
            }
            (Ok(()), false) => "DualSense visível de novo para todos os programas".into(),
            (Err(e), true) => format!("Não foi possível esconder o DualSense: {e}"),
            (Err(e), false) => format!("Não foi possível mostrar o DualSense de novo: {e}. Reiniciar o PC desfaz."),
        };
        let repeated = {
            let mut state = self.hide_state();
            // Showing is tried on every turn; say it once.
            let repeated = result.is_err() && state.error.as_deref() == Some(message.as_str());
            state.gave_up = hidden && result.is_err();
            state.error = result.is_err().then(|| message.clone());
            repeated
        };
        if !repeated {
            self.event(message);
        }
    }
}
