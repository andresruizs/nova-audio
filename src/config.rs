//! Configuración en `~/.config/nova-audio/config.toml`.

use crate::engine::{Engine, Rule};
use crate::headset;
use nova_proto::{App as AppStatus, AppRule, Channel, Curve, HeadsetSetting, Kind, Preset};
use serde::Deserialize;
use std::collections::{BTreeMap, HashSet};
use std::io;
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};
use toml_edit::DocumentMut;

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Microphone {
    pub denoise: bool,
    /// Umbral en dB de la puerta de ruido.
    pub gate: Option<f32>,
}

/// Ajustes de los auriculares; los que faltan no se tocan.
#[derive(Debug, Default, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct HeadsetConfig {
    pub sidetone: Option<u8>,
    pub mic_volume: Option<u8>,
    pub limiter: Option<bool>,
    pub auto_off: Option<u8>,
    pub led: Option<u8>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Config {
    /// `node.name` de la salida. Sin él se buscan los auriculares.
    pub output: Option<String>,
    /// `node.name` del micrófono. Sin él se busca el de los auriculares.
    pub input: Option<String>,
    /// Canales con volumen inteligente.
    pub leveler: Vec<Channel>,
    /// Sonido envolvente en Game.
    pub spatial: bool,
    pub microphone: Microphone,
    pub headset: HeadsetConfig,
    /// Preset habitual de cada canal.
    channels: BTreeMap<Channel, String>,
    /// De mayor a menor prioridad.
    apps: Vec<AppRule>,
    presets: BTreeMap<String, Curve>,
    /// Presets escritos en el archivo, a diferencia de los de serie.
    #[serde(skip)]
    custom: HashSet<String>,
}

const GATE_RANGE: RangeInclusive<f32> = -80.0..=-10.0;
const DEFAULT_PRESET: &str = "plano";

/// Puntos de partida genéricos, sin medir unos auriculares concretos.
fn builtin() -> Vec<(&'static str, Curve)> {
    let mut clean = Curve::from_gains([0.0, 0.0, -2.0, -2.0, 0.0, 0.0, 2.0, 3.0, 1.0, 0.0]);
    clean.types[0] = Kind::HighPass;
    clean.freqs[0] = 90.0;
    clean.q[0] = 0.7;
    let mut radio = Curve::from_gains([0.0, 0.0, 3.0, 1.0, -1.0, 0.0, 2.0, 3.0, 0.0, -2.0]);
    (radio.types[0], radio.freqs[0], radio.q[0]) = (Kind::HighPass, 70.0, 0.7);
    vec![
        (DEFAULT_PRESET, Curve::default()),
        ("graves", Curve::from_gains([5.0, 5.0, 3.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0])),
        ("pasos", Curve::from_gains([-6.0, -4.0, -2.0, 0.0, 0.0, 2.0, 5.0, 4.0, 1.0, 0.0])),
        ("disparos y pasos", Curve::from_gains([-3.0, -2.0, -1.0, -1.0, 0.0, 1.0, 4.0, 4.0, 2.0, 1.0])),
        ("mundo abierto", Curve::from_gains([3.0, 2.0, 1.0, 0.0, -1.0, 0.0, 1.0, 2.0, 2.0, 2.0])),
        ("carreras", Curve::from_gains([4.0, 4.0, 2.0, 0.0, -1.0, 0.0, 1.0, 1.0, 0.0, -1.0])),
        ("terror", Curve::from_gains([4.0, 2.0, 0.0, -1.0, 0.0, 1.0, 2.0, 3.0, 3.0, 2.0])),
        ("cine", Curve::from_gains([4.0, 3.0, 1.0, -1.0, 0.0, 1.0, 2.0, 2.0, 1.0, 1.0])),
        ("música", Curve::from_gains([3.0, 2.0, 0.0, -1.0, -1.0, 0.0, 0.0, 1.0, 2.0, 2.0])),
        ("agudos", Curve::from_gains([0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 3.0, 4.0, 4.0])),
        ("diálogos", Curve::from_gains([-4.0, -3.0, -2.0, 0.0, 1.0, 3.0, 4.0, 3.0, 0.0, -1.0])),
        ("noche", Curve::from_gains([-8.0, -6.0, -3.0, 0.0, 1.0, 1.0, 1.0, 0.0, -2.0, -3.0])),
        ("micro claro", clean),
        ("micro radio", radio),
    ]
}

