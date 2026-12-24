//! `ds5ctl`: talk to a DualSense from the terminal, through the `ds5` crate.

use std::process::ExitCode;
use std::thread;
use std::time::Duration;

use ds5::device::InputReader;
use ds5::output::scale_color;
use ds5::{DualSense, Output, PlayerLeds, TriggerEffect};

const USAGE: &str = "\
uso: ds5ctl <comando>

  info                         nós encontrados, barramento e estado
  watch                        mostra botões, analógicos e gatilhos ao vivo (Ctrl+C sai)
  lightbar R G B [BRILHO]      cor da barra (0-255; brilho 0-255)
  leds N                       LEDs de jogador (0-5)
  rumble DIREITO ESQUERDO [MS] vibração de motor por MS milissegundos (padrão 500)
  trigger l2|r2|both MODO [P...]
                               efeito de gatilho: off, feedback, weapon, bow,
                               galloping, machine, vibration, feedback-raw, vibration-raw
  preset l2|r2|both ID         aplica um preset (off, soft, medium, hard, weapon, bow...)
  presets                      lista os presets
  reset                        gatilhos sem efeito e motores parados
  dongle                       firmware, formato, sinal e configuração do DS5Dongle
  dongle set CAMPO=VALOR... [--save]
                               muda campos na RAM do dongle (--save grava na flash)";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(command) = args.first() else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    let rest = &args[1..];
    let result = match command.as_str() {
        "info" => info(),
        "watch" => watch(),
        "lightbar" => lightbar(rest),
        "leds" => leds(rest),
        "rumble" => rumble(rest),
        "trigger" => trigger(rest),
        "preset" => preset(rest),
        "presets" => {
            for p in ds5::presets::PRESETS {
                println!("{:<14} {:<18} {}", p.id, p.label, p.description);
            }
            Ok(())
        }
        "reset" => send(&Output {
            rumble: Some((0, 0)),
            left_trigger: Some(TriggerEffect::Off),
            right_trigger: Some(TriggerEffect::Off),
            ..Default::default()
        }),
        "dongle" => dongle(rest),
        "-h" | "--help" | "help" => {
            println!("{USAGE}");
            Ok(())
        }
        other => Err(format!("comando desconhecido: {other}\n\n{USAGE}")),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("ds5ctl: {message}");
            ExitCode::FAILURE
        }
    }
}

fn numbers(args: &[String]) -> Result<Vec<i64>, String> {
    args.iter().map(|a| a.parse::<i64>().map_err(|_| format!("número inválido: {a}"))).collect()
}

fn byte(value: i64) -> u8 {
    value.clamp(0, 255) as u8
}

fn send(output: &Output) -> Result<(), String> {
    let mut pad = DualSense::new();
    pad.send(output).map_err(|e| e.to_string())?;
    if let Some(node) = pad.node() {
        eprintln!("enviado para {} ({:?})", node.path.display(), node.bus);
    }
    Ok(())
}

fn info() -> Result<(), String> {
    let nodes = DualSense::probe_all();
    if nodes.is_empty() {
        return Err("nenhum DualSense (054c:0ce6/0df2) em /sys/class/hidraw".into());
    }
    for (node, state) in nodes {
        println!(
            "{}  {}  {}  {:?}  phys={}  uniq={}",
            node.path.display(),
            ds5::link::identify(&node).unwrap_or_else(|| ds5::link::guess(&node)).label(),
            if node.is_edge() { "Edge" } else { "DualSense" },
            state,
            node.phys,
            if node.uniq.is_empty() { "-" } else { &node.uniq },
        );
    }
    if let Some((capacity, status)) = ds5::discovery::kernel_battery() {
        println!("bateria (kernel): {capacity}% {status}");
    }
    Ok(())
}

fn watch() -> Result<(), String> {
    let reader = InputReader::start();
    let mut last = String::new();
    loop {
        let line = match reader.latest() {
            None => "aguardando o controle…".to_string(),
            Some(s) => {
                let pressed: Vec<&str> = s.pressed().iter().map(|b| b.name()).collect();
                format!(
                    "L({:+.2},{:+.2}) R({:+.2},{:+.2})  L2 {:3} R2 {:3}  bat {}%{}  toques {:?}  [{}]",
                    s.left_stick.0, s.left_stick.1, s.right_stick.0, s.right_stick.1,
                    s.left_trigger, s.right_trigger,
                    s.battery.unwrap_or(0), if s.charging { "⚡" } else { "" },
                    s.touches, pressed.join(" "),
                )
            }
        };
        if line != last {
            println!("{line}");
            last = line;
        }
        thread::sleep(Duration::from_millis(50));
    }
}

fn lightbar(args: &[String]) -> Result<(), String> {
    let n = numbers(args)?;
    if n.len() < 3 {
        return Err("uso: ds5ctl lightbar R G B [BRILHO]".into());
    }
    let mut color = (byte(n[0]), byte(n[1]), byte(n[2]));
    if let Some(&brightness) = n.get(3) {
        color = scale_color(color, byte(brightness));
    }
    send(&Output { lightbar: Some(color), ..Default::default() })
}

