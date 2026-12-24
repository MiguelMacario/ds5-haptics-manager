//! What the Dongle page shows for each firmware layout: label, kind and
//! range of every field (ported from the Python app's `SETTINGS` /
//! `SETTINGS_V3`). v0.7.2 (30 bytes) gets its own list: some names changed
//! meaning (`speaker_volume`), one is gone (`disable_inactive_disconnect`)
//! and `wake_enable` is legacy there.

use ds5::dongle::Layout;

#[derive(Debug, Clone, Copy)]
pub enum Kind {
    /// Slider; stored value = shown value * factor.
    Scale { min: f64, max: f64, suffix: &'static str, factor: f64 },
    Switch,
    Choice(&'static [&'static str]),
}

#[derive(Debug, Clone, Copy)]
pub struct Item {
    pub key: &'static str,
    pub label: &'static str,
    pub kind: Kind,
    /// Only on layouts at least this new (v1/v2 lists).
    pub since: Layout,
}

const BUTTONS: &[&str] = &["Quadrado", "X", "Círculo", "Triângulo", "L1", "R1", "Create", "Options", "Mudo"];
const POLLING: &[&str] = &["250 Hz", "500 Hz", "1000 Hz"];
const CONTROLLER: &[&str] = &["DualSense", "DualSense Edge", "Automático"];
/// `auto_haptics_enable`: 0 off, 1 mix, 2 replace.
pub const AUTO_HAPTICS: &[&str] = &["Desligada", "Mista", "Só pelo som"];

const fn scale(key: &'static str, label: &'static str, min: f64, max: f64, suffix: &'static str) -> Item {
    Item { key, label, kind: Kind::Scale { min, max, suffix, factor: 1.0 }, since: Layout::V1 }
}
const fn switch(key: &'static str, label: &'static str) -> Item {
    Item { key, label, kind: Kind::Switch, since: Layout::V1 }
}
const fn choice(key: &'static str, label: &'static str, options: &'static [&'static str]) -> Item {
    Item { key, label, kind: Kind::Choice(options), since: Layout::V1 }
}
const fn since(mut item: Item, layout: Layout) -> Item {
    item.since = layout;
    item
}

const GAIN: Item = Item {
    key: "haptics_gain",
    label: "Força geral da vibração",
    kind: Kind::Scale { min: 100.0, max: 200.0, suffix: "%", factor: 0.01 },
    since: Layout::V1,
};

pub const GROUPS_OLD: &[(&str, &[Item])] = &[
    ("Vibração", &[
        GAIN,
        choice("auto_haptics_enable", "Vibração pelo som", AUTO_HAPTICS),
        scale("auto_haptics_gain", "Força da vibração pelo som", 0.0, 200.0, "%"),
        scale("auto_haptics_lowpass_hz", "Limite de frequência", 20.0, 400.0, " Hz"),
        since(switch("auto_haptics_mute_replace", "Silenciar o alto-falante em \"Só pelo som\""), Layout::V2),
        since(switch("auto_haptics_mute_mix", "Silenciar o alto-falante em \"Mista\""), Layout::V2),
    ]),
    ("Áudio", &[
        scale("speaker_volume", "Volume do alto-falante", -100.0, 0.0, " dB"),
        scale("audio_buffer_length", "Reserva de áudio", 16.0, 128.0, " amostras"),
    ]),
    ("Conexão", &[
        choice("polling_rate_mode", "Leituras do controle por segundo", POLLING),
        choice("controller_mode", "Aparecer no PC como", CONTROLLER),
        scale("inactive_time", "Desligar sem uso", 5.0, 60.0, " min"),
        switch("disable_inactive_disconnect", "Nunca desligar sem uso"),
        since(switch("wake_enable", "Acordar o controle pelo dongle"), Layout::V2),
    ]),
    ("Atalhos", &[
        switch("enable_poweroff_shortcut", "Atalho para desligar o controle"),
        choice("poweroff_button", "Botão do atalho de desligar", BUTTONS),
        switch("enable_touchpad", "Atalho para o touchpad"),
        choice("touchpad_button", "Botão do atalho do touchpad", BUTTONS),
    ]),
    ("LEDs", &[
        switch("disable_pico_led", "Apagar a luz do dongle"),
        switch("battery_color_enable", "Barra de luz mostra a bateria"),
    ]),
];

