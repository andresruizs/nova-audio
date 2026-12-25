//! Acceso al dongle por hidraw.

use crate::protocol::{self, AudioSettings, Event, MSG_SIZE};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// La interfaz 3 recibe comandos; la 5 envía avisos.
const IFACE_COMMAND: u8 = 3;
const IFACE_EVENTS: u8 = 5;

pub struct Dongle {
    command: File,
    events: Option<File>,
    pub product: u16,
}

fn err(msg: impl Into<String>) -> io::Error {
    io::Error::other(msg.into())
}

/// Extrae (vendor, product) de la línea `HID_ID=0003:00001038:00002253`.
fn parse_hid_id(uevent: &str) -> Option<(u16, u16)> {
    let mut ids = uevent.lines().find_map(|l| l.strip_prefix("HID_ID="))?.split(':').skip(1);
    let mut next = || u32::from_str_radix(ids.next()?, 16).ok()?.try_into().ok();
    Some((next()?, next()?))
}

fn interface_number(hid_device: &Path) -> Option<u8> {
    let usb_interface = hid_device.canonicalize().ok()?.parent()?.join("bInterfaceNumber");
    u8::from_str_radix(fs::read_to_string(usb_interface).ok()?.trim(), 16).ok()
}

/// `/sys` o `/dev`. Las pruebas usan un árbol falso con `NOVA_AUDIO_SYSROOT`.
pub fn root(dir: &str) -> PathBuf {
    let root = std::env::var_os("NOVA_AUDIO_SYSROOT").unwrap_or_else(|| "/".into());
    PathBuf::from(root).join(dir)
}

/// Producto, interfaz de comandos e interfaz de avisos.
pub fn find() -> io::Result<(u16, PathBuf, Option<PathBuf>)> {
    let (mut product, mut command, mut events) = (0, None, None);
    for entry in fs::read_dir(root("sys/class/hidraw"))
        .map_err(|e| err(format!("no hay dispositivos hidraw: {e}")))?
        .flatten()
    {
        let device = entry.path().join("device");
        let Ok(uevent) = fs::read_to_string(device.join("uevent")) else { continue };
        let Some((vendor, id)) = parse_hid_id(&uevent) else { continue };
        if vendor != protocol::VENDOR || !protocol::PRODUCTS.contains(&id) {
            continue;
        }
        let node = root("dev").join(entry.file_name());
        match interface_number(&device) {
            Some(IFACE_COMMAND) => (product, command) = (id, Some(node)),
            Some(IFACE_EVENTS) => events = Some(node),
            _ => {}
        }
    }
    let command = command.ok_or_else(|| err("no encuentro el dongle del Nova 5/5X"))?;
    Ok((product, command, events))
}

pub fn open(path: &Path, nonblocking: bool) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(if nonblocking { libc::O_NONBLOCK } else { 0 } | libc::O_NOCTTY)
        .open(path)
        .map_err(|e| err(format!("{}: {e} (¿falta la regla udev?)", path.display())))
}

impl Dongle {
    pub fn open() -> io::Result<Self> {
        let (product, command, events) = find()?;
        Ok(Self {
            command: open(&command, false)?,
            events: events.as_deref().map(|p| open(p, false)).transpose()?,
            product,
        })
    }

    pub fn send(&mut self, cmd: &[u8]) -> io::Result<()> {
        self.command.write_all(&protocol::packet(cmd))
    }

    /// Bloquea hasta recibir un mensaje de cualquiera de las dos interfaces.
    /// `None` si vence el plazo; sin plazo no gasta CPU.
    pub fn read(&mut self, timeout: Option<Duration>) -> io::Result<Option<Vec<u8>>> {
        let fd = |f: &File| libc::pollfd { fd: f.as_raw_fd(), events: libc::POLLIN, revents: 0 };
        let mut fds = vec![fd(&self.command)];
        fds.extend(self.events.as_ref().map(fd));
        let ms = timeout.map_or(-1, |t| t.as_millis() as i32);
        // SAFETY: `fds` es un vector válido y vive durante toda la llamada.
        let n = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, ms) };
        if n < 0 {
            return Err(io::Error::last_os_error());
        }
        let sources = [Some(&mut self.command), self.events.as_mut()];
        for (pfd, file) in fds.iter().zip(sources.into_iter().flatten()) {
            // Con el dongle desconectado llega POLLHUP y la lectura devuelve el error.
            if pfd.revents != 0 {
                let mut buf = vec![0u8; MSG_SIZE];
                let len = file.read(&mut buf)?;
                buf.truncate(len);
                return Ok(Some(buf));
            }
        }
        Ok(None)
    }

    /// Envía una consulta y espera su respuesta, saltando los avisos intermedios.
    pub fn query(&mut self, cmd: u8) -> io::Result<Vec<u8>> {
        self.send(&[cmd])?;
        let deadline = Instant::now() + Duration::from_secs(1);
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.read(Some(left))? {
                Some(frame) if frame.first() == Some(&cmd) => return Ok(frame),
                Some(_) => {}
                None => return Err(err(format!("sin respuesta a 0x{cmd:02x}"))),
            }
        }
    }

    pub fn status(&mut self) -> io::Result<(Event, Vec<u8>)> {
        let raw = self.query(protocol::CMD_STATUS)?;
        let event = protocol::parse_event(&raw).ok_or_else(|| err("estado incompleto"))?;
        Ok((event, raw))
    }

    pub fn audio_settings(&mut self) -> io::Result<AudioSettings> {
        let raw = self.query(protocol::CMD_READ_AUDIO)?;
        AudioSettings::parse(&raw).ok_or_else(|| err("ajustes incompletos"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lee_el_identificador_usb() {
        let uevent = "DRIVER=hid-generic\nHID_ID=0003:00001038:00002253\nHID_NAME=x\n";
        assert_eq!(parse_hid_id(uevent), Some((0x1038, 0x2253)));
        assert_eq!(parse_hid_id("HID_NAME=x"), None);
    }
}
