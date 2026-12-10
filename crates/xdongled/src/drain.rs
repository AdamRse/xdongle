//! Background readers that keep the dongle's IN endpoints flowing.
//!
//! The chip forwards received frames and events to the host. If nobody reads
//! them its queues fill up and the MCU stops processing commands (seen on
//! hardware: LED and shutdown commands ignored after init). xone keeps IN
//! URBs submitted at all times for the same reason.
//!
//! For now every message is discarded; step 03 will decode them.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use xdongle_core::usb::{BulkIn, UsbError, UsbTransport};

/// Read timeout: only bounds how fast a stop request is noticed.
const READ_TIMEOUT: Duration = Duration::from_secs(1);

/// Readers of both bulk IN endpoints.
pub struct Drain {
    stop: Arc<AtomicBool>,
    threads: Vec<JoinHandle<u64>>,
}

impl Drain {
    /// Start one reader thread per IN endpoint. Must only be called once no
    /// other code reads these endpoints (after init: one reader per endpoint).
    pub fn start<T>(usb: &Arc<T>) -> std::io::Result<Self>
    where
        T: UsbTransport + 'static,
    {
        let stop = Arc::new(AtomicBool::new(false));
        let mut threads = Vec::with_capacity(2);
        for ep in [BulkIn::Event, BulkIn::Wlan] {
            let usb = Arc::clone(usb);
            let stop = Arc::clone(&stop);
            let name = match ep {
                BulkIn::Event => "xdongle-event-in",
                BulkIn::Wlan => "xdongle-wlan-in",
            };
            threads.push(
                thread::Builder::new()
                    .name(name.into())
                    .spawn(move || read_loop(usb.as_ref(), ep, &stop))?,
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
                Ok(count) => log::debug!("{name}: {count} messages discarded"),
                Err(_) => log::warn!("{name} panicked"),
            }
        }
    }
}

/// Read and discard until `stop`. Returns the number of messages read.
/// The buffer is allocated once: no allocation in the loop.
fn read_loop<T: UsbTransport + ?Sized>(usb: &T, ep: BulkIn, stop: &AtomicBool) -> u64 {
    let mut count = 0u64;
    let mut buf = vec![0u8; ep.transfer_len()];
    while !stop.load(Ordering::Relaxed) {
        match usb.bulk_in(ep, &mut buf, READ_TIMEOUT) {
            Ok(n) => {
                count += 1;
                log::trace!("{ep:?}: discarded {n} bytes");
            }
            Err(UsbError::Timeout) => {}
            Err(UsbError::Disconnected) => {
                log::warn!("dongle disconnected ({ep:?} reader)");
                break;
            }
            Err(e) => {
                log::warn!("{ep:?} reader stopped: {e}");
                break;
            }
        }
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;
    use xdongle_core::usb::mock::MockTransport;

    #[test]
    fn readers_consume_both_endpoints_until_stopped() {
        let m = Arc::new(MockTransport::new());
        for _ in 0..3 {
            m.push_bulk_in(BulkIn::Event, Ok(vec![0; 8]));
        }
        m.push_bulk_in(BulkIn::Wlan, Ok(vec![0; 64]));
        let drain = Drain::start(&m).unwrap();
        thread::sleep(Duration::from_millis(100));
        drain.stop();
        // Everything was consumed by the readers.
        let mut buf = vec![0u8; BulkIn::Wlan.transfer_len()];
        for ep in [BulkIn::Event, BulkIn::Wlan] {
            assert_eq!(
                m.bulk_in(ep, &mut buf, Duration::ZERO),
                Err(UsbError::Timeout)
            );
        }
    }

    #[test]
    fn reader_stops_on_disconnect() {
        let m = MockTransport::new();
        m.push_bulk_in(BulkIn::Event, Ok(vec![0; 8]));
        m.push_bulk_in(BulkIn::Event, Err(UsbError::Disconnected));
        m.push_bulk_in(BulkIn::Event, Ok(vec![0; 8]));
        let stop = AtomicBool::new(false);
        assert_eq!(read_loop(&m, BulkIn::Event, &stop), 1);
    }
}
