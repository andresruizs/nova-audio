//! Cambios en el texto de config.toml que conservan comentarios y orden.

use nova_proto::{AppRule, Channel, Curve, HeadsetSetting, Kind};
use toml_edit::{value, Array, ArrayOfTables, DocumentMut, Item, Table};

type Result = std::result::Result<(), String>;

/// Escribe una clave o la quita para volver al valor por defecto.
fn put(table: &mut Table, key: &str, new: Option<impl Into<toml_edit::Value>>) {
    match new {
        Some(v) => table[key] = value(v),
        None => {
            table.remove(key);
        }
    }
}

pub fn set_output(doc: &mut DocumentMut, output: Option<&str>) -> Result {
    put(doc, "output", output);
    Ok(())
}

pub fn set_input(doc: &mut DocumentMut, input: Option<&str>) -> Result {
    put(doc, "input", input);
    Ok(())
}

pub fn set_spatial(doc: &mut DocumentMut, on: bool) -> Result {
    put(doc, "spatial", on.then_some(true));
    Ok(())
}

pub fn set_levelers(doc: &mut DocumentMut, channels: &[Channel]) -> Result {
    let names: Array = channels.iter().map(|c| c.name()).collect();
    put(doc, "leveler", (!channels.is_empty()).then_some(names));
    Ok(())
}

pub fn set_microphone(doc: &mut DocumentMut, denoise: bool, gate: Option<f32>) -> Result {
    let table = table(doc, "microphone")?;
    put(table, "denoise", denoise.then_some(true));
    put(table, "gate", gate.map(f64::from));
    Ok(())
}

pub fn set_headset(doc: &mut DocumentMut, setting: HeadsetSetting) -> Result {
    let (key, new) = match setting {
        HeadsetSetting::Sidetone(v) => ("sidetone", value(i64::from(v))),
        HeadsetSetting::MicVolume(v) => ("mic_volume", value(i64::from(v))),
        HeadsetSetting::Limiter(v) => ("limiter", value(v)),
        HeadsetSetting::AutoOff(v) => ("auto_off", value(i64::from(v))),
        HeadsetSetting::Led(v) => ("led", value(i64::from(v))),
    };
    table(doc, "headset")?[key] = new;
    Ok(())
}

/// Tabla `[name]`, creándola si falta.
fn table<'a>(doc: &'a mut DocumentMut, name: &str) -> std::result::Result<&'a mut Table, String> {
    doc.entry(name)
        .or_insert_with(|| {
            let mut t = Table::new();
            // Sin cabecera propia cuando solo contiene subtablas.
            t.set_implicit(true);
            Item::Table(t)
        })
        .as_table_mut()
        .ok_or_else(|| format!("«{name}» no está escrito como [{name}]; edítalo a mano"))
}

fn apps(doc: &mut DocumentMut) -> std::result::Result<&mut ArrayOfTables, String> {
    doc.entry("apps")
        .or_insert_with(|| Item::ArrayOfTables(ArrayOfTables::new()))
        .as_array_of_tables_mut()
        .ok_or_else(|| "las apps no están escritas como [[apps]]; edítalas a mano".into())
}

fn is_app(t: &Table, app: &str) -> bool {
    t.get("app").and_then(Item::as_str) == Some(app)
}

pub fn set_default(doc: &mut DocumentMut, channel: Channel, preset: &str) -> Result {
    table(doc, "channels")?[channel.name()] = value(preset);
    Ok(())
}

pub fn set_app(doc: &mut DocumentMut, rule: &AppRule) -> Result {
    let apps = apps(doc)?;
    let app = rule.app.as_str();
    if !apps.iter().any(|t| is_app(t, app)) {
        let mut t = Table::new();
        t["app"] = value(app);
        apps.push(t);
    }
    let entry = apps.iter_mut().find(|t| is_app(t, app)).expect("se acaba de asegurar");
    entry["channel"] = value(rule.channel.name());
    put(entry, "preset", rule.preset.as_deref());
    put(entry, "sidetone", rule.sidetone.map(i64::from));
    put(entry, "mic_volume", rule.mic_volume.map(i64::from));
    Ok(())
}

/// Cambia la prioridad de una app un puesto. En los extremos no hace nada.
pub fn move_app(doc: &mut DocumentMut, app: &str, up: bool) -> Result {
    let apps = apps(doc)?;
    let mut tables: Vec<Table> = apps.iter().cloned().collect();
    let Some(from) = tables.iter().position(|t| is_app(t, app)) else {
        return Err(format!("la app «{app}» no está configurada"));
    };
    let to = if up { from.checked_sub(1) } else { Some(from + 1).filter(|i| *i < tables.len()) };
    let Some(to) = to else { return Ok(()) };
    // Al escribir se ordena por posición: se quedan donde estaban y se cambia el contenido.
    let positions: Vec<_> = tables.iter().map(Table::position).collect();
    tables.swap(from, to);
    apps.clear();
    for (mut t, position) in tables.into_iter().zip(positions) {
        t.set_position(position);
        apps.push(t);
    }
    Ok(())
}

pub fn remove_app(doc: &mut DocumentMut, app: &str) -> Result {
    apps(doc)?.retain(|t| !is_app(t, app));
    Ok(())
}

