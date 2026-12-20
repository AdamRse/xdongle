//! Service mode: bring the dongle up, run pairing and controller
//! associations until SIGINT/SIGTERM, then stop it cleanly.
//!
//! The dongle is brought up again from scratch after a system resume or
//! when it disappears and comes back within [`REAPPEAR_TIMEOUT`] (USB reset
//! on resume); if it stays away, the service ends successfully.
//!
//! Threads: two USB readers ([`Readers`]), one rumble reader
//! ([`FfThread`]), one signal forwarder, and this
//! one, which owns the dongle and runs events and timers one at a time.

use std::fmt;
use std::path::Path;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use crate::capture::Capture;
use crate::control::{self, Control};
use crate::controllers::Controllers;
use crate::ff::FfThread;
use crate::gamepad::{Backend, Uinput};
use crate::readers::{Msg, Readers};
use crate::resume::{self, SuspendWatch};
use crate::stats::Latency;
use anyhow::{Context, anyhow};
use signal_hook::consts::{SIGINT, SIGTERM, SIGUSR1};
use signal_hook::iterator::Signals;
use xdongle_core::firmware::{self, Firmware};
use xdongle_core::gip::{Host, HostEvent, OutPacket};
use xdongle_core::mt76::client::MAX_WCID;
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
/// Time for the POWER off packets to leave before the clients are removed.
const POWER_OFF_GRACE: Duration = Duration::from_millis(100);
/// How often the event loop checks for a system resume.
const RESUME_CHECK: Duration = Duration::from_secs(2);
/// Wait for a lost dongle to come back (USB reset on resume).
const REAPPEAR_TIMEOUT: Duration = Duration::from_secs(10);
const REAPPEAR_POLL: Duration = Duration::from_millis(500);

/// Initialisation attempts. Seen on hardware: right after the reset of a
/// running firmware (resume, crash, restart), the first init may time out
/// (no answer to POWER_SAVING_OP, then a register write stalls); a second
/// full reset and upload works. No more: hammering a chip that keeps timing
/// out left it unable to enumerate until a power cycle (B01).
const INIT_ATTEMPTS: u32 = 2;
const INIT_RETRY_DELAY: Duration = Duration::from_secs(1);
/// Period of the latency summary in the debug log (`-v`).
const STATS_PERIOD: Duration = Duration::from_secs(300);

/// Exit status when nothing can be done until the user acts (no dongle, no
/// firmware): systemd must not restart the service (`RestartPreventExitStatus`).
pub const EXIT_UNAVAILABLE: u8 = 69;

/// Error meaning "nothing to run": see [`EXIT_UNAVAILABLE`].
#[derive(Debug)]
pub struct Unavailable(String);

impl fmt::Display for Unavailable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Unavailable {}

const POWER_CYCLE_HINT: &str = "unplug the dongle for 10 s and plug it back in (the USB \
     ports stay powered while the PC is off or asleep, so only unplugging resets it)";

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
    /// The system was suspended: the dongle state is unknown.
    Resumed,
}

/// Run the service until a stop signal.
pub fn run(
    firmware_override: Option<&Path>,
    capture_path: Option<&Path>,
    channel_scan: bool,
    rumble: bool,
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

    // Lets users pair without root; signals still work without it.
    let control = match Control::start(Path::new(control::SOCKET), tx.clone()) {
        Ok(c) => Some(c),
        Err(e) => {
            log::warn!(
                "pairing socket {} unavailable ({e}); pair with the dongle button or \
                 `sudo xdongled --pair`",
                control::SOCKET
            );
            None
        }
    };

    let capture = capture_path
        .map(|p| {
            Capture::create(p)
                .map(Arc::new)
                .with_context(|| format!("cannot create the capture file {}", p.display()))
        })
        .transpose()?;

    // Kept across re-inits: one summary for the whole run.
    let latency = Arc::new(Latency::default());
    let result = loop {
        match run_dongle(
            firmware_override,
            channel_scan,
            rumble,
            &tx,
            &rx,
            capture.as_ref(),
            &latency,
        ) {
            Ok(End::Stopped) => break Ok(()),
            Ok(lost) => {
                if lost == End::Resumed {
                    log::info!("system resumed, bringing the dongle up again");
                } else {
                    log::info!("dongle lost, waiting up to {REAPPEAR_TIMEOUT:?} for it");
                }
                match wait_dongle(&rx, REAPPEAR_TIMEOUT, || {
                    usb::list_dongles().is_ok_and(|d| !d.is_empty())
                }) {
                    Wait::Found => {}
                    Wait::Stopped => break Ok(()),
                    Wait::Gone => {
                        log::info!("dongle unplugged, stopping");
                        break Ok(());
                    }
                }
            }
            Err(e) => break Err(e),
        }
    };

    if let Some(c) = control {
        c.stop();
    }
    signal_handle.close();
    if signal_thread.join().is_err() {
        log::warn!("signal thread panicked");
    }
    if let Some(p) = capture_path {
        log::info!("capture written to {}", p.display());
    }
    log::info!("{}", latency.snapshot());
    result
}

