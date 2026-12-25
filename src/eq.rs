//! Canales virtuales con EQ de 10 bandas sobre `filter-chain` de PipeWire.

use nova_proto::{Channel, Curve, BANDS};
use pipewire::spa::pod::{self, serialize::PodSerializer, Value};
use pipewire::spa::sys::{SPA_PARAM_Props, SPA_PROP_params, SPA_TYPE_OBJECT_Props};
use std::fmt::Write;
use std::io::Cursor;

/// Controles de la cadena `chain` (0 o 1) para que suene `curve`.
pub fn controls(curve: &Curve, chain: usize) -> Vec<(String, f32)> {
    let mut controls = vec![(format!("c{chain}_preamp:Mult"), curve.preamp())];
    for i in 0..BANDS {
        controls.push((format!("c{chain}_b{i}:Freq"), curve.freqs[i]));
        controls.push((format!("c{chain}_b{i}:Q"), curve.q[i]));
        controls.push((format!("c{chain}_b{i}:Gain"), curve.gains[i]));
    }
    controls
}

/// Mezcla de las dos cadenas: solo suena la 0 con `t` = 0 y solo la 1 con `t` = 1.
pub fn mix(t: f32) -> Vec<(String, f32)> {
    vec![("mix:Gain 1".into(), 1.0 - t), ("mix:Gain 2".into(), t)]
}

/// Parámetro `Props` serializado, para aplicar todos los controles a la vez.
pub fn props(controls: Vec<(String, f32)>) -> Vec<u8> {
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

/// Dos cadenas de EQ iguales en paralelo. PipeWire reinicia un filtro al cambiarlo, y eso
/// se oye; por eso se ajusta la cadena que está en silencio y luego se funde hacia ella.
fn channel_module(channel: Channel) -> String {
    let mut nodes = String::from("{ type = builtin name = in label = copy }\n");
    let mut links = String::new();
    for chain in 0..2 {
        let preamp = format!("c{chain}_preamp");
        let _ = writeln!(
            nodes,
            "{{ type = builtin name = {preamp} label = linear control = {{ \"Mult\" = 1.0 \"Add\" = 0.0 }} }}"
        );
        let _ = writeln!(links, "{{ output = \"in:Out\" input = \"{preamp}:In\" }}");
        let mut previous = preamp;
        for (i, freq) in Curve::default().freqs.iter().enumerate() {
            let label = match i {
                0 => "bq_lowshelf",
                9 => "bq_highshelf",
                _ => "bq_peaking",
            };
            let name = format!("c{chain}_b{i}");
            let _ = writeln!(
                nodes,
                "{{ type = builtin name = {name} label = {label} control = {{ \"Freq\" = {freq:.1} \"Q\" = 1.0 \"Gain\" = 0.0 }} }}"
            );
            let _ = writeln!(links, "{{ output = \"{previous}:Out\" input = \"{name}:In\" }}");
            previous = name;
        }
        let _ = writeln!(links, "{{ output = \"{previous}:Out\" input = \"mix:In {}\" }}", chain + 1);
    }
    nodes.push_str(
        "{ type = builtin name = mix label = mixer control = { \"Gain 1\" = 1.0 \"Gain 2\" = 0.0 } }\n",
    );
    let (sink, output) = (channel.sink(), channel.output());
    let description = format!("Nova {channel:?}");
    format!(
        r#"{{ name = libpipewire-module-filter-chain args = {{
  node.description = "{description}"
  audio.channels = 2
  audio.position = [ FL FR ]
  filter.graph = {{ nodes = [
{nodes}] links = [
{links}]
  inputs = [ "in:In" ]
  outputs = [ "mix:Out" ]
  }}
  capture.props = {{ node.name = {sink} media.class = Audio/Sink }}
  playback.props = {{ node.name = {output} node.passive = true }}
}} }}
"#
    )
}

/// Configuración para `pipewire -c`: un proceso con todos los canales.
pub fn config() -> String {
    let channels: String = Channel::ALL.into_iter().map(channel_module).collect();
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
    fn la_configuracion_tiene_un_canal_completo_por_nombre() {
        let c = config();
        assert_eq!(c.matches("label = bq_").count(), 60);
        for ch in Channel::ALL {
            assert!(c.contains(&format!("node.name = {} media.class = Audio/Sink", ch.sink())));
        }
    }
}
