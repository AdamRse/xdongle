//! Service mode: bring the dongle up, run pairing and controller
//! associations until SIGINT/SIGTERM, then stop it cleanly.
//!
//! Threads: two USB readers ([`Readers`]), one signal forwarder, and this
//! one, which owns the dongle and runs events and timers one at a time.

use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use crate::capture::Capture;
use crate::readers::{Msg, Readers};
use anyhow::{Context, anyhow};
use signal_hook::consts::{SIGINT, SIGTERM, SIGUSR1};
use signal_hook::iterator::Signals;
use xdongle_core::firmware::{self, Firmware};
use xdongle_core::mt76::{self, Mt76Error, radio::MacFmt};
use xdongle_core::usb::{self, DongleInfo, NusbTransport, UsbError, UsbTransport};
use xdongle_core::wlan::{Dongle, Event};

/// Time left to the MCU to run the shutdown commands.
const SHUTDOWN_GRACE: Duration = Duration::from_millis(200);
/// Maximum wait for the dongle to come back after the firmware start.
const REENUM_TIMEOUT: Duration = Duration::from_secs(5);
const REENUM_POLL: Duration = Duration::from_millis(100);
/// Let the kernel finish probing the re-enumerated device before claiming it.
const REENUM_SETTLE: Duration = Duration::from_millis(200);
/// Pending messages to the event loop (bounded: no allocation per message).
const EVENT_QUEUE: usize = 64;

const GUARD_HINT: &str = "if this persists, the kernel Wi-Fi driver mt76x2u may be taking \
     the dongle back: run `sudo scripts/mt76x2u-guard.sh install`, then unplug and replug \
     the dongle";

/// How the event loop ended.
#[derive(Debug, PartialEq, Eq)]
enum End {
    /// Stop requested.
    Stopped,
    /// The dongle is gone.
    Unplugged,
}

/// Run the service until a stop signal.
pub fn run(
    firmware_override: Option<&Path>,
    capture_path: Option<&Path>,
    channel_scan: bool,
) -> anyhow::Result<()> {
    let (tx, rx) = mpsc::sync_channel::<Msg>(EVENT_QUEUE);

    // Installed first: a stop request during init is honoured right after
    // it, with a clean shutdown; a pairing request is kept for later.
    let mut signals =
        Signals::new([SIGINT, SIGTERM, SIGUSR1]).context("cannot install the signal handlers")?;
    let signal_handle = signals.handle();
    let signal_tx = tx.clone();
    let signal_thread = thread::Builder::new()
        .name("xdongle-signals".into())
        .spawn(move || {
            for sig in signals.forever() {
                if signal_tx.send(Msg::Signal(sig)).is_err() {
                    break;
                }
            }
        })
        .context("cannot start the signal thread")?;

    let capture = capture_path
        .map(|p| {
            Capture::create(p)
                .map(Arc::new)
                .with_context(|| format!("cannot create the capture file {}", p.display()))
        })
        .transpose()?;

    let result = run_dongle(firmware_override, channel_scan, &tx, &rx, capture.as_ref());

    signal_handle.close();
    if signal_thread.join().is_err() {
        log::warn!("signal thread panicked");
    }
    if let Some(p) = capture_path {
        log::info!("capture written to {}", p.display());
    }
    result
}

fn run_dongle(
    firmware_override: Option<&Path>,
    channel_scan: bool,
    tx: &mpsc::SyncSender<Msg>,
    rx: &Receiver<Msg>,
    capture: Option<&Arc<Capture>>,
) -> anyhow::Result<()> {
    let dongle = pick_dongle()?;
    let data = read_firmware(&dongle, firmware_override)?;
    let fw = Firmware::parse(&data)?;

    let mut current = dongle;
    let mt = mt76::bring_up(
        |reconnect| {
            if reconnect {
                current = wait_reenumeration(&current)?;
            }
            open(&current, reconnect).map(Arc::new)
        },
        &fw,
    )
    .map_err(explain)?;

    if mt.missed_response() {
        log::warn!("the dongle did not answer every command during init; {GUARD_HINT}");
    }

    // From now on the chip must be read continuously, or it stops
    // processing commands; command responses come through the readers.
    let mut dongle = Dongle::new(mt);
    dongle.set_channel_scan(channel_scan);
    if !channel_scan {
        log::info!("channel scan while pairing disabled");
    }
    let readers = Readers::start(dongle.mt76().transport(), &dongle.rx_handler(), tx, capture)
        .context("cannot start the USB readers")?;

    if let Some(c) = capture {
        let mt = dongle.mt76();
        c.note(format_args!(
            "dongle {} channel {}",
            MacFmt(&mt.address()),
            mt.channel().map_or(0, |c| c.index)
        ));
    }
    let end = match step(dongle.start()) {
        Some(end) => end,
        None => {
            let mt = dongle.mt76();
            log::info!(
                "dongle ready (address {}, channel {}); `sudo xdongled --pair` or the dongle \
                 button pairs a controller; Ctrl+C stops",
                MacFmt(&mt.address()),
                mt.channel().map_or(0, |c| c.index)
            );
            event_loop(&mut dongle, rx, capture.map(AsRef::as_ref))
        }
    };

    let result = match end {
        End::Stopped => {
            if let Err(e) = dongle.shutdown() {
                log::warn!("clean shutdown failed: {e}");
            }
            // Keep reading while the MCU runs the shutdown commands.
            thread::sleep(SHUTDOWN_GRACE);
            log::info!("dongle stopped");
            Ok(())
        }
        End::Unplugged => Err(anyhow!("the dongle was unplugged")),
    };
    readers.stop();
    result
}

