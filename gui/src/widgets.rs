//! Piezas que usan varias páginas.

use crate::{set_options, Context};
use adw::prelude::*;
use gtk::glib;
use nova_proto::{Output, Request};
use std::cell::RefCell;
use std::ops::RangeInclusive;
use std::rc::Rc;
use std::time::Duration;

/// Espera a que se deje de mover un control: cada cambio se escribe en disco.
const DEBOUNCE: Duration = Duration::from_millis(300);

/// Interruptor que pide algo al servicio.
pub fn switch(
    context: &Rc<Context>,
    title: &str,
    subtitle: &str,
    request: impl Fn(bool) -> Request + 'static,
) -> adw::SwitchRow {
    let row = adw::SwitchRow::builder().title(title).subtitle(subtitle).build();
    let ctx = context.clone();
    row.connect_active_notify(move |row| {
        if !ctx.is_updating() {
            ctx.send(&request(row.is_active()));
        }
    });
    row
}

/// Número que se envía cuando deja de cambiar.
#[derive(Clone)]
pub struct Number {
    pub row: adw::SpinRow,
    pending: Rc<RefCell<Option<glib::SourceId>>>,
}

impl Number {
    pub fn new(
        context: &Rc<Context>,
        title: &str,
        range: RangeInclusive<f64>,
        step: f64,
        request: impl Fn(f64) -> Request + 'static,
    ) -> Self {
        let row = adw::SpinRow::with_range(*range.start(), *range.end(), step);
        row.set_title(title);
        let pending: Rc<RefCell<Option<glib::SourceId>>> = Rc::default();
        let (ctx, slot, request) = (context.clone(), pending.clone(), Rc::new(request));
        row.connect_value_notify(move |row| {
            if ctx.is_updating() {
                return;
            }
            if let Some(waiting) = slot.take() {
                waiting.remove();
            }
            let (ctx, done, request, row) = (ctx.clone(), slot.clone(), request.clone(), row.clone());
            let source = glib::timeout_add_local_once(DEBOUNCE, move || {
                done.take();
                ctx.send(&request(row.value()));
            });
            slot.replace(Some(source));
        });
        Self { row, pending }
    }

    /// Muestra el valor real, salvo que se esté cambiando ahora mismo.
    pub fn show(&self, value: Option<f64>) {
        if let (Some(value), true) = (value, self.pending.borrow().is_none()) {
            self.row.set_value(value);
        }
    }
}

/// Lista para elegir la salida o el micrófono.
pub struct DeviceRow {
    pub row: adw::ComboRow,
    options: gtk::StringList,
    /// `node.name` de cada opción; la primera es la automática.
    names: Rc<RefCell<Vec<Option<String>>>>,
}

impl DeviceRow {
    pub fn new(
        context: &Rc<Context>,
        title: &str,
        request: impl Fn(Option<String>) -> Request + 'static,
    ) -> Self {
        let options = gtk::StringList::new(&[]);
        let row = adw::ComboRow::builder().title(title).use_markup(false).model(&options).build();
        let names: Rc<RefCell<Vec<Option<String>>>> = Rc::default();
        let (ctx, choices) = (context.clone(), names.clone());
        row.connect_selected_notify(move |row| {
            if !ctx.is_updating() {
                let chosen = choices.borrow().get(row.selected() as usize).cloned();
                if let Some(name) = chosen {
                    ctx.send(&request(name));
                }
            }
        });
        Self { row, options, names }
    }

    pub fn refresh(&self, devices: &[Output], current: Option<&str>, configured: Option<&str>) {
        let mut labels = vec!["Automático".to_owned()];
        let mut values = vec![None];
        for d in devices {
            labels.push(d.description.clone());
            values.push(Some(d.name.clone()));
        }
        // El configurado puede estar desconectado.
        let configured = configured.map(str::to_owned);
        if let (Some(name), false) = (&configured, values.contains(&configured)) {
            labels.push(format!("{name} (desconectado)"));
            values.push(configured.clone());
        }
        let selected = values.iter().position(|v| *v == configured).unwrap_or(0);
        self.names.replace(values);
        set_options(&self.options, &labels);
        self.row.set_selected(selected as u32);
        self.row.set_subtitle(&match current {
            Some(name) => {
                let known = devices.iter().find(|d| d.name == name);
                format!("En uso: {}", known.map_or(name, |d| &d.description))
            }
            None => "No hay ninguno".into(),
        });
    }
}
