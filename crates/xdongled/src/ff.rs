//! Force-feedback thread: waits for the requests of the games on the
//! gamepads (upload, erase, play, gain) and forwards them to the event loop
//! as [`HostEvent::Ff`], where they become RUMBLE packets.
//!
//! The thread blocks in `poll` on duplicates of the gamepad descriptors and
//! on an eventfd, written when a gamepad is created or removed
//! ([`Waker`]) and at stop: no periodic wake-up. The controllers lock is
//! taken only to read what is pending (non-blocking descriptors). A
//! duplicate keeps its device alive: the list is rebuilt as soon as the
//! waker fires.

use std::io;
use std::os::fd::OwnedFd;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{SyncSender, TrySendError};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};

use rustix::event::{EventfdFlags, PollFd, PollFlags, eventfd, poll};
use xdongle_core::gip::HostEvent;
use xdongle_core::mt76::client::MAX_WCID;

use crate::controllers::Controllers;
use crate::gamepad::Backend;
use crate::readers::Msg;

/// Wakes the force-feedback thread up (gamepad list changed, stop).
#[derive(Debug, Clone)]
pub struct Waker(Arc<OwnedFd>);

impl Waker {
    /// A waker of its own (the thread creates its own).
    pub(crate) fn new() -> io::Result<Self> {
        Ok(Self(Arc::new(eventfd(
            0,
            EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK,
        )?)))
    }

    /// Wake the thread up.
    pub fn wake(&self) {
        // Only fails if the counter is saturated: already awake.
        let _ = rustix::io::write(&*self.0, &1u64.to_ne_bytes());
    }

    /// Clear the pending wake-ups; whether there was any.
    pub(crate) fn clear(&self) -> bool {
        let mut buf = [0u8; 8];
        rustix::io::read(&*self.0, &mut buf).is_ok()
    }
}

/// The force-feedback thread, stopped when dropped.
pub struct FfThread {
    stop: Arc<AtomicBool>,
    waker: Waker,
    thread: Option<JoinHandle<()>>,
}

impl FfThread {
    /// Start watching the gamepads of `controllers`.
    pub fn start<B>(
        controllers: &Arc<Mutex<Controllers<B>>>,
        events: &SyncSender<Msg>,
    ) -> io::Result<Self>
    where
        B: Backend + Send + 'static,
        B::Pad: Send,
    {
        let waker = Waker::new()?;
        controllers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .set_waker(waker.clone());
        let stop = Arc::new(AtomicBool::new(false));
        let ctx = (
            Arc::clone(controllers),
            events.clone(),
            waker.clone(),
            Arc::clone(&stop),
        );
        let thread = thread::Builder::new()
            .name("xdongle-ff".into())
            .spawn(move || run(&ctx.0, &ctx.1, &ctx.2, &ctx.3))?;
        Ok(Self {
            stop,
            waker,
            thread: Some(thread),
        })
    }

    /// Stop the thread and wait for it (it releases its gamepad
    /// descriptors).
    pub fn stop(self) {}
}

impl Drop for FfThread {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.waker.wake();
        if let Some(t) = self.thread.take()
            && t.join().is_err()
        {
            log::warn!("xdongle-ff panicked");
        }
    }
}

fn run<B: Backend>(
    controllers: &Mutex<Controllers<B>>,
    events: &SyncSender<Msg>,
    waker: &Waker,
    stop: &AtomicBool,
) {
    let lock = || controllers.lock().unwrap_or_else(PoisonError::into_inner);
    let mut watched: Vec<(u8, OwnedFd)> = Vec::with_capacity(MAX_WCID.into());
    let mut ready: Vec<u8> = Vec::with_capacity(MAX_WCID.into());
    let mut refresh = true;
    while !stop.load(Ordering::Relaxed) {
        if refresh {
            watched.clear();
            lock().ff_fds(&mut watched);
            refresh = false;
        }
        ready.clear();
        {
            let mut fds: Vec<PollFd<'_>> = Vec::with_capacity(watched.len() + 1);
            fds.push(PollFd::new(&*waker.0, PollFlags::IN));
            for (_, fd) in &watched {
                fds.push(PollFd::new(fd, PollFlags::IN));
            }
            match poll(&mut fds, None) {
                Ok(_) => {}
                Err(rustix::io::Errno::INTR) => continue,
                Err(e) => {
                    log::warn!("rumble disabled: poll failed: {e}");
                    return;
                }
            }
            for (i, fd) in fds.iter().enumerate() {
                let r = fd.revents();
                if r.is_empty() {
                    continue;
                }
                match i.checked_sub(1).and_then(|i| watched.get(i)) {
                    None => {
                        waker.clear();

                        refresh = true;
                    }
                    Some(&(wcid, _)) => {
                        if r.intersects(PollFlags::ERR | PollFlags::HUP | PollFlags::NVAL) {
                            refresh = true;
                        }
                        ready.push(wcid);
                    }
                }
            }
        }
        if ready.is_empty() {
            continue;
        }
        let mut c = lock();
        for &wcid in &ready {
            c.ff_read(wcid, &mut |assoc_id, ev| {
                let msg = Msg::Gip {
                    wcid,
                    assoc_id,
                    event: HostEvent::Ff(ev),
                };
                match events.try_send(msg) {
                    Ok(()) | Err(TrySendError::Disconnected(_)) => {}
                    Err(TrySendError::Full(_)) => {
                        log::warn!("client {wcid}: event queue full, rumble request lost");
                    }
                }
            });
        }
    }
}

#[cfg(test)]
mod tests;