pub const GROUPS_V3: &[(&str, &[Item])] = &[
    ("Vibração", &[
        GAIN,
        choice("auto_haptics_enable", "Vibração pelo som", AUTO_HAPTICS),
        scale("auto_haptics_gain", "Força da vibração pelo som", 0.0, 200.0, "%"),
        scale("auto_haptics_lowpass_hz", "Limite de frequência", 20.0, 400.0, " Hz"),
        switch("auto_haptics_mute_replace", "Silenciar o alto-falante em \"Só pelo som\""),
        switch("auto_haptics_mute_mix", "Silenciar o alto-falante em \"Mista\""),
        scale("trigger_reduce", "Redução de força dos gatilhos", 0.0, 10.0, ""),
    ]),
    ("Áudio", &[
        scale("speaker_volume", "Volume do alto-falante", 0.0, 127.0, ""),
        scale("headset_volume", "Volume do fone no controle", 0.0, 127.0, ""),
        scale("speaker_gain", "Reforço do alto-falante", 0.0, 7.0, ""),
        scale("audio_buffer_length", "Reserva de áudio", 16.0, 128.0, " amostras"),
        switch("disable_speaker", "Desligar alto-falante e fone do controle"),
        switch("disable_mic", "Desligar o microfone do controle"),
    ]),
    ("Conexão", &[
        choice("polling_rate_mode", "Leituras do controle por segundo", POLLING),
        choice("controller_mode", "Aparecer no PC como", CONTROLLER),
        scale("inactive_time", "Desligar sem uso", 0.0, 60.0, " min"),
        switch("enable_wake", "Acordar o PC pelo botão PS"),
        switch("enable_usb_sn", "Informar o número de série"),
    ]),
    ("Atalhos", &[
        switch("enable_poweroff_shortcut", "Atalho para desligar o controle"),
        choice("poweroff_button", "Botão do atalho de desligar", BUTTONS),
        switch("enable_touchpad", "Atalho para o touchpad"),
        choice("touchpad_button", "Botão do atalho do touchpad", BUTTONS),
        switch("ps_shortcut_enabled", "Botão PS abre a Xbox Game Bar"),
    ]),
    ("LEDs", &[
        switch("disable_pico_led", "Apagar a luz do dongle"),
        switch("battery_color_enable", "Barra de luz mostra a bateria"),
    ]),
];

