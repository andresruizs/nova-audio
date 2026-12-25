//! Lado del servicio del socket de órdenes.

use nova_proto::{socket, Reply, Request};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::time::Duration;

/// El servicio atiende en el mismo hilo: un cliente parado no debe retenerlo.
const TIMEOUT: Duration = Duration::from_millis(200);
const MAX_REQUEST: u64 = 8192;

pub fn listen() -> io::Result<UnixListener> {
    let path = socket()?;
    if UnixStream::connect(&path).is_ok() {
        return Err(io::Error::other("el servicio ya está en marcha"));
    }
    // Resto de una ejecución anterior.
    let _ = std::fs::remove_file(&path);
    UnixListener::bind(&path)
}

/// Atiende una conexión. Si pide seguir el estado, la devuelve para enviarle los cambios.
pub fn serve(
    listener: &UnixListener,
    handle: impl FnOnce(Request) -> Reply,
) -> io::Result<Option<UnixStream>> {
    let (mut stream, _) = listener.accept()?;
    stream.set_read_timeout(Some(TIMEOUT))?;
    stream.set_write_timeout(Some(TIMEOUT))?;
    let mut line = String::new();
    BufReader::new((&stream).take(MAX_REQUEST)).read_line(&mut line)?;
    // Conexión de prueba de otro servicio que intenta arrancar.
    if line.is_empty() {
        return Ok(None);
    }
    let reply = match serde_json::from_str(&line) {
        Ok(Request::Watch) => {
            stream.set_nonblocking(true)?;
            return Ok(Some(stream));
        }
        Ok(request) => handle(request),
        Err(e) => Err(format!("petición no válida: {e}")),
    };
    stream.write_all(serde_json::to_string(&reply)?.as_bytes())?;
    Ok(None)
}
