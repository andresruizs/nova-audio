//! El servicio: crea los canales, encamina las apps y aplica presets.
//! Sin sondeo: solo despierta con eventos de PipeWire, procesos u órdenes.

use crate::config::Config;
use crate::engine::Engine;
use crate::eq;
use crate::process::ProcessWatcher;
use crate::volume::{self, Volume, Volumes};
use crate::{edit, identify, ipc};
use nova_proto::{App, Channel, ChannelStatus, Curve, Output, Reply, Request, Status};
use pipewire as pw;
use pw::client::{Client, ClientListener};
use pw::loop_::{Signal, TimerSource};
use pw::metadata::Metadata;
use pw::node::{Node, NodeListener};
use pw::spa::param::ParamType;
use pw::spa::pod::Pod;
use pw::spa::support::system::IoFlags;
use pw::spa::utils::dict::DictRef;
use pw::types::ObjectType;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Un cambio de preset: primero se asienta la cadena en silencio y luego se funde hacia ella.
const FADE_STEP: Duration = Duration::from_millis(10);
const SETTLE_STEPS: u32 = 10;
const FADE_STEPS: u32 = 25;

/// Una vista previa dura esto desde la última vez que alguien pidió el estado.
const PREVIEW_TIMEOUT: Duration = Duration::from_secs(5);
/// Se guarda el volumen cuando deja de cambiar, no a cada paso.
const SAVE_DELAY: Duration = Duration::from_secs(2);

/// Parte del `node.name` que da ALSA a los auriculares, en minúsculas.
const HEADSET: &str = "arctis_nova_5";

type Error = Box<dyn std::error::Error>;

/// Dispositivo virtual de un canal.
struct SinkNode {
    id: u32,
    serial: String,
    proxy: Node,
    _listener: NodeListener,
}

struct Strip {
    channel: Channel,
    engine: Engine,
    node: Option<SinkNode>,
    volume: Volume,
    /// Curva que alguien está probando y hasta cuándo.
    preview: Option<(Curve, Instant)>,
    /// Última curva pedida.
    applied: Option<Curve>,
    /// Cadena de EQ que suena (0 o 1).
    chain: usize,
    /// Paso del fundido en curso hacia la otra cadena.
    fade: Option<u32>,
}

impl Strip {
    fn set_props(&self, bytes: &[u8]) {
        if let (Some(node), Some(pod)) = (&self.node, Pod::from_bytes(bytes)) {
            node.proxy.set_param(ParamType::Props, 0, pod);
        }
    }

    fn send(&self, controls: Vec<(String, f32)>) {
        self.set_props(&eq::props(controls));
    }

    fn set_volume(&mut self, volume: Volume) {
        self.volume = volume;
        self.set_props(&volume.props());
    }

    fn sync(&mut self, config: &Config) {
        // Durante un fundido suenan las dos cadenas: el siguiente cambio espera a que acabe.
        if self.node.is_none() || self.fade.is_some() {
            return;
        }
        let preset = self.engine.preset();
        let preview = self.preview.map(|(curve, _)| curve);
        let Some(curve) = preview.or_else(|| config.curve(preset).copied()) else { return };
        if self.applied == Some(curve) {
            return;
        }
        if preview.is_none() {
            println!("{}: {preset}", self.channel.name());
        }
        self.applied = Some(curve);
        self.send(eq::controls(&curve, 1 - self.chain));
        self.fade = Some(0);
    }

    fn fade_step(&mut self, config: &Config) {
        let Some(step) = self.fade else { return };
        let step = step + 1;
        self.fade = Some(step);
        if let Some(done) = step.checked_sub(SETTLE_STEPS) {
            let t = done as f32 / FADE_STEPS as f32;
            self.send(eq::mix(if self.chain == 0 { t } else { 1.0 - t }));
            if done == FADE_STEPS {
                self.chain = 1 - self.chain;
                self.fade = None;
                self.sync(config);
            }
        }
    }
}

