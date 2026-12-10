//! Service mode: bring the dongle up, keep it running until SIGINT/SIGTERM,
//! then stop it cleanly.

use std::path::Path;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use crate::drain::Drain;
use anyhow::{Context, anyhow};
use signal_hook::consts::{SIGINT, SIGTERM};
use signal_hook::iterator::Signals;
use xdongle_core::firmware::{self, Firmware};
use xdongle_core::mt76::{self, LedMode, Mt76Error, radio::MacFmt};
use xdongle_core::usb::{self, DongleInfo, NusbTransport, UsbError};

/// LED blink signalling "dongle ready".
const READY_BLINK: Duration = Duration::from_secs(3);
/// Time left to the MCU to run the shutdown commands.
const SHUTDOWN_GRACE: Duration = Duration::from_millis(200);
/// Maximum wait for the dongle to come back after the firmware start.
const REENUM_TIMEOUT: Duration = Duration::from_secs(5);
const REENUM_POLL: Duration = Duration::from_millis(100);
/// Let the kernel finish probing the re-enumerated device before claiming it.
const REENUM_SETTLE: Duration = Duration::from_millis(200);

const GUARD_HINT: &str = "if this persists, the kernel Wi-Fi driver mt76x2u may be taking \
     the dongle back: run `sudo scripts/mt76x2u-guard.sh install`, then unplug and replug \
     the dongle";

/// Run the service until a stop signal.
pub fn run(firmware_override: Option<&Path>) -> anyhow::Result<()> {
    // Installed first: a stop request during init is honoured right after it,
    // with a clean shutdown.
    let mut signals =
        Signals::new([SIGINT, SIGTERM]).context("cannot install the signal handlers")?;

    let dongle = pick_dongle()?;
    let data = read_firmware(&dongle, firmware_override)?;
    let fw = Firmware::parse(&data)?;

    let mut current = dongle;
    let mut mt = mt76::bring_up(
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
    // processing commands.
    let drain = Drain::start(mt.transport()).context("cannot start the USB readers")?;

    if signals.pending().next().is_none() {
        mt.set_led_mode(LedMode::Blink)?;
        thread::sleep(READY_BLINK);
        mt.set_led_mode(LedMode::Off)?;
        log::info!(
            "dongle ready (address {}, channel {}); press Ctrl+C to stop",
            MacFmt(&mt.address()),
            mt.channel().map_or(0, |c| c.index)
        );
        if let Some(sig) = signals.forever().next() {
            log::info!("signal {sig} received, stopping");
        }
    } else {
        log::info!("stop requested during init, stopping");
    }

    if let Err(e) = mt.shutdown() {
        log::warn!("clean shutdown failed: {e}");
    }
    // Keep reading while the MCU runs the shutdown commands.
    thread::sleep(SHUTDOWN_GRACE);
    drain.stop();
    log::info!("dongle stopped");
    Ok(())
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
