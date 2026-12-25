mod config;
mod daemon;
mod edit;
mod engine;
mod graph;
mod headset;
mod hid;
mod identify;
mod ipc;
mod process;
mod protocol;
mod update;
mod volume;

use nova_proto::{call, Channel, Headset, HeadsetSetting, Request, Status};
use protocol::HwBand;
use std::time::Duration;

const HELP: &str = "\
nova-audio servicio                 crea los canales; lo arranca systemd
nova-audio estado                   canales, salida y apps que suenan
nova-audio presets                  lista de presets
nova-audio preset <canal> <preset>  cambio a mano (canales: game, chat, media, mic)
nova-audio auto <canal>             vuelve a lo configurado
nova-audio volumen <canal> <0-100>  volumen del canal
nova-audio importar <archivo> <nombre>
                                    preset de EasyEffects, EqualizerAPO o AutoEq
nova-audio inteligente <canal> si|no
                                    iguala lo flojo y lo fuerte
nova-audio envolvente si|no         7.1 en Game; hay un corte breve al cambiarlo
nova-audio ruido si|no              reducción de ruido del micrófono
nova-audio puerta <dB>|no           calla el micrófono por debajo de ese nivel
nova-audio recargar                 aplica los cambios de config.toml

nova-audio auriculares              batería, ChatMix y ajustes
nova-audio auriculares sidetone <0-10>
nova-audio auriculares micro <0-15>
nova-audio auriculares limitador si|no
nova-audio auriculares apagado <minutos>   0 es nunca
nova-audio auriculares luz <0-3>
nova-audio auriculares grabar-eq <preset>  lo guarda en su memoria

Diagnóstico directo del dongle, sin el servicio:
nova-audio usb estado               batería y ajustes; solo lee
nova-audio usb escuchar             muestra los avisos según llegan
nova-audio usb probar-eq            cambia el EQ interno 5 s y lo restaura

nova-audio actualizar               instala la última versión publicada
nova-audio ayuda                    este texto";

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
        ["importar", file, name] => import(file, name),
        ["inteligente", ch, on] => channel(ch).and_then(|channel| {
            send(Request::SetLeveler { channel, on: yes(on)? }, status_text)
        }),
        ["envolvente", on] => yes(on).and_then(|on| send(Request::SetSpatial { on }, status_text)),
        ["ruido", on] => yes(on).and_then(|on| send(Request::SetDenoise { on }, status_text)),
        ["puerta", "no"] => send(Request::SetGate { threshold: None }, status_text),
        ["puerta", db] => number(db)
            .and_then(|db| send(Request::SetGate { threshold: Some(db) }, status_text)),
        ["auriculares"] => send(Request::Status, |s| headset_text(&s.headset)),
        ["auriculares", "grabar-eq", preset] => write_curve(preset),
        ["auriculares", what, value] => setting(what, value)
            .and_then(|s| send(Request::SetHeadset(s), |s| headset_text(&s.headset))),
        ["usb", "estado"] => headset_status(),
        ["usb", "escuchar"] => listen(),
        ["usb", "probar-eq"] => try_hardware_eq(),
        ["actualizar"] => update::run(),
        ["actualizar", "--comprobar"] => update::check(),
        ["ayuda" | "--help" | "-h"] => {
            println!("{HELP}");
            Ok(())
        }
        _ => Err(HELP.into()),
    };
    if let Err(e) = result {
        eprintln!("{e}");
        std::process::exit(1);
    }
}

fn channel(name: &str) -> Result<Channel> {
    Channel::from_name(name).ok_or_else(|| "canales: game, chat, media, mic".into())
}

fn yes(text: &str) -> Result<bool> {
    match text {
        "si" | "sí" => Ok(true),
        "no" => Ok(false),
        _ => Err("se espera «si» o «no»".into()),
    }
}

fn number<T: std::str::FromStr>(text: &str) -> Result<T> {
    text.parse().map_err(|_| format!("«{text}» no es un número válido").into())
}

fn setting(what: &str, value: &str) -> Result<HeadsetSetting> {
    Ok(match what {
        "sidetone" => HeadsetSetting::Sidetone(number(value)?),
        "micro" => HeadsetSetting::MicVolume(number(value)?),
        "limitador" => HeadsetSetting::Limiter(yes(value)?),
        "apagado" => HeadsetSetting::AutoOff(number(value)?),
        "luz" => HeadsetSetting::Led(number(value)?),
        _ => return Err(HELP.into()),
    })
}

fn import(file: &str, name: &str) -> Result<()> {
    let text = std::fs::read_to_string(file).map_err(|e| format!("{file}: {e}"))?;
    let curve = nova_proto::import(&text).map_err(|e| format!("{file}: {e}"))?;
    send(Request::SavePreset { name: name.into(), curve }, |_| format!("preset «{name}» guardado"))
}

fn write_curve(preset: &str) -> Result<()> {
    let status = call(&Request::Status)?;
    let found = status.presets.iter().find(|p| p.name == preset);
    let curve = found.ok_or_else(|| format!("el preset «{preset}» no existe"))?.curve;
    send(Request::WriteHeadsetCurve { curve }, |_| format!("«{preset}» grabado en los auriculares"))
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
        let leveler = if c.leveler { ", inteligente" } else { "" };
        lines.push(format!("{:<6} {}{why}, {volume}{leveler}{missing}", c.channel.name(), c.preset));
    }
    lines.push(format!("salida {}", status.output.as_deref().unwrap_or("ninguna")));
    lines.push(format!("micrófono {}", status.input.as_deref().unwrap_or("ninguno")));
    let gate = status.gate.map_or("no".into(), |db| format!("{db} dB"));
    let on = |v| if v { "sí" } else { "no" };
    lines.push(format!(
        "envolvente {}, reducción de ruido {}, puerta {gate}",
        on(status.spatial),
        on(status.denoise)
    ));
    lines.push("apps con sonido:".into());
    for a in status.apps.iter().filter(|a| a.playing) {
        let channel = a.rule.as_ref().map_or("sin canal asignado", |r| r.channel.name());
        lines.push(format!("  {} → {channel}", a.app));
    }
    lines.join("\n")
}

fn headset_text(h: &Headset) -> String {
    if let Some(e) = &h.error {
        return format!("dongle no disponible: {e}");
    }
    if !h.online {
        return if h.dongle { "auriculares apagados" } else { "dongle no conectado" }.into();
    }
    let show = |v: Option<u8>| v.map_or("?".into(), |v| v.to_string());
    let mut lines = vec![format!(
        "batería {} %{}",
        show(h.battery),
        if h.charging { ", cargando" } else { "" }
    )];
    if let Some((game, chat)) = h.chatmix {
        lines.push(format!("ChatMix: game {game} %, chat {chat} %"));
    }
    let limiter = h.limiter.map_or("?", |on| if on { "sí" } else { "no" });
    lines.push(format!(
        "sidetone {}/10, micro {}/15, limitador {limiter}",
        show(h.sidetone),
        show(h.mic_volume)
    ));
    lines.push(format!("apagado {} min, luz {}/3", show(h.auto_off), show(h.led)));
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
