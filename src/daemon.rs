//! El servicio: crea los canales, encamina las apps y aplica presets.
//! Sin sondeo: solo despierta con eventos de PipeWire, procesos u órdenes.

use crate::config::Config;
use crate::engine::Engine;
use crate::graph::{self, Controls};
use crate::headset::{Link, Overrides};
use crate::process::ProcessWatcher;
use crate::volume::{self, Volume, Volumes};
use crate::{edit, identify, ipc};
use nova_proto::{App, Channel, ChannelStatus, Curve, Output, Reply, Request, Status};
use std::io::Write;
use std::os::unix::net::UnixStream;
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
use std::collections::HashMap;
use std::os::unix::process::CommandExt;
use std::process::{Child, Command};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Una vista previa dura esto desde la última vez que alguien pidió el estado.
const PREVIEW_TIMEOUT: Duration = Duration::from_secs(5);
/// Se guarda el volumen cuando deja de cambiar, no a cada paso.
const SAVE_DELAY: Duration = Duration::from_secs(2);
/// Junta los cambios seguidos antes de avisar a quien sigue el estado.
const NOTIFY_DELAY: Duration = Duration::from_millis(50);
/// Canales de un Game envolvente (7.1).
const SURROUND_CHANNELS: usize = 8;

/// Parte del `node.name` que da ALSA a los auriculares, en minúsculas.
const HEADSET: &str = "arctis_nova_5";

type Error = Box<dyn std::error::Error>;

/// Dispositivo virtual de un canal.
struct VirtualNode {
    id: u32,
    serial: String,
    proxy: Node,
    _listener: NodeListener,
}

struct Strip {
    channel: Channel,
    engine: Engine<String>,
    node: Option<VirtualNode>,
    volume: Volume,
    /// Curva que alguien está probando y hasta cuándo.
    preview: Option<(Curve, Instant)>,
    /// Última curva pedida.
    applied: Option<Curve>,
    /// Últimos controles enviados aparte del EQ.
    effects: Controls,
    /// Canales de audio del dispositivo.
    width: usize,
}

impl Strip {
    fn set_props(&self, bytes: &[u8]) {
        if let (Some(node), Some(pod)) = (&self.node, Pod::from_bytes(bytes)) {
            node.proxy.set_param(ParamType::Props, 0, pod);
        }
    }

    fn send(&self, controls: Controls) {
        self.set_props(&graph::props(controls));
    }

    fn set_effects(&mut self, controls: Controls) {
        if self.node.is_some() && self.effects != controls {
            self.send(controls.clone());
            self.effects = controls;
        }
    }

    fn set_volume(&mut self, volume: Volume) {
        self.volume = volume;
        self.set_props(&volume.props(self.width));
    }

    fn sync(&mut self, config: &Config) {
        if self.node.is_none() {
            return;
        }
        let preset = self.engine.value();
        let preview = self.preview.map(|(curve, _)| curve);
        let Some(curve) = preview.or_else(|| config.curve(preset).copied()) else { return };
        if self.applied == Some(curve) {
            return;
        }
        if preview.is_none() {
            println!("{}: {preset}", self.channel.name());
        }
        self.applied = Some(curve);
        self.send(graph::curve(&curve));
    }
}

struct Stream {
    client: u32,
    routed: bool,
}

/// Salida o micrófono que no es nuestro.
struct Device {
    input: bool,
    name: String,
    description: String,
    serial: String,
    priority: i32,
}