fn leds(args: &[String]) -> Result<(), String> {
    let n = numbers(args)?;
    let count = *n.first().ok_or("uso: ds5ctl leds N")?;
    send(&Output { player_leds: Some(PlayerLeds::Player(count.clamp(0, 5) as u8)), ..Default::default() })
}

fn rumble(args: &[String]) -> Result<(), String> {
    let n = numbers(args)?;
    if n.len() < 2 {
        return Err("uso: ds5ctl rumble DIREITO ESQUERDO [MS]".into());
    }
    let ms = n.get(2).copied().unwrap_or(500).clamp(0, 10_000) as u64;
    let mut pad = DualSense::new();
    let on = Output { rumble: Some((byte(n[0]), byte(n[1]))), ..Default::default() };
    // Re-sent every 100 ms: the controller stops rumbling on its own when
    // reports stop coming.
    let mut left = ms;
    loop {
        pad.send(&on).map_err(|e| e.to_string())?;
        let step = left.min(100);
        thread::sleep(Duration::from_millis(step));
        left -= step;
        if left == 0 {
            break;
        }
    }
    pad.send(&Output { rumble: Some((0, 0)), ..Default::default() }).map_err(|e| e.to_string())
}

fn sides(text: &str) -> Result<(bool, bool), String> {
    match text.to_ascii_lowercase().as_str() {
        "l2" | "left" => Ok((true, false)),
        "r2" | "right" => Ok((false, true)),
        "both" | "ambos" => Ok((true, true)),
        other => Err(format!("lado inválido: {other} (use l2, r2 ou both)")),
    }
}

fn apply_trigger(side: &str, effect: TriggerEffect) -> Result<(), String> {
    let (left, right) = sides(side)?;
    send(&Output {
        left_trigger: left.then(|| effect.clone()),
        right_trigger: right.then_some(effect),
        ..Default::default()
    })
}

fn trigger(args: &[String]) -> Result<(), String> {
    if args.len() < 2 {
        return Err("uso: ds5ctl trigger l2|r2|both MODO [PARÂMETROS...]".into());
    }
    let params = numbers(&args[2..])?;
    let effect = TriggerEffect::from_args(&args[1], &params).ok_or(format!("modo desconhecido: {}", args[1]))?;
    println!("{effect:?}");
    apply_trigger(&args[0], effect)
}

fn dongle(args: &[String]) -> Result<(), String> {
    use ds5::dongle::{self, Dongle};
    let mut d = Dongle::open().map_err(|e| e.to_string())?;
    let (layout, config) = d.read_config().map_err(|e| e.to_string())?;
    if args.first().map(String::as_str) == Some("set") {
        let persist = args.iter().any(|a| a == "--save");
        let mut new = config.clone();
        for pair in args[1..].iter().filter(|a| *a != "--save") {
            let (key, value) = pair.split_once('=').ok_or(format!("use CAMPO=VALOR: {pair}"))?;
            if !layout.field_names().contains(&key) {
                return Err(format!("campo desconhecido para o formato {layout:?}: {key}"));
            }
            let value: f64 = value.parse().map_err(|_| format!("valor inválido: {value}"))?;
            new.insert(key.to_string(), value);
        }
        let new = dongle::clamp(&new, layout);
        let reconnect = dongle::needs_reconnect(&config, &new);
        d.write_config(&new, persist, reconnect).map_err(|e| e.to_string())?;
        for (key, value) in &new {
            if config.get(key) != Some(value) {
                println!("{key}: {} -> {value}", config[key]);
            }
        }
        println!("{}", if persist { "gravado na flash" } else { "gravado só na RAM (some ao desconectar)" });
        if reconnect {
            println!("o dongle vai reconectar no USB");
        }
        return Ok(());
    }
    println!("dongle: {}", d.path.display());
    println!("firmware: {}", d.firmware().unwrap_or_else(|| "?".into()));
    println!("formato: {layout:?} ({} bytes)", layout.size());
    if let Some(link) = d.link() {
        println!(
            "rssi: {} dBm  microfone: {:?}  alto-falante: {:?}  mantém a vibração do jogo: {}",
            link.rssi, link.mic_streaming, link.speaker_driven, link.keeps_motors
        );
    }
    for (key, value) in &config {
        println!("  {key:<28} {value}");
    }
    for c in dongle::conflicts(&config) {
        println!("aviso: {}", c.title);
    }
    Ok(())
}

fn preset(args: &[String]) -> Result<(), String> {
    if args.len() < 2 {
        return Err("uso: ds5ctl preset l2|r2|both ID".into());
    }
    if ds5::presets::get(&args[1]).is_none() {
        return Err(format!("preset desconhecido: {} (veja ds5ctl presets)", args[1]));
    }
    apply_trigger(&args[0], ds5::presets::resolve(&args[1]))
}