struct Stream {
    client: u32,
    routed: bool,
}

struct Sink {
    name: String,
    description: String,
    serial: String,
    priority: i32,
}

struct State {
    config: Config,
    strips: [Strip; 3],
    metadata: Option<(u32, Metadata)>,
    clients: HashMap<u32, (Client, ClientListener)>,
    /// App de cada cliente ya identificado.
    client_apps: HashMap<u32, String>,
    client_names: HashMap<u32, String>,
    /// App de cada proceso vigilado.
    processes: HashMap<i32, String>,
    streams: HashMap<u32, Stream>,
    /// Flujos de nuestros canales hacia la salida.
    outputs: BTreeSet<u32>,
    /// Dispositivos de salida que no son nuestros.
    sinks: HashMap<u32, Sink>,
    fade_timer: Option<TimerSource<'static>>,
    expiry_timer: Option<TimerSource<'static>>,
    save_timer: Option<TimerSource<'static>>,
    /// Hay volúmenes sin guardar.
    unsaved: bool,
}

fn strips(config: &Config, volumes: &Volumes) -> [Strip; 3] {
    Channel::ALL.map(|channel| Strip {
        channel,
        engine: config.engine(channel),
        node: None,
        volume: volumes.get(&channel).copied().unwrap_or_default(),
        preview: None,
        applied: None,
        chain: 0,
        fade: None,
    })
}

impl State {
    fn new(config: Config) -> Self {
        Self {
            strips: strips(&config, &volume::load()),
            config,
            metadata: None,
            clients: HashMap::new(),
            client_apps: HashMap::new(),
            client_names: HashMap::new(),
            processes: HashMap::new(),
            streams: HashMap::new(),
            outputs: BTreeSet::new(),
            sinks: HashMap::new(),
            fade_timer: None,
            expiry_timer: None,
            save_timer: None,
            unsaved: false,
        }
    }

    /// Lleva a PipeWire lo que hayan decidido los motores y programa los plazos.
    fn sync(&mut self) {
        for strip in &mut self.strips {
            strip.sync(&self.config);
        }
        if let (true, Some(timer)) = (self.strips.iter().any(|s| s.fade.is_some()), &self.fade_timer) {
            let _ = timer.update_timer(Some(FADE_STEP), Some(FADE_STEP));
        }
        let expiry = self
            .strips
            .iter()
            .flat_map(|s| [s.engine.next_expiry(), s.preview.map(|(_, until)| until)])
            .flatten()
            .min();
        if let Some(timer) = &self.expiry_timer {
            // El margen evita despertar justo antes del plazo.
            let delay = expiry.map(|t| {
                t.saturating_duration_since(Instant::now()) + Duration::from_millis(10)
            });
            let _ = timer.update_timer(delay, None);
        }
    }

    fn fade_step(&mut self) {
        for strip in &mut self.strips {
            strip.fade_step(&self.config);
        }
        if let (true, Some(timer)) = (self.strips.iter().all(|s| s.fade.is_none()), &self.fade_timer) {
            let _ = timer.update_timer(None, None);
        }
    }

    fn expire(&mut self) {
        for strip in &mut self.strips {
            let now = Instant::now();
            strip.engine.expire(now);
            strip.preview = strip.preview.filter(|(_, until)| *until > now);
        }
        self.sync();
    }

    fn process_opened(&mut self, app: &str, pid: i32) {
        for strip in &mut self.strips {
            strip.engine.opened(app, pid);
        }
    }

    fn process_closed(&mut self, pid: i32) {
        self.processes.remove(&pid);
        for strip in &mut self.strips {
            strip.engine.closed(pid, Instant::now());
        }
    }

