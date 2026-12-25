//! Ventana de nova-audio. Todo el trabajo lo hace el servicio; aquí solo se muestra y se pide.

mod apps;
mod equalizer;
mod headset;
mod microphone;
mod mixer;
mod widgets;

use adw::prelude::*;
use nova_proto::{call, CallError, Request, Status};
use std::cell::{Cell, RefCell};
use std::process::Command;
use std::rc::Rc;
use std::time::Duration;

const APP_ID: &str = "local.nova_audio.Ventana";

type Refresh = Box<dyn Fn(&Status)>;

/// Lo que comparten las páginas.
pub struct Context {
    toasts: adw::ToastOverlay,
    stack: gtk::Stack,
    status: RefCell<Option<Status>>,
    /// Se están rellenando los controles: sus avisos no son del usuario.
    updating: Cell<bool>,
    pages: RefCell<Vec<Refresh>>,
}

impl Context {
    /// Pide algo al servicio por acción del usuario.
    pub fn send(self: &Rc<Self>, request: &Request) -> bool {
        let result = call(request);
        let done = result.is_ok();
        self.receive(result);
        done
    }

    pub fn is_updating(&self) -> bool {
        self.updating.get()
    }

    fn receive(self: &Rc<Self>, result: Result<Status, CallError>) {
        match result {
            Ok(status) => {
                self.status.replace(Some(status));
                self.stack.set_visible_child_name("pages");
            }
            Err(CallError::Unreachable(_)) => {
                self.stack.set_visible_child_name("stopped");
                return;
            }
            Err(e) => self.toast(&e.to_string()),
        }
        // Tras un rechazo, repintar devuelve los controles a su valor real. Se hace al terminar
        // el aviso en curso, porque puede cambiar la lista del propio control que lo lanzó.
        let context = self.clone();
        gtk::glib::idle_add_local_once(move || {
            let status = context.status.borrow().clone();
            if let Some(status) = status {
                context.updating.set(true);
                for refresh in context.pages.borrow().iter() {
                    refresh(&status);
                }
                context.updating.set(false);
            }
        });
    }

    pub fn toast(&self, text: &str) {
        let toast = adw::Toast::new(text);
        toast.set_use_markup(false);
        self.toasts.add_toast(toast);
    }
}

/// Cambia las opciones de una lista solo si son otras, para no cerrarla mientras se usa.
pub fn set_options(model: &gtk::StringList, options: &[String]) {
    let same = model.n_items() as usize == options.len()
        && options.iter().enumerate().all(|(i, o)| model.string(i as u32).as_deref() == Some(o));
    if !same {
        let options: Vec<&str> = options.iter().map(String::as_str).collect();
        model.splice(0, model.n_items(), &options);
    }
}

pub fn position(options: &[String], wanted: &str) -> u32 {
    options.iter().position(|o| o == wanted).map_or(gtk::INVALID_LIST_POSITION, |i| i as u32)
}

fn stopped_page(context: &Rc<Context>) -> adw::StatusPage {
    let button = gtk::Button::builder().label("Iniciar servicio").halign(gtk::Align::Center).build();
    button.add_css_class("pill");
    button.add_css_class("suggested-action");
    let weak = Rc::downgrade(context);
    button.connect_clicked(move |_| {
        let started = Command::new("systemctl").args(["--user", "start", "nova-audio"]).status();
        if let (false, Some(context)) = (started.is_ok_and(|s| s.success()), weak.upgrade()) {
            context.toast("No se pudo iniciar; mira journalctl --user -u nova-audio");
        }
    });
    adw::StatusPage::builder()
        .icon_name("audio-headphones-symbolic")
        .title("El servicio no está en marcha")
        .description("Los canales y los presets dependen de él.")
        .child(&button)
        .build()
}

fn build(app: &adw::Application) {
    if let Some(window) = app.active_window() {
        window.present();
        return;
    }
    let context = Rc::new(Context {
        toasts: adw::ToastOverlay::new(),
        stack: gtk::Stack::new(),
        status: RefCell::default(),
        updating: Cell::default(),
        pages: RefCell::default(),
    });

    let (mixer, refresh_mixer) = mixer::build(&context);
    let equalizer = equalizer::Equalizer::new(&context);
    let (apps, refresh_apps) = apps::build(&context);
    let (microphone, refresh_microphone) = microphone::build(&context);
    let (headset, refresh_headset) = headset::build(&context);

    let views = adw::ViewStack::new();
    views.add_titled_with_icon(&mixer, Some("mixer"), "Mezclador", "audio-volume-high-symbolic");
    views.add_titled_with_icon(&equalizer.page, Some("eq"), "Ecualizador", "preferences-other-symbolic");
    views.add_titled_with_icon(&apps, Some("apps"), "Aplicaciones", "view-grid-symbolic");
    views.add_titled_with_icon(&microphone, Some("mic"), "Micrófono", "audio-input-microphone-symbolic");
    views.add_titled_with_icon(&headset, Some("headset"), "Auriculares", "audio-headphones-symbolic");

    let eq = equalizer.clone();
    context.pages.replace(vec![
        Box::new(refresh_mixer),
        Box::new(move |status| eq.refresh(status)),
        Box::new(refresh_apps),
        Box::new(refresh_microphone),
        Box::new(refresh_headset),
    ]);

    context.stack.add_named(&views, Some("pages"));
    context.stack.add_named(&stopped_page(&context), Some("stopped"));
    context.toasts.set_child(Some(&context.stack));

    let header = adw::HeaderBar::new();
    let switcher =
        adw::ViewSwitcher::builder().stack(&views).policy(adw::ViewSwitcherPolicy::Wide).build();
    header.set_title_widget(Some(&switcher));
    // En una ventana estrecha las páginas pasan abajo.
    let bar = adw::ViewSwitcherBar::builder().stack(&views).build();
    let (top, bottom) = (switcher.clone(), bar.clone());
    context.stack.connect_visible_child_name_notify(move |stack| {
        let running = stack.visible_child_name().as_deref() == Some("pages");
        top.set_visible(running);
        bottom.set_visible(running);
    });

    let layout = adw::ToolbarView::new();
    layout.add_top_bar(&header);
    layout.set_content(Some(&context.toasts));
    layout.add_bottom_bar(&bar);
    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("Nova Audio")
        .default_width(860)
        .default_height(780)
        .width_request(360)
        .height_request(400)
        .content(&layout)
        .build();
    let narrow = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
        adw::BreakpointConditionLengthType::MaxWidth,
        820.0,
        adw::LengthUnit::Sp,
    ));
    narrow.add_setter(&bar, "reveal", Some(&true.to_value()));
    narrow.add_setter(&header, "title-widget", Some(&None::<gtk::Widget>.to_value()));
    window.add_breakpoint(narrow);

    context.receive(call(&Request::Status));
    let (weak, eq) = (window.downgrade(), equalizer.clone());
    gtk::glib::timeout_add_local(Duration::from_secs(1), move || {
        let Some(window) = weak.upgrade() else { return gtk::glib::ControlFlow::Break };
        // Oculta no hace falta refrescar, salvo para mantener viva una vista previa.
        if !window.is_suspended() || eq.is_dirty() {
            context.receive(call(&Request::Status));
        }
        gtk::glib::ControlFlow::Continue
    });
    window.connect_close_request(move |_| {
        equalizer.stop_preview();
        gtk::glib::Propagation::Proceed
    });
    window.present();
}

fn main() -> gtk::glib::ExitCode {
    let app = adw::Application::builder().application_id(APP_ID).build();
    app.connect_activate(build);
    app.run()
}
