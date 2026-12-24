//! The DSX bridge as the service runs it.

use std::sync::{Arc, MutexGuard, Weak};

use ds5::{Output, Side};

use crate::bridge::{Bridge, Stats};
use crate::bridge;
use crate::dsx::Command;

use super::Service;

impl Service {
    pub(super) fn bridge_slot(&self) -> MutexGuard<'_, Option<Bridge>> {
        self.bridge.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn udp_running(&self) -> bool {
        self.bridge_slot().is_some()
    }

    pub fn start_udp(self: &Arc<Self>) -> Result<(), String> {
        let mut slot = self.bridge_slot();
        if slot.is_some() {
            return Ok(());
        }
        let (host, port) = self.lock().settings.udp_endpoint();
        let target: Arc<dyn bridge::Target> = Arc::new(BridgeTarget(Arc::downgrade(self)));
        match Bridge::start(&host, port, target) {
            Ok(b) => {
                *slot = Some(b);
                *self.bridge_error.lock().unwrap_or_else(|p| p.into_inner()) = None;
                drop(slot);
                self.event(format!("Ponte UDP ouvindo em {host}:{port}"));
                Ok(())
            }
            Err(e) => {
                let message = format!("Ponte UDP não subiu em {host}:{port}: {e}");
                *self.bridge_error.lock().unwrap_or_else(|p| p.into_inner()) = Some(message.clone());
                drop(slot);
                self.event(&message);
                Err(message)
            }
        }
    }

    /// Stops the bridge and hands the controller back to the user's choices.
    pub fn stop_udp(&self) {
        let taken = self.bridge_slot().take();
        if let Some(b) = taken {
            b.stop();
            let mut inner = self.lock();
            inner.take_back();
            inner.event("Ponte UDP desligada");
        }
    }

    pub fn set_udp(self: &Arc<Self>, enabled: bool) -> Result<(), String> {
        if enabled { self.start_udp() } else { self.stop_udp(); Ok(()) }
    }

    /// Saves the port and restarts the bridge only if it was running.
    pub fn set_udp_port(self: &Arc<Self>, port: u16) -> Result<(), String> {
        if port == 0 {
            return Err("Porta inválida".into());
        }
        let was_running = self.udp_running();
        if self.lock().settings.get().udp_port == port {
            return Ok(());
        }
        self.stop_udp();
        self.lock().settings.update(|s| s.udp_port = port).map_err(|e| e.to_string())?;
        if was_running { self.start_udp() } else { Ok(()) }
    }

    pub fn udp_stats(&self) -> Stats {
        match self.bridge_slot().as_ref() {
            Some(b) => b.stats(),
            None => {
                let (host, port) = self.lock().settings.udp_endpoint();
                Stats { host, port, error: self.bridge_error.lock().unwrap_or_else(|p| p.into_inner()).clone(), ..Default::default() }
            }
        }
    }

    /// Whether DSX currently owns this trigger (the audio engine yields).
    pub fn udp_driving(&self, side: Side) -> bool {
        self.bridge_slot().as_ref().is_some_and(|b| b.driving(side))
    }

    pub(super) fn invalidate_bridge(&self) {
        if let Some(b) = self.bridge_slot().as_ref() {
            b.invalidate();
        }
    }
}

/// The bridge's view of the service. Weak, so the bridge never keeps a
/// shut-down service alive.
pub(super) struct BridgeTarget(pub(super) Weak<Service>);

impl bridge::Target for BridgeTarget {
    fn send(&self, output: &Output, wanted: &dyn Fn() -> bool) -> Result<bool, String> {
        let service = self.0.upgrade().ok_or("serviço encerrado")?;
        let mut inner = service.lock();
        // Asked with the controller ours: whoever hands it back lets go of
        // the bridge's state first, and then waits for this lock.
        if !wanted() {
            return Ok(false);
        }
        inner.pad.send(output).map(|()| true).map_err(|e| e.to_string())
    }

    fn generation(&self) -> u64 {
        self.0.upgrade().map(|s| { let i = s.lock(); i.pad.generation() + i.connects }).unwrap_or(0)
    }

    fn command(&self, command: &Command) -> bool {
        let Some(service) = self.0.upgrade() else { return false };
        match command {
            Command::Profile(name) => match service.apply_profile(name) {
                Ok(()) => true,
                Err(e) => { service.event(e); false }
            },
            Command::Restore => { service.restore_defaults(); true }
            Command::Reset => { service.take_back_from_dsx(); true }
            _ => false,
        }
    }

    fn event(&self, message: String) {
        if let Some(service) = self.0.upgrade() {
            service.event(message);
        }
    }
}