    /// Los auriculares, la salida configurada o, si faltan, la de mayor prioridad.
    /// Nunca un canal nuestro, para no encadenarlos.
    fn output(&self) -> Option<&Sink> {
        let find = |f: &dyn Fn(&str) -> bool| self.sinks.values().find(|s| f(&s.name));
        match &self.config.output {
            Some(name) => find(&|n| n == name),
            None => find(&|n| n.to_lowercase().contains(HEADSET)),
        }
        .or_else(|| self.sinks.values().max_by_key(|s| (s.priority, &s.name)))
    }

    fn route_outputs(&self) {
        let (Some((_, metadata)), Some(sink)) = (&self.metadata, self.output()) else { return };
        for id in &self.outputs {
            metadata.set_property(*id, "target.object", Some("Spa:Id"), Some(&sink.serial));
        }
    }

    /// Encamina una sola vez cada flujo: si luego se mueve a mano, se respeta.
    fn route_streams(&mut self) {
        let Some((_, metadata)) = &self.metadata else { return };
        for (id, stream) in self.streams.iter_mut().filter(|(_, s)| !s.routed) {
            let Some(app) = self.client_apps.get(&stream.client) else { continue };
            let Some(channel) = self.config.channel_of(app) else { continue };
            if let Some(node) = &self.strips[channel as usize].node {
                metadata.set_property(*id, "target.object", Some("Spa:Id"), Some(&node.serial));
                stream.routed = true;
            }
        }
    }

    fn node_added(&mut self, id: u32, props: &DictRef, bind: impl FnOnce(usize) -> Option<(Node, NodeListener)>) {
        let get = |key| props.get(key).unwrap_or_default();
        let (name, serial) = (get("node.name"), get("object.serial").to_owned());
        if let Some(strip) = self.strips.iter_mut().find(|s| s.channel.sink() == name) {
            strip.node = bind(strip.channel as usize)
                .map(|(proxy, _listener)| SinkNode { id, serial, proxy, _listener });
            (strip.applied, strip.chain, strip.fade) = (None, 0, None);
            strip.set_volume(strip.volume);
            self.sync();
            self.route_streams();
        } else if Channel::ALL.iter().any(|c| c.output() == name) {
            self.outputs.insert(id);
            self.route_outputs();
        } else if get("media.class") == "Audio/Sink" {
            let priority = get("priority.session").parse().unwrap_or(0);
            let description = props.get("node.description").unwrap_or(name).to_owned();
            self.sinks.insert(id, Sink { name: name.to_owned(), description, serial, priority });
            self.route_outputs();
        } else if get("media.class") == "Stream/Output/Audio" {
            if let Ok(client) = get("client.id").parse() {
                self.streams.insert(id, Stream { client, routed: false });
                self.route_streams();
            }
        }
    }

    fn removed(&mut self, id: u32) {
        self.clients.remove(&id);
        self.client_apps.remove(&id);
        self.client_names.remove(&id);
        self.streams.remove(&id);
        self.outputs.remove(&id);
        if self.sinks.remove(&id).is_some() {
            self.route_outputs();
        }
        if self.metadata.as_ref().is_some_and(|(m, _)| *m == id) {
            self.metadata = None;
        }
        for strip in &mut self.strips {
            if strip.node.as_ref().is_some_and(|n| n.id == id) {
                strip.node = None;
            }
        }
    }

    /// PipeWire avisa del volumen de un canal, lo haya cambiado quien lo haya cambiado.
    fn volume_changed(&mut self, strip: usize, pod: &[u8]) {
        let strip = &mut self.strips[strip];
        let before = strip.volume;
        strip.volume.update(pod);
        if strip.volume != before {
            self.save_later();
        }
    }

    fn save_later(&mut self) {
        self.unsaved = true;
        if let Some(timer) = &self.save_timer {
            let _ = timer.update_timer(Some(SAVE_DELAY), None);
        }
    }

    fn save_volumes(&mut self) {
        if std::mem::take(&mut self.unsaved) {
            let volumes = self.strips.iter().map(|s| (s.channel, s.volume)).collect();
            if let Err(e) = volume::save(&volumes) {
                eprintln!("no se pudo guardar el volumen: {e}");
            }
        }
    }