/// What a field does, in one line. Taken from how the firmware uses it.
pub fn help(key: &str) -> &'static str {
    match key {
        "haptics_gain" => "Vale para toda a vibração, a do jogo e a que vem do som.",
        "auto_haptics_enable" => "Mista soma a vibração do jogo com a tirada do som. Só pelo som ignora a do jogo.",
        "auto_haptics_gain" => "Age só na vibração tirada do som.",
        "auto_haptics_lowpass_hz" => "Sons acima deste valor são atenuados. Mais baixo: só graves e impactos. Mais alto: vozes também vibram.",
        "auto_haptics_mute_replace" | "auto_haptics_mute_mix" => "O som vira vibração, mas não sai pelo alto-falante do controle.",
        "trigger_reduce" => "Enfraquece os gatilhos adaptativos. Em 0, quem decide é o jogo.",
        "speaker_volume" => "Volume do alto-falante embutido no controle.",
        "headset_volume" => "Volume do fone ligado no controle.",
        "speaker_gain" => "Amplificação extra. Em 0, quem decide é o jogo.",
        "audio_buffer_length" => "Menor: o som e a vibração chegam antes, mas podem falhar com sinal fraco.",
        "disable_speaker" => "Nenhum som sai do controle, nem pelo fone.",
        "disable_mic" => "O microfone do controle deixa de funcionar.",
        "polling_rate_mode" => "Mais leituras, resposta mais rápida. Em 1000 Hz, a vibração pelo som pode falhar.",
        "controller_mode" => "Automático segue o modelo que estiver conectado.",
        "inactive_time" => "Tempo parado até o controle desligar. No firmware novo, 0 é nunca.",
        "disable_inactive_disconnect" => "O controle fica ligado até você desligar, e gasta mais bateria.",
        "wake_enable" => "Desliga o controle quando o PC dorme e acorda o PC quando ele reconecta.",
        "enable_wake" => "Aperte PS para acordar o PC.",
        "enable_usb_sn" => "Alguns programas usam o número para reconhecer o controle.",
        "enable_poweroff_shortcut" => "Aperte PS e o botão escolhido.",
        "poweroff_button" | "touchpad_button" => "Usado junto com o botão PS.",
        "enable_touchpad" => "Aperte PS e o botão escolhido para ligar e desligar o touchpad. Ele sempre começa ligado.",
        "ps_shortcut_enabled" => "Feito para o Windows: um toque envia Windows+G, e segurar envia Windows+Tab.",
        "disable_pico_led" => "Ela ainda acende para avisar que a bateria está acabando.",
        "battery_color_enable" => "A cor muda com a carga e passa por cima da que você escolheu em Luzes.",
        _ => "",
    }
}

/// The groups a firmware with this layout supports.
pub fn groups(layout: Layout) -> Vec<(&'static str, Vec<Item>)> {
    let source = if layout == Layout::V3 { GROUPS_V3 } else { GROUPS_OLD };
    source
        .iter()
        .map(|(title, items)| (*title, items.iter().filter(|i| i.since <= layout).copied().collect::<Vec<_>>()))
        .filter(|(_, items)| !items.is_empty())
        .collect()
}

/// How a stored value reads in the confirmation list.
pub fn display(item: &Item, value: f64) -> String {
    match item.kind {
        Kind::Switch => if value != 0.0 { "ligado" } else { "desligado" }.into(),
        Kind::Choice(options) => options.get(value as usize).map(|s| s.to_string()).unwrap_or_else(|| value.to_string()),
        Kind::Scale { suffix, factor, .. } => format!("{}{suffix}", (value / factor).round()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_field_has_a_control_and_ranges_match_the_limits() {
        for layout in Layout::ALL {
            let shown: Vec<&str> = groups(layout).iter().flat_map(|(_, items)| items.iter().map(|i| i.key)).collect();
            for item in groups(layout).iter().flat_map(|(_, i)| i.clone()) {
                assert!(layout.field_names().contains(&item.key), "{layout:?} {}", item.key);
                assert!(!help(item.key).is_empty(), "sem explicação: {}", item.key);
                if let Kind::Scale { min, max, factor, .. } = item.kind {
                    let (lo, hi) = layout.limits(item.key).expect(item.key);
                    assert!(((min * factor) - lo).abs() < 1e-9 && ((max * factor) - hi).abs() < 1e-9, "{}", item.key);
                }
            }
            // Only the legacy wake flag of v3 has no control.
            for field in layout.field_names() {
                if !(layout == Layout::V3 && field == "wake_enable") {
                    assert!(shown.contains(&field), "{layout:?} sem controle para {field}");
                }
            }
        }
    }

    #[test]
    fn old_firmware_hides_the_v2_fields() {
        let v1: Vec<&str> = groups(Layout::V1).iter().flat_map(|(_, i)| i.iter().map(|x| x.key)).collect();
        assert!(!v1.contains(&"wake_enable"));
        assert!(groups(Layout::V2).iter().any(|(_, i)| i.iter().any(|x| x.key == "wake_enable")));
    }
}