/// Run events and timers until a stop signal or the dongle disappears.
fn event_loop<T: UsbTransport>(
    dongle: &mut Dongle<T>,
    rx: &Receiver<Msg>,
    capture: Option<&Capture>,
) -> End {
    loop {
        let msg = match dongle.next_deadline() {
            Some(at) => match rx.recv_timeout(at.saturating_duration_since(Instant::now())) {
                Ok(m) => Some(m),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return End::Stopped,
            },
            None => match rx.recv() {
                Ok(m) => Some(m),
                Err(_) => return End::Stopped,
            },
        };
        let result = match msg {
            Some(Msg::Signal(SIGUSR1)) => {
                log::info!("pairing requested");
                if let Some(c) = capture {
                    c.note(format_args!("pairing requested"));
                }
                dongle.handle(Event::PairCommand, Instant::now())
            }
            Some(Msg::Signal(sig)) => {
                log::info!("signal {sig} received, stopping");
                return End::Stopped;
            }
            Some(Msg::Disconnected) => return End::Unplugged,
            Some(Msg::Dongle(ev)) => {
                if let Some(c) = capture {
                    c.note(format_args!("{ev:?}"));
                }
                dongle.handle(ev, Instant::now())
            }
            None => Ok(()),
        };
        if let Some(end) = step(result).or_else(|| step(dongle.tick(Instant::now()))) {
            return end;
        }
    }
}

/// Keep running after a failed command (`None`), unless the dongle is gone.
fn step(result: Result<(), Mt76Error>) -> Option<End> {
    match result {
        Ok(()) => None,
        Err(Mt76Error::Usb(UsbError::Disconnected | UsbError::NotFound)) => Some(End::Unplugged),
        Err(e) => {
            log::warn!("dongle command failed: {e}");
            None
        }
    }
}

fn pick_dongle() -> anyhow::Result<DongleInfo> {
    let mut dongles = usb::list_dongles()?;
    if dongles.is_empty() {
        return Err(anyhow!(
            "no supported dongle found (plug it in; `xdongled --probe` for details)"
        ));
    }
    if dongles.len() > 1 {
        log::warn!(
            "{} dongles found, only the first one is used",
            dongles.len()
        );
    }
    let d = dongles.swap_remove(0);
    log::info!(
        "dongle {:04x} ({}) at {}",
        d.model.product_id,
        d.model.name,
        d.location()
    );
    if !d.model.tested {
        log::warn!("this dongle model has not been tested yet");
    }
    Ok(d)
}

fn read_firmware(d: &DongleInfo, override_path: Option<&Path>) -> anyhow::Result<Vec<u8>> {
    let candidates = firmware::search_paths(d.model, override_path);
    let path = firmware::find_existing(&candidates).ok_or_else(|| {
        anyhow!(
            "no firmware found for dongle {:04x}: run ./scripts/fetch-firmware.sh \
             or pass --firmware <file>",
            d.model.product_id
        )
    })?;
    log::info!("firmware {}", path.display());
    Ok(firmware::load(path)?)
}

fn open(d: &DongleInfo, reconnect: bool) -> Result<NusbTransport, UsbError> {
    let transport = NusbTransport::open(d)?;
    if reconnect && let Some(drv) = d.kernel_driver.as_deref() {
        log::warn!("kernel driver {drv} had bound to the dongle again after the firmware start");
    }
    Ok(transport)
}

