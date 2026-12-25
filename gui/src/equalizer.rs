//! Editor de presets. Mientras hay cambios sin guardar se oyen en el canal elegido.

use crate::{position, set_options, Context};
use adw::prelude::*;
use gtk::{cairo, gdk, glib};
use nova_proto::{Channel, Curve, Kind, Request, Status, BANDS, FREQ_RANGE, GAIN_RANGE, Q_RANGE};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

/// Límite vertical de la gráfica en dB: la suma de bandas puede pasar de 12.
const MAX_DB: f64 = 18.0;
const MARGIN: (f64, f64) = (40.0, 24.0);
const POINT_RADIUS: f64 = 7.0;
/// Agrupa los cambios al arrastrar para no saturar el servicio.
const PREVIEW_DELAY: Duration = Duration::from_millis(60);
/// Los presets de texto ocupan unos pocos kB.
const MAX_IMPORT: u64 = 1 << 20;

fn kind_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Peak => "Pico",
        Kind::LowShelf => "Estante grave",
        Kind::HighShelf => "Estante agudo",
        Kind::LowPass => "Paso bajo (quita agudos)",
        Kind::HighPass => "Paso alto (quita graves)",
    }
}

fn read_preset(path: &std::path::Path) -> Result<Curve, String> {
    let size = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
    if size > MAX_IMPORT {
        return Err("el archivo es demasiado grande para ser un preset".into());
    }
    nova_proto::import(&std::fs::read_to_string(path).map_err(|e| e.to_string())?)
}

/// Paso entre la gráfica en píxeles y (Hz, dB).
#[derive(Clone, Copy)]
struct Plot {
    width: f64,
    height: f64,
}

impl Plot {
    fn new(width: i32, height: i32) -> Self {
        Self { width: f64::from(width), height: f64::from(height) }
    }

    fn x(self, freq: f64) -> f64 {
        let (min, max) = (f64::from(*FREQ_RANGE.start()).ln(), f64::from(*FREQ_RANGE.end()).ln());
        MARGIN.0 + (freq.ln() - min) / (max - min) * (self.width - MARGIN.0 - 12.0)
    }

    fn freq(self, x: f64) -> f64 {
        let (min, max) = (f64::from(*FREQ_RANGE.start()).ln(), f64::from(*FREQ_RANGE.end()).ln());
        (min + (x - MARGIN.0) / (self.width - MARGIN.0 - 12.0) * (max - min)).exp()
    }

    fn y(self, db: f64) -> f64 {
        (MAX_DB - db) / (2.0 * MAX_DB) * (self.height - MARGIN.1)
    }

    fn db(self, y: f64) -> f64 {
        MAX_DB - y / (self.height - MARGIN.1) * 2.0 * MAX_DB
    }

    fn point(self, curve: &Curve, band: usize) -> (f64, f64) {
        (self.x(f64::from(curve.freqs[band])), self.y(f64::from(curve.gains[band])))
    }

    fn nearest(self, curve: &Curve, x: f64, y: f64) -> usize {
        let distance = |i: &usize| {
            let (px, py) = self.point(curve, *i);
            (px - x).hypot(py - y)
        };
        (0..BANDS).min_by(|a, b| distance(a).total_cmp(&distance(b))).unwrap_or(0)
    }
}

pub struct Equalizer {
    pub page: adw::PreferencesPage,
    context: Rc<Context>,
    curve: Cell<Curve>,
    /// Curva guardada del preset abierto.
    saved: Cell<Curve>,
    preset: RefCell<String>,
    band: Cell<usize>,
    preview_pending: Cell<bool>,
    /// Canal en el que suena ahora la vista previa.
    previewing: Cell<Option<Channel>>,
    area: gtk::DrawingArea,
    preset_row: adw::ComboRow,
    presets: gtk::StringList,
    channel_row: adw::ComboRow,
    band_group: adw::PreferencesGroup,
    kind: adw::ComboRow,
    freq: adw::SpinRow,
    gain: adw::SpinRow,
    q: adw::SpinRow,
    save: gtk::Button,
    discard: gtk::Button,
    remove: gtk::Button,
}

