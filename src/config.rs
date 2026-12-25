//! Configuración en `~/.config/nova-audio/config.toml`.

use crate::engine::{Engine, Rule};
use nova_proto::{App as AppStatus, Channel, Curve, Preset};
use serde::Deserialize;
use std::collections::{BTreeMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use toml_edit::DocumentMut;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct App {
    /// Clave que muestra `nova-audio estado`, p. ej. `steam:730`.
    pub app: String,
    pub channel: Channel,
    pub preset: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Config {
    /// `node.name` de la salida. Sin él se buscan los auriculares.
    pub output: Option<String>,
    /// Preset habitual de cada canal.
    channels: BTreeMap<Channel, String>,
    /// De mayor a menor prioridad.
    apps: Vec<App>,
    presets: BTreeMap<String, Curve>,
    /// Presets escritos en el archivo, a diferencia de los de serie.
    #[serde(skip)]
    custom: HashSet<String>,
}

const DEFAULT_PRESET: &str = "plano";

fn builtin() -> [(&'static str, Curve); 3] {
    [
        (DEFAULT_PRESET, Curve::default()),
        ("graves", Curve::from_gains([5.0, 5.0, 3.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0])),
        ("pasos", Curve::from_gains([-6.0, -4.0, -2.0, 0.0, 0.0, 2.0, 5.0, 4.0, 1.0, 0.0])),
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
        let mut seen = HashSet::new();
        for a in &config.apps {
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
            .map(|a| AppStatus {
                app: a.app.clone(),
                name: None,
                playing: false,
                channel: Some(a.channel),
                preset: a.preset.clone(),
            })
            .collect()
    }

    pub fn channel_of(&self, app: &str) -> Option<Channel> {
        self.apps.iter().find(|a| a.app == app).map(|a| a.channel)
    }

    pub fn engine(&self, channel: Channel) -> Engine {
        let rules = self
            .apps
            .iter()
            .filter(|a| a.channel == channel)
            .filter_map(|a| Some(Rule { app: a.app.clone(), preset: a.preset.clone()? }))
            .collect();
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
        assert_eq!(c.engine(Channel::Chat).preset(), "plano");
        assert_eq!(c.presets().len(), 3);
    }

    #[test]
    fn explica_los_errores() {
        let e = |t: &str| Config::parse(t).unwrap_err();
        assert!(e("[channels]\ngame = \"nada\"").contains("«nada» no existe"));
        assert!(e("[channels]\nmusica = \"plano\"").contains("musica"));
        assert!(e("salida = \"x\"").contains("salida"));
        assert!(e("[presets.x]\ngains = [99,0,0,0,0,0,0,0,0,0]").contains("«x»"));
        assert!(e("[presets.x]\ngains = [1]").contains("gains"));
        let app = "[[apps]]\napp = \"a\"\nchannel = \"game\"\n";
        assert!(e(&app.repeat(2)).contains("repetida"));
    }
}
