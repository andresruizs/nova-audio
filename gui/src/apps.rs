//! Qué hace cada aplicación mientras está abierta, por orden de prioridad.

use crate::{position, Context};
use adw::prelude::*;
use nova_proto::{App, AppRule, Channel, Request, Status};
use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

fn combo(title: &str, options: &[String], selected: u32) -> adw::ComboRow {
    let options: Vec<&str> = options.iter().map(String::as_str).collect();
    let row = adw::ComboRow::builder()
        .title(title)
        .use_markup(false)
        .model(&gtk::StringList::new(&options))
        .build();
    row.set_selected(selected);
    row
}

fn title(app: &App) -> (&str, String) {
    let state = if app.playing { format!("{} · sonando", app.app) } else { app.app.clone() };
    (app.name.as_deref().unwrap_or(&app.app), state)
}

/// «No cambiar» y los números hasta `max`.
fn levels(max: u8) -> Vec<String> {
    std::iter::once("No cambiar".to_owned()).chain((0..=max).map(|v| v.to_string())).collect()
}

fn level(row: &adw::ComboRow) -> Option<u8> {
    row.selected().checked_sub(1).and_then(|v| u8::try_from(v).ok())
}

fn assigned(context: &Rc<Context>, app: &App, rule: &AppRule, presets: &[String], place: (bool, bool)) -> adw::ExpanderRow {
    let (name, state) = title(app);
    let row = adw::ExpanderRow::builder().use_markup(false).title(name).build();
    let preset = rule.preset.as_deref().unwrap_or("sin preset");
    row.set_subtitle(&format!("{state}\n{:?}, {preset}", rule.channel));

    let button = |icon: &str, tooltip: &str, enabled: bool, request: Request| {
        let b = gtk::Button::builder()
            .icon_name(icon)
            .tooltip_text(tooltip)
            .valign(gtk::Align::Center)
            .sensitive(enabled)
            .build();
        b.add_css_class("flat");
        let ctx = context.clone();
        b.connect_clicked(move |_| {
            ctx.send(&request);
        });
        b
    };
    let key = || app.app.clone();
    let priority = adw::ActionRow::builder().title("Prioridad").build();
    priority.add_suffix(&button("go-up-symbolic", "Subir", !place.0, Request::MoveApp { app: key(), up: true }));
    priority.add_suffix(&button("go-down-symbolic", "Bajar", !place.1, Request::MoveApp { app: key(), up: false }));
    priority.add_suffix(&button("user-trash-symbolic", "Quitar la app de la lista", true, Request::RemoveApp { app: key() }));

    let channels: Vec<String> = Channel::PLAYBACK.iter().map(|c| format!("{c:?}")).collect();
    let channel = combo("Canal", &channels, rule.channel as u32);
    let mut options = vec!["Sin preset".to_owned()];
    options.extend_from_slice(presets);
    let preset = combo("Preset", &options, rule.preset.as_deref().map_or(0, |p| position(&options, p)));
    let chosen = |v: Option<u8>| v.map_or(0, |v| u32::from(v) + 1);
    let sidetone = combo("Oírte a ti mismo (sidetone)", &levels(10), chosen(rule.sidetone));
    let mic = combo("Volumen del micrófono", &levels(15), chosen(rule.mic_volume));
    for child in [&channel, &preset, &sidetone, &mic] {
        row.add_row(child);
    }
    row.add_row(&priority);

    let send = {
        let (context, app) = (context.clone(), key());
        let (channel, preset, sidetone, mic) = (channel.clone(), preset.clone(), sidetone.clone(), mic.clone());
        move |_: &adw::ComboRow| {
            let Some(channel) = Channel::PLAYBACK.get(channel.selected() as usize) else { return };
            let preset = preset.selected() as usize;
            context.send(&Request::SetApp(AppRule {
                app: app.clone(),
                channel: *channel,
                preset: options.get(preset).filter(|_| preset > 0).cloned(),
                sidetone: level(&sidetone),
                mic_volume: level(&mic),
            }));
        }
    };
    for child in [&channel, &preset, &sidetone, &mic] {
        child.connect_selected_notify(send.clone());
    }
    row
}

/// Una app sin canal todavía: elegirlo la añade.
fn unassigned(context: &Rc<Context>, app: &App) -> adw::ComboRow {
    let mut options = vec!["Sin canal".to_owned()];
    options.extend(Channel::PLAYBACK.iter().map(|c| format!("{c:?}")));
    let (name, state) = title(app);
    let row = combo(name, &options, 0);
    row.set_subtitle(&state);
    let (context, app) = (context.clone(), app.app.clone());
    row.connect_selected_notify(move |row| {
        let channel = (row.selected() as usize).checked_sub(1).and_then(|i| Channel::PLAYBACK.get(i));
        if let Some(channel) = channel {
            context.send(&Request::SetApp(AppRule {
                app: app.clone(),
                channel: *channel,
                preset: None,
                sidetone: None,
                mic_volume: None,
            }));
        }
    });
    row
}

pub fn build(context: &Rc<Context>) -> (adw::PreferencesPage, impl Fn(&Status)) {
    let page = adw::PreferencesPage::new();
    let known = adw::PreferencesGroup::builder()
        .title("Asignadas")
        .description("Los cambios se aplican al abrir la app y se deshacen al cerrarla. Si coinciden varias en un canal, manda la que esté más arriba.")
        .build();
    let others = adw::PreferencesGroup::builder()
        .title("Sonando sin asignar")
        .description("Elige un canal para que la app salga siempre por él.")
        .build();
    page.add(&known);
    page.add(&others);

    type Shown = (Vec<App>, Vec<String>);
    let shown: RefCell<Option<Shown>> = RefCell::default();
    let rows: RefCell<Vec<(adw::PreferencesGroup, gtk::Widget)>> = RefCell::default();
    let open: Rc<RefCell<HashSet<String>>> = Rc::default();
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
        let mut new: Vec<(adw::PreferencesGroup, gtk::Widget)> = Vec::new();
        let rules: Vec<_> = wanted.0.iter().filter_map(|a| Some((a, a.rule.as_ref()?))).collect();
        for (i, (app, rule)) in rules.iter().enumerate() {
            let row = assigned(&context, app, rule, &wanted.1, (i == 0, i + 1 == rules.len()));
            row.set_expanded(open.borrow().contains(&app.app));
            let (open, key) = (open.clone(), app.app.clone());
            row.connect_expanded_notify(move |row| {
                if row.is_expanded() {
                    open.borrow_mut().insert(key.clone());
                } else {
                    open.borrow_mut().remove(&key);
                }
            });
            new.push((known.clone(), row.upcast()));
        }
        for app in wanted.0.iter().filter(|a| a.rule.is_none()) {
            new.push((others.clone(), unassigned(&context, app).upcast()));
        }
        for (group, text) in
            [(&known, "Todavía no hay ninguna"), (&others, "Pon algo a sonar y aparecerá aquí")]
        {
            if !new.iter().any(|(g, _)| g == group) {
                let empty = adw::ActionRow::builder().title(text).sensitive(false).build();
                new.push((group.clone(), empty.upcast()));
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