struct State {
    config: Config,
    strips: [Strip; 4],
    sidetone: Engine<Option<u8>>,
    mic_volume: Engine<Option<u8>>,
    headset: Link,
    filters: Child,
    watcher: Rc<ProcessWatcher>,
    /// Conexiones que siguen el estado.
    followers: Vec<UnixStream>,
    metadata: Option<(u32, Metadata)>,
    clients: HashMap<u32, (Client, ClientListener)>,
    /// App de cada cliente ya identificado.
    client_apps: HashMap<u32, String>,
    client_names: HashMap<u32, String>,
    /// App de cada proceso vigilado.
    processes: HashMap<i32, String>,
    streams: HashMap<u32, Stream>,
    /// Flujos que unen nuestros canales con la salida o con el micrófono.
    links: HashMap<u32, Channel>,
    devices: HashMap<u32, Device>,
    notify_timer: Option<TimerSource<'static>>,
    expiry_timer: Option<TimerSource<'static>>,
    save_timer: Option<TimerSource<'static>>,
    /// Hay volúmenes sin guardar.
    unsaved: bool,
}

fn strips(config: &Config, volumes: &Volumes) -> [Strip; 4] {
    Channel::ALL.map(|channel| Strip {
        channel,
        engine: config.engine(channel),
        node: None,
        volume: volumes.get(&channel).copied().unwrap_or_default(),
        preview: None,
        applied: None,
        effects: Controls::new(),
        width: width(channel, config.spatial),
    })
}

fn width(channel: Channel, spatial: bool) -> usize {
    match channel {
        Channel::Mic => 1,
        Channel::Game if spatial => SURROUND_CHANNELS,
        _ => 2,
    }
}

impl State {
    fn new(config: Config, filters: Child, watcher: Rc<ProcessWatcher>) -> std::io::Result<Self> {
        Ok(Self {
            strips: strips(&config, &volume::load()),
            sidetone: config.headset_engine(|a| a.sidetone),
            mic_volume: config.headset_engine(|a| a.mic_volume),
            headset: Link::new()?,
            filters,
            watcher,
            followers: Vec::new(),
            config,
            metadata: None,
            clients: HashMap::new(),
            client_apps: HashMap::new(),
            client_names: HashMap::new(),
            processes: HashMap::new(),
            streams: HashMap::new(),
            links: HashMap::new(),
            devices: HashMap::new(),
            notify_timer: None,
            expiry_timer: None,
            save_timer: None,
            unsaved: false,
        })
    }

