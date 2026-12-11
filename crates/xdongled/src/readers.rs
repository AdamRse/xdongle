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
use std::time::Duration;

use xdongle_core::gip::HostEvent;
use xdongle_core::usb::{BulkIn, UsbError, UsbTransport};
use xdongle_core::wlan::{Event, Rx, RxHandler};

use crate::capture::{Capture, Hex};
use crate::controllers::Controllers;
use crate::gamepad::Backend;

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
        let data = &buf[..n];
        match ctx.handler.handle(data) {
            Ok(Rx::Done) => {}
            Ok(Rx::Event(ev)) => match ctx.events.try_send(Msg::Dongle(ev)) {
                Ok(()) => {}
                Err(TrySendError::Full(_)) => log::warn!("event queue full, {ev:?} dropped"),
                Err(TrySendError::Disconnected(_)) => break,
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
            }
            Err(e) => log::debug!("{ep:?}: {e}: {}", Hex(&data[..n.min(64)])),
        }
    }
    count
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
mod tests {
    use super::*;
    use std::sync::mpsc;
    use xdongle_core::mt76::Mt76;
    use xdongle_core::usb::mock::MockTransport;
    use xdongle_core::wlan::Dongle;

    use crate::gamepad::testing::FakeBackend;

    fn fake() -> Arc<Mutex<Controllers<FakeBackend>>> {
        Arc::new(Mutex::new(Controllers::new(FakeBackend::default())))
    }

    /// Button event message (CPU_RX port, event 0x04).
    fn button() -> Vec<u8> {
        let mut m = ((1u32 << 27) | (4 << 20)).to_le_bytes().to_vec();
        m.extend_from_slice(&[0; 4]);
        m
    }

    #[test]
    fn events_are_forwarded_until_disconnect() {
        let m = Arc::new(MockTransport::new());
        let dongle = Dongle::new(Mt76::new(Arc::clone(&m)));
        let (tx, rx) = mpsc::sync_channel(8);
        m.push_bulk_in(BulkIn::Event, Ok(vec![0; 3]));
        m.push_bulk_in(BulkIn::Event, Ok(button()));
        m.push_bulk_in(BulkIn::Event, Err(UsbError::Disconnected));
        let readers = Readers::start(&m, &dongle.rx_handler(), &tx, None, &fake()).unwrap();
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(1)),
            Ok(Msg::Dongle(Event::Button))
        );
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(1)),
            Ok(Msg::Disconnected)
        );
        readers.stop();
    }

    /// ANNOUNCE of the user's controller, captured in step 04.
    const ANNOUNCE: &str = "0220011c7eed80b6981200005e04ea0203000100c50400000405010001000100";

    fn unhex(s: &str) -> Vec<u8> {
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect()
    }

    /// Controller data as the chip delivers it: `EVT 0x0c` message on the
    /// event endpoint, RXWI + QoS data header + GIP.
    fn data_event(wcid: u8, source: [u8; 6], gip: &[u8]) -> Vec<u8> {
        let mpdu = (26 + gip.len()) as u32;
        let mut body = vec![0u8; 32];
        body[4..8].copy_from_slice(&(u32::from(wcid) | (mpdu << 16)).to_le_bytes());
        let mut hdr = [0u8; 26];
        hdr[0] = 0x88;
        hdr[10..16].copy_from_slice(&source);
        body.extend_from_slice(&hdr);
        body.extend_from_slice(gip);
        let info = (1u32 << 27) | (0x0c << 20) | body.len() as u32;
        let mut m = info.to_le_bytes().to_vec();
        m.extend_from_slice(&body);
        m.extend_from_slice(&[0; 4]);
        m
    }

    #[test]
    fn controller_data_on_the_event_endpoint_reaches_gip() {
        let ctrl = [0x7e, 0xed, 0x80, 0xb6, 0x98, 0x12];
        let m = Arc::new(MockTransport::new());
        let mut dongle = Dongle::new(Mt76::new(Arc::clone(&m)));
        let _ = dongle.start();
        dongle
            .handle(
                Event::Associate { address: ctrl },
                std::time::Instant::now(),
            )
            .unwrap();
        let (tx, rx) = mpsc::sync_channel(8);
        m.push_bulk_in(BulkIn::Event, Ok(data_event(1, ctrl, &unhex(ANNOUNCE))));
        m.push_bulk_in(BulkIn::Event, Err(UsbError::Disconnected));
        let readers = Readers::start(&m, &dongle.rx_handler(), &tx, None, &fake()).unwrap();
        let msg = rx.recv_timeout(Duration::from_secs(1)).unwrap();
        let Msg::Gip {
            wcid: 1,
            assoc_id: 1,
            event: HostEvent::Announce(a),
        } = msg
        else {
            unreachable!("{msg:?}")
        };
        assert_eq!((a.vendor_id, a.product_id), (0x045e, 0x02ea));
        assert_eq!(a.firmware, [3, 1, 1221, 0]);
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(1)),
            Ok(Msg::Disconnected)
        );
        readers.stop();
    }
}