fn read() -> Result<(PathBuf, String), String> {
    let path = Config::path()?;
    match std::fs::read_to_string(&path) {
        Ok(text) => Ok((path, text)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok((path, String::new())),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

/// Nunca deja el archivo a medias. Si es un enlace, escribe en su destino.
pub fn write_atomic(path: &Path, text: &str) -> io::Result<()> {
    let path = path.canonicalize().unwrap_or_else(|_| path.to_owned());
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut temporary = path.clone().into_os_string();
    temporary.push(".tmp");
    std::fs::write(&temporary, text)?;
    std::fs::rename(&temporary, &path)
}

impl Config {
    pub fn path() -> Result<PathBuf, String> {
        let dir = std::env::var_os("XDG_CONFIG_HOME").filter(|d| !d.is_empty()).map(PathBuf::from);
        dir.or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".config")))
            .map(|d| d.join("nova-audio/config.toml"))
            .ok_or_else(|| "no se conoce la carpeta personal".into())
    }

    /// Sin archivo se usan los valores por defecto.
    pub fn load() -> Result<Self, String> {
        let (path, text) = read()?;
        Self::parse(&text).map_err(|e| format!("{}: {e}", path.display()))
    }

    /// Edita el archivo y devuelve la configuración resultante. Si no es válida, no escribe.
    pub fn edit(change: impl FnOnce(&mut DocumentMut) -> Result<(), String>) -> Result<Self, String> {
        let (path, text) = read()?;
        let mut doc: DocumentMut = text.parse().map_err(|e| format!("{}: {e}", path.display()))?;
        change(&mut doc)?;
        let text = doc.to_string();
        let config = Self::parse(&text)?;
        write_atomic(&path, &text).map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(config)
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        let mut config: Self = toml::from_str(text).map_err(|e| e.to_string())?;
        for (name, curve) in &config.presets {
            curve.check().map_err(|e| format!("preset «{name}»: {e}"))?;
        }
        config.custom = config.presets.keys().cloned().collect();
        for (name, curve) in builtin() {
            config.presets.entry(name.into()).or_insert(curve);
        }
        let used = config.channels.values().chain(config.apps.iter().filter_map(|a| a.preset.as_ref()));
        for name in used {
            if !config.presets.contains_key(name) {
                return Err(format!("el preset «{name}» no existe"));
            }
        }
        if config.leveler.contains(&Channel::Mic) {
            return Err("el volumen inteligente es para game, chat y media".into());
        }
        if config.microphone.gate.is_some_and(|g| !GATE_RANGE.contains(&g)) {
            return Err("la puerta de ruido va de -80 a -10 dB".into());
        }
        let h = &config.headset;
        let checks = [
            h.sidetone.map(HeadsetSetting::Sidetone),
            h.mic_volume.map(HeadsetSetting::MicVolume),
            h.auto_off.map(HeadsetSetting::AutoOff),
            h.led.map(HeadsetSetting::Led),
        ];
        checks.into_iter().flatten().try_for_each(headset::check)?;
        let mut seen = HashSet::new();
        for a in &config.apps {
            if a.channel == Channel::Mic {
                return Err(format!("la app «{}» no puede ir al canal mic", a.app));
            }
            let levels =
                [a.sidetone.map(HeadsetSetting::Sidetone), a.mic_volume.map(HeadsetSetting::MicVolume)];
            levels
                .into_iter()
                .flatten()
                .try_for_each(headset::check)
                .map_err(|e| format!("app «{}»: {e}", a.app))?;
            if !seen.insert(&a.app) {
                return Err(format!("la app «{}» está repetida", a.app));
            }
        }
        Ok(config)
    }

    pub fn curve(&self, preset: &str) -> Option<&Curve> {
        self.presets.get(preset)
    }

    pub fn presets(&self) -> Vec<Preset> {
        self.presets
            .iter()
            .map(|(name, curve)| Preset {
                name: name.clone(),
                curve: *curve,
                custom: self.custom.contains(name),
                builtin: Self::is_builtin(name),
            })
            .collect()
    }

    /// Hay algún canal o app que lo usa.
    pub fn uses_preset(&self, name: &str) -> bool {
        self.channels.values().chain(self.apps.iter().filter_map(|a| a.preset.as_ref())).any(|p| p == name)
    }

    pub fn is_builtin(name: &str) -> bool {
        builtin().iter().any(|(n, _)| *n == name)
    }

    /// Apps configuradas, por prioridad y como si ninguna sonara.
    pub fn apps(&self) -> Vec<AppStatus> {
        self.apps
            .iter()
            .map(|a| AppStatus { app: a.app.clone(), name: None, playing: false, rule: Some(a.clone()) })
            .collect()
    }

    pub fn channel_of(&self, app: &str) -> Option<Channel> {
        self.apps.iter().find(|a| a.app == app).map(|a| a.channel)
    }

    #[cfg(test)]
    pub fn rules(&self) -> &[AppRule] {
        &self.apps
    }

    /// Reglas de las apps que fijan algún valor.
    fn engine_rules<T>(&self, value: impl Fn(&AppRule) -> Option<T>) -> Vec<Rule<T>> {
        self.apps.iter().filter_map(|a| Some(Rule { app: a.app.clone(), value: value(a)? })).collect()
    }

    /// Para un ajuste de los auriculares: sin apps no hay valor.
    pub fn headset_engine(&self, value: impl Fn(&AppRule) -> Option<u8>) -> Engine<Option<u8>> {
        Engine::new(self.engine_rules(|a| value(a).map(Some)), None)
    }

    pub fn engine(&self, channel: Channel) -> Engine<String> {
        let rules = self.engine_rules(|a| a.preset.clone().filter(|_| a.channel == channel));
        let base = self.channels.get(&channel).map_or(DEFAULT_PRESET, String::as_str);
        Engine::new(rules, base.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn el_ejemplo_es_valido() {
        let c = Config::parse(include_str!("../config.ejemplo.toml")).unwrap();
        assert_eq!(c.channel_of("steam:730"), Some(Channel::Game));
        assert_eq!(c.channel_of("exe:otra"), None);
    }

    #[test]
    fn vacio_usa_valores_por_defecto() {
        let c = Config::parse("").unwrap();
        assert_eq!(c.engine(Channel::Chat).value(), "plano");
        assert!(c.presets().iter().all(|p| p.builtin && p.curve.check().is_ok()));
    }

    #[test]
    fn explica_los_errores() {
        let e = |t: &str| Config::parse(t).unwrap_err();
        assert!(e("[channels]\ngame = \"nada\"").contains("«nada» no existe"));
        assert!(e("[channels]\nmusica = \"plano\"").contains("musica"));
        assert!(e("salida = \"x\"").contains("salida"));
        assert!(e("[presets.x]\ngains = [99,0,0,0,0,0,0,0,0,0]").contains("«x»"));
        assert!(e("[presets.x]\ngains = [1]").contains("gains"));
        assert!(e("[microphone]\ngate = 3").contains("-80"));
        assert!(e("[headset]\nsidetone = 11").contains("0 a 10"));
        assert!(e("leveler = [\"mic\"]").contains("inteligente"));
        assert!(e("[[apps]]\napp = \"a\"\nchannel = \"mic\"").contains("mic"));
        assert!(e("[[apps]]\napp = \"a\"\nchannel = \"game\"\nmic_volume = 16").contains("«a»"));
        let app = "[[apps]]\napp = \"a\"\nchannel = \"game\"\n";
        assert!(e(&app.repeat(2)).contains("repetida"));
    }
}
