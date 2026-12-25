//! Tipos y mensajes que comparten el servicio, la terminal y la ventana.
//!
//! Por el socket va una petición JSON por conexión, en una línea, y vuelve un [`Reply`].

mod curve;
mod import;

pub use curve::{Curve, Kind, BANDS, FREQ_RANGE, GAIN_RANGE, Q_RANGE, RATE};
pub use import::import;
use serde::{Deserialize, Serialize};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    Game,
    Chat,
    Media,
    /// El micrófono ya procesado, que las apps ven como otra entrada.
    Mic,
}

impl Channel {
    pub const ALL: [Self; 4] = [Self::Game, Self::Chat, Self::Media, Self::Mic];
    /// Los que reproducen sonido y pueden recibir apps.
    pub const PLAYBACK: [Self; 3] = [Self::Game, Self::Chat, Self::Media];

    pub fn name(self) -> &'static str {
        ["game", "chat", "media", "mic"][self as usize]
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.name() == name)
    }

    /// Nombre del dispositivo virtual en PipeWire.
    pub fn node(self) -> String {
        format!("nova_{}", self.name())
    }

    /// Nombre del flujo que une el canal con los auriculares o, en `Mic`, con su micrófono.
    pub fn link(self) -> String {
        format!("nova_{}_{}", self.name(), if self == Self::Mic { "in" } else { "out" })
    }
}

/// Un ajuste que se guarda en los auriculares.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HeadsetSetting {
    /// Oírse a uno mismo, de 0 a 10.
    Sidetone(u8),
    /// De 0 a 15.
    MicVolume(u8),
    Limiter(bool),
    /// Minutos sin uso hasta apagarse; 0 es nunca.
    AutoOff(u8),
    /// Brillo de la luz de micro silenciado, de 0 a 3.
    Led(u8),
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
    SetApp(AppRule),
    /// Sube o baja su prioridad un puesto.
    MoveApp { app: String, up: bool },
    RemoveApp { app: String },
    SavePreset { name: String, curve: Curve },
    RemovePreset { name: String },
    SetInput { input: Option<String> },
    /// Volumen inteligente de un canal.
    SetLeveler { channel: Channel, on: bool },
    /// Sonido envolvente en Game. Reinicia los canales: hay un corte breve.
    SetSpatial { on: bool },
    SetDenoise { on: bool },
    /// Umbral de la puerta de ruido en dB; `None` la quita.
    SetGate { threshold: Option<f32> },
    SetHeadset(HeadsetSetting),
    /// Graba una curva en la memoria de los auriculares.
    WriteHeadsetCurve { curve: Curve },
    /// Mantiene la conexión y envía un [`Reply`] por línea con cada cambio.
    Watch,
}

/// Qué hacer mientras una app está abierta.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppRule {
    /// Clave estable, p. ej. `steam:730`.
    pub app: String,
    pub channel: Channel,
    #[serde(default)]
    pub preset: Option<String>,
    /// Sidetone de los auriculares, de 0 a 10.
    #[serde(default)]
    pub sidetone: Option<u8>,
    /// Volumen del micro de los auriculares, de 0 a 15.
    #[serde(default)]
    pub mic_volume: Option<u8>,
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
    pub input: Option<String>,
    pub configured_input: Option<String>,
    pub inputs: Vec<Output>,
    pub presets: Vec<Preset>,
    pub apps: Vec<App>,
    pub spatial: bool,
    pub denoise: bool,
    pub gate: Option<f32>,
    pub headset: Headset,
}

/// Lo que se sabe de los auriculares; `None` es que aún no lo han dicho.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Headset {
    /// El dongle está conectado y se puede usar.
    pub dongle: bool,
    /// Por qué no se puede usar un dongle que sí está.
    pub error: Option<String>,
    pub online: bool,
    pub battery: Option<u8>,
    pub charging: bool,
    /// Volumen de Game y Chat según la rueda, de 0 a 100. Solo en el 5X.
    pub chatmix: Option<(u8, u8)>,
    pub sidetone: Option<u8>,
    pub mic_volume: Option<u8>,
    pub limiter: Option<bool>,
    pub auto_off: Option<u8>,
    pub led: Option<u8>,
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
    pub leveler: bool,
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
    pub app: String,
    /// Nombre que da la propia app, si está sonando.
    pub name: Option<String>,
    pub playing: bool,
    /// Lo configurado para ella.
    pub rule: Option<AppRule>,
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

fn connect(request: &Request) -> io::Result<UnixStream> {
    let mut stream = UnixStream::connect(socket()?)?;
    stream.set_write_timeout(Some(Duration::from_secs(1)))?;
    let mut line = serde_json::to_string(request)?;
    line.push('\n');
    stream.write_all(line.as_bytes())?;
    Ok(stream)
}

pub fn call(request: &Request) -> Result<Status, CallError> {
    let exchange = || -> io::Result<Reply> {
        let mut stream = connect(request)?;
        stream.set_read_timeout(Some(Duration::from_secs(1)))?;
        let mut reply = String::new();
        stream.read_to_string(&mut reply)?;
        Ok(serde_json::from_str(&reply)?)
    };
    exchange().map_err(|e| CallError::Unreachable(e.to_string()))?.map_err(CallError::Rejected)
}

/// Bloquea y llama a `changed` con cada cambio de estado, hasta que el servicio se cierre.
pub fn watch(mut changed: impl FnMut(Status)) -> io::Result<()> {
    for line in BufReader::new(connect(&Request::Watch)?).lines() {
        if let Ok(status) = serde_json::from_str::<Reply>(&line?)? {
            changed(status);
        }
    }
    Ok(())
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