pub fn save_preset(doc: &mut DocumentMut, name: &str, curve: &Curve) -> Result {
    // Redondeo a centésimas: 0.1_f32 pasaría a escribirse 0.10000000149011612.
    let numbers = |v: &[f32]| -> Array {
        v.iter().map(|x| (f64::from(*x) * 100.0).round() / 100.0).collect()
    };
    let presets = table(doc, "presets")?;
    let preset = presets
        .entry(name)
        .or_insert_with(|| Item::Table(Table::new()))
        .as_table_like_mut()
        .ok_or_else(|| format!("el preset «{name}» no es una tabla"))?;
    let default = Curve::default();
    preset.insert("gains", value(numbers(&curve.gains)));
    for (key, current, usual) in [("freqs", &curve.freqs, &default.freqs), ("q", &curve.q, &default.q)] {
        if current == usual {
            preset.remove(key);
        } else {
            preset.insert(key, value(numbers(current)));
        }
    }
    if curve.types == default.types {
        preset.remove("types");
    } else {
        let names: Array = curve.types.iter().map(|k| kind_name(*k)).collect();
        preset.insert("types", value(names));
    }
    Ok(())
}

/// El mismo nombre que lee serde.
fn kind_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Peak => "peak",
        Kind::LowShelf => "lowshelf",
        Kind::HighShelf => "highshelf",
        Kind::LowPass => "lowpass",
        Kind::HighPass => "highpass",
    }
}

pub fn remove_preset(doc: &mut DocumentMut, name: &str) -> Result {
    table(doc, "presets")?.remove(name);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    const EXAMPLE: &str = include_str!("../config.ejemplo.toml");

    fn rule(app: &str, channel: Channel, preset: Option<&str>) -> AppRule {
        AppRule { app: app.into(), channel, preset: preset.map(str::to_owned), sidetone: None, mic_volume: None }
    }

    fn edit(text: &str, f: impl FnOnce(&mut DocumentMut) -> Result) -> String {
        let mut doc = text.parse().unwrap();
        f(&mut doc).unwrap();
        let out = doc.to_string();
        Config::parse(&out).unwrap_or_else(|e| panic!("{e}\n{out}"));
        out
    }

    #[test]
    fn conserva_los_comentarios() {
        let out = edit(EXAMPLE, |d| set_app(d, &rule("steam:730", Channel::Media, None)));
        assert!(out.contains("# Preset habitual de cada canal."));
        let c = Config::parse(&out).unwrap();
        assert_eq!(c.channel_of("steam:730"), Some(Channel::Media));
        assert_eq!(out.matches("steam:730").count(), 1);
    }

    #[test]
    fn crea_lo_que_falta_en_un_archivo_vacio() {
        let mut curve = Curve::from_gains([0.1; 10]);
        curve.types = std::array::from_fn(|i| Kind::ALL[i % 5]);
        let out = edit("", |d| {
            save_preset(d, "mi preset", &curve)?;
            set_app(d, &rule("exe:a b", Channel::Game, Some("mi preset")))?;
            set_default(d, Channel::Chat, "graves")?;
            set_headset(d, HeadsetSetting::Sidetone(4))?;
            set_microphone(d, true, Some(-45.0))?;
            set_levelers(d, &[Channel::Chat])?;
            set_spatial(d, true)?;
            set_input(d, Some("micro"))?;
            set_output(d, Some("salida"))
        });
        let c = Config::parse(&out).unwrap();
        assert_eq!(c.curve("mi preset"), Some(&curve));
        assert_eq!(c.output.as_deref(), Some("salida"));
        assert_eq!((c.headset.sidetone, c.microphone.gate, c.spatial), (Some(4), Some(-45.0), true));
        assert!(c.microphone.denoise && c.leveler == [Channel::Chat]);
        assert!(!out.contains("freqs"), "{out}");
    }

    #[test]
    fn borra_apps_y_presets() {
        let out = edit(EXAMPLE, |d| {
            remove_app(d, "exe:mpv")?;
            remove_preset(d, "voces")
        });
        assert!(!out.contains("exe:mpv") && !out.contains("[presets.voces]"));
        assert!(out.contains("exe:discord"));
    }

    #[test]
    fn reordena_las_apps_con_sus_comentarios() {
        let text = "[[apps]]\napp = \"a\"\nchannel = \"game\"\n\n# Sobre b\n[[apps]]\napp = \"b\"\nchannel = \"chat\"\n\n[headset]\nled = 1\n";
        let order = |t: &str| Config::parse(t).unwrap().rules().iter().map(|r| r.app.clone()).collect::<String>();
        let out = edit(text, |d| move_app(d, "b", true));
        assert_eq!(order(&out), "ba", "{out}");
        assert!(out.find("# Sobre b").unwrap() < out.find("app = \"b\"").unwrap());
        assert!(out.find("[headset]").unwrap() > out.find("app = \"a\"").unwrap());
        assert_eq!(order(&edit(&out, |d| move_app(d, "b", true))), "ba");
        assert_eq!(order(&edit(&out, |d| move_app(d, "b", false))), "ab");
    }

    #[test]
    fn avisa_si_no_puede_editar() {
        let mut doc = "apps = [{app = \"a\", channel = \"game\"}]".parse().unwrap();
        assert!(remove_app(&mut doc, "a").is_err());
    }
}
