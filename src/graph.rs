//! Descripción de los canales para `filter-chain` de PipeWire y los controles que cambian en marcha.

use nova_proto::{Channel, Curve, BANDS, RATE};
use pipewire::spa::pod::{self, serialize::PodSerializer, Value};
use pipewire::spa::sys::{SPA_PARAM_Props, SPA_PROP_params, SPA_TYPE_OBJECT_Props};
use std::fmt::Write;
use std::io::Cursor;
use std::path::{Path, PathBuf};

/// Los que recibe el efecto, por su lugar en [`Curve::coefficients`]; `a0` siempre es 1.
const COEFFICIENTS: [(&str, usize); 5] = [("b0", 0), ("b1", 1), ("b2", 2), ("a1", 4), ("a2", 5)];
/// Orden de PipeWire para 7.1; coincide con los nombres de las entradas del efecto.
const SURROUND: [&str; 8] = ["FL", "FR", "FC", "LFE", "RL", "RR", "SL", "SR"];

pub type Controls = Vec<(String, f32)>;

/// Controles para que suene `curve`. El efecto se encarga de que el cambio no haga clic.
pub fn curve(curve: &Curve) -> Controls {
    let mut controls = vec![("eq:Preamp".into(), curve.preamp())];
    for band in 0..BANDS {
        let c = curve.coefficients(band);
        controls.extend(COEFFICIENTS.map(|(name, i)| (format!("eq:{band} {name}"), c[i] as f32)));
    }
    controls
}

/// Volumen inteligente, ganancia de ChatMix y volumen del canal, como amplitudes de 0 a 1.
pub fn level(leveler: bool, chatmix: f32, volume: f32) -> Controls {
    vec![
        ("level:Enabled".into(), f32::from(u8::from(leveler))),
        ("level:Gain".into(), chatmix),
        ("level:Volume".into(), volume),
    ]
}

/// Limpieza del micro.
pub fn microphone(denoise: bool, gate: Option<f32>) -> Controls {
    vec![
        ("denoise:Enabled".into(), f32::from(u8::from(denoise))),
        ("gate:Threshold".into(), gate.map_or(0.0, |db| 10f32.powf(db / 20.0))),
    ]
}

/// Parámetro `Props` serializado, para aplicar todos los controles a la vez.
pub fn props(controls: Controls) -> Vec<u8> {
    let params = controls
        .into_iter()
        .flat_map(|(name, value)| [Value::String(name), Value::Float(value)])
        .collect();
    let object = Value::Object(pod::Object {
        type_: SPA_TYPE_OBJECT_Props,
        id: SPA_PARAM_Props,
        properties: vec![pod::Property::new(SPA_PROP_params, Value::Struct(params))],
    });
    PodSerializer::serialize(Cursor::new(Vec::new()), &object)
        .expect("escribir en memoria no falla")
        .0
        .into_inner()
}

/// Complemento LADSPA con nuestros efectos.
const PLUGIN: &str = "libnova_fx";

/// Su carpeta: la del programa o `../lib/nova-audio`. PipeWire la busca en `LADSPA_PATH`.
pub fn plugin_dir() -> Result<PathBuf, String> {
    let file = format!("{PLUGIN}.so");
    let exe = std::env::current_exe().and_then(|p| p.canonicalize()).map_err(|e| e.to_string())?;
    let dir = exe.parent().unwrap_or(Path::new("/"));
    [dir.to_owned(), dir.join("../lib/nova-audio")]
        .into_iter()
        .find(|d| d.join(&file).exists())
        .ok_or_else(|| format!("falta {file}; vuelve a ejecutar instalar.sh"))
}

#[derive(Default)]
struct Graph {
    nodes: String,
    links: String,
}

impl Graph {
    fn effect(&mut self, name: &str, label: &str, controls: &[(&str, f64)]) {
        let controls: String = controls.iter().map(|(k, v)| format!("\"{k}\" = {v:?} ")).collect();
        let _ = writeln!(
            self.nodes,
            "{{ type = ladspa plugin = {PLUGIN} label = {label} name = {name} control = {{ {controls}}} }}"
        );
    }

    fn link(&mut self, output: &str, input: &str) {
        let _ = writeln!(self.links, "{{ output = \"{output}\" input = \"{input}\" }}");
    }

