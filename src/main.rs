mod config;
mod daemon;
mod edit;
mod engine;
mod eq;
mod hid;
mod identify;
mod ipc;
mod process;
mod protocol;
mod volume;

use nova_proto::{call, Channel, Request, Status};
use protocol::HwBand;
use std::time::Duration;

const HELP: &str = "\
nova-audio servicio                 crea los canales; lo arranca systemd
nova-audio estado                   canales, salida y apps que suenan
nova-audio presets                  lista de presets
nova-audio preset <canal> <preset>  cambio a mano (canales: game, chat, media)
nova-audio auto <canal>             vuelve a lo configurado
nova-audio volumen <canal> <0-100>  volumen del canal
nova-audio recargar                 aplica los cambios de config.toml

Auriculares (necesitan el dongle; aún sin probar en uno real):
nova-audio usb estado               batería y ajustes; solo lee
nova-audio usb escuchar             muestra los avisos según llegan
nova-audio usb probar-eq            cambia el EQ interno 5 s y lo restaura";

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match args[..] {
        ["servicio"] => daemon::run(),
        ["estado"] => send(Request::Status, status_text),
        ["presets"] => send(Request::Status, |s| {
            s.presets.iter().map(|p| p.name.as_str()).collect::<Vec<_>>().join("\n")
        }),
        ["recargar"] => send(Request::Reload, |_| "configuración recargada".into()),
        ["preset", ch, preset] => channel(ch).and_then(|channel| {
            send(Request::Preset { channel, preset: preset.into() }, status_text)
        }),
        ["auto", ch] => channel(ch).and_then(|channel| send(Request::Auto { channel }, status_text)),
        ["volumen", ch, volume] => channel(ch).and_then(|channel| {
            let volume = volume.parse().ok().filter(|v| *v <= 100).ok_or("el volumen va de 0 a 100")?;
            send(Request::Volume { channel, volume }, status_text)
        }),
        ["usb", "estado"] => headset_status(),
        ["usb", "escuchar"] => listen(),
        ["usb", "probar-eq"] => try_hardware_eq(),
        _ => Err(HELP.into()),
    };
    if let Err(e) = result {
        eprintln!("{e}");
        std::process::exit(1);
    }
}

fn channel(name: &str) -> Result<Channel> {
    Channel::from_name(name).ok_or_else(|| "canales: game, chat, media".into())
}

fn send(request: Request, show: impl FnOnce(&Status) -> String) -> Result<()> {
    println!("{}", show(&call(&request)?));
    Ok(())
}

fn status_text(status: &Status) -> String {
    let mut lines = Vec::new();
    for c in &status.channels {
        let why = match &c.app {
            _ if c.manual => " (a mano)".into(),
            Some(app) => format!(" (por {app})"),
            None => String::new(),
        };
        let volume = if c.mute { "silenciado".into() } else { format!("{} %", c.volume) };
        let missing = if c.available { "" } else { " [no disponible]" };
        lines.push(format!("{:<6} {}{why}, {volume}{missing}", c.channel.name(), c.preset));
    }
    lines.push(format!("salida {}", status.output.as_deref().unwrap_or("ninguna")));
    lines.push("apps con sonido:".into());
    for a in status.apps.iter().filter(|a| a.playing) {
        let channel = a.channel.map_or("sin canal asignado", Channel::name);
        lines.push(format!("  {} → {channel}", a.app));
    }
    lines.join("\n")
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x} ")).collect()
}

fn headset_status() -> Result<()> {
    let mut dongle = hid::Dongle::open()?;
    let (event, raw) = dongle.status()?;
    println!("dongle 1038:{:04x}\n{event:?}\nbytes: {}", dongle.product, hex(&raw[..raw.len().min(16)]));
    let s = dongle.audio_settings()?;
    println!("micro {}/15, sidetone {}/10, limitador {}", s.mic_volume, s.sidetone, s.limiter);
    for b in s.bands() {
        println!("  {:>5} Hz {:+.1} dB, Q {:.3}, tipo {}", b.freq, b.gain_db, b.q, b.kind);
    }
    Ok(())
}

fn listen() -> Result<()> {
    let mut dongle = hid::Dongle::open()?;
    println!("Apaga y enciende los auriculares o gira ChatMix. Ctrl+C para salir.");
    loop {
        if let Some(frame) = dongle.read(None)? {
            match protocol::parse_event(&frame) {
                Some(event) => println!("{event:?}"),
                None => println!("sin identificar: {}", hex(&frame[..frame.len().min(16)])),
            }
        }
    }
}

fn try_hardware_eq() -> Result<()> {
    let mut dongle = hid::Dongle::open()?;
    let original = dongle.audio_settings()?.raw_bands;
    println!("EQ original, por si hubiera que restaurarlo a mano: {}", hex(&original));

    // Solo atenúa, para que no haya un salto de volumen.
    let test = protocol::encode_bands(&[HwBand { freq: 1000, kind: 5, gain_db: -10.0, q: 0.707 }])?;
    dongle.send(&protocol::eq_command_raw(&test))?;
    println!("Agudos atenuados durante 5 s…");
    std::thread::sleep(Duration::from_secs(5));

    dongle.send(&protocol::eq_command_raw(&original))?;
    std::thread::sleep(Duration::from_millis(100));
    if dongle.audio_settings()?.raw_bands != original {
        return Err("el EQ leído no coincide con el original".into());
    }
    println!("EQ original restaurado.");
    Ok(())
}