    /// Lleva a PipeWire lo que hayan decidido los motores y programa los plazos.
    fn sync(&mut self) {
        let chatmix = self.headset.info.chatmix.unwrap_or((100, 100));
        for strip in &mut self.strips {
            strip.sync(&self.config);
            let percent = match strip.channel {
                Channel::Game => chatmix.0,
                Channel::Chat => chatmix.1,
                _ => 100,
            };
            strip.set_effects(if strip.channel == Channel::Mic {
                graph::microphone(self.config.microphone.denoise, self.config.microphone.gate)
            } else {
                graph::level(
                    self.config.leveler.contains(&strip.channel),
                    Volume::linear(percent),
                    Volume::linear(strip.volume.percent),
                )
            });
        }
        self.apply_headset(false);
        self.notify();
        let expiry = self
            .strips
            .iter()
            .flat_map(|s| [s.engine.next_expiry(), s.preview.map(|(_, until)| until)])
            .chain([self.sidetone.next_expiry(), self.mic_volume.next_expiry()])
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

    fn apply_headset(&mut self, save: bool) {
        let apps = Overrides { sidetone: *self.sidetone.value(), mic_volume: *self.mic_volume.value() };
        self.headset.apply(&self.config.headset, apps, save);
    }

    fn headset_ready(&mut self) {
        if self.headset.ready() {
            self.sync();
        }
    }

    /// Avisa pronto a quien sigue el estado. Sin nadie, no despierta.
    fn notify(&self) {
        if let (false, Some(timer)) = (self.followers.is_empty(), &self.notify_timer) {
            let _ = timer.update_timer(Some(NOTIFY_DELAY), None);
        }
    }

    fn send_status(&mut self) {
        let Ok(mut line) = serde_json::to_string(&Reply::Ok(self.status())) else { return };
        line.push('\n');
        // Quien se ha ido o no lee deja de recibir.
        self.followers.retain_mut(|s| s.write_all(line.as_bytes()).is_ok());
    }

    /// Cambia el proceso de audio. Hay un corte breve mientras vuelven los canales.
    fn restart_filters(&mut self) -> Result<(), String> {
        let new = spawn_filters(&self.config).map_err(|e| e.to_string())?;
        let mut old = std::mem::replace(&mut self.filters, new);
        let _ = old.kill();
        let _ = old.wait();
        for strip in &mut self.strips {
            strip.width = width(strip.channel, self.config.spatial);
        }
        self.watcher.add(self.filters.id() as i32).map_err(|e| e.to_string())
    }

    fn expire(&mut self) {
        let now = Instant::now();
        self.sidetone.expire(now);
        self.mic_volume.expire(now);
        for strip in &mut self.strips {
            strip.engine.expire(now);
            strip.preview = strip.preview.filter(|(_, until)| *until > now);
        }
        self.sync();
    }

    fn process_opened(&mut self, app: &str, pid: i32) {
        for strip in &mut self.strips {
            strip.engine.opened(app, pid);
        }
        self.sidetone.opened(app, pid);
        self.mic_volume.opened(app, pid);
    }

    fn process_closed(&mut self, pid: i32) {
        self.processes.remove(&pid);
        for strip in &mut self.strips {
            strip.engine.closed(pid, Instant::now());
        }
        self.sidetone.closed(pid, Instant::now());
        self.mic_volume.closed(pid, Instant::now());
    }

    /// La salida o el micrófono configurados, los auriculares o, si faltan, el de mayor
    /// prioridad. Nunca un canal nuestro, para no encadenarlos.
    fn device(&self, input: bool) -> Option<&Device> {
        let devices = || self.devices.values().filter(|d| d.input == input);
        let find = |f: &dyn Fn(&str) -> bool| devices().find(|d| f(&d.name));
        match if input { &self.config.input } else { &self.config.output } {
            Some(name) => find(&|n| n == name),
            None => find(&|n| n.to_lowercase().contains(HEADSET)),
        }
        .or_else(|| devices().max_by_key(|s| (s.priority, &s.name)))
    }

    fn route_links(&self) {
        let Some((_, metadata)) = &self.metadata else { return };
        for (id, channel) in &self.links {
            if let Some(device) = self.device(*channel == Channel::Mic) {
                metadata.set_property(*id, "target.object", Some("Spa:Id"), Some(&device.serial));
            }
        }
        self.notify();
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
        self.notify();
    }

    fn node_added(&mut self, id: u32, props: &DictRef, bind: impl FnOnce(usize) -> Option<(Node, NodeListener)>) {
        let get = |key| props.get(key).unwrap_or_default();
        let (name, serial) = (get("node.name"), get("object.serial").to_owned());
        if let Some(strip) = self.strips.iter_mut().find(|s| s.channel.node() == name) {
            strip.node = bind(strip.channel as usize)
                .map(|(proxy, _listener)| VirtualNode { id, serial, proxy, _listener });
            strip.applied = None;
            strip.effects.clear();
            strip.set_volume(strip.volume);
            self.sync();
            self.route_streams();
        } else if let Some(channel) = Channel::ALL.into_iter().find(|c| c.link() == name) {
            self.links.insert(id, channel);
            self.route_links();
        } else if matches!(get("media.class"), "Audio/Sink" | "Audio/Source" | "Audio/Source/Virtual") {
            let input = get("media.class") != "Audio/Sink";
            let priority = get("priority.session").parse().unwrap_or(0);
            let description = props.get("node.description").unwrap_or(name).to_owned();
            self.devices.insert(id, Device { input, name: name.to_owned(), description, serial, priority });
            self.route_links();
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
        self.links.remove(&id);
        if self.devices.remove(&id).is_some() {
            self.route_links();
        }
        // Cliente cuyo proceso no se pudo localizar: hace sus veces.
        if self.processes.contains_key(&stand_in(id)) {
            self.process_closed(stand_in(id));
            self.sync();
        }
        if self.metadata.as_ref().is_some_and(|(m, _)| *m == id) {
            self.metadata = None;
        }
        for strip in &mut self.strips {
            if strip.node.as_ref().is_some_and(|n| n.id == id) {
                strip.node = None;
                // Cuando vuelva habrá que llevar allí sus apps otra vez.
                for stream in self.streams.values_mut() {
                    let app = self.client_apps.get(&stream.client);
                    if app.and_then(|a| self.config.channel_of(a)) == Some(strip.channel) {
                        stream.routed = false;
                    }
                }
            }
        }
        self.notify();
    }

    /// PipeWire avisa del volumen de un canal, lo haya cambiado quien lo haya cambiado.
    fn volume_changed(&mut self, strip: usize, pod: &[u8]) {
        let strip = &mut self.strips[strip];
        let before = strip.volume;
        strip.volume.update(pod);
        if strip.volume != before {
            self.save_later();
            self.sync();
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

    fn use_config(&mut self, config: Config) -> Result<(), String> {
        let restart = config.spatial != self.config.spatial;
        let mut headset = [config.headset_engine(|a| a.sidetone), config.headset_engine(|a| a.mic_volume)];
        for (pid, app) in &self.processes {
            headset.iter_mut().for_each(|e| e.opened(app, *pid));
        }
        [self.sidetone, self.mic_volume] = headset;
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
        if restart {
            self.restart_filters()?;
        }
        self.sync();
        self.route_streams();
        self.route_links();
        Ok(())
    }

    fn edit(
        &mut self,
        change: impl FnOnce(&mut toml_edit::DocumentMut) -> Result<(), String>,
    ) -> Result<(), String> {
        self.use_config(Config::edit(change)?)
    }

    fn devices(&self, input: bool) -> Vec<Output> {
        let mut list: Vec<_> = self
            .devices
            .values()
            .filter(|d| d.input == input)
            .map(|d| Output { name: d.name.clone(), description: d.description.clone() })
            .collect();
        list.sort_by(|a, b| a.name.cmp(&b.name));
        list
    }

    fn status(&self) -> Status {
        let mut apps = self.config.apps();
        for stream in self.streams.values() {
            let Some(key) = self.client_apps.get(&stream.client) else { continue };
            let i = apps.iter().position(|a| a.app == *key).unwrap_or_else(|| {
                apps.push(App { app: key.clone(), name: None, playing: true, rule: None });
                apps.len() - 1
            });
            apps[i].playing = true;
            apps[i].name = self.client_names.get(&stream.client).cloned();
        }
        let configured = self.config.apps().len();
        apps[configured..].sort_by(|a, b| a.app.cmp(&b.app));

        Status {
            channels: self
                .strips
                .iter()
                .map(|s| ChannelStatus {
                    channel: s.channel,
                    available: s.node.is_some(),
                    preset: s.engine.value().clone(),
                    app: s.engine.app().map(str::to_owned),
                    manual: s.engine.is_manual(),
                    volume: s.volume.percent,
                    mute: s.volume.mute,
                    leveler: self.config.leveler.contains(&s.channel),
                })
                .collect(),
            output: self.device(false).map(|d| d.name.clone()),
            configured_output: self.config.output.clone(),
            outputs: self.devices(false),
            input: self.device(true).map(|d| d.name.clone()),
            configured_input: self.config.input.clone(),
            inputs: self.devices(true),
            spatial: self.config.spatial,
            denoise: self.config.microphone.denoise,
            gate: self.config.microphone.gate,
            headset: self.headset.info.clone(),
            presets: self.config.presets(),
            apps,
        }
    }

    fn known_preset(&self, name: &str) -> Result<(), String> {
        self.config.curve(name).map(|_| ()).ok_or_else(|| format!("el preset «{name}» no existe"))
    }

    fn handle(&mut self, request: Request) -> Reply {
        match request {
            Request::Status | Request::Watch => {
                for (_, until) in self.strips.iter_mut().filter_map(|s| s.preview.as_mut()) {
                    *until = Instant::now() + PREVIEW_TIMEOUT;
                }
            }
            Request::Reload => self.use_config(Config::load()?)?,
            Request::Preset { channel, preset } => {
                self.known_preset(&preset)?;
                self.strips[channel as usize].engine.set_manual(preset);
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
                self.edit(|d| edit::set_output(d, output.as_deref()))?;
            }
            Request::SetDefault { channel, preset } => {
                let config = Config::edit(|d| edit::set_default(d, channel, &preset))?;
                self.strips[channel as usize].engine.set_auto();
                self.use_config(config)?;
            }
            Request::SetApp(rule) => self.edit(|d| edit::set_app(d, &rule))?,
            Request::MoveApp { app, up } => self.edit(|d| edit::move_app(d, &app, up))?,
            Request::RemoveApp { app } => self.edit(|d| edit::remove_app(d, &app))?,
            Request::SetInput { input } => self.edit(|d| edit::set_input(d, input.as_deref()))?,
            Request::SetLeveler { channel, on } => {
                let mut channels = self.config.leveler.clone();
                channels.retain(|c| *c != channel);
                channels.extend(on.then_some(channel));
                channels.sort();
                self.edit(|d| edit::set_levelers(d, &channels))?;
            }
            Request::SetSpatial { on } => self.edit(|d| edit::set_spatial(d, on))?,
            Request::SetDenoise { on } => {
                let gate = self.config.microphone.gate;
                self.edit(|d| edit::set_microphone(d, on, gate))?;
            }
            Request::SetGate { threshold } => {
                let denoise = self.config.microphone.denoise;
                self.edit(|d| edit::set_microphone(d, denoise, threshold))?;
            }
            Request::SetHeadset(setting) => {
                self.edit(|d| edit::set_headset(d, setting))?;
                self.apply_headset(true);
            }
            Request::WriteHeadsetCurve { curve } => {
                curve.check()?;
                self.headset.write_curve(&curve)?;
            }
            Request::SavePreset { name, curve } => {
                let name = name.trim();
                if name.is_empty() {
                    return Err("falta el nombre del preset".into());
                }
                self.edit(|d| edit::save_preset(d, name, &curve))?;
            }
            Request::RemovePreset { name } => {
                // Uno de serie recupera su curva original, así que puede seguir en uso.
                if self.config.uses_preset(&name) && !Config::is_builtin(&name) {
                    return Err(format!("«{name}» lo usa un canal o una app"));
                }
                self.edit(|d| edit::remove_preset(d, &name))?;
            }
        }
        self.sync();
        Ok(self.status())
    }
}

/// Número que representa a un cliente sin proceso conocido; los de verdad son positivos.
fn stand_in(client: u32) -> i32 {
    -(client as i32) - 1
}

/// Bloquea o libera las señales de parada en este hilo y los que cree después.
/// Sin bloquearlas, una puede llegar a un hilo de PipeWire y matar el servicio de golpe.
fn block_stop_signals(how: libc::c_int) -> std::io::Result<()> {
    // SAFETY: `set` se inicia con sigemptyset antes de leerse; todas son seguras entre fork y exec.
    let error = unsafe {
        let mut set = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        libc::sigaddset(&mut set, libc::SIGTERM);
        libc::sigaddset(&mut set, libc::SIGINT);
        libc::pthread_sigmask(how, &set, std::ptr::null_mut())
    };
    if error == 0 { Ok(()) } else { Err(std::io::Error::from_raw_os_error(error)) }
}

/// Procesa el audio en un PipeWire aparte, que muere con el servicio.
fn spawn_filters(config: &Config) -> Result<Child, Error> {
    let path = nova_proto::runtime_dir()?.join("nova-audio.conf");
    std::fs::write(&path, graph::config(config.spatial))?;
    let mut command = Command::new("pipewire");
    command.arg("-c").arg(&path).env("LADSPA_PATH", graph::plugin_dir()?);
    // SAFETY: entre fork y exec solo se llama a funciones que son seguras ahí.
    unsafe {
        command.pre_exec(|| match libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM) {
            0 => block_stop_signals(libc::SIG_UNBLOCK),
            _ => Err(std::io::Error::last_os_error()),
        });
    }
    command.spawn().map_err(|e| format!("no se pudo iniciar pipewire: {e}").into())
}

pub fn run() -> Result<(), Error> {
    let config = Config::load()?;
    let listener = ipc::listen()?;
    block_stop_signals(libc::SIG_BLOCK)?;
    let processes = Rc::new(ProcessWatcher::new()?);
    let filters = spawn_filters(&config)?;
    processes.add(filters.id() as i32)?;
    let state = Rc::new(RefCell::new(State::new(config, filters, processes.clone())?));
    let result = serve(&state, &processes, listener);
    let filters = &mut state.borrow_mut().filters;
    let _ = filters.kill();
    let _ = filters.wait();
    result
}

fn serve(
    state: &Rc<RefCell<State>>,
    processes: &Rc<ProcessWatcher>,
    listener: std::os::unix::net::UnixListener,
) -> Result<(), Error> {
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

    let timer = |action: fn(&mut State)| {
        let state = Rc::downgrade(state);
        main_loop.loop_().add_timer(move |_| {
            if let Some(state) = state.upgrade() {
                action(&mut state.borrow_mut());
            }
        })
    };
    {
        let mut s = state.borrow_mut();
        s.expiry_timer = Some(timer(State::expire));
        s.save_timer = Some(timer(State::save_volumes));
        s.notify_timer = Some(timer(State::send_status));
    }

    let _signals = [Signal::INT, Signal::TERM]
        .map(|s| main_loop.loop_().add_signal_local(s, move || main_loop.quit()));

    let headset = state.borrow().headset.epoll.try_clone()?;
    let _headset = main_loop.loop_().add_io(headset, IoFlags::IN, {
        let state = state.clone();
        move |_| state.borrow_mut().headset_ready()
    });

    let _exits = main_loop.loop_().add_io(processes.epoll.try_clone()?, IoFlags::IN, {
        let (state, processes, fail) = (state.clone(), processes.clone(), fail.clone());
        move |_| {
            let mut s = state.borrow_mut();
            for pid in processes.take_finished() {
                if pid == s.filters.id() as i32 {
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
            match ipc::serve(listener, |request| state.borrow_mut().handle(request)) {
                Ok(Some(follower)) => {
                    let mut s = state.borrow_mut();
                    s.followers.push(follower);
                    s.send_status();
                }
                Ok(None) => {}
                Err(e) => eprintln!("orden: {e}"),
            }
        }
    });

    let client_info = {
        let (state, processes) = (Rc::downgrade(state), processes.clone());
        move |id: u32, props: &DictRef| {
            let pid = identify::process(|key| props.get(key));
            let sandbox = identify::flatpak(|key| props.get(key));
            // Las propiedades pueden llegar en varias tandas.
            if pid.is_none() && sandbox.is_none() {
                return false;
            }
            let app = pid.and_then(identify::app_key).or_else(|| Some(format!("flatpak:{}", sandbox?)));
            let (Some(state), Some(app)) = (state.upgrade(), app) else { return true };
            let mut s = state.borrow_mut();
            s.client_apps.insert(id, app.clone());
            if let Some(name) = props.get("application.name") {
                s.client_names.insert(id, name.to_owned());
            }
            // Si no se puede vigilar es que ya ha terminado.
            let pid = pid.unwrap_or_else(|| stand_in(id));
            if pid < 0 || processes.add(pid).is_ok() {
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
                        s.route_links();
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
