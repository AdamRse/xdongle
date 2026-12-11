//! Reader threads of the dongle's IN endpoints.
//!
//! The chip must be read continuously after init, or its queues fill up and
//! the MCU stops processing commands (seen on hardware in step 02: LED and
//! shutdown commands ignored). xone keeps IN URBs submitted for the same
//! reason. Each thread decodes its messages through [`RxHandler`]: command
//! responses wake the command sender, events go to the event loop,
//! controller data goes to the GIP reception ([`Controllers`]) and to the
//! capture. Controller data frames come as `EVT 0x0c` messages on the event
//! endpoint (seen on hardware, step 04), possibly on the WLAN one too: both
//! threads share the GIP state.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{SyncSender, TrySendError};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use xdongle_core::gip::HostEvent;
use xdongle_core::usb::{BulkIn, UsbError, UsbTransport};
use xdongle_core::wlan::{Event, Rx, RxHandler};

use crate::capture::{Capture, Hex};
use crate::controllers::Controllers;
use crate::gamepad::Backend;
use crate::stats::Latency;

/// Read timeout: only bounds how fast a stop request is noticed.
const READ_TIMEOUT: Duration = Duration::from_secs(1);

/// Messages to the event loop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Msg {
    /// Dongle event to run.
    Dongle(Event),
    /// Unix signal received.
    Signal(i32),
    /// Pairing requested through the control socket.
    Pair,
    /// GIP event of a client, for [`xdongle_core::gip::Host`].
    Gip {
        /// Client WCID.
        wcid: u8,
        /// Its association.
        assoc_id: u32,
        /// What happened.
        event: HostEvent,
    },
    /// The dongle is gone.
    Disconnected,
}

/// Readers of both bulk IN endpoints.
pub struct Readers {
    stop: Arc<AtomicBool>,
    threads: Vec<JoinHandle<u64>>,
}

/// What a reader thread needs.
struct Ctx<T: ?Sized, B: Backend> {
    usb: Arc<T>,
    handler: RxHandler,
    events: SyncSender<Msg>,
    capture: Option<Arc<Capture>>,
    controllers: Arc<Mutex<Controllers<B>>>,
    latency: Arc<Latency>,
    stop: Arc<AtomicBool>,
}

impl Readers {
    /// Start one reader thread per IN endpoint. Nothing else may read these
    /// endpoints from now on.
    pub fn start<T, B>(
        usb: &Arc<T>,
        handler: &RxHandler,
        events: &SyncSender<Msg>,
        capture: Option<&Arc<Capture>>,
        controllers: &Arc<Mutex<Controllers<B>>>,
        latency: &Arc<Latency>,
    ) -> std::io::Result<Self>
    where
        T: UsbTransport + 'static,
        B: Backend + Send + 'static,
        B::Pad: Send,
    {
        let stop = Arc::new(AtomicBool::new(false));
        let mut threads = Vec::with_capacity(2);
        for ep in [BulkIn::Event, BulkIn::Wlan] {
            let ctx = Ctx {
                usb: Arc::clone(usb),
                handler: handler.clone(),
                events: events.clone(),
                capture: capture.cloned(),
                controllers: Arc::clone(controllers),
                latency: Arc::clone(latency),
                stop: Arc::clone(&stop),
            };
            let name = match ep {
                BulkIn::Event => "xdongle-event-in",
                BulkIn::Wlan => "xdongle-wlan-in",
            };
            threads.push(
                thread::Builder::new()
                    .name(name.into())
                    .spawn(move || read_loop(&ctx, ep))?,
            );
        }
        Ok(Self { stop, threads })
    }

    /// Stop the readers and wait for them (at most [`READ_TIMEOUT`]).
    pub fn stop(self) {
        self.stop.store(true, Ordering::Relaxed);
        for t in self.threads {
            let name = t.thread().name().unwrap_or("reader").to_owned();
            match t.join() {
                Ok(count) => log::debug!("{name}: {count} messages read"),
                Err(_) => log::warn!("{name} panicked"),
            }
        }
    }
}

/// Read and dispatch until stopped. Returns the number of messages read.
/// The buffer is allocated once: no allocation in the loop.
fn read_loop<T: UsbTransport + ?Sized, B: Backend>(ctx: &Ctx<T, B>, ep: BulkIn) -> u64 {
    let mut count = 0u64;
    let mut buf = vec![0u8; ep.transfer_len()];
    while !ctx.stop.load(Ordering::Relaxed) {
        let n = match ctx.usb.bulk_in(ep, &mut buf, READ_TIMEOUT) {
            Ok(n) => n,
            Err(UsbError::Timeout) => continue,
            Err(e) => {
                if e == UsbError::Disconnected {
                    log::warn!("dongle disconnected ({ep:?} reader)");
                } else {
                    log::warn!("{ep:?} reader stopped: {e}");
                }
                // The loop may be gone already.
                let _ = ctx.events.try_send(Msg::Disconnected);
                break;
            }
        };
        count += 1;
        if !dispatch(ctx, ep, &buf[..n], Instant::now()) {
            break;
        }
    }
    count
}

/// Decode and dispatch one message. Returns `false` when the event loop is
/// gone. `received`: end of the USB read, for the latency counters. Hot
/// path: must not allocate (checked by the tests).
fn dispatch<T: UsbTransport + ?Sized, B: Backend>(
    ctx: &Ctx<T, B>,
    ep: BulkIn,
    data: &[u8],
    received: Instant,
) -> bool {
    match ctx.handler.handle(data) {
        Ok(Rx::Done) => {}
        Ok(Rx::Event(ev)) => match ctx.events.try_send(Msg::Dongle(ev)) {
            Ok(()) => {}
            Err(TrySendError::Full(_)) => log::warn!("event queue full, {ev:?} dropped"),
            Err(TrySendError::Disconnected(_)) => return false,
        },
        Ok(Rx::Data {
            wcid,
            assoc_id,
            payload,
        }) => {
            log::trace!("client {wcid}: {}", Hex(payload));
            if let Some(c) = &ctx.capture {
                c.data(wcid, payload);
            }
            gip(ctx, wcid, assoc_id, payload);
            ctx.latency.record(received.elapsed());
        }
        Err(e) => log::debug!("{ep:?}: {e}: {}", Hex(&data[..data.len().min(64)])),
    }
    true
}

/// Hand a client's data to the GIP reception.
fn gip<T: UsbTransport + ?Sized, B: Backend>(
    ctx: &Ctx<T, B>,
    wcid: u8,
    assoc_id: u32,
    payload: &[u8],
) {
    let mut emit = |event| {
        let msg = Msg::Gip {
            wcid,
            assoc_id,
            event,
        };
        if let Err(TrySendError::Full(_)) = ctx.events.try_send(msg) {
            log::warn!("event queue full, client {wcid} {event:?} dropped");
        }
    };
    // Uncontended in practice (one endpoint carries the data).
    let result = ctx
        .controllers
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .process(wcid, assoc_id, payload, &mut emit);
    match result {
        Ok(0) => {}
        Ok(_) => ctx.handler.gip_started(wcid, assoc_id),
        Err(e) => log::debug!(
            "client {wcid}: {e}: {}",
            Hex(&payload[..payload.len().min(64)])
        ),
    }
}

#[cfg(test)]
mod tests;
