//! A qué canal va cada aplicación y qué preset activa.

use crate::{position, Context};
use adw::prelude::*;
use nova_proto::{App, Channel, Request, Status};
use std::cell::RefCell;
use std::rc::Rc;

fn dropdown(options: &[String], selected: u32, tooltip: &str) -> gtk::DropDown {
    let options: Vec<&str> = options.iter().map(String::as_str).collect();
    let d = gtk::DropDown::from_strings(&options);
    d.set_selected(selected);
    d.set_valign(gtk::Align::Center);
    d.set_tooltip_text(Some(tooltip));
    d
}

fn row(context: &Rc<Context>, app: &App, presets: &[String]) -> adw::ActionRow {
    let row = adw::ActionRow::builder()
        .use_markup(false)
        .title(app.name.as_deref().unwrap_or(&app.app))
        .subtitle(if app.playing { format!("{} · sonando", app.app) } else { app.app.clone() })
        .build();

    let mut channels = vec!["Sin canal".to_owned()];
    channels.extend(Channel::ALL.iter().map(|c| format!("{c:?}")));
    let channel = dropdown(&channels, app.channel.map_or(0, |c| c as u32 + 1), "Canal");
    let mut options = vec!["Sin preset".to_owned()];
    options.extend_from_slice(presets);
    let selected = app.preset.as_deref().map_or(0, |p| position(&options, p));
    let preset = dropdown(&options, selected, "Preset mientras esté abierta");
    preset.set_sensitive(app.channel.is_some());
    row.add_suffix(&channel);
    row.add_suffix(&preset);

    let send = {
        let (context, key) = (context.clone(), app.app.clone());
        let (channel, preset) = (channel.clone(), preset.clone());
        move |_: &gtk::DropDown| {
            let app = key.clone();
            let chosen = (channel.selected() as usize).checked_sub(1).map(|i| Channel::ALL[i]);
            let preset = options.get(preset.selected() as usize).filter(|_| preset.selected() > 0);
            context.send(&match chosen {
                Some(channel) => Request::SetApp { app, channel, preset: preset.cloned() },
                None => Request::RemoveApp { app },
            });
        }
    };
    channel.connect_selected_notify(send.clone());
    preset.connect_selected_notify(send);
    row
}

pub fn build(context: &Rc<Context>) -> (adw::PreferencesPage, impl Fn(&Status)) {
    let page = adw::PreferencesPage::new();
    let assigned = adw::PreferencesGroup::builder()
        .title("Asignadas")
        .description("El preset se activa al abrir la app y se quita al cerrarla. Si coinciden varias en un canal, manda la primera.")
        .build();
    let others = adw::PreferencesGroup::builder()
        .title("Sonando sin asignar")
        .description("Elige un canal para que la app salga siempre por él.")
        .build();
    page.add(&assigned);
    page.add(&others);

    type Shown = (Vec<App>, Vec<String>);
    let shown: RefCell<Option<Shown>> = RefCell::default();
    let rows: RefCell<Vec<(adw::PreferencesGroup, adw::ActionRow)>> = RefCell::default();
    let context = Rc::downgrade(context);
    let refresh = move |status: &Status| {
        let presets: Vec<String> = status.presets.iter().map(|p| p.name.clone()).collect();
        let wanted = (status.apps.clone(), presets);
        // Rehacer las filas cerraría una lista desplegada: solo si algo ha cambiado.
        if shown.borrow().as_ref() == Some(&wanted) {
            return;
        }
        let Some(context) = context.upgrade() else { return };
        for (group, row) in rows.take() {
            group.remove(&row);
        }
        let mut new = Vec::new();
        for (group, has_channel, empty) in [
            (&assigned, true, "Todavía no hay ninguna"),
            (&others, false, "Pon algo a sonar y aparecerá aquí"),
        ] {
            let before = new.len();
            for app in wanted.0.iter().filter(|a| a.channel.is_some() == has_channel) {
                new.push((group.clone(), row(&context, app, &wanted.1)));
            }
            if new.len() == before {
                let placeholder = adw::ActionRow::builder().title(empty).sensitive(false).build();
                new.push((group.clone(), placeholder));
            }
        }
        for (group, row) in &new {
            group.add(row);
        }
        rows.replace(new);
        shown.replace(Some(wanted));
    };
    (page, refresh)
}
