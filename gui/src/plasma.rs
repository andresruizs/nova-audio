//! Aspecto en KDE Plasma: los colores del esquema elegido y formas al estilo Breeze.
//! En los demás escritorios no hace nada.

use adw::prelude::*;
use gtk::{gdk, gio, glib};
use std::collections::HashMap;
use std::fmt::Write;
use std::path::PathBuf;

type Rgb = [u8; 3];

const SHAPE: &str = "
window.csd:not(.maximized):not(.fullscreen):not(.tiled) { border-radius: 6px; }
button:not(.circular):not(.pill), entry, spinbutton, menubutton, popover > contents,
row.combo popover > contents, dialog.alert sheet { border-radius: 5px; }
.card, list.boxed-list { border-radius: 5px; }
list.boxed-list > row:first-child, list.boxed-list > row.expander:first-child row.header {
  border-top-left-radius: 5px; border-top-right-radius: 5px; }
list.boxed-list > row:last-child, list.boxed-list > row.expander:last-child:not(:checked) row.header,
list.boxed-list > row.expander:last-child list.nested > row:last-child {
  border-bottom-left-radius: 5px; border-bottom-right-radius: 5px; }
row > box.header { min-height: 40px; }
row > box.header > box.title { margin-top: 4px; margin-bottom: 4px; }
";

/// Claves `[grupo]clave` de los archivos de KDE; manda el primero que la define.
#[derive(Default)]
struct Scheme(HashMap<String, String>);

impl Scheme {
    fn add(&mut self, text: &str) {
        let mut group = "";
        for line in text.lines().map(str::trim) {
            if line.starts_with('[') {
                group = line;
            } else if let Some((key, value)) = line.split_once('=') {
                self.0.entry(format!("{group}{}", key.trim())).or_insert_with(|| value.trim().into());
            }
        }
    }

    fn color(&self, key: &str) -> Option<Rgb> {
        parse_color(self.0.get(key)?)
    }

    /// Colores de libadwaita y si el esquema es oscuro. `None` si faltan los básicos.
    fn css(&self) -> Option<(String, bool)> {
        let window = self.color("[Colors:Window]BackgroundNormal")?;
        let text = self.color("[Colors:Window]ForegroundNormal")?;
        let view = self.color("[Colors:View]BackgroundNormal").unwrap_or(window);
        let view_text = self.color("[Colors:View]ForegroundNormal").unwrap_or(text);
        let header = self.color("[Colors:Header]BackgroundNormal").unwrap_or(window);
        let header_text = self.color("[Colors:Header]ForegroundNormal").unwrap_or(text);

        let mut css = String::new();
        let mut define = |name: &str, [r, g, b]: Rgb| {
            let _ = writeln!(css, "@define-color {name} rgb({r},{g},{b});");
        };
        for (name, back, front) in [
            ("window", window, text),
            ("dialog", window, text),
            ("view", view, view_text),
            ("card", view, view_text),
            ("popover", view, view_text),
            ("headerbar", header, header_text),
        ] {
            define(&format!("{name}_bg_color"), back);
            define(&format!("{name}_fg_color"), front);
        }
        define("headerbar_backdrop_color", window);
        let selection = self.color("[Colors:Selection]BackgroundNormal");
        if let Some(accent) = self.color("[General]AccentColor").or(selection) {
            define("accent_bg_color", accent);
            define("accent_fg_color", self.color("[Colors:Selection]ForegroundNormal").unwrap_or([255; 3]));
            // Para textos y trazos: acercado al color del texto, que contrasta con el fondo.
            css.push_str("@define-color accent_color mix(@accent_bg_color, @window_fg_color, 0.2);\n");
        }
        Some((css, luminance(window) < luminance(text)))
    }
}

/// `r,g,b`, `r,g,b,a` o `#rrggbb`.
fn parse_color(value: &str) -> Option<Rgb> {
    if let Some(hex) = value.strip_prefix('#') {
        let n = u32::from_str_radix(hex, 16).ok().filter(|_| hex.len() == 6)?;
        return Some([(n >> 16) as u8, (n >> 8) as u8, n as u8]);
    }
    let mut parts = value.split(',').map(|part| part.trim().parse().ok());
    Some([parts.next()??, parts.next()??, parts.next()??])
}

fn luminance([r, g, b]: Rgb) -> u32 {
    299 * u32::from(r) + 587 * u32::from(g) + 114 * u32::from(b)
}