    fn use_config(&mut self, config: Config) {
        for strip in &mut self.strips {
            let mut engine = config.engine(strip.channel);
            for (pid, app) in &self.processes {
                engine.opened(app, *pid);
            }
            engine.inherit(&strip.engine, |preset| config.curve(preset).is_some());
            strip.engine = engine;
        }
        // Solo se mueven las apps cuyo canal ha cambiado: el resto pudo moverse a mano.
        for stream in self.streams.values_mut() {
            if let Some(app) = self.client_apps.get(&stream.client) {
                if config.channel_of(app) != self.config.channel_of(app) {
                    stream.routed = false;
                }
            }
        }
        self.config = config;
        self.sync();
        self.route_streams();
        self.route_outputs();
    }

    fn status(&self) -> Status {
        let mut apps = self.config.apps();
        for stream in self.streams.values() {
            let Some(key) = self.client_apps.get(&stream.client) else { continue };
            let i = apps.iter().position(|a| a.app == *key).unwrap_or_else(|| {
                apps.push(App { app: key.clone(), name: None, playing: true, channel: None, preset: None });
                apps.len() - 1
            });
            apps[i].playing = true;
            apps[i].name = self.client_names.get(&stream.client).cloned();
        }
        let configured = self.config.apps().len();
        apps[configured..].sort_by(|a, b| a.app.cmp(&b.app));

        let mut outputs: Vec<_> = self
            .sinks
            .values()
            .map(|s| Output { name: s.name.clone(), description: s.description.clone() })
            .collect();
        outputs.sort_by(|a, b| a.name.cmp(&b.name));

        Status {
            channels: self
                .strips
                .iter()
                .map(|s| ChannelStatus {
                    channel: s.channel,
                    available: s.node.is_some(),
                    preset: s.engine.preset().to_owned(),
                    app: s.engine.app().map(str::to_owned),
                    manual: s.engine.is_manual(),
                    volume: s.volume.percent,
                    mute: s.volume.mute,
                })
                .collect(),
            output: self.output().map(|s| s.name.clone()),
            configured_output: self.config.output.clone(),
            outputs,
            presets: self.config.presets(),
            apps,
        }
    }

    fn known_preset(&self, name: &str) -> Result<(), String> {
        self.config.curve(name).map(|_| ()).ok_or_else(|| format!("el preset «{name}» no existe"))
    }

    fn handle(&mut self, request: Request) -> Reply {
        match request {
            Request::Status => {
                for (_, until) in self.strips.iter_mut().filter_map(|s| s.preview.as_mut()) {
                    *until = Instant::now() + PREVIEW_TIMEOUT;
                }
            }
            Request::Reload => self.use_config(Config::load()?),
            Request::Preset { channel, preset } => {
                self.known_preset(&preset)?;
                self.strips[channel as usize].engine.set_manual(&preset);
            }
            Request::Auto { channel } => self.strips[channel as usize].engine.set_auto(),
            Request::Volume { channel, volume } => {
                let strip = &mut self.strips[channel as usize];
                strip.set_volume(Volume { percent: volume.min(100), ..strip.volume });
                self.save_later();
            }
            Request::Mute { channel, mute } => {
                let strip = &mut self.strips[channel as usize];
                strip.set_volume(Volume { mute, ..strip.volume });
                self.save_later();
            }
            Request::Preview { channel, curve } => {
                if let Some(curve) = &curve {
                    curve.check()?;
                }
                self.strips[channel as usize].preview =
                    curve.map(|c| (c, Instant::now() + PREVIEW_TIMEOUT));
            }
            Request::SetOutput { output } => {
                self.use_config(Config::edit(|d| edit::set_output(d, output.as_deref()))?);
            }
            Request::SetDefault { channel, preset } => {
                let config = Config::edit(|d| edit::set_default(d, channel, &preset))?;
                self.strips[channel as usize].engine.set_auto();
                self.use_config(config);
            }
            Request::SetApp { app, channel, preset } => {
                self.use_config(Config::edit(|d| edit::set_app(d, &app, channel, preset.as_deref()))?);
            }
            Request::RemoveApp { app } => {
                self.use_config(Config::edit(|d| edit::remove_app(d, &app))?);
            }
            Request::SavePreset { name, curve } => {
                let name = name.trim();
                if name.is_empty() {
                    return Err("falta el nombre del preset".into());
                }
                self.use_config(Config::edit(|d| edit::save_preset(d, name, &curve))?);
            }
            Request::RemovePreset { name } => {
                // Uno de serie recupera su curva original, así que puede seguir en uso.
                if self.config.uses_preset(&name) && !Config::is_builtin(&name) {
                    return Err(format!("«{name}» lo usa un canal o una app"));
                }
                self.use_config(Config::edit(|d| edit::remove_preset(d, &name))?);
            }
        }
        self.sync();
        Ok(self.status())
    }
}

