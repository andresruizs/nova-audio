//! Limpieza y volumen del micrófono.

use crate::mixer::Strip;
use crate::widgets::{switch, DeviceRow, Number};
use crate::Context;
use adw::prelude::*;
use nova_proto::{Channel, Request, Status};
use std::rc::Rc;

/// Umbral con el que se activa la puerta.
const DEFAULT_GATE: f32 = -45.0;

pub fn build(context: &Rc<Context>) -> (adw::PreferencesPage, impl Fn(&Status)) {
    let page = adw::PreferencesPage::new();
    let source = adw::PreferencesGroup::builder()
        .description("Para que te oigan así, elige «Nova Mic» como micrófono en Discord o en el juego.")
        .build();
    let input = DeviceRow::new(context, "Micrófono", |input| Request::SetInput { input });
    source.add(&input.row);
    page.add(&source);

    let clean = adw::PreferencesGroup::builder().title("Limpieza").build();
    let denoise = switch(
        context,
        "Reducción de ruido",
        "Quita ventiladores y teclado; añade 10 ms de retraso",
        |on| Request::SetDenoise { on },
    );
    let gate = switch(context, "Puerta de ruido", "Silencio total mientras no hablas", |on| {
        Request::SetGate { threshold: on.then_some(DEFAULT_GATE) }
    });
    let threshold = Number::new(context, "Umbral de la puerta (dB)", -80.0..=-10.0, 1.0, |v| {
        Request::SetGate { threshold: Some(v as f32) }
    });
    threshold.row.set_subtitle("Súbelo hasta que deje de pasar el ruido");
    clean.add(&denoise);
    clean.add(&gate);
    clean.add(&threshold.row);
    page.add(&clean);

    let (strip, group) = Strip::new(context, Channel::Mic);
    group.set_title("Volumen y ecualizador");
    page.add(&group);

    let refresh = move |status: &Status| {
        input.refresh(&status.inputs, status.input.as_deref(), status.configured_input.as_deref());
        denoise.set_active(status.denoise);
        gate.set_active(status.gate.is_some());
        threshold.row.set_sensitive(status.gate.is_some());
        threshold.show(Some(f64::from(status.gate.unwrap_or(DEFAULT_GATE))));
        strip.refresh(status);
    };
    (page, refresh)
}
