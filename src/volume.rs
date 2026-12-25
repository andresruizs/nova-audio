//! Volumen de los canales: lectura de PipeWire y memoria entre sesiones.

use nova_proto::Channel;
use pipewire::spa::pod::{self, deserialize::PodDeserializer, serialize::PodSerializer, Value, ValueArray};
use pipewire::spa::sys::{SPA_PARAM_Props, SPA_PROP_channelVolumes, SPA_PROP_mute, SPA_TYPE_OBJECT_Props};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::{self, Cursor};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Volume {
    /// De 0 a 100 en la escala cúbica de los mezcladores.
    pub percent: u8,
    pub mute: bool,
}

impl Default for Volume {
    fn default() -> Self {
        Self { percent: 100, mute: false }
    }
}

impl Volume {
    /// Amplitud de un porcentaje en la escala cúbica.
    pub fn linear(percent: u8) -> f32 {
        (f32::from(percent) / 100.0).powi(3)
    }

    pub fn props(self, channels: usize) -> Vec<u8> {
        let linear = Self::linear(self.percent);
        let object = Value::Object(pod::Object {
            type_: SPA_TYPE_OBJECT_Props,
            id: SPA_PARAM_Props,
            properties: vec![
                pod::Property::new(SPA_PROP_mute, Value::Bool(self.mute)),
                pod::Property::new(
                    SPA_PROP_channelVolumes,
                    Value::ValueArray(ValueArray::Float(vec![linear; channels])),
                ),
            ],
        });
        PodSerializer::serialize(Cursor::new(Vec::new()), &object)
            .expect("escribir en memoria no falla")
            .0
            .into_inner()
    }

    /// Actualiza lo que traiga un parámetro `Props`; puede traer solo una parte.
    pub fn update(&mut self, pod: &[u8]) {
        let Ok((_, Value::Object(object))) = PodDeserializer::deserialize_any_from(pod) else { return };
        for p in object.properties {
            match (p.key, p.value) {
                (key, Value::Bool(mute)) if key == SPA_PROP_mute => self.mute = mute,
                (key, Value::ValueArray(ValueArray::Float(v)))
                    if key == SPA_PROP_channelVolumes && !v.is_empty() =>
                {
                    let loudest = v.iter().copied().fold(0.0, f32::max);
                    self.percent = (loudest.cbrt() * 100.0).round().min(100.0) as u8;
                }
                _ => {}
            }
        }
    }
}

pub type Volumes = BTreeMap<Channel, Volume>;

fn path() -> Option<PathBuf> {
    let var = |name| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    let dir = var("XDG_STATE_HOME").or_else(|| Some(var("HOME")?.join(".local/state")))?;
    Some(dir.join("nova-audio/volumes.json"))
}

/// Si falta o está dañado, todo al 100 %.
pub fn load() -> Volumes {
    path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

pub fn save(volumes: &Volumes) -> io::Result<()> {
    let path = path().ok_or_else(|| io::Error::other("no se conoce la carpeta personal"))?;
    crate::config::write_atomic(&path, &serde_json::to_string(volumes)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ida_y_vuelta_por_pipewire() {
        for percent in [0, 1, 33, 50, 99, 100] {
            let sent = Volume { percent, mute: percent == 50 };
            let mut read = Volume::default();
            read.update(&sent.props(2));
            assert_eq!(read, sent);
        }
        let mut v = Volume { percent: 7, mute: true };
        v.update(b"nada");
        assert_eq!(v, Volume { percent: 7, mute: true });
    }
}
