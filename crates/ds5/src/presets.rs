//! The named trigger presets the app offers (same ids as the Python app,
//! so saved profiles keep working).

use crate::trigger::TriggerEffect;

pub struct Preset {
    pub id: &'static str,
    pub label: &'static str,
    pub mode: &'static str,
    pub params: &'static [i64],
    pub description: &'static str,
}

pub const PRESETS: &[Preset] = &[
    Preset { id: "off", label: "Normal", mode: "off", params: &[],
        description: "O gatilho como veio de fábrica, sem resistência acrescentada." },
    // Feedback starts further along as it gets stronger on purpose: a strong
    // resistance from rest is a locked trigger, not a firm one.
    Preset { id: "soft", label: "Suave", mode: "feedback", params: &[3, 2],
        description: "Resistência leve na segunda metade do curso." },
    Preset { id: "medium", label: "Médio", mode: "feedback", params: &[3, 4],
        description: "Resistência média, do meio do curso em diante." },
    Preset { id: "hard", label: "Firme", mode: "feedback", params: &[4, 6],
        description: "Resistência firme. Boa para arco ou freio." },
    Preset { id: "very-hard", label: "Muito firme", mode: "feedback", params: &[5, 8],
        description: "O máximo de resistência, começando mais adiante no curso." },
    Preset { id: "feedback", label: "Feedback (cheio)", mode: "feedback", params: &[0, 8],
        description: "Resistência máxima desde o repouso." },
    Preset { id: "weapon", label: "Arma", mode: "weapon", params: &[2, 6, 8],
        description: "Resiste até um ponto e então cede, como um gatilho de arma." },
    Preset { id: "weapon-light", label: "Arma leve", mode: "weapon", params: &[2, 5, 4],
        description: "O mesmo, com menos força — pistola em vez de fuzil." },
    Preset { id: "bow", label: "Arco", mode: "bow", params: &[1, 4, 8, 8],
        description: "Tensiona ao longo do curso e estala no fim." },
    Preset { id: "machine-gun", label: "Metralhadora", mode: "machine", params: &[1, 9, 7, 7, 40, 0],
        description: "Vibração ritmada ao longo de todo o curso." },
    Preset { id: "galloping", label: "Galope", mode: "galloping", params: &[0, 9, 1, 5, 5],
        description: "Dois batimentos alternados, como cascos." },
    Preset { id: "vibration", label: "Vibração", mode: "vibration", params: &[0, 6, 60],
        description: "Vibração constante a partir do repouso." },
];

pub const DEFAULT: &str = "off";

pub fn get(id: &str) -> Option<&'static Preset> {
    PRESETS.iter().find(|p| p.id == id)
}

/// The effect for a preset id. An unknown id resolves to `Off`: a profile
/// edited by hand, or saved by a newer version, must never break applying
/// the rest of it.
pub fn resolve(id: &str) -> TriggerEffect {
    get(id)
        .and_then(|p| TriggerEffect::from_args(p.mode, p.params))
        .unwrap_or(TriggerEffect::Off)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_preset_resolves() {
        for p in PRESETS {
            assert!(TriggerEffect::from_args(p.mode, p.params).is_some(), "{}", p.id);
        }
    }

    #[test]
    fn unknown_ids_are_off() {
        assert_eq!(resolve("nao-existe"), TriggerEffect::Off);
    }

    #[test]
    fn legacy_ids_keep_their_meaning() {
        assert_eq!(resolve("feedback"), TriggerEffect::Feedback { position: 0, strength: 8 });
        assert_eq!(resolve("weapon"), TriggerEffect::Weapon { start: 2, end: 6, strength: 8 });
        assert_eq!(resolve("off"), TriggerEffect::Off);
    }
}