fn button(label: &str, class: Option<&str>) -> gtk::Button {
    let b = gtk::Button::with_label(label);
    if let Some(class) = class {
        b.add_css_class(class);
    }
    b
}

fn spin(title: &str, range: std::ops::RangeInclusive<f32>, step: f64, digits: u32) -> adw::SpinRow {
    let row = adw::SpinRow::with_range(f64::from(*range.start()), f64::from(*range.end()), step);
    row.set_title(title);
    row.set_digits(digits);
    row
}

impl Equalizer {
    pub fn new(context: &Rc<Context>) -> Rc<Self> {
        let presets = gtk::StringList::new(&[]);
        let channels: Vec<String> = Channel::ALL.iter().map(|c| format!("{c:?}")).collect();
        let channels: Vec<&str> = channels.iter().map(String::as_str).collect();
        let area = gtk::DrawingArea::builder().content_height(300).hexpand(true).build();
        // La clase da a `area.color()` el color de énfasis del sistema.
        area.add_css_class("accent");
        area.set_tooltip_text(Some("Arrastra los puntos; la rueda cambia el ancho y el doble clic pone la banda a cero"));

        let this = Rc::new(Self {
            page: adw::PreferencesPage::new(),
            context: context.clone(),
            curve: Cell::default(),
            saved: Cell::default(),
            preset: RefCell::default(),
            band: Cell::new(0),
            preview_pending: Cell::default(),
            previewing: Cell::default(),
            area,
            preset_row: adw::ComboRow::builder().title("Preset").use_markup(false).model(&presets).build(),
            presets,
            channel_row: adw::ComboRow::builder()
                .title("Escuchar en")
                .subtitle("Los cambios suenan en este canal mientras editas")
                .model(&gtk::StringList::new(&channels))
                .build(),
            band_group: adw::PreferencesGroup::new(),
            kind: adw::ComboRow::builder()
                .title("Tipo")
                .model(&gtk::StringList::new(&Kind::ALL.map(kind_name)))
                .build(),
            freq: spin("Frecuencia (Hz)", FREQ_RANGE, 1.0, 0),
            gain: spin("Ganancia (dB)", GAIN_RANGE, 0.5, 1),
            q: spin("Q (más alto, más estrecho)", Q_RANGE, 0.1, 2),
            save: button("Guardar", Some("suggested-action")),
            discard: button("Descartar", None),
            remove: button("", Some("destructive-action")),
        });
        this.build_layout();
        this.connect_rows();
        this.connect_area();
        this.show();
        this
    }

    fn build_layout(self: &Rc<Self>) {
        let source = adw::PreferencesGroup::new();
        source.add(&self.preset_row);
        source.add(&self.channel_row);

        let card = gtk::Box::new(gtk::Orientation::Vertical, 0);
        card.add_css_class("card");
        self.area.set_margin_top(8);
        self.area.set_margin_bottom(4);
        card.append(&self.area);
        let graph = adw::PreferencesGroup::new();
        graph.add(&card);

        self.band_group.add(&self.kind);
        for row in [&self.freq, &self.gain, &self.q] {
            self.band_group.add(row);
        }

        let save_as = button("Guardar como…", None);
        let this = Rc::downgrade(self);
        save_as.connect_clicked(move |_| {
            if let Some(this) = this.upgrade() {
                this.ask_name();
            }
        });
        let import = gtk::Button::builder()
            .icon_name("document-open-symbolic")
            .tooltip_text("Importar de EasyEffects, EqualizerAPO o AutoEq")
            .valign(gtk::Align::Center)
            .build();
        import.add_css_class("flat");
        let this = Rc::downgrade(self);
        import.connect_clicked(move |_| {
            if let Some(this) = this.upgrade() {
                this.import();
            }
        });
        let write = gtk::Button::builder()
            .icon_name("media-floppy-symbolic")
            .tooltip_text("Grabar en la memoria de los auriculares, para usarlos sin este equipo")
            .valign(gtk::Align::Center)
            .build();
        write.add_css_class("flat");
        let this = Rc::downgrade(self);
        write.connect_clicked(move |_| {
            if let Some(this) = this.upgrade() {
                this.ask_write();
            }
        });
        self.preset_row.add_suffix(&import);
        self.preset_row.add_suffix(&write);
        let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        self.remove.set_hexpand(true);
        self.remove.set_halign(gtk::Align::Start);
        for b in [&self.remove, &self.discard, &save_as, &self.save] {
            buttons.append(b);
        }
        let actions = adw::PreferencesGroup::new();
        actions.add(&buttons);

        for group in [&source, &graph, &actions, &self.band_group] {
            self.page.add(group);
        }
    }