    fn equalizer(&mut self, label: &str) {
        let flat = curve(&Curve::default());
        let controls: Vec<_> =
            flat.iter().map(|(name, v)| (name.trim_start_matches("eq:"), f64::from(*v))).collect();
        self.effect("eq", label, &controls);
    }
}

fn module(channel: Channel, spatial: bool) -> String {
    let mut g = Graph::default();
    let quoted = |ports: &[String]| ports.iter().map(|p| format!("\"{p}\" ")).collect::<String>();
    let (inputs, outputs, capture, playback);
    let (node, link) = (channel.node(), channel.link());
    if channel == Channel::Mic {
        g.effect("denoise", "nova_denoise", &[("Enabled", 0.0)]);
        g.effect("gate", "nova_gate", &[("Threshold", 0.0)]);
        g.link("denoise:Out", "gate:In");
        g.equalizer("nova_eq_mono");
        g.link("gate:Out", "eq:In");
        inputs = vec!["denoise:In".to_owned()];
        outputs = vec!["eq:Out".to_owned()];
        // Pasivo: sin nadie grabando, ni abre el micro ni gasta.
        capture = format!("node.name = {link} node.passive = true audio.position = [ MONO ]");
        playback = format!("node.name = {node} media.class = Audio/Source audio.position = [ MONO ]");
    } else {
        let position = if spatial {
            g.effect("surround", "nova_surround", &[]);
            inputs = SURROUND.iter().map(|p| format!("surround:{p}")).collect();
            SURROUND.join(" ")
        } else {
            inputs = vec!["eq:In L".to_owned(), "eq:In R".to_owned()];
            "FL FR".into()
        };
        g.effect("level", "nova_leveler", &[("Enabled", 0.0), ("Gain", 1.0), ("Volume", 1.0)]);
        g.equalizer("nova_eq");
        for side in ["L", "R"] {
            if spatial {
                g.link(&format!("surround:Out {side}"), &format!("eq:In {side}"));
            }
            g.link(&format!("eq:Out {side}"), &format!("level:In {side}"));
        }
        outputs = vec!["level:Out L".to_owned(), "level:Out R".to_owned()];
        capture = format!("node.name = {node} media.class = Audio/Sink audio.position = [ {position} ]");
        playback = format!("node.name = {link} node.passive = true audio.position = [ FL FR ]");
    }
    let Graph { nodes, links } = g;
    format!(
        r#"{{ name = libpipewire-module-filter-chain args = {{
  node.description = "Nova {channel:?}"
  audio.rate = {RATE}
  filter.graph = {{
  nodes = [
{nodes}]
  links = [
{links}]
  inputs = [ {} ]
  outputs = [ {} ]
  }}
  capture.props = {{ {capture} audio.channels = {} }}
  playback.props = {{ {playback} audio.channels = {} }}
}} }}
"#,
        quoted(&inputs),
        quoted(&outputs),
        inputs.len(),
        outputs.len(),
    )
}

/// Configuración para `pipewire -c`: un proceso con todos los canales.
pub fn config(spatial: bool) -> String {
    let channels: String =
        Channel::ALL.into_iter().map(|c| module(c, spatial && c == Channel::Game)).collect();
    format!(
        r#"context.properties = {{ log.level = 2 }}
context.spa-libs = {{
  audio.convert.* = audioconvert/libspa-audioconvert
  support.* = support/libspa-support
}}
context.modules = [
{{ name = libpipewire-module-rt flags = [ ifexists nofail ] }}
{{ name = libpipewire-module-protocol-native }}
{{ name = libpipewire-module-client-node }}
{{ name = libpipewire-module-adapter }}
{channels}]
"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cada_control_apunta_a_un_nodo_que_existe() {
        for spatial in [false, true] {
            let text = config(spatial);
            let mut names = curve(&Curve::default());
            names.extend(level(true, 1.0, 1.0));
            names.extend(microphone(true, Some(-40.0)));
            for (name, _) in names {
                let node = name.split(':').next().unwrap();
                assert!(text.contains(&format!("name = {node} ")), "{node}");
            }
            assert_eq!(text.contains("nova_surround"), spatial);
            assert!(text.contains("plugin = libnova_fx "));
        }
    }
}