fn run_dongle(
    firmware_override: Option<&Path>,
    channel_scan: bool,
    rumble: bool,
    tx: &mpsc::SyncSender<Msg>,
    rx: &Receiver<Msg>,
    capture: Option<&Arc<Capture>>,
    latency: &Arc<Latency>,
) -> anyhow::Result<End> {
    let dongle = pick_dongle()?;
    let data = read_firmware(&dongle, firmware_override)?;
    let fw = Firmware::parse(&data)?;
    log_firmware(&dongle, fw.header());

    let mut current = dongle;
    let mut attempt = 1;
    let mt = loop {
        let result = mt76::bring_up(
            |reconnect| {
                if reconnect {
                    current = wait_reenumeration(&current)?;
                }
                open(&current, reconnect).map(Arc::new)
            },
            &fw,
        );
        match result {
            Ok(mt) => break mt,
            Err(e) if attempt < INIT_ATTEMPTS && retryable(&e) => {
                log::warn!("dongle initialisation failed ({e}), trying again");
                attempt += 1;
                thread::sleep(INIT_RETRY_DELAY);
                current = pick_dongle()?;
            }
            Err(e) => return Err(explain(e)),
        }
    };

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
    // Gamepads live with the readers; the loop removes those of departed
    // clients. All are removed when the readers stop.
    let pads = Arc::new(Mutex::new(Controllers::new(Uinput { rumble })));
    let readers = Readers::start(
        dongle.mt76().transport(),
        &dongle.rx_handler(),
        tx,
        capture,
        &pads,
        latency,
    )
    .context("cannot start the USB readers")?;
    let ff = if rumble {
        Some(FfThread::start(&pads, tx).context("cannot start the rumble thread")?)
    } else {
        log::info!("rumble disabled");
        None
    };

    if let Some(c) = capture {
        let mt = dongle.mt76();
        c.note(format_args!(
            "dongle {} channel {}",
            MacFmt(&mt.address()),
            mt.channel().map_or(0, |c| c.index)
        ));
    }
    let mut host = Host::new();
    let end = match step(dongle.start()) {
        Some(end) => end,
        None => {
            let mt = dongle.mt76();
            log::info!(
                "dongle ready (address {}, channel {}); `xdongled --pair` or the dongle \
                 button pairs a controller",
                MacFmt(&mt.address()),
                mt.channel().map_or(0, |c| c.index)
            );
            let mut watch = SuspendWatch::new(resume::suspended_total());
            let mut next_stats = Instant::now() + STATS_PERIOD;
            event_loop(
                &mut dongle,
                &mut host,
                &pads,
                rx,
                capture.map(AsRef::as_ref),
                // Called at least every RESUME_CHECK.
                &mut || {
                    let now = Instant::now();
                    if now >= next_stats {
                        next_stats = now + STATS_PERIOD;
                        log::debug!("{}", latency.snapshot());
                    }
                    watch.resumed(resume::suspended_total())
                },
            )
        }
    };

    match end {
        End::Stopped => {
            // Turn the controllers off first, as Windows and xone do.
            let (n, result) = sending(&mut dongle, |send| {
                host.power_off_all(&mut |w, p| send(w, p))
            });
            if n > 0 {
                if let Err(e) = result {
                    log::warn!("cannot turn the controllers off: {e}");
                }
                thread::sleep(POWER_OFF_GRACE);
                log::info!("{n} controller(s) turned off");
            }
            if let Err(e) = dongle.shutdown() {
                log::warn!("clean shutdown failed: {e}");
            }
            // Keep reading while the MCU runs the shutdown commands.
            thread::sleep(SHUTDOWN_GRACE);
            log::info!("dongle stopped");
        }
        // Nothing to send to a dongle that is gone or in an unknown state.
        End::Unplugged | End::Resumed => {}
    }
    readers.stop();
    if let Some(ff) = ff {
        ff.stop();
    }
    Ok(end)
}