    fn connect_rows(self: &Rc<Self>) {
        let on = |f: fn(&Rc<Self>)| {
            let this = Rc::downgrade(self);
            move || {
                if let Some(this) = this.upgrade().filter(|t| !t.context.is_updating()) {
                    f(&this);
                }
            }
        };
        let edited = on(|t| {
            let (mut curve, i) = (t.curve.get(), t.band.get());
            if let Some(kind) = Kind::ALL.get(t.kind.selected() as usize) {
                curve.types[i] = *kind;
            }
            curve.freqs[i] = t.freq.value() as f32;
            curve.gains[i] = t.gain.value() as f32;
            curve.q[i] = t.q.value() as f32;
            t.edit(curve);
        });
        let kind = edited.clone();
        self.kind.connect_selected_notify(move |_| kind());
        for row in [&self.freq, &self.gain, &self.q] {
            let edited = edited.clone();
            row.connect_value_notify(move |_| edited());
        }
        let chosen = on(|t| {
            if let Some(name) = t.presets.string(t.preset_row.selected()) {
                let status = t.context.status.borrow().clone();
                if let Some(status) = status {
                    t.open(&name, &status);
                }
            }
        });
        self.preset_row.connect_selected_notify(move |_| chosen());
        let moved = on(|t| t.queue_preview());
        self.channel_row.connect_selected_notify(move |_| moved());

        let save = on(|t| {
            let name = t.preset.borrow().clone();
            t.save_as(&name);
        });
        self.save.connect_clicked(move |_| save());
        let discard = on(|t| t.edit(t.saved.get()));
        self.discard.connect_clicked(move |_| discard());
        let remove = on(|t| {
            let name = t.preset.borrow().clone();
            t.context.send(&Request::RemovePreset { name });
        });
        self.remove.connect_clicked(move |_| remove());
    }

    fn connect_area(self: &Rc<Self>) {
        let this = Rc::downgrade(self);
        self.area.set_draw_func(move |area, cr, width, height| {
            if let Some(this) = this.upgrade() {
                // Un fallo de cairo solo afecta a este fotograma.
                let _ = this.draw(area, cr, Plot::new(width, height));
            }
        });

        let drag = gtk::GestureDrag::new();
        // Distancia del ratón al centro del punto, para que no salte al cogerlo.
        let grab = Rc::new(Cell::new((0.0, 0.0)));
        let (this, offset) = (Rc::downgrade(self), grab.clone());
        drag.connect_drag_begin(move |_, x, y| {
            let Some(this) = this.upgrade() else { return };
            let (plot, curve) = (this.plot(), this.curve.get());
            let band = plot.nearest(&curve, x, y);
            let (px, py) = plot.point(&curve, band);
            offset.set((px - x, py - y));
            this.band.set(band);
            this.show();
        });
        let this = Rc::downgrade(self);
        drag.connect_drag_update(move |gesture, dx, dy| {
            let (Some(this), Some((x, y))) = (this.upgrade(), gesture.start_point()) else { return };
            // Un clic con pulso inquieto solo selecciona.
            if dx.hypot(dy) < 3.0 {
                return;
            }
            let (plot, (ox, oy)) = (this.plot(), grab.get());
            let (mut curve, i) = (this.curve.get(), this.band.get());
            let freq = plot.freq(x + dx + ox).round() as f32;
            let gain = ((plot.db(y + dy + oy) * 2.0).round() / 2.0) as f32;
            curve.freqs[i] = freq.clamp(*FREQ_RANGE.start(), *FREQ_RANGE.end());
            curve.gains[i] = gain.clamp(*GAIN_RANGE.start(), *GAIN_RANGE.end());
            this.edit(curve);
        });
        self.area.add_controller(drag);

        let click = gtk::GestureClick::new();
        let this = Rc::downgrade(self);
        click.connect_pressed(move |_, presses, _, _| {
            if let (2, Some(this)) = (presses, this.upgrade()) {
                let mut curve = this.curve.get();
                curve.gains[this.band.get()] = 0.0;
                this.edit(curve);
            }
        });
        self.area.add_controller(click);

        let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
        let this = Rc::downgrade(self);
        scroll.connect_scroll(move |_, _, dy| {
            if let Some(this) = this.upgrade() {
                let (mut curve, i) = (this.curve.get(), this.band.get());
                let q = curve.q[i] * 1.1f32.powf(-dy as f32);
                curve.q[i] = ((q * 100.0).round() / 100.0).clamp(*Q_RANGE.start(), *Q_RANGE.end());
                this.edit(curve);
            }
            glib::Propagation::Stop
        });
        self.area.add_controller(scroll);
    }