/// The dongle may re-enumerate when its firmware starts: wait for a device at
/// the same physical port with a new address.
fn wait_reenumeration(old: &DongleInfo) -> Result<DongleInfo, UsbError> {
    let deadline = Instant::now() + REENUM_TIMEOUT;
    let same_port = |d: &DongleInfo| d.bus == old.bus && d.ports == old.ports;
    loop {
        let dongles = usb::list_dongles()?;
        if let Some(d) = dongles
            .iter()
            .find(|d| same_port(d) && d.address != old.address)
        {
            log::info!("dongle back at {} (address {})", d.location(), d.address);
            thread::sleep(REENUM_SETTLE);
            // Refresh the kernel driver after the settle delay.
            let fresh = usb::list_dongles()?
                .into_iter()
                .find(|x| same_port(x) && x.address == d.address);
            return fresh.ok_or(UsbError::NotFound);
        }
        if Instant::now() >= deadline {
            // No new address: maybe only the handle was invalidated.
            return dongles
                .into_iter()
                .find(same_port)
                .ok_or(UsbError::NotFound);
        }
        thread::sleep(REENUM_POLL);
    }
}

/// Turn an init error into a message with a hint for the user.
fn explain(e: Mt76Error) -> anyhow::Error {
    let hint = match &e {
        Mt76Error::Usb(UsbError::PermissionDenied) => {
            "run as root (`sudo xdongled`); udev rules come later".to_owned()
        }
        Mt76Error::Usb(UsbError::Busy) => {
            "another program uses the dongle (another xdongled, xow, xone?)".to_owned()
        }
        Mt76Error::Usb(UsbError::NotFound | UsbError::Disconnected) => {
            format!("the dongle disappeared; unplug and replug it; {GUARD_HINT}")
        }
        Mt76Error::Timeout(_) => format!("unplug and replug the dongle; {GUARD_HINT}"),
        _ => String::new(),
    };
    if hint.is_empty() {
        anyhow!("dongle initialisation failed: {e}")
    } else {
        anyhow!("dongle initialisation failed: {e}\nhint: {hint}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::sync::mpsc::SyncSender;
    use xdongle_core::mt76::Mt76;
    use xdongle_core::usb::mock::{MockTransport, Op};

    /// Dongle on a mock whose MCU never answers (commands time out once,
    /// then stop waiting).
    fn mock_dongle() -> (Arc<MockTransport>, Dongle<Arc<MockTransport>>) {
        let m = Arc::new(MockTransport::new());
        let mt = Mt76::new(Arc::clone(&m));
        let mut dongle = Dongle::new(mt);
        // Use up the single response timeout before the test starts.
        let _ = dongle.start();
        m.take_ops();
        (m, dongle)
    }

    fn led_commands(ops: &[Op]) -> Vec<u8> {
        ops.iter()
            .filter_map(|op| match op {
                // LED_MODE_OP = 16: info byte 3 = 0x51, byte 2 high nibble 0.
                Op::BulkOut(d) if d[3] == 0x51 && d[2] & 0xf0 == 0 => Some(d[4]),
                _ => None,
            })
            .collect()
    }

    fn send(tx: &SyncSender<Msg>, msgs: &[Msg]) {
        for m in msgs {
            tx.send(*m).unwrap();
        }
    }

    #[test]
    fn loop_pairs_on_sigusr1_and_stops_on_sigterm() {
        let (m, mut dongle) = mock_dongle();
        let (tx, rx) = mpsc::sync_channel(8);
        send(&tx, &[Msg::Signal(SIGUSR1), Msg::Signal(SIGTERM)]);
        assert_eq!(event_loop(&mut dongle, &rx, None), End::Stopped);
        assert!(dongle.is_pairing());
        // Pairing LED (blink = 0).
        assert_eq!(led_commands(&m.take_ops()), [0]);
    }

    #[test]
    fn loop_ends_when_unplugged() {
        let (m, mut dongle) = mock_dongle();
        let (tx, rx) = mpsc::sync_channel(8);
        send(&tx, &[Msg::Disconnected]);
        assert_eq!(event_loop(&mut dongle, &rx, None), End::Unplugged);

        // A USB disconnect while running an event ends the loop too.
        m.push_bulk_out_error(UsbError::Disconnected);
        send(&tx, &[Msg::Dongle(Event::Button)]);
        assert_eq!(event_loop(&mut dongle, &rx, None), End::Unplugged);
    }

    #[test]
    fn loop_survives_command_errors() {
        let (m, mut dongle) = mock_dongle();
        let (tx, rx) = mpsc::sync_channel(8);
        m.push_bulk_out_error(UsbError::Stall);
        send(&tx, &[Msg::Dongle(Event::Button), Msg::Signal(SIGINT)]);
        assert_eq!(event_loop(&mut dongle, &rx, None), End::Stopped);
    }

    #[test]
    fn errors_carry_hints() {
        let msg = explain(Mt76Error::Usb(UsbError::PermissionDenied)).to_string();
        assert!(msg.contains("sudo xdongled"));
        let msg = explain(Mt76Error::Timeout("firmware start")).to_string();
        assert!(msg.contains("firmware start"));
        assert!(msg.contains("mt76x2u-guard.sh install"));
        let msg = explain(Mt76Error::InvalidArgument("x")).to_string();
        assert!(!msg.contains("hint"));
    }
}
