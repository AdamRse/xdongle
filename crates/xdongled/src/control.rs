//! Local control socket: lets any local user ask the service to pair a
//! controller without root (`xdongled --pair`).
//!
//! A Unix datagram socket; the only request is [`PAIR`], anything else is
//! ignored. Pairing lasts 60 s and has no other effect, so the socket is
//! writable by everyone.

use std::fs;
use std::io::{self, ErrorKind};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixDatagram;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{SyncSender, TrySendError};
use std::thread::{self, JoinHandle};

use crate::readers::Msg;

/// Socket of the service (its directory is created by systemd, or by the
/// service itself when started by hand as root).
pub const SOCKET: &str = "/run/xdongle/control";
/// Pairing request.
pub const PAIR: &[u8] = b"pair";

/// Running control socket.
pub struct Control {
    sock: Arc<UnixDatagram>,
    path: PathBuf,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Control {
    /// Listen at `path` and forward pairing requests to `tx`.
    pub fn start(path: &Path, tx: SyncSender<Msg>) -> io::Result<Self> {
        if let Some(dir) = path.parent()
            && !dir.exists()
        {
            fs::create_dir_all(dir)?;
            fs::set_permissions(dir, fs::Permissions::from_mode(0o755))?;
        }
        remove_stale(path)?;
        let sock = Arc::new(UnixDatagram::bind(path)?);
        fs::set_permissions(path, fs::Permissions::from_mode(0o666))?;

        let stop = Arc::new(AtomicBool::new(false));
        let (s, st) = (Arc::clone(&sock), Arc::clone(&stop));
        let thread = thread::Builder::new()
            .name("xdongle-control".into())
            .spawn(move || serve(&s, &st, &tx));
        let thread = match thread {
            Ok(t) => t,
            Err(e) => {
                let _ = fs::remove_file(path);
                return Err(e);
            }
        };
        Ok(Self {
            sock,
            path: path.to_owned(),
            stop,
            thread: Some(thread),
        })
    }

    /// Stop listening and remove the socket file.
    pub fn stop(mut self) {
        self.shutdown();
    }

    fn shutdown(&mut self) {
        self.stop.store(true, Ordering::Release);
        // Wakes the blocked `recv` (returns 0 bytes).
        let _ = self.sock.shutdown(std::net::Shutdown::Both);
        if let Some(t) = self.thread.take()
            && t.join().is_err()
        {
            log::warn!("control thread panicked");
        }
        let _ = fs::remove_file(&self.path);
    }
}

impl Drop for Control {
    fn drop(&mut self) {
        if self.thread.is_some() {
            self.shutdown();
        }
    }
}

/// Remove a socket file left by a service that died; fail if a service
/// still listens there.
fn remove_stale(path: &Path) -> io::Result<()> {
    if fs::symlink_metadata(path).is_err() {
        return Ok(());
    }
    match UnixDatagram::unbound()?.connect(path) {
        Ok(()) => Err(io::Error::new(
            ErrorKind::AddrInUse,
            "another xdongled already listens there",
        )),
        Err(e) if e.kind() == ErrorKind::ConnectionRefused => fs::remove_file(path),
        Err(e) => Err(e),
    }
}

fn serve(sock: &UnixDatagram, stop: &AtomicBool, tx: &SyncSender<Msg>) {
    let mut buf = [0u8; 16];
    loop {
        let n = match sock.recv(&mut buf) {
            Ok(n) => n,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => {
                if !stop.load(Ordering::Acquire) {
                    log::warn!("control socket: {e}");
                }
                return;
            }
        };
        if stop.load(Ordering::Acquire) {
            return;
        }
        if buf.get(..n) != Some(PAIR) {
            log::debug!("control socket: unknown request ignored");
            continue;
        }
        match tx.try_send(Msg::Pair) {
            Ok(()) => {}
            Err(TrySendError::Full(_)) => log::warn!("event queue full, pairing request lost"),
            Err(TrySendError::Disconnected(_)) => return,
        }
    }
}

/// Send a pairing request to the service listening at `path`.
pub fn request_pair(path: &Path) -> io::Result<()> {
    UnixDatagram::unbound()?.send_to(PAIR, path).map(|_| ())
}

#[cfg(test)]
mod tests;
