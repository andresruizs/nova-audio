//! Vigilancia de procesos sin sondeo.

use std::cell::RefCell;
use std::collections::HashMap;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

pub fn new_epoll() -> io::Result<OwnedFd> {
    // SAFETY: llamada sin punteros.
    owned(unsafe { libc::epoll_create1(libc::EPOLL_CLOEXEC) })
}

/// Añade `fd` al conjunto; cerrarlo lo retira.
pub fn watch(epoll: &OwnedFd, fd: &impl AsRawFd, data: u64) -> io::Result<()> {
    let mut event = libc::epoll_event { events: libc::EPOLLIN as u32, u64: data };
    // SAFETY: ambos descriptores están abiertos y `event` es válido.
    let r = unsafe {
        libc::epoll_ctl(epoll.as_raw_fd(), libc::EPOLL_CTL_ADD, fd.as_raw_fd(), &mut event)
    };
    if r < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Avisa del final de procesos con pidfd, agrupados en un solo epoll.
pub struct ProcessWatcher {
    pub epoll: OwnedFd,
    pidfds: RefCell<HashMap<i32, OwnedFd>>,
}

fn owned(fd: libc::c_int) -> io::Result<OwnedFd> {
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: el descriptor acaba de crearse y nadie más lo posee.
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

impl ProcessWatcher {
    pub fn new() -> io::Result<Self> {
        Ok(Self { epoll: new_epoll()?, pidfds: RefCell::default() })
    }

    pub fn add(&self, pid: i32) -> io::Result<()> {
        if self.pidfds.borrow().contains_key(&pid) {
            return Ok(());
        }
        // SAFETY: llamada sin punteros.
        let fd = owned(unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) } as libc::c_int)?;
        watch(&self.epoll, &fd, pid as u64)?;
        self.pidfds.borrow_mut().insert(pid, fd);
        Ok(())
    }

    pub fn take_finished(&self) -> Vec<i32> {
        let mut events = [libc::epoll_event { events: 0, u64: 0 }; 16];
        // SAFETY: `events` tiene la capacidad indicada; el plazo 0 no bloquea.
        let n = unsafe { libc::epoll_wait(self.epoll.as_raw_fd(), events.as_mut_ptr(), 16, 0) };
        let finished: Vec<i32> =
            events[..n.max(0) as usize].iter().map(|e| e.u64 as i32).collect();
        // Cerrar el pidfd lo retira también del epoll.
        self.pidfds.borrow_mut().retain(|pid, _| !finished.contains(pid));
        finished
    }
}
