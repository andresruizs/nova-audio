//! Actualización desde los releases de GitHub con el gestor de paquetes del sistema.
//! Solo se conecta cuando se le pide.

use crate::Result;
use serde::Deserialize;
use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const LATEST: &str = "https://api.github.com/repos/andresruizs/nova-audio/releases/latest";

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
    /// `sha256:…`, calculado por GitHub al subir el archivo.
    digest: Option<String>,
}

struct Manager {
    /// Responde bien solo si nova-audio se instaló con él.
    query: &'static [&'static str],
    extension: &'static str,
    install: &'static [&'static str],
}

const MANAGERS: [Manager; 4] = [
    Manager {
        query: &["dpkg", "-s", "nova-audio"],
        extension: ".deb",
        install: &["apt-get", "install", "-y"],
    },
    Manager {
        query: &["pacman", "-Q", "nova-audio"],
        extension: ".pkg.tar.zst",
        install: &["pacman", "-U", "--noconfirm"],
    },
    // openSUSE también usa rpm, pero instala con zypper.
    Manager {
        query: &["sh", "-c", "command -v zypper && rpm -q nova-audio"],
        extension: ".rpm",
        install: &["zypper", "--non-interactive", "install", "--allow-unsigned-rpm"],
    },
    Manager {
        query: &["rpm", "-q", "nova-audio"],
        extension: ".rpm",
        install: &["dnf", "install", "-y"],
    },
];

/// Escribe la versión nueva, si la hay. Es lo que consulta la ventana.
pub fn check() -> Result<()> {
    if manager().is_some() {
        let release = latest()?;
        if is_newer(&release.tag_name, env!("CARGO_PKG_VERSION")) {
            println!("{}", release.tag_name.trim_start_matches('v'));
        }
    }
    Ok(())
}

pub fn run() -> Result<()> {
    let manager = manager().ok_or(
        "nova-audio no se instaló con un paquete; descarga el de tu sistema desde \
         https://github.com/andresruizs/nova-audio/releases",
    )?;
    let release = latest()?;
    if !is_newer(&release.tag_name, env!("CARGO_PKG_VERSION")) {
        println!("Ya tienes la última versión, {}.", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    let asset = release
        .assets
        .iter()
        .find(|a| a.name.ends_with(manager.extension))
        .ok_or_else(|| format!("{} aún no tiene paquete para tu sistema", release.tag_name))?;
    let expected = asset.digest.as_deref().and_then(|d| d.strip_prefix("sha256:"));
    let expected = expected.ok_or("el release no indica la suma de comprobación")?;

    let dir = TempDir::new()?;
    // El nombre viene de la red: no debe poder salir de la carpeta.
    let file = dir.0.join(format!("nova-audio{}", manager.extension));
    println!("Descargando {}…", asset.name);
    curl(&[&asset.browser_download_url, "-o", path(&file)?])?;
    let sum = output(Command::new("sha256sum").arg(&file))?;
    if sum.split_whitespace().next() != Some(expected) {
        return Err("la descarga no coincide con la publicada; no se ha instalado nada".into());
    }

    // Desde la ventana no hay terminal donde escribir la contraseña.
    let root = if std::io::stdin().is_terminal() { "sudo" } else { "pkexec" };
    let status = Command::new(root).args(manager.install).arg(&file).status();
    if !status.map_err(|e| format!("{root}: {e}"))?.success() {
        return Err("no se pudo instalar la actualización".into());
    }
    println!("Actualizado a {}.", release.tag_name.trim_start_matches('v'));
    Ok(())
}

fn manager() -> Option<&'static Manager> {
    MANAGERS.iter().find(|m| {
        let mut query = Command::new(m.query[0]);
        query.args(&m.query[1..]).stdout(Stdio::null()).stderr(Stdio::null());
        query.status().is_ok_and(|s| s.success())
    })
}

fn latest() -> Result<Release> {
    // La variable es para las pruebas.
    let url = std::env::var("NOVA_AUDIO_RELEASES").unwrap_or_else(|_| LATEST.into());
    Ok(serde_json::from_str(&curl(&[&url])?)?)
}

fn curl(args: &[&str]) -> Result<String> {
    let mut command = Command::new("curl");
    command.args(["-fsSL", "--connect-timeout", "10", "--proto", "=https,http"]).args(args);
    output(&mut command).map_err(|e| format!("no se pudo consultar GitHub: {e}").into())
}

fn output(command: &mut Command) -> Result<String> {
    let output = command.output()?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().into());
    }
    Ok(String::from_utf8(output.stdout)?)
}

fn path(path: &Path) -> Result<&str> {
    path.to_str().ok_or_else(|| "ruta temporal no válida".into())
}

fn is_newer(tag: &str, current: &str) -> bool {
    fn parse(version: &str) -> Option<Vec<u32>> {
        version.trim_start_matches('v').split('.').map(|n| n.parse().ok()).collect()
    }
    matches!((parse(tag), parse(current)), (Some(new), Some(old)) if new > old)
}

/// Carpeta que solo puede leer el usuario y se borra al terminar.
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Result<Self> {
        Ok(Self(output(Command::new("mktemp").arg("-d"))?.trim_end().into()))
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::is_newer;

    #[test]
    fn compares_versions_as_numbers() {
        assert!(is_newer("v0.10.0", "0.9.9"));
        assert!(!is_newer("v0.5.0", "0.5.0"));
        assert!(!is_newer("v0.4.9", "0.5.0"));
        assert!(!is_newer("v0.6.0-beta", "0.5.0"));
    }
}