/// Procesa el audio en un PipeWire aparte, que muere con el servicio.
fn spawn_filters() -> Result<Child, Error> {
    let path = nova_proto::runtime_dir()?.join("nova-audio.conf");
    std::fs::write(&path, eq::config())?;
    let mut command = Command::new("pipewire");
    command.arg("-c").arg(&path);
    // SAFETY: entre fork y exec solo se llama a prctl, que es segura ahí.
    unsafe {
        command.pre_exec(|| match libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM) {
            0 => Ok(()),
            _ => Err(std::io::Error::last_os_error()),
        });
    }
    command.spawn().map_err(|e| format!("no se pudo iniciar pipewire: {e}").into())
}

pub fn run() -> Result<(), Error> {
    let config = Config::load()?;
    let listener = ipc::listen()?;
    let mut filters = spawn_filters()?;
    let result = serve(config, listener, filters.id() as i32);
    let _ = filters.kill();
    let _ = filters.wait();
    result
}

fn serve(config: Config, listener: std::os::unix::net::UnixListener, filters: i32) -> Result<(), Error> {
    pw::init();
    // Vive lo que el proceso: así los temporizadores pueden guardarse en el estado.
    let main_loop: &'static _ = Box::leak(Box::new(pw::main_loop::MainLoopRc::new(None)?));
    let context = pw::context::ContextRc::new(main_loop, None)?;
    let core = context.connect_rc(None)?;
    let registry = core.get_registry_rc()?;

    // Motivo de la salida; systemd reinicia el servicio si es un fallo.
    let failure: Rc<RefCell<Option<String>>> = Rc::default();
    let fail = {
        let failure = failure.clone();
        move |reason: String| {
            failure.borrow_mut().get_or_insert(reason);
            main_loop.quit();
        }
    };

    let state = Rc::new(RefCell::new(State::new(config)));
    let timer = |action: fn(&mut State)| {
        let state = Rc::downgrade(&state);
        main_loop.loop_().add_timer(move |_| {
            if let Some(state) = state.upgrade() {
                action(&mut state.borrow_mut());
            }
        })
    };
    let (fade, expiry) = (timer(State::fade_step), timer(State::expire));
    state.borrow_mut().save_timer = Some(timer(State::save_volumes));
    state.borrow_mut().fade_timer = Some(fade);
    state.borrow_mut().expiry_timer = Some(expiry);

    let _signals = [Signal::INT, Signal::TERM]
        .map(|s| main_loop.loop_().add_signal_local(s, move || main_loop.quit()));

    let processes = Rc::new(ProcessWatcher::new()?);
    processes.add(filters)?;
    let _exits = main_loop.loop_().add_io(processes.epoll.try_clone()?, IoFlags::IN, {
        let (state, processes, fail) = (state.clone(), processes.clone(), fail.clone());
        move |_| {
            let mut s = state.borrow_mut();
            for pid in processes.take_finished() {
                if pid == filters {
                    fail("el proceso de los canales ha terminado".into());
                }
                s.process_closed(pid);
            }
            s.sync();
        }
    });

    let _commands = main_loop.loop_().add_io(listener, IoFlags::IN, {
        let state = state.clone();
        move |listener| {
            if let Err(e) = ipc::serve(listener, |request| state.borrow_mut().handle(request)) {
                eprintln!("orden: {e}");
            }
        }
    });

    let client_info = {
        let (state, processes) = (Rc::downgrade(&state), processes.clone());
        move |id: u32, props: &DictRef| {
            // En clientes PulseAudio, sec.pid es el de pipewire-pulse.
            let pid = props.get("application.process.id").or_else(|| props.get("pipewire.sec.pid"));
            let Some(pid) = pid.and_then(|p| p.parse::<i32>().ok()) else { return false };
            let (Some(state), Some(app)) = (state.upgrade(), identify::app_key(pid)) else {
                return true;
            };
            let mut s = state.borrow_mut();
            s.client_apps.insert(id, app.clone());
            if let Some(name) = props.get("application.name") {
                s.client_names.insert(id, name.to_owned());
            }
            // Si no se puede vigilar es que ya ha terminado.
            if processes.add(pid).is_ok() {
                s.process_opened(&app, pid);
                s.processes.insert(pid, app);
                s.sync();
            }
            s.route_streams();
            true
        }
    };

    let _globals = registry
        .add_listener_local()
        .global({
            let (state, registry) = (state.clone(), registry.downgrade());
            move |global| {
                let (Some(registry), Some(props)) = (registry.upgrade(), global.props) else { return };
                match global.type_ {
                    ObjectType::Node => {
                        let weak = Rc::downgrade(&state);
                        let bind = |strip| {
                            let node: Node = registry.bind(global).ok()?;
                            let listener = node
                                .add_listener_local()
                                .param(move |_, _, _, _, pod| {
                                    if let (Some(state), Some(pod)) = (weak.upgrade(), pod) {
                                        state.borrow_mut().volume_changed(strip, pod.as_bytes());
                                    }
                                })
                                .register();
                            node.subscribe_params(&[ParamType::Props]);
                            Some((node, listener))
                        };
                        state.borrow_mut().node_added(global.id, props, bind);
                    }
                    ObjectType::Metadata if props.get("metadata.name") == Some("default") => {
                        let mut s = state.borrow_mut();
                        s.metadata = registry.bind(global).ok().map(|m| (global.id, m));
                        s.route_outputs();
                        s.route_streams();
                    }
                    ObjectType::Client => {
                        let Ok(client) = registry.bind::<Client, _>(global) else { return };
                        let (id, seen, client_info) = (global.id, Cell::new(false), client_info.clone());
                        let listener = client
                            .add_listener_local()
                            .info(move |info| {
                                if let (false, Some(props)) = (seen.get(), info.props()) {
                                    seen.set(client_info(id, props));
                                }
                            })
                            .register();
                        state.borrow_mut().clients.insert(id, (client, listener));
                    }
                    _ => {}
                }
            }
        })
        .global_remove({
            let state = state.clone();
            move |id| state.borrow_mut().removed(id)
        })
        .register();

    let _core = core
        .add_listener_local()
        .error(move |id, _, res, message| {
            // Un objeto puede desaparecer mientras se usa: solo importa perder la conexión.
            if id == pw::core::PW_ID_CORE && res == -libc::EPIPE {
                fail(format!("se perdió PipeWire: {message}"));
            }
        })
        .register();

    main_loop.run();

    // Suelta los proxies antes de cerrar la conexión.
    let mut s = state.borrow_mut();
    s.save_volumes();
    s.clients.clear();
    s.metadata = None;
    for strip in &mut s.strips {
        strip.node = None;
    }
    drop(s);
    let reason = failure.borrow_mut().take();
    reason.map_or(Ok(()), |r| Err(r.into()))
}
