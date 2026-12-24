//! The dongle's settings: read, saved, copied and restored.

use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use ds5::dongle::{Config, Dongle, Layout};
use ds5::dongle;

use crate::dongle_copies as copies;
use crate::dongle_copies::{Found, same_value};
use crate::dsp::haptics::DongleIo;
use crate::paths;

use super::{DongleInfo, Service};

/// Held across every read-modify-write of the dongle's configuration: the
/// automatic gain has its own thread. Nothing that takes [`Inner`] may run
/// under it. Holds what a profile changed in the dongle's RAM.
pub(super) static DONGLE: Mutex<Option<ProfileLoan>> = Mutex::new(None);

impl Service {
    pub fn dongle_read(&self) -> Result<DongleInfo, String> {
        let borrowed = self.borrowed();
        let info = {
            let loan = dongle_lock();
            let mut d = Dongle::open().map_err(|e| e.to_string())?;
            let (layout, config) = d.read_config().map_err(|e| e.to_string())?;
            DongleInfo { layout, config: own_config(&loan, &borrowed.undo(&config)), firmware: d.firmware(), path: d.path.clone() }
        };
        self.lock().dongle_layout = Some(info.layout);
        Ok(info)
    }

    /// Keeps a copy of the user's settings when they changed, and notices
    /// when the dongle lost them. Quiet without a dongle.
    pub(super) fn guard_dongle(&self) {
        let borrowed = self.borrowed();
        let (lost, news) = {
            let loan = dongle_lock();
            let Ok(mut d) = Dongle::open() else { return };
            let Ok((layout, config)) = d.read_config() else { return };
            let own = own_config(&loan, &borrowed.undo(&config));
            let dir = paths::dongle_backup_dir();
            match copies::judge(&dir, layout, &own) {
                Found::Known => (None, None),
                Found::Lost(copy) => (Some(copy), Some("Os ajustes do dongle voltaram ao padrão; há uma cópia dos seus".to_string())),
                Found::New => {
                    let kept = copies::keep(&dir, layout, &own, d.firmware().as_deref());
                    (None, kept.err().map(|e| format!("Dongle: não foi possível guardar uma cópia dos ajustes — {e}")))
                }
            }
        };
        self.lock().dongle_lost = lost;
        if let Some(news) = news {
            self.event(news);
        }
    }

    /// Puts back the settings that the dongle lost. Like [`Self::dongle_save`].
    pub fn restore_dongle(&self) -> Result<bool, String> {
        let copy = self.lock().dongle_lost.clone().ok_or("Não há ajustes perdidos para restaurar")?;
        let info = self.dongle_read()?;
        let (config, _) = self.dongle_import(&copy, info.layout, &info.config)?;
        self.dongle_save(&config)
    }

    /// The dongle stays as it is: from now on these are the user's settings.
    pub fn accept_dongle(&self) -> Result<(), String> {
        let info = self.dongle_read()?;
        copies::keep(&paths::dongle_backup_dir(), info.layout, &info.config, info.firmware.as_deref()).map_err(|e| e.to_string())?;
        self.lock().dongle_lost = None;
        Ok(())
    }

    /// Writes to flash, after a backup of what the dongle holds now.
    /// Refused unless the dongle was read first (the layout depends on the
    /// firmware). Returns whether the USB reconnected.
    pub fn dongle_save(&self, config: &Config) -> Result<bool, String> {
        let expected = self.lock().dongle_layout.ok_or("Leia o dongle antes de gravar")?;
        let borrowed = self.borrowed();
        let reconnect = {
            let mut loan = dongle_lock();
            let mut d = Dongle::open().map_err(|e| e.to_string())?;
            let (layout, current) = d.read_config().map_err(|e| e.to_string())?;
            if layout != expected {
                return Err("O firmware do dongle mudou desde a leitura; leia de novo".into());
            }
            let firmware = d.firmware();
            let dir = paths::dongle_backup_dir();
            copies::keep(&dir, layout, &own_config(&loan, &borrowed.undo(&current)), firmware.as_deref()).map_err(|e| format!("Backup: {e}"))?;
            let new = dongle::clamp(config, layout);
            let reconnect = dongle::needs_reconnect(&current, &new);
            d.write_config(&new, true, reconnect).map_err(|e| e.to_string())?;
            // What the dongle holds now is the user's, all of it.
            *loan = None;
            let _ = copies::keep(&dir, layout, &new, firmware.as_deref());
            reconnect
        };
        self.lock().dongle_lost = None;
        self.refresh_gain();
        self.event(if reconnect { "Dongle: configuração salva; reconectando o USB" } else { "Dongle: configuração gravada" });
        if reconnect {
            // The dongle comes back as a new PipeWire node and the loopback
            // does not follow it by itself.
            let ok = self.audio_lock().relink_loopback(Duration::from_secs(15));
            if !ok {
                self.event("O áudio do dongle pode precisar de \"Voltar a todo o som do PC\" (em Áudio) depois da reconexão do USB.");
            }
        }
        Ok(reconnect)
    }

