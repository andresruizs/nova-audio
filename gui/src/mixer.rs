//! Salida, volumen y preset de cada canal.

use crate::widgets::{switch, DeviceRow};
use crate::{position, set_options, Context};
use adw::prelude::*;
use nova_proto::{Channel, Request, Status};
use std::rc::Rc;

pub struct Strip {
    channel: Channel,
    volume: gtk::Scale,
    percent: gtk::Label,
    mute: gtk::ToggleButton,
    preset: adw::ComboRow,
    presets: gtk::StringList,
    auto: gtk::Button,
}

impl Strip {
    pub fn new(context: &Rc<Context>, channel: Channel) -> (Rc<Self>, adw::PreferencesGroup) {
        let volume = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 100.0, 1.0);
        volume.set_hexpand(true);
        volume.set_size_request(220, -1);
        volume.update_property(&[gtk::accessible::Property::Label(&format!("Volumen de {channel:?}"))]);
        let percent = gtk::Label::builder().width_chars(5).xalign(1.0).build();
        percent.add_css_class("numeric");
        percent.add_css_class("dim-label");
        let mute = gtk::ToggleButton::builder()
            .icon_name("audio-volume-muted-symbolic")
            .tooltip_text("Silenciar")
            .valign(gtk::Align::Center)
            .build();
        mute.add_css_class("flat");
        let volume_row = adw::ActionRow::builder().title("Volumen").build();
        volume_row.add_suffix(&volume);
        volume_row.add_suffix(&percent);
        volume_row.add_suffix(&mute);

        let presets = gtk::StringList::new(&[]);
        let preset = adw::ComboRow::builder().title("Preset").use_markup(false).model(&presets).build();
        let auto = gtk::Button::builder()
            .icon_name("edit-undo-symbolic")
            .tooltip_text("Volver al preset automático")
            .valign(gtk::Align::Center)
            .build();
        auto.add_css_class("flat");
        preset.add_suffix(&auto);

        let group = adw::PreferencesGroup::builder().title(format!("{channel:?}")).build();
        group.add(&volume_row);
        group.add(&preset);
        let strip = Rc::new(Self { channel, volume, percent, mute, preset, presets, auto });
        strip.connect(context);
        (strip, group)
    }

    fn connect(self: &Rc<Self>, context: &Rc<Context>) {
        let channel = self.channel;
        let ctx = context.clone();
        self.volume.connect_value_changed(move |scale| {
            if !ctx.is_updating() {
                ctx.send(&Request::Volume { channel, volume: scale.value().round() as u8 });
            }
        });
        let ctx = context.clone();
        self.mute.connect_toggled(move |button| {
            if !ctx.is_updating() {
                ctx.send(&Request::Mute { channel, mute: button.is_active() });
            }
        });
        let ctx = context.clone();
        self.auto.connect_clicked(move |_| {
            ctx.send(&Request::Auto { channel });
        });
        let (ctx, strip) = (context.clone(), Rc::downgrade(self));
        self.preset.connect_selected_notify(move |row| {
            let Some(strip) = strip.upgrade() else { return };
            let Some(preset) = strip.presets.string(row.selected()) else { return };
            if ctx.is_updating() {
                return;
            }
            // Con una app al mando es un cambio pasajero; si no, pasa a ser el habitual.
            let app_in_control = ctx.status.borrow().as_ref().is_some_and(|s| {
                s.channels.iter().any(|c| c.channel == channel && c.app.is_some())
            });
            let preset = preset.to_string();
            ctx.send(&if app_in_control {
                Request::Preset { channel, preset }
            } else {
                Request::SetDefault { channel, preset }
            });
        });
    }

    pub fn refresh(&self, status: &Status) {
        let Some(channel) = status.channels.iter().find(|c| c.channel == self.channel) else { return };
        let names: Vec<String> = status.presets.iter().map(|p| p.name.clone()).collect();
        self.volume.set_sensitive(channel.available);
        // Mientras se arrastra, el valor redondeado no debe tirar del control.
        if self.volume.value().round() as u8 != channel.volume {
            self.volume.set_value(f64::from(channel.volume));
        }
        self.percent.set_label(&format!("{} %", channel.volume));
        self.mute.set_active(channel.mute);
        set_options(&self.presets, &names);
        self.preset.set_selected(position(&names, &channel.preset));
        let app = channel.app.as_ref().map(|key| {
            status.apps.iter().find(|a| a.app == *key).and_then(|a| a.name.as_ref()).unwrap_or(key)
        });
        self.preset.set_subtitle(&match (app, channel.manual) {
            _ if !channel.available => "Canal no disponible".into(),
            (Some(app), true) => format!("Elegido a mano hasta cerrar {app}"),
            (Some(app), false) => format!("Activado por {app}"),
            (None, true) => "Elegido a mano".into(),
            (None, false) => "Habitual".into(),
        });
        self.auto.set_visible(channel.manual);
    }
}

pub fn build(context: &Rc<Context>) -> (adw::PreferencesPage, impl Fn(&Status)) {
    let page = adw::PreferencesPage::new();
    let output = DeviceRow::new(context, "Salida", |output| Request::SetOutput { output });
    let group = adw::PreferencesGroup::new();
    group.add(&output.row);
    page.add(&group);

    let spatial = switch(
        context,
        "Sonido envolvente",
        "Para juegos en 7.1; al cambiarlo hay un corte breve",
        |on| Request::SetSpatial { on },
    );
    let strips = Channel::PLAYBACK.map(|channel| {
        let (strip, group) = Strip::new(context, channel);
        let leveler = switch(context, "Volumen inteligente", "Iguala lo flojo y lo fuerte", move |on| {
            Request::SetLeveler { channel, on }
        });
        group.add(&leveler);
        if channel == Channel::Game {
            group.add(&spatial);
        }
        page.add(&group);
        (strip, leveler)
    });

    let refresh = move |status: &Status| {
        output.refresh(&status.outputs, status.output.as_deref(), status.configured_output.as_deref());
        spatial.set_active(status.spatial);
        for (strip, leveler) in &strips {
            strip.refresh(status);
            leveler.set_active(status.channels.iter().any(|c| c.channel == strip.channel && c.leveler));
        }
    };
    (page, refresh)
}
