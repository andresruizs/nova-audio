//! Batería y ajustes que viven en los auriculares.

use crate::widgets::{switch, Number};
use crate::{set_options, Context};
use adw::prelude::*;
use nova_proto::{HeadsetSetting, Request, Status};
use std::cell::RefCell;
use std::rc::Rc;

/// Ajuste que los auriculares no saben decir: hasta que se elige aquí no se conoce.
struct Choice {
    row: adw::ComboRow,
    options: gtk::StringList,
    usual: &'static [u8],
    /// Valores de la lista, detrás de «Sin elegir».
    values: Rc<RefCell<Vec<u8>>>,
    label: fn(u8) -> String,
}

impl Choice {
    fn new(
        context: &Rc<Context>,
        title: &str,
        usual: &'static [u8],
        label: fn(u8) -> String,
        setting: fn(u8) -> HeadsetSetting,
    ) -> Self {
        let options = gtk::StringList::new(&[]);
        let row = adw::ComboRow::builder().title(title).model(&options).build();
        let values: Rc<RefCell<Vec<u8>>> = Rc::default();
        let (ctx, choices) = (context.clone(), values.clone());
        row.connect_selected_notify(move |row| {
            if ctx.is_updating() {
                return;
            }
            let chosen = row.selected().checked_sub(1).and_then(|i| choices.borrow().get(i as usize).copied());
            if let Some(value) = chosen {
                ctx.send(&Request::SetHeadset(setting(value)));
            }
        });
        Self { row, options, usual, values, label }
    }

    fn show(&self, value: Option<u8>) {
        let mut values = self.usual.to_vec();
        values.extend(value.filter(|v| !self.usual.contains(v)));
        let mut labels = vec!["Sin elegir".to_owned()];
        labels.extend(values.iter().map(|v| (self.label)(*v)));
        let selected = value.and_then(|v| values.iter().position(|x| *x == v)).map_or(0, |i| i + 1);
        self.values.replace(values);
        set_options(&self.options, &labels);
        self.row.set_selected(selected as u32);
        self.row.set_subtitle(if value.is_none() { "Se conserva el que tengan los auriculares" } else { "" });
    }
}

fn info(title: &str) -> (adw::ActionRow, gtk::Label) {
    let label = gtk::Label::new(None);
    label.add_css_class("dim-label");
    let row = adw::ActionRow::builder().title(title).build();
    row.add_suffix(&label);
    (row, label)
}

pub fn build(context: &Rc<Context>) -> (gtk::Stack, impl Fn(&Status)) {
    let page = adw::PreferencesPage::new();
    let state = adw::PreferencesGroup::new();
    let (battery_row, battery) = info("Batería");
    let (chatmix_row, chatmix) = info("Rueda ChatMix");
    state.add(&battery_row);
    state.add(&chatmix_row);
    page.add(&state);

    let number = |title: &str, max: f64, setting: fn(u8) -> HeadsetSetting| {
        Number::new(context, title, 0.0..=max, 1.0, move |v| Request::SetHeadset(setting(v as u8)))
    };
    let voice = adw::PreferencesGroup::builder().title("Voz").build();
    let sidetone = number("Oírte a ti mismo (sidetone)", 10.0, HeadsetSetting::Sidetone);
    let mic = number("Volumen del micrófono", 15.0, HeadsetSetting::MicVolume);
    voice.add(&sidetone.row);
    voice.add(&mic.row);
    page.add(&voice);

    let device = adw::PreferencesGroup::builder().title("Dispositivo").build();
    let limiter = switch(context, "Limitar el volumen máximo", "Protege el oído de golpes de sonido", |on| {
        Request::SetHeadset(HeadsetSetting::Limiter(on))
    });
    let auto_off = Choice::new(
        context,
        "Apagarse sin uso",
        &[0, 5, 10, 15, 30, 60, 90],
        |v| if v == 0 { "Nunca".into() } else { format!("Tras {v} minutos") },
        HeadsetSetting::AutoOff,
    );
    let led = Choice::new(
        context,
        "Luz de micro silenciado",
        &[0, 1, 2, 3],
        |v| ["Apagada", "Baja", "Media", "Alta"][usize::from(v.min(3))].into(),
        HeadsetSetting::Led,
    );
    device.add(&limiter);
    device.add(&auto_off.row);
    device.add(&led.row);
    page.add(&device);

    let missing = adw::StatusPage::builder().icon_name("audio-headphones-symbolic").build();
    let stack = gtk::Stack::new();
    stack.add_named(&page, Some("page"));
    stack.add_named(&missing, Some("missing"));

    let shown = stack.clone();
    let refresh = move |status: &Status| {
        let h = &status.headset;
        if !h.online {
            let (title, description) = match &h.error {
                Some(e) => ("No se puede usar el dongle", e.as_str()),
                None if h.dongle => ("Auriculares apagados", "Enciéndelos para ver sus ajustes."),
                None => ("Dongle no conectado", "Enchufa el dongle USB del Arctis Nova 5."),
            };
            missing.set_title(title);
            missing.set_description(Some(&gtk::glib::markup_escape_text(description)));
            shown.set_visible_child_name("missing");
            return;
        }
        shown.set_visible_child_name("page");
        let level = h.battery.map_or("Sin datos".into(), |b| format!("{b} %"));
        battery.set_label(&if h.charging { format!("{level}, cargando") } else { level });
        chatmix_row.set_visible(h.chatmix.is_some());
        if let Some((game, chat)) = h.chatmix {
            chatmix.set_label(&format!("Juego {game} % · Chat {chat} %"));
        }
        // Si una app abierta lo ha cambiado, aquí se ve el valor de ahora.
        let playing = |changes: fn(&nova_proto::AppRule) -> bool| {
            let mut rules = status.apps.iter().filter(|a| a.playing).filter_map(|a| a.rule.as_ref());
            if rules.any(changes) { "Cambiado por una app abierta" } else { "" }
        };
        sidetone.row.set_subtitle(playing(|r| r.sidetone.is_some()));
        mic.row.set_subtitle(playing(|r| r.mic_volume.is_some()));
        sidetone.show(h.sidetone.map(f64::from));
        mic.show(h.mic_volume.map(f64::from));
        limiter.set_active(h.limiter == Some(true));
        auto_off.show(h.auto_off);
        led.show(h.led);
    };
    (stack, refresh)
}
