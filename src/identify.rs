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

pub fn app_key(pid: i32) -> Option<String> {
    let dir = format!("/proc/{pid}");
    let read = |f: &str| fs::read(format!("{dir}/{f}")).unwrap_or_default();
    let exe = fs::read_link(format!("{dir}/exe")).ok();
    let info = fs::read_to_string(format!("{dir}/root/.flatpak-info")).unwrap_or_default();
    let flatpak = info.lines().find_map(|l| l.strip_prefix("name="));
    key(&read("environ"), &read("cmdline"), exe.as_deref().and_then(|p| p.to_str()), flatpak)
}

#[cfg(test)]
mod tests {
    use super::*;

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
