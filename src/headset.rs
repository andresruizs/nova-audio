//! Los auriculares dentro del servicio: conexión en caliente, estado y ajustes.
//! Sin sondeo: escucha los avisos del dongle y los cambios de `/dev`.

use crate::config::HeadsetConfig;
use crate::hid;
use crate::process::{new_epoll, watch};
use crate::protocol::{self, Event};
use nova_proto::{Curve, Headset, HeadsetSetting};
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;

struct Device {
    command: File,
    events: Option<File>,
    product: u16,
}

/// Lo que piden las apps abiertas, por encima de lo configurado.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Overrides {
    pub sidetone: Option<u8>,
    pub mic_volume: Option<u8>,
}

pub struct Link {
    /// Avisa de cualquier novedad; hay que llamar a [`Link::ready`].
    pub epoll: OwnedFd,
    changes: File,
    device: Option<Device>,
    pub info: Headset,
    /// Valores propios de los auriculares, a los que se vuelve al cerrar una app.
    own: Overrides,
    /// Lo último enviado por una app.
    sent: Overrides,
}

impl Link {
    pub fn new() -> io::Result<Self> {
        // SAFETY: llamada sin punteros.
        let fd = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: el descriptor acaba de crearse y nadie más lo posee.
        let changes = unsafe { File::from_raw_fd(fd) };
        let dev = std::ffi::CString::new(hid::root("dev").as_os_str().as_bytes())?;
        // El permiso llega después que el dispositivo, cuando udev aplica su regla: por eso ATTRIB.
        // SAFETY: `dev` es una cadena válida durante la llamada.
        if unsafe { libc::inotify_add_watch(fd, dev.as_ptr(), libc::IN_CREATE | libc::IN_ATTRIB) } < 0 {
            return Err(io::Error::last_os_error());
        }
        let epoll = new_epoll()?;
        watch(&epoll, &changes, 0)?;
        let mut link = Self {
            epoll,
            changes,
            device: None,
            info: Headset::default(),
            own: Overrides::default(),
            sent: Overrides::default(),
        };
        link.connect();
        Ok(link)
    }

    fn connect(&mut self) {
        self.disconnect(None);
        let (product, command, events) = match hid::find() {
            Ok(found) => found,
            // Sin dongle no hay nada que contar.
            Err(_) => return,
        };
        let open = || -> io::Result<Device> {
            let command = hid::open(&command, true)?;
            let events = events.as_deref().map(|p| hid::open(p, true)).transpose()?;
            for file in std::iter::once(&command).chain(&events) {
                watch(&self.epoll, file, 0)?;
            }
            Ok(Device { command, events, product })
        };
        match open() {
            Ok(device) => {
                self.device = Some(device);
                self.info.dongle = true;
                self.send(&[protocol::CMD_STATUS]);
            }
            Err(e) => self.info.error = Some(e.to_string()),
        }
    }

    fn disconnect(&mut self, error: Option<String>) {
        self.device = None;
        self.info = Headset { error, ..Headset::default() };
        self.sent = Overrides::default();
    }

    fn send(&mut self, command: &[u8]) {
        let Some(device) = &mut self.device else { return };
        if let Err(e) = device.command.write_all(&protocol::packet(command)) {
            self.disconnect(Some(format!("no se pudo escribir en el dongle: {e}")));
        }
    }

    /// Atiende lo pendiente sin bloquear. Devuelve si algo ha cambiado.
    pub fn ready(&mut self) -> bool {
        let before = self.info.clone();
        let mut buffer = [0u8; 4096];
        let mut plugged = false;
        while let Ok(n @ 1..) = self.changes.read(&mut buffer) {
            plugged |= buffer[..n].windows(6).any(|w| w == b"hidraw");
        }
        // Las dos interfaces aparecen por separado.
        if plugged && self.device.as_ref().is_none_or(|d| d.events.is_none()) {
            self.connect();
        }
        for frame in self.frames() {
            self.received(&frame);
        }
        self.info != before
    }

    fn frames(&mut self) -> Vec<Vec<u8>> {
        let mut frames = Vec::new();
        let Some(device) = &mut self.device else { return frames };
        let mut lost = false;
        for file in std::iter::once(&mut device.command).chain(&mut device.events) {
            loop {
                let mut frame = [0u8; protocol::MSG_SIZE];
                match file.read(&mut frame) {
                    Ok(n @ 1..) => frames.push(frame[..n].to_vec()),
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                    _ => {
                        lost = true;
                        break;
                    }
                }
            }
        }
        if lost {
            self.disconnect(None);
            frames.clear();
        }
        frames
    }

