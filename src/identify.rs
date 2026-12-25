//! Convierte un PID en una clave estable de aplicación.

use std::fs;

fn var<'a>(environ: &'a [u8], name: &str) -> Option<&'a str> {
    environ.split(|b| *b == 0).find_map(|entry| {
        std::str::from_utf8(entry).ok()?.strip_prefix(name)?.strip_prefix('=')
    })
    .filter(|v| !v.is_empty())
}

fn key(environ: &[u8], cmdline: &[u8], exe: Option<&str>, flatpak: Option<&str>) -> Option<String> {
    for name in ["SteamAppId", "SteamGameId"] {
        if let Some(id) = var(environ, name).filter(|v| *v != "0") {
            return Some(format!("steam:{id}"));
        }
    }
    if let Some(name) = var(environ, "HEROIC_APP_NAME") {
        return Some(format!("heroic:{name}"));
    }
    if let Some(name) = var(environ, "GAME_NAME") {
        return Some(format!("lutris:{name}"));
    }
    if let Some(id) = flatpak {
        return Some(format!("flatpak:{id}"));
    }
    // Con Wine el ejecutable es el cargador; el nombre útil está en los argumentos.
    let windows_exe = cmdline
        .split(|b| *b == 0)
        .filter_map(|a| std::str::from_utf8(a).ok())
        .find(|a| a.to_ascii_lowercase().ends_with(".exe"));
    let path = windows_exe.or(exe)?;
    let base = path.rsplit(['/', '\\']).next()?;
    Some(format!("exe:{}", base.to_lowercase()))
}

/// Proceso de un cliente de PipeWire, visto desde fuera de su aislamiento.
pub fn process<'a>(props: impl Fn(&str) -> Option<&'a str>) -> Option<i32> {
    let number = |name| props(name)?.parse::<i32>().ok();
    // PipeWire lo sabe por el socket, pero en clientes PulseAudio es el de pipewire-pulse.
    if props("client.api") != Some("pipewire-pulse") {
        return number("pipewire.sec.pid").or_else(|| number("application.process.id"));
    }
    let declared = number("application.process.id")?;
    match flatpak(&props) {
        // Dentro de Flatpak los procesos se numeran aparte.
        Some(app) => sandboxed(declared, app),
        None => Some(declared),
    }
}

/// Aplicación Flatpak según PipeWire.
pub fn flatpak<'a>(props: impl Fn(&str) -> Option<&'a str>) -> Option<&'a str> {
    props("pipewire.access.portal.app_id").filter(|id| !id.is_empty())
}

fn sandboxed(inner: i32, app: &str) -> Option<i32> {
    fs::read_dir("/proc").ok()?.flatten().find_map(|entry| {
        let pid = entry.file_name().to_str()?.parse().ok()?;
        let status = fs::read_to_string(entry.path().join("status")).ok()?;
        (inner_pid(&status)? == inner && flatpak_id(pid).as_deref() == Some(app)).then_some(pid)
    })
}

/// Número del proceso en su propio espacio, si no es el general.
fn inner_pid(status: &str) -> Option<i32> {
    let mut pids = status.lines().find_map(|l| l.strip_prefix("NSpid:"))?.split_whitespace();
    pids.next()?;
    pids.next_back()?.parse().ok()
}

fn flatpak_id(pid: i32) -> Option<String> {
    let info = fs::read_to_string(format!("/proc/{pid}/root/.flatpak-info")).ok()?;
    info.lines().find_map(|l| l.strip_prefix("name=")).map(str::to_owned)
}

pub fn app_key(pid: i32) -> Option<String> {
    let dir = format!("/proc/{pid}");
    let read = |f: &str| fs::read(format!("{dir}/{f}")).unwrap_or_default();
    let exe = fs::read_link(format!("{dir}/exe")).ok();
    key(&read("environ"), &read("cmdline"), exe.as_deref().and_then(|p| p.to_str()), flatpak_id(pid).as_deref())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_confunde_los_procesos_de_un_aislamiento() {
        assert_eq!(inner_pid("Name:\tx\nNSpid:\t5120\t2\nThreads:\t1\n"), Some(2));
        assert_eq!(inner_pid("NSpid:\t5120\n"), None);
        let native = [("application.process.id", "2"), ("pipewire.sec.pid", "5120")];
        let get = |k: &str| native.iter().find(|(n, _)| *n == k).map(|(_, v)| *v);
        assert_eq!(process(get), Some(5120));
        let pulse = [("client.api", "pipewire-pulse"), ("application.process.id", "77"), ("pipewire.sec.pid", "9")];
        assert_eq!(process(|k: &str| pulse.iter().find(|(n, _)| *n == k).map(|(_, v)| *v)), Some(77));
    }

    #[test]
    fn reconoce_lanzadores_y_ejecutables() {
        let k = |env: &[u8], cmd: &[u8], exe, fp| key(env, cmd, exe, fp).unwrap();
        assert_eq!(k(b"A=1\0SteamAppId=730\0", b"", Some("/usr/bin/x"), None), "steam:730");
        assert_eq!(k(b"SteamAppId=0\0", b"", Some("/usr/bin/MPV"), None), "exe:mpv");
        assert_eq!(k(b"HEROIC_APP_NAME=Quail\0", b"", None, None), "heroic:Quail");
        assert_eq!(k(b"", b"", Some("/app/bin/x"), Some("org.x.Y")), "flatpak:org.x.Y");
        assert_eq!(
            k(b"", b"C:\\Juego\\Game.exe\0-w\0", Some("/usr/bin/wine64-preloader"), None),
            "exe:game.exe"
        );
        assert_eq!(key(b"", b"", None, None), None);
    }
}