/// Outcome of [`wait_dongle`].
#[derive(Debug, PartialEq, Eq)]
enum Wait {
    /// A dongle is there; stale messages were dropped.
    Found,
    /// Stop requested meanwhile.
    Stopped,
    /// No dongle within the timeout.
    Gone,
}

/// Wait for a dongle (`present`) while honouring stop signals; drop the
/// messages left by the previous readers so they do not reach the next run.
fn wait_dongle(rx: &Receiver<Msg>, timeout: Duration, mut present: impl FnMut() -> bool) -> Wait {
    let deadline = Instant::now() + timeout;
    loop {
        // Drain first: a stop request wins over a dongle found.
        loop {
            match rx.try_recv() {
                Ok(Msg::Signal(SIGUSR1) | Msg::Pair) => {
                    log::info!("pairing request ignored: the dongle is not ready");
                }
                Ok(Msg::Signal(sig)) => {
                    log::info!("signal {sig} received, stopping");
                    return Wait::Stopped;
                }
                Ok(_) => {}
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => return Wait::Stopped,
            }
        }
        if present() {
            return Wait::Found;
        }
        let now = Instant::now();
        if now >= deadline {
            return Wait::Gone;
        }
        thread::sleep(REAPPEAR_POLL.min(deadline - now));
    }
}

/// Run events and timers until a stop signal or the dongle disappears.
fn event_loop<T: UsbTransport, B: Backend>(
    dongle: &mut Dongle<T>,
    host: &mut Host,
    pads: &Mutex<Controllers<B>>,
    rx: &Receiver<Msg>,
    capture: Option<&Capture>,
    resumed: &mut dyn FnMut() -> bool,
) -> End {
    loop {
        // Woken at least every RESUME_CHECK to notice a resume.
        let deadline = [dongle.next_deadline(), host.next_deadline()]
            .into_iter()
            .flatten()
            .fold(Instant::now() + RESUME_CHECK, Instant::min);
        let msg = match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(m) => Some(m),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => return End::Stopped,
        };
        if resumed() {
            return End::Resumed;
        }
        let result = match msg {
            Some(Msg::Signal(SIGUSR1) | Msg::Pair) => {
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
            Some(Msg::Gip {
                wcid,
                assoc_id,
                event,
            }) => {
                if let Some(c) = capture
                    && !matches!(event, HostEvent::Send(_))
                {
                    c.note(format_args!("client {wcid}: {event:?}"));
                }
                // Events of a client that left meanwhile are dropped.
                if dongle.assoc_id(wcid) == assoc_id {
                    sending(dongle, |send| {
                        host.handle(wcid, assoc_id, event, Instant::now(), &mut |w, p| {
                            send(w, p)
                        });
                    })
                    .1
                } else {
                    Ok(())
                }
            }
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
        host.retain(|w, a| dongle.assoc_id(w) == a);
        // Read the clients first: never hold both locks.
        let current: [u32; MAX_WCID as usize] =
            std::array::from_fn(|i| u8::try_from(i + 1).map_or(0, |w| dongle.assoc_id(w)));
        pads.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|w| current.get(usize::from(w) - 1).copied().unwrap_or(0));
        let (ready, result) = sending(dongle, |send| {
            host.tick(Instant::now(), &mut |w, p| send(w, p))
        });
        if ready > 0 {
            log::info!("controller ready: power on, LED on, rumble stopped");
        }
        if let Some(end) = step(result) {
            return end;
        }
    }
}