    fn received(&mut self, frame: &[u8]) {
        if let Some(audio) = protocol::AudioSettings::parse(frame) {
            // Un valor que puso una app no es el propio de los auriculares.
            if Some(audio.sidetone) != self.sent.sidetone {
                self.own.sidetone = Some(audio.sidetone);
            }
            if Some(audio.mic_volume) != self.sent.mic_volume {
                self.own.mic_volume = Some(audio.mic_volume);
            }
            self.info.sidetone = Some(audio.sidetone);
            self.info.mic_volume = Some(audio.mic_volume);
            self.info.limiter = Some(audio.limiter);
            return;
        }
        match protocol::parse_event(frame) {
            Some(Event::Status { online, battery, charging, game, chat }) => {
                self.set_online(online);
                if online {
                    self.info.battery = Some(battery.min(100));
                    self.info.charging = charging;
                    self.set_chatmix(game, chat);
                    self.send(&[protocol::CMD_READ_AUDIO]);
                }
            }
            Some(Event::Online(online)) => {
                let was = self.info.online;
                self.set_online(online);
                if online && !was {
                    self.send(&[protocol::CMD_STATUS]);
                }
            }
            Some(Event::Battery(level)) => self.info.battery = Some(level.min(100)),
            Some(Event::Charging(charging)) => self.info.charging = charging,
            Some(Event::ChatMix { game, chat }) => self.set_chatmix(game, chat),
            None => {}
        }
    }

    fn set_online(&mut self, online: bool) {
        if !online {
            self.info = Headset { dongle: true, ..Headset::default() };
        }
        self.info.online = online;
    }

    fn set_chatmix(&mut self, game: u8, chat: u8) {
        // El Nova 5 normal no tiene rueda, y con las dos partes a cero no se oiría nada.
        let wheel = self.device.as_ref().is_some_and(|d| d.product != protocol::NOVA_5);
        self.info.chatmix = (wheel && (game, chat) != (0, 0)).then_some((game.min(100), chat.min(100)));
    }

    /// Envía solo lo que no coincide con lo que tienen los auriculares.
    /// `save` lo graba en su memoria: solo para cambios del usuario.
    pub fn apply(&mut self, config: &HeadsetConfig, apps: Overrides, save: bool) {
        // Antes de leer sus ajustes no se sabe a qué habría que volver.
        if !self.info.online || self.info.limiter.is_none() {
            return;
        }
        let sidetone = apps.sidetone.or(config.sidetone).or(self.own.sidetone);
        let mic_volume = apps.mic_volume.or(config.mic_volume).or(self.own.mic_volume);
        let settings = [
            (self.info.sidetone, sidetone, protocol::CMD_SIDETONE),
            (self.info.mic_volume, mic_volume, protocol::CMD_MIC_VOLUME),
            (self.info.limiter.map(u8::from), config.limiter.map(u8::from), protocol::CMD_LIMITER),
            (self.info.auto_off, config.auto_off, protocol::CMD_AUTO_OFF),
            (self.info.led, config.led, protocol::CMD_LED),
        ];
        for (current, wanted, command) in settings {
            if let Some(value) = wanted.filter(|_| wanted != current) {
                let raw = if command == protocol::CMD_LED { protocol::led(value) } else { value };
                self.send(&[command, raw]);
            }
        }
        if save {
            self.send(&[protocol::CMD_SAVE]);
        }
        if self.device.is_none() {
            return;
        }
        self.sent = apps;
        self.info.sidetone = sidetone;
        self.info.mic_volume = mic_volume;
        self.info.limiter = config.limiter.or(self.info.limiter);
        self.info.auto_off = config.auto_off;
        self.info.led = config.led;
    }

    pub fn write_curve(&mut self, curve: &Curve) -> Result<(), String> {
        if !self.info.online {
            return Err("los auriculares no están encendidos".into());
        }
        let raw = protocol::encode_bands(&protocol::from_curve(curve))?;
        self.send(&protocol::eq_command_raw(&raw));
        self.send(&[protocol::CMD_SAVE]);
        self.info.error.clone().map_or(Ok(()), Err)
    }
}

pub fn check(setting: HeadsetSetting) -> Result<(), String> {
    let (value, max, what) = match setting {
        HeadsetSetting::Sidetone(v) => (v, 10, "el sidetone"),
        HeadsetSetting::MicVolume(v) => (v, 15, "el volumen del micro"),
        HeadsetSetting::AutoOff(v) => (v, 90, "el apagado automático"),
        HeadsetSetting::Led(v) => (v, 3, "el brillo de la luz"),
        HeadsetSetting::Limiter(_) => return Ok(()),
    };
    if value > max {
        return Err(format!("{what} va de 0 a {max}"));
    }
    Ok(())
}

/// Para que el bucle vigile el conjunto.
impl AsRawFd for Link {
    fn as_raw_fd(&self) -> std::os::fd::RawFd {
        self.epoll.as_raw_fd()
    }
}
