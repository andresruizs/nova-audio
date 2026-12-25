//! Cambios en el texto de config.toml que conservan comentarios y orden.

use nova_proto::{Channel, Curve};
use toml_edit::{value, Array, ArrayOfTables, DocumentMut, Item, Table};

type Result = std::result::Result<(), String>;

pub fn set_output(doc: &mut DocumentMut, output: Option<&str>) -> Result {
    match output {
        Some(name) => doc["output"] = value(name),
        None => {
            doc.remove("output");
        }
    }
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

pub fn set_app(doc: &mut DocumentMut, app: &str, channel: Channel, preset: Option<&str>) -> Result {
    let apps = apps(doc)?;
    if !apps.iter().any(|t| is_app(t, app)) {
        let mut t = Table::new();
        t["app"] = value(app);
        apps.push(t);
    }
    let entry = apps.iter_mut().find(|t| is_app(t, app)).expect("se acaba de asegurar");
    entry["channel"] = value(channel.name());
    match preset {
        Some(p) => entry["preset"] = value(p),
        None => {
            entry.remove("preset");
        }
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
    Ok(())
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

    fn edit(text: &str, f: impl FnOnce(&mut DocumentMut) -> Result) -> String {
        let mut doc = text.parse().unwrap();
        f(&mut doc).unwrap();
        let out = doc.to_string();
        Config::parse(&out).unwrap_or_else(|e| panic!("{e}\n{out}"));
        out
    }

    #[test]
    fn conserva_los_comentarios() {
        let out = edit(EXAMPLE, |d| set_app(d, "steam:730", Channel::Media, None));
        assert!(out.contains("# Preset habitual de cada canal."));
        let c = Config::parse(&out).unwrap();
        assert_eq!(c.channel_of("steam:730"), Some(Channel::Media));
        assert_eq!(out.matches("steam:730").count(), 1);
    }

    #[test]
    fn crea_lo_que_falta_en_un_archivo_vacio() {
        let curve = Curve::from_gains([0.1; 10]);
        let out = edit("", |d| {
            save_preset(d, "mi preset", &curve)?;
            set_app(d, "exe:a b", Channel::Game, Some("mi preset"))?;
            set_default(d, Channel::Chat, "graves")?;
            set_output(d, Some("salida"))
        });
        let c = Config::parse(&out).unwrap();
        assert_eq!(c.curve("mi preset"), Some(&curve));
        assert_eq!(c.output.as_deref(), Some("salida"));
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
    fn avisa_si_no_puede_editar() {
        let mut doc = "apps = [{app = \"a\", channel = \"game\"}]".parse().unwrap();
        assert!(remove_app(&mut doc, "a").is_err());
    }
}
