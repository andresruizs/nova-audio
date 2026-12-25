//! Tipos y mensajes que comparten el servicio, la terminal y la ventana.
//!
//! Por el socket va una petición JSON por conexión, en una línea, y vuelve un [`Reply`].

mod curve;

pub use curve::{Curve, BANDS, FREQ_RANGE, GAIN_RANGE, Q_RANGE};
use serde::{Deserialize, Serialize};
use std::io::{self, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    Game,
    Chat,
    Media,
}

impl Channel {
    pub const ALL: [Self; 3] = [Self::Game, Self::Chat, Self::Media];

    pub fn name(self) -> &'static str {
        ["game", "chat", "media"][self as usize]
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.name() == name)
    }

    /// Nombre del dispositivo virtual en PipeWire.
    pub fn sink(self) -> String {
        format!("nova_{}", self.name())
    }

    /// Nombre del flujo que lleva el canal a los auriculares.
    pub fn output(self) -> String {
        format!("nova_{}_out", self.name())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Request {
    Status,
    Reload,
    /// Cambio a mano, solo para esta sesión.
    Preset { channel: Channel, preset: String },
    /// Olvida los cambios a mano.
    Auto { channel: Channel },
    /// De 0 a 100, con la misma escala que el mezclador del sistema.
    Volume { channel: Channel, volume: u8 },
    Mute { channel: Channel, mute: bool },
    /// Hace sonar una curva sin guardarla; `None` la quita. Caduca si se deja de pedir el estado.
    Preview { channel: Channel, curve: Option<Curve> },
    // Las siguientes editan config.toml.
    SetOutput { output: Option<String> },
    SetDefault { channel: Channel, preset: String },
    SetApp { app: String, channel: Channel, preset: Option<String> },
    RemoveApp { app: String },
    SavePreset { name: String, curve: Curve },
    RemovePreset { name: String },
}

/// El estado tras cumplir la petición, o el motivo por el que no se cumplió.
pub type Reply = Result<Status, String>;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Status {
    pub channels: Vec<ChannelStatus>,
    /// Salida en uso.
    pub output: Option<String>,
    /// Salida fijada en la configuración.
    pub configured_output: Option<String>,
    pub outputs: Vec<Output>,
    pub presets: Vec<Preset>,
    pub apps: Vec<App>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChannelStatus {
    pub channel: Channel,
    pub available: bool,
    pub preset: String,
    /// Aplicación que decide el preset.
    pub app: Option<String>,
    pub manual: bool,
    pub volume: u8,
    pub mute: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Output {
    pub name: String,
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Preset {
    pub name: String,
    pub curve: Curve,
    /// Está en config.toml.
    pub custom: bool,
    /// Es de serie: borrarlo de config.toml recupera el original.
    pub builtin: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct App {
    /// Clave estable, p. ej. `steam:730`.
    pub app: String,
    /// Nombre que da la propia app, si está sonando.
    pub name: Option<String>,
    pub playing: bool,
    pub channel: Option<Channel>,
    pub preset: Option<String>,
}

pub fn runtime_dir() -> io::Result<PathBuf> {
    std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .ok_or_else(|| io::Error::other("falta XDG_RUNTIME_DIR; ¿hay sesión de usuario?"))
}

pub fn socket() -> io::Result<PathBuf> {
    Ok(runtime_dir()?.join("nova-audio.sock"))
}

#[derive(Debug)]
pub enum CallError {
    /// El servicio no está en marcha o no contesta.
    Unreachable(String),
    /// El servicio ha rechazado la petición.
    Rejected(String),
}

impl std::fmt::Display for CallError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unreachable(e) => write!(f, "el servicio no responde: {e}"),
            Self::Rejected(e) => f.write_str(e),
        }
    }
}

impl std::error::Error for CallError {}

pub fn call(request: &Request) -> Result<Status, CallError> {
    let exchange = || -> io::Result<Reply> {
        let mut stream = UnixStream::connect(socket()?)?;
        stream.set_read_timeout(Some(Duration::from_secs(1)))?;
        stream.set_write_timeout(Some(Duration::from_secs(1)))?;
        let mut line = serde_json::to_string(request)?;
        line.push('\n');
        stream.write_all(line.as_bytes())?;
        let mut reply = String::new();
        stream.read_to_string(&mut reply)?;
        Ok(serde_json::from_str(&reply)?)
    };
    exchange().map_err(|e| CallError::Unreachable(e.to_string()))?.map_err(CallError::Rejected)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn las_peticiones_van_en_una_linea() {
        let r = Request::SavePreset { name: "a\nb".into(), curve: Curve::default() };
        let text = serde_json::to_string(&r).unwrap();
        assert!(!text.contains('\n'));
        assert_eq!(serde_json::from_str::<Request>(&text).unwrap(), r);
    }
}