/// Keep running after a failed command (`None`), unless the dongle is gone.
/// Run `f` with a GIP packet sender; returns its result and the first
/// send error.
fn sending<T: UsbTransport, R>(
    dongle: &mut Dongle<T>,
    f: impl FnOnce(&mut dyn FnMut(u8, OutPacket)) -> R,
) -> (R, Result<(), Mt76Error>) {
    let mut first = None;
    let r = f(&mut |w, p| {
        if let Err(e) = send(dongle, w, p) {
            first.get_or_insert(e);
        }
    });
    (r, first.map_or(Ok(()), Err))
}

/// Send a GIP packet to a client.
fn send<T: UsbTransport>(dongle: &mut Dongle<T>, wcid: u8, p: OutPacket) -> Result<(), Mt76Error> {
    log::trace!("client {wcid} <- {p:?}");
    dongle.send_client_data(wcid, p.as_bytes())
}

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
        return Err(Unavailable(
            "no supported dongle found (plug it in; `xdongled --probe` for details)".into(),
        )
        .into());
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

fn log_firmware(d: &DongleInfo, h: &firmware::FirmwareHeader) {
    log::info!(
        "firmware build {}, ILM {} bytes, DLM {} bytes",
        h.build_time_str(),
        h.ilm_len,
        h.dlm_len
    );
    if !h.is_published_for(d.model) {
        log::warn!(
            "this is not the firmware published for dongle {:04x} (expected build {}): \
             run xdongle-fetch-firmware --all (or ./scripts/fetch-firmware.sh) if the dongle misbehaves",
            d.model.product_id,
            d.model.firmware_build
        );
    }
}

fn read_firmware(d: &DongleInfo, override_path: Option<&Path>) -> anyhow::Result<Vec<u8>> {
    let candidates = firmware::search_paths(d.model, override_path);
    let path = firmware::find_existing(&candidates).ok_or_else(|| {
        Unavailable(format!(
            "no firmware found for dongle {:04x}: run xdongle-fetch-firmware --all (or ./scripts/fetch-firmware.sh) \
             or pass --firmware <file>",
            d.model.product_id
        ))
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
            // No new address: maybe only the handle was invalidated, or the
            // chip hung (then the next read times out: Unresponsive).
            log::info!("the dongle did not re-enumerate: reopening it as is");
            return dongles
                .into_iter()
                .find(same_port)
                .ok_or(UsbError::NotFound);
        }
        thread::sleep(REENUM_POLL);
    }
}

/// Init errors worth a new attempt: the chip did not answer in time.
fn retryable(e: &Mt76Error) -> bool {
    matches!(e, Mt76Error::Timeout(_) | Mt76Error::Usb(UsbError::Timeout))
}

/// Turn an init error into a message with a hint for the user. A chip that
/// times out gives [`Unavailable`]: systemd must not restart the service and
/// hammer it again (B01).
fn explain(e: Mt76Error) -> anyhow::Error {
    let hint = match &e {
        Mt76Error::Usb(UsbError::PermissionDenied) => {
            "run as root (`sudo xdongled`), or let the installed service do it \
             (xdongle package or scripts/install.sh)"
                .to_owned()
        }
        Mt76Error::Usb(UsbError::Busy) => {
            "another program uses the dongle (another xdongled, xow, xone?)".to_owned()
        }
        Mt76Error::Usb(UsbError::NotFound | UsbError::Disconnected) => {
            format!("the dongle disappeared; unplug and replug it; {GUARD_HINT}")
        }
        Mt76Error::Unresponsive => POWER_CYCLE_HINT.to_owned(),
        Mt76Error::Timeout(_) | Mt76Error::Usb(UsbError::Timeout) => {
            format!("{POWER_CYCLE_HINT}; {GUARD_HINT}")
        }
        _ => String::new(),
    };
    let msg = if hint.is_empty() {
        format!("dongle initialisation failed: {e}")
    } else {
        format!("dongle initialisation failed: {e}\nhint: {hint}")
    };
    if gives_up(&e) {
        Unavailable(msg).into()
    } else {
        anyhow!(msg)
    }
}

/// Init errors after which the service must stop for good.
fn gives_up(e: &Mt76Error) -> bool {
    retryable(e) || matches!(e, Mt76Error::Unresponsive)
}

#[cfg(test)]
mod tests;