    fn plot(&self) -> Plot {
        Plot::new(self.area.width(), self.area.height())
    }

    pub fn is_dirty(&self) -> bool {
        self.curve.get() != self.saved.get()
    }

    fn edit(self: &Rc<Self>, curve: Curve) {
        self.curve.set(curve);
        self.show();
        self.queue_preview();
    }

    /// Lleva el estado a los controles.
    fn show(&self) {
        let (curve, i, dirty) = (self.curve.get(), self.band.get(), self.is_dirty());
        let before = self.context.updating.replace(true);
        self.band_group.set_title(&format!("Banda {}", i + 1));
        let kind = Kind::ALL.iter().position(|k| *k == curve.types[i]).unwrap_or(0);
        self.kind.set_selected(kind as u32);
        self.gain.set_sensitive(curve.types[i].uses_gain());
        self.freq.set_value(f64::from(curve.freqs[i]));
        self.gain.set_value(f64::from(curve.gains[i]));
        self.q.set_value(f64::from(curve.q[i]));
        self.context.updating.set(before);
        self.save.set_sensitive(dirty);
        self.discard.set_sensitive(dirty);
        // Cambiar de preset perdería los cambios: antes hay que guardarlos o descartarlos.
        self.preset_row.set_sensitive(!dirty);
        self.preset_row.set_subtitle(if dirty { "Con cambios sin guardar" } else { "" });
        self.area.queue_draw();
    }

    fn queue_preview(self: &Rc<Self>) {
        if self.preview_pending.replace(true) {
            return;
        }
        let this = Rc::downgrade(self);
        glib::timeout_add_local_once(PREVIEW_DELAY, move || {
            if let Some(this) = this.upgrade() {
                this.preview_pending.set(false);
                this.preview();
            }
        });
    }

    fn preview(&self) {
        let wanted = self.is_dirty().then(|| Channel::ALL[self.channel_row.selected() as usize % Channel::ALL.len()]);
        if self.previewing.get() != wanted {
            self.stop_preview();
        }
        if let Some(channel) = wanted {
            self.context.send(&Request::Preview { channel, curve: Some(self.curve.get()) });
            self.previewing.set(wanted);
        }
    }

    pub fn stop_preview(&self) {
        if let Some(channel) = self.previewing.take() {
            self.context.send(&Request::Preview { channel, curve: None });
        }
    }

    fn save_as(&self, name: &str) {
        let curve = self.curve.get();
        if self.context.send(&Request::SavePreset { name: name.trim().into(), curve }) {
            self.preset.replace(name.trim().into());
            self.saved.set(curve);
            self.stop_preview();
            self.show();
            self.context.toast("Preset guardado");
        }
    }

