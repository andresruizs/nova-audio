//! Icono de bandeja: batería, presets y acceso a la ventana.
//! El servicio avisa de cada cambio, así que en reposo no despierta.

use ksni::blocking::TrayMethods;
use ksni::menu::{CheckmarkItem, MenuItem, RadioGroup, RadioItem, StandardItem, SubMenu};
use nova_proto::{call, watch, Channel, Headset, Request, Status};
use std::process::Command;
use std::time::Duration;

/// Solo se usa con el servicio parado.
const RETRY: Duration = Duration::from_secs(5);
const LOW_BATTERY: u8 = 15;

#[derive(Default)]
struct Icon {
    /// `None` si el servicio no responde.
    status: Option<Status>,
}

fn send(request: &Request) {
    if let Err(e) = call(request) {
        eprintln!("{e}");
    }
}

fn open_window() {
    // Instalada junto a este programa.
    let window = std::env::current_exe().map(|p| p.with_file_name("nova-audio-gui"));
    match window.and_then(|w| Command::new(w).spawn()) {
        // Recogerla evita que quede como proceso zombi.
        Ok(mut child) => drop(std::thread::spawn(move || child.wait())),
        Err(e) => eprintln!("no se pudo abrir la ventana: {e}"),
    }
}

fn headset(h: &Headset) -> String {
    match h.battery {
        Some(level) if h.charging => format!("Batería: {level} %, cargando"),
        Some(level) => format!("Batería: {level} %"),
        None if h.dongle => "Auriculares apagados".into(),
        None => "Dongle no conectado".into(),
    }
}

fn check(label: &str, checked: bool, request: Request) -> MenuItem<Icon> {
    CheckmarkItem {
        label: label.into(),
        checked,
        activate: Box::new(move |_| send(&request)),
        ..Default::default()
    }
    .into()
}

fn preset_menu(status: &Status, channel: Channel) -> MenuItem<Icon> {
    let Some(strip) = status.channels.iter().find(|c| c.channel == channel) else {
        return MenuItem::Separator;
    };
    // La primera opción devuelve el control a las apps.
    let mut names = vec!["Automático".to_owned()];
    names.extend(status.presets.iter().map(|p| p.name.clone()));
    let selected = if strip.manual { names.iter().position(|n| *n == strip.preset).unwrap_or(0) } else { 0 };
    let options = names.iter().map(|n| RadioItem { label: n.clone(), ..Default::default() }).collect();
    let select = move |_: &mut Icon, i: usize| {
        send(&match names.get(i).filter(|_| i > 0) {
            Some(preset) => Request::Preset { channel, preset: preset.clone() },
            None => Request::Auto { channel },
        });
    };
    SubMenu {
        label: format!("{channel:?}: {}", strip.preset),
        submenu: vec![RadioGroup { selected, select: Box::new(select), options }.into()],
        ..Default::default()
    }
    .into()
}

impl ksni::Tray for Icon {
    fn id(&self) -> String {
        "nova-audio".into()
    }

    fn title(&self) -> String {
        "Nova Audio".into()
    }

    fn icon_name(&self) -> String {
        "audio-headphones".into()
    }

    fn attention_icon_name(&self) -> String {
        "battery-caution".into()
    }

    fn status(&self) -> ksni::Status {
        let low = self.status.as_ref().is_some_and(|s| {
            !s.headset.charging && s.headset.battery.is_some_and(|b| b <= LOW_BATTERY)
        });
        if low { ksni::Status::NeedsAttention } else { ksni::Status::Active }
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        let description = match &self.status {
            Some(s) => headset(&s.headset),
            None => "El servicio no está en marcha".into(),
        };
        ksni::ToolTip { title: "Nova Audio".into(), description, ..Default::default() }
    }

    fn activate(&mut self, _: i32, _: i32) {
        open_window();
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let text = |label: String| StandardItem { label, enabled: false, ..Default::default() }.into();
        let mut menu = Vec::new();
        if let Some(status) = &self.status {
            menu.push(text(headset(&status.headset)));
            if let Some((game, chat)) = status.headset.chatmix {
                menu.push(text(format!("ChatMix: juego {game} %, chat {chat} %")));
            }
            menu.push(MenuItem::Separator);
            menu.extend(Channel::ALL.map(|c| preset_menu(status, c)));
            menu.push(MenuItem::Separator);
            menu.push(check(
                "Reducir el ruido del micrófono",
                status.denoise,
                Request::SetDenoise { on: !status.denoise },
            ));
            menu.push(check(
                "Sonido envolvente en Game",
                status.spatial,
                Request::SetSpatial { on: !status.spatial },
            ));
        } else {
            menu.push(text("El servicio no está en marcha".into()));
        }
        menu.push(MenuItem::Separator);
        menu.push(
            StandardItem {
                label: "Abrir Nova Audio".into(),
                activate: Box::new(|_| open_window()),
                ..Default::default()
            }
            .into(),
        );
        menu
    }
}

fn main() {
    // La bandeja del escritorio puede arrancar después.
    let icon = match Icon::default().assume_sni_available(true).spawn() {
        Ok(icon) => icon,
        Err(e) => {
            eprintln!("no se pudo mostrar el icono: {e}");
            std::process::exit(1);
        }
    };
    loop {
        let _ = watch(|status| {
            icon.update(|i| i.status = Some(status));
        });
        icon.update(|i| i.status = None);
        std::thread::sleep(RETRY);
    }
}