fn is_plasma(desktop: &str) -> bool {
    desktop.split(':').any(|name| name.eq_ignore_ascii_case("KDE"))
}

/// Los del usuario primero. Plasma deja los del tema global en `kdedefaults`.
fn config_files() -> Vec<PathBuf> {
    let user = glib::user_config_dir();
    let mut dirs = vec![user.clone(), user.join("kdedefaults")];
    dirs.extend(glib::system_config_dirs());
    dirs.into_iter().map(|dir| dir.join("kdeglobals")).collect()
}

fn read_scheme() -> Scheme {
    let mut scheme = Scheme::default();
    for file in config_files() {
        if let Ok(text) = std::fs::read_to_string(file) {
            scheme.add(&text);
        }
    }
    // Puede constar solo el nombre del esquema, sin sus colores.
    let name = scheme.0.get("[General]ColorScheme").filter(|name| !name.contains('/'));
    if let Some(file) = name.map(|name| format!("color-schemes/{name}.colors")) {
        let mut dirs = vec![glib::user_data_dir()];
        dirs.extend(glib::system_data_dirs());
        if let Some(text) = dirs.iter().find_map(|dir| std::fs::read_to_string(dir.join(&file)).ok()) {
            scheme.add(&text);
        }
    }
    scheme
}

fn apply(provider: &gtk::CssProvider) {
    let (colors, tone) = match read_scheme().css() {
        Some((css, true)) => (css, adw::ColorScheme::ForceDark),
        Some((css, false)) => (css, adw::ColorScheme::ForceLight),
        None => (String::new(), adw::ColorScheme::Default),
    };
    adw::StyleManager::default().set_color_scheme(tone);
    provider.load_from_string(&(colors + SHAPE));
}

/// Aplica el aspecto y lo mantiene al día si se cambia el esquema con la ventana abierta.
pub fn setup() {
    if !is_plasma(&std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default()) {
        return;
    }
    let Some(display) = gdk::Display::default() else { return };
    let provider = gtk::CssProvider::new();
    apply(&provider);
    gtk::style_context_add_provider_for_display(
        &display,
        &provider,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
    for file in config_files().into_iter().take(2) {
        let monitor = gio::File::for_path(file)
            .monitor_file(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE);
        if let Ok(monitor) = monitor {
            let provider = provider.clone();
            monitor.connect_changed(move |_, _, _, event| {
                use gio::FileMonitorEvent::{ChangesDoneHint, Created};
                if matches!(event, ChangesDoneHint | Created) {
                    apply(&provider);
                }
            });
            // Vigila mientras dure el programa.
            std::mem::forget(monitor);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DARK: &str = "[Colors:Window]\nBackgroundNormal=32,35,38\nForegroundNormal=252,252,252\n\
        [Colors:Window][Inactive]\nBackgroundNormal=1,1,1\n\
        [Colors:Selection]\nBackgroundNormal=61,174,233\n";

    #[test]
    fn traduce_el_esquema() {
        let mut scheme = Scheme::default();
        scheme.add(DARK);
        let (css, dark) = scheme.css().unwrap();
        assert!(dark);
        assert!(css.contains("window_bg_color rgb(32,35,38);"));
        assert!(css.contains("accent_bg_color rgb(61,174,233);"));
    }

    #[test]
    fn manda_el_primer_archivo() {
        let mut scheme = Scheme::default();
        scheme.add("[General]\nAccentColor=1,2,3\n[Colors:Window]\nBackgroundNormal=#fafafa\nForegroundNormal=0,0,0,255");
        scheme.add(DARK);
        let (css, dark) = scheme.css().unwrap();
        assert!(!dark);
        assert!(css.contains("window_bg_color rgb(250,250,250);"));
        assert!(css.contains("accent_bg_color rgb(1,2,3);"));
    }

    #[test]
    fn sin_colores_validos_no_toca_nada() {
        let mut scheme = Scheme::default();
        scheme.add("[Colors:Window]\nBackgroundNormal=300,0,0\nForegroundNormal=0,0");
        assert!(scheme.css().is_none());
        assert_eq!(parse_color("#12"), None);
    }

    #[test]
    fn solo_en_plasma() {
        assert!(is_plasma("KDE") && is_plasma("ubuntu:KDE"));
        assert!(!is_plasma("GNOME") && !is_plasma(""));
    }
}