    /// Writes `config` to `~/Downloads/ds5-dongle-<stamp>.json`, in the same
    /// format as the automatic backups.
    pub fn dongle_export(&self, info: &DongleInfo, config: &Config) -> Result<PathBuf, String> {
        let dir = paths::home().join("Downloads");
        let path = dir.join(format!("ds5-dongle-{}.json", paths::stamp()));
        copies::write(&path, info.layout, config, info.firmware.as_deref()).map_err(|e| e.to_string())?;
        self.event(format!("Dongle: configuração exportada para {}", path.display()));
        Ok(path)
    }

    /// Exported files and automatic backups, newest first.
    pub fn dongle_files(&self) -> Vec<PathBuf> {
        let mut files = copies::files(&paths::home().join("Downloads"), "ds5-dongle");
        files.extend(copies::files(&paths::dongle_backup_dir(), "dongle-"));
        files.sort_by_key(|p| std::cmp::Reverse(copies::modified(p)));
        files
    }

    /// Reads a file for staging in the form -- nothing is written to the
    /// dongle here. Values saved under another layout are translated, so a
    /// field is never read with the wrong meaning. What the file does not
    /// say stays as it is in `current`.
    pub fn dongle_import(&self, path: &std::path::Path, layout: Layout, current: &Config) -> Result<(Config, Option<String>), String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("Não foi possível ler o arquivo: {e}"))?;
        copies::import(&text, layout, current)
    }
}

pub(super) fn dongle_lock() -> MutexGuard<'static, Option<ProfileLoan>> {
    DONGLE.lock().unwrap_or_else(|p| p.into_inner())
}

/// What a profile changed in the dongle's RAM, to give it back: the
/// changed fields only, as they were and as the profile set them.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct ProfileLoan {
    pub(super) before: Config,
    pub(super) ours: Config,
}

impl ProfileLoan {
    /// `config` without the profile. A field that no longer holds our value
    /// was changed by someone after us (or the dongle restarted), and stays.
    pub(super) fn undo(&self, config: &Config) -> Config {
        let mut out = config.clone();
        for (key, ours) in &self.ours {
            if let (Some(now), Some(before)) = (out.get_mut(key), self.before.get(key)) {
                if same_value(*now, *ours) {
                    *now = *before;
                }
            }
        }
        out
    }

    /// Takes the last profile out of `now` and puts `settings` in, in the
    /// dongle's layout: field meanings differ between firmwares. Returns
    /// what to write and the new loan.
    pub(super) fn swap(now: &Config, last: Option<&ProfileLoan>, settings: Option<&Config>, layout: Layout) -> (Config, Option<ProfileLoan>) {
        let base = last.map_or_else(|| now.clone(), |l| l.undo(now));
        let Some(settings) = settings else { return (base, None) };
        let mut wanted = base.clone();
        wanted.extend(dongle::translate(settings, layout));
        let wanted = dongle::clamp(&wanted, layout);
        let mut loan = ProfileLoan { before: Config::new(), ours: Config::new() };
        for (key, before) in &base {
            if let Some(ours) = wanted.get(key).filter(|v| !same_value(**v, *before)) {
                loan.before.insert(key.clone(), *before);
                loan.ours.insert(key.clone(), *ours);
            }
        }
        (wanted, (!loan.ours.is_empty()).then_some(loan))
    }

    /// One field was changed by this app meanwhile.
    pub(super) fn note(&mut self, key: &str, before: f64, ours: f64) {
        self.before.insert(key.into(), before);
        self.ours.insert(key.into(), ours);
    }
}

/// The configuration without what a profile put there.
pub(super) fn own_config(loan: &Option<ProfileLoan>, config: &Config) -> Config {
    loan.as_ref().map_or_else(|| config.clone(), |l| l.undo(config))
}

/// The dongle's RAM, never its flash.
pub(super) struct DongleRam;

impl DongleIo for DongleRam {
    fn update(&self, change: &mut dyn FnMut(&Config) -> Option<Config>) -> Result<(), String> {
        let _io = dongle_lock();
        let mut d = Dongle::open().map_err(|e| e.to_string())?;
        let (_, config) = d.read_config().map_err(|e| e.to_string())?;
        match change(&config) {
            Some(new) => d.write_config(&new, false, false).map_err(|e| e.to_string()),
            None => Ok(()),
        }
    }
}