    fn ask_name(self: &Rc<Self>) {
        let entry = adw::EntryRow::builder().title("Nombre").activates_default(true).build();
        let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).build();
        list.add_css_class("boxed-list");
        list.append(&entry);
        let dialog = adw::AlertDialog::builder()
            .heading("Guardar como")
            .extra_child(&list)
            .default_response("save")
            .close_response("cancel")
            .build();
        dialog.add_responses(&[("cancel", "Cancelar"), ("save", "Guardar")]);
        dialog.set_response_appearance("save", adw::ResponseAppearance::Suggested);
        dialog.set_response_enabled("save", false);
        let (this, d) = (Rc::downgrade(self), dialog.downgrade());
        entry.connect_changed(move |entry| {
            let (Some(this), Some(dialog)) = (this.upgrade(), d.upgrade()) else { return };
            let name = entry.text();
            let taken = position(&this.names(), name.trim()) != gtk::INVALID_LIST_POSITION;
            dialog.set_body(if taken { "Ya existe un preset con ese nombre." } else { "" });
            dialog.set_response_enabled("save", !taken && !name.trim().is_empty());
        });
        let (this, field) = (Rc::downgrade(self), entry.clone());
        dialog.connect_response(Some("save"), move |_, _| {
            if let Some(this) = this.upgrade() {
                this.save_as(&field.text());
            }
        });
        dialog.present(Some(&self.page));
        entry.grab_focus();
    }

    /// Lo importado se oye y se puede retocar antes de guardarlo.
    fn import(self: &Rc<Self>) {
        let window = self.page.root().and_downcast::<gtk::Window>();
        let this = Rc::downgrade(self);
        gtk::FileDialog::builder().title("Importar preset").build().open(
            window.as_ref(),
            gtk::gio::Cancellable::NONE,
            move |file| {
                // Cancelar también llega como error.
                let (Some(this), Ok(file)) = (this.upgrade(), file) else { return };
                let Some(path) = file.path() else { return };
                match read_preset(&path) {
                    Ok(curve) => {
                        this.edit(curve);
                        this.ask_name();
                    }
                    Err(e) => this.context.toast(&format!("No se pudo importar: {e}")),
                }
            },
        );
    }

    fn ask_write(self: &Rc<Self>) {
        let dialog = adw::AlertDialog::builder()
            .heading("¿Grabar en los auriculares?")
            .body("Sustituye el ecualizador que tienen guardado. Se sumará al del canal: si usas los dos a la vez, el efecto será doble.")
            .default_response("cancel")
            .close_response("cancel")
            .build();
        dialog.add_responses(&[("cancel", "Cancelar"), ("write", "Grabar")]);
        dialog.set_response_appearance("write", adw::ResponseAppearance::Destructive);
        let this = Rc::downgrade(self);
        dialog.connect_response(Some("write"), move |_, _| {
            let Some(this) = this.upgrade() else { return };
            if this.context.send(&Request::WriteHeadsetCurve { curve: this.curve.get() }) {
                this.context.toast("Grabado en los auriculares");
            }
        });
        dialog.present(Some(&self.page));
    }

    fn names(&self) -> Vec<String> {
        (0..self.presets.n_items()).filter_map(|i| self.presets.string(i)).map(Into::into).collect()
    }

    fn open(self: &Rc<Self>, name: &str, status: &Status) {
        let Some(preset) = status.presets.iter().find(|p| p.name == name) else { return };
        self.preset.replace(preset.name.clone());
        self.saved.set(preset.curve);
        self.curve.set(preset.curve);
        self.set_removable(status);
        self.show();
    }

    fn set_removable(&self, status: &Status) {
        let preset = status.presets.iter().find(|p| p.name == *self.preset.borrow());
        self.remove.set_visible(preset.is_some_and(|p| p.custom));
        let builtin = preset.is_some_and(|p| p.builtin);
        self.remove.set_label(if builtin { "Restaurar original" } else { "Borrar" });
    }

    pub fn refresh(self: &Rc<Self>, status: &Status) {
        let names: Vec<String> = status.presets.iter().map(|p| p.name.clone()).collect();
        set_options(&self.presets, &names);
        let current = status.presets.iter().find(|p| p.name == *self.preset.borrow()).cloned();
        match current {
            // Cambió fuera de aquí, o se restauró el original.
            Some(p) if !self.is_dirty() && p.curve != self.saved.get() => self.open(&p.name, status),
            Some(_) => {}
            // Al arrancar, o si se ha borrado: el preset que suena en el primer canal.
            None if !self.is_dirty() => self.open(&status.channels[0].preset, status),
            None => {}
        }
        self.preset_row.set_selected(position(&names, &self.preset.borrow()));
        self.set_removable(status);
    }

    fn draw(&self, area: &gtk::DrawingArea, cr: &cairo::Context, plot: Plot) -> Result<(), cairo::Error> {
        let accent = area.color();
        let shade = if adw::StyleManager::default().is_dark() { 1.0 } else { 0.0 };
        let gray = |alpha: f64| cr.set_source_rgba(shade, shade, shade, alpha);
        let (curve, bottom) = (self.curve.get(), plot.height - MARGIN.1);
        let (left, right) = (plot.x(20.0), plot.x(20000.0));

        cr.set_line_width(1.0);
        cr.set_font_size(11.0);
        for db in [-12, -6, 0, 6, 12] {
            let y = plot.y(f64::from(db)).round() + 0.5;
            gray(if db == 0 { 0.3 } else { 0.1 });
            cr.move_to(left, y);
            cr.line_to(right, y);
            cr.stroke()?;
            let text = if db == 0 { "0 dB".into() } else { format!("{db:+}") };
            gray(0.6);
            cr.move_to(left - 6.0 - cr.text_extents(&text)?.x_advance(), y + 4.0);
            cr.show_text(&text)?;
        }
        for (freq, text) in [(50.0, "50"), (100.0, "100"), (200.0, "200"), (500.0, "500"), (1e3, "1k"), (2e3, "2k"), (5e3, "5k"), (1e4, "10k")] {
            let x = plot.x(freq).round() + 0.5;
            gray(0.1);
            cr.move_to(x, 0.0);
            cr.line_to(x, bottom);
            cr.stroke()?;
            gray(0.6);
            cr.move_to(x - cr.text_extents(text)?.x_advance() / 2.0, plot.height - 8.0);
            cr.show_text(text)?;
        }

        let paint = |c: &gdk::RGBA, alpha: f64| {
            cr.set_source_rgba(c.red().into(), c.green().into(), c.blue().into(), alpha);
        };
        cr.save()?;
        cr.rectangle(left, 0.0, right - left, bottom);
        cr.clip();
        let mut x = left;
        while x <= right {
            cr.line_to(x, plot.y(curve.response(plot.freq(x))));
            x += 2.0;
        }
        let line = cr.copy_path()?;
        cr.line_to(right, plot.y(0.0));
        cr.line_to(left, plot.y(0.0));
        paint(&accent, 0.15);
        cr.fill()?;
        cr.append_path(&line);
        paint(&accent, 1.0);
        cr.set_line_width(2.0);
        cr.stroke()?;
        cr.restore()?;

        for i in 0..BANDS {
            let (x, y) = plot.point(&curve, i);
            let selected = i == self.band.get();
            cr.arc(x, y, if selected { POINT_RADIUS + 2.0 } else { POINT_RADIUS }, 0.0, std::f64::consts::TAU);
            paint(&accent, if selected { 1.0 } else { 0.55 });
            cr.fill_preserve()?;
            cr.set_source_rgba(1.0 - shade, 1.0 - shade, 1.0 - shade, 0.9);
            cr.set_line_width(1.5);
            cr.stroke()?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn la_grafica_va_y_vuelve() {
        let plot = Plot::new(700, 300);
        for f in [20.0, 440.0, 20000.0] {
            assert!((plot.freq(plot.x(f)) / f - 1.0).abs() < 1e-9);
        }
        assert!((plot.db(plot.y(-7.5)) + 7.5).abs() < 1e-9);
        let curve = Curve::from_gains([0.0, 0.0, 0.0, 6.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
        let (x, y) = plot.point(&curve, 3);
        assert_eq!(plot.nearest(&curve, x + 4.0, y - 4.0), 3);
    }
}
