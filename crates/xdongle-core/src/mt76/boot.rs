//! Firmware upload and start.
//!
//! Upload from xone (`xone_mt76_send_firmware`, `xone_mt76_load_firmware`,
//! `transport/mt76.c`, GPL-2.0-or-later). Reset of an already running
//! firmware from xow (`Mt76::loadFirmware`, `dongle/mt76.cpp`,
//! GPL-2.0-or-later): reset the IVB then upload again. xone only restarts the
//! resident firmware, which is wrong when `mt76x2u` loaded MediaTek's generic
//! firmware first (see `.docs/PROTOCOL.md` §2). Quiesce before the reset and
//! keepalive reads after the start from xone (`xone_mt76_quiesce`,
//! `xone_mt76_wait_keepalive`, `transport/mt76.c`, GPL-2.0-or-later).

use std::time::{Duration, Instant};

use super::message::command_info;
use super::{Mt76, Mt76Error, Result, regs};
use crate::firmware::Firmware;
use crate::usb::{BulkIn, UsbError, UsbTransport};

/// Delay after the firmware start: the chip briefly drops off the USB bus
/// (xone: 500 ms).
pub const FIRMWARE_START_DELAY: Duration = Duration::from_millis(500);

/// Delay after the firmware reset before touching MAC registers (mainline
/// mt76x2u: 5-10 ms; doubled for margin).
pub const FIRMWARE_RESET_DELAY: Duration = Duration::from_millis(20);

/// Period of the keepalive reads during [`FIRMWARE_START_DELAY`]. xone: after
/// an idle gap of a few hundred ms (USB 2.0 LPM), the first access makes a
/// warm chip drop off the bus, in a loop; 10-20 ms gaps are fine.
const KEEPALIVE_PERIOD: Duration = Duration::from_millis(15);

/// Quiesce before a firmware reset (xone): settle time after stopping the
/// MAC, then drain of each IN endpoint with short reads, bounded in time.
const QUIESCE_SETTLE: Duration = Duration::from_millis(20);
const DRAIN_READ_TIMEOUT: Duration = Duration::from_millis(20);
const DRAIN_MAX: Duration = Duration::from_millis(250);

/// Outcome of [`Mt76::load_firmware`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FirmwareStart {
    /// The firmware runs and the transport is still usable.
    Running,
    /// The dongle dropped off the bus while starting the firmware: reopen
    /// it, then call [`Mt76::wait_firmware_started`] on the new transport.
    Disconnected,
}

/// Full start of a dongle: open it, upload and start the firmware, reopen
/// it if it dropped off the bus meanwhile, then initialise the radio.
///
/// `open(reconnect)` returns a transport; `reconnect` is `true` when the
/// dongle must be found again after re-enumeration.
pub fn bring_up<T, F>(mut open: F, fw: &Firmware<'_>) -> Result<Mt76<T>>
where
    T: UsbTransport,
    F: FnMut(bool) -> std::result::Result<T, UsbError>,
{
    bring_up_with(&mut open, fw, std::thread::sleep)
}

pub(super) fn bring_up_with<T, F>(
    open: &mut F,
    fw: &Firmware<'_>,
    sleep: fn(Duration),
) -> Result<Mt76<T>>
where
    T: UsbTransport,
    F: FnMut(bool) -> std::result::Result<T, UsbError>,
{
    let mut mt = Mt76::new(open(false)?);
    mt.set_sleep(sleep);
    if mt.load_firmware(fw)? == FirmwareStart::Disconnected {
        log::info!("dongle dropped off the bus while starting the firmware: reopening");
        drop(mt);
        mt = Mt76::new(open(true)?);
        mt.set_sleep(sleep);
        // A chip that no longer answers here hung instead of restarting:
        // hammering it makes things worse (B01, seen on hardware).
        mt.wait_firmware_started().map_err(unresponsive)?;
    }
    mt.init_radio()?;
    Ok(mt)
}

/// A transfer timeout means the chip stopped answering.
fn unresponsive(e: Mt76Error) -> Mt76Error {
    match e {
        Mt76Error::Usb(UsbError::Timeout) => Mt76Error::Unresponsive,
        other => other,
    }
}

/// Map an error seen after the firmware start: USB errors mean the chip is
/// re-enumerating.
fn usb_drop(e: Mt76Error) -> Result<FirmwareStart> {
    match e {
        Mt76Error::Usb(usb) => {
            log::debug!("USB error after firmware start ({usb}): assuming re-enumeration");
            Ok(FirmwareStart::Disconnected)
        }
        other => Err(other),
    }
}

impl<T: UsbTransport> Mt76<T> {
    /// Whether a firmware (any) is running: `FCE_DMA_ADDR` is non-zero.
    pub fn firmware_running(&self) -> Result<bool> {
        Ok(self.read_reg(regs::FCE_DMA_ADDR | regs::CFG)? != 0)
    }

    /// Upload and start Microsoft's firmware. A firmware already running
    /// (ours from a previous run, or MediaTek's from `mt76x2u`) is reset
    /// first, then replaced.
    /// A chip that does not answer the first register read is reported as
    /// [`Mt76Error::Unresponsive`].
    pub fn load_firmware(&mut self, fw: &Firmware<'_>) -> Result<FirmwareStart> {
        if self.firmware_running().map_err(unresponsive)? {
            log::info!("a firmware is already running: resetting it");
            self.quiesce()?;
            self.reset_firmware()?;
        }
        log::debug!(
            "uploading firmware (ILM {} bytes, DLM {} bytes, build {})",
            fw.ilm().len(),
            fw.dlm().len(),
            fw.header().build_time_str()
        );
        self.send_firmware(fw)?;
        self.write_reg(regs::FCE_DMA_ADDR | regs::CFG, 0)?;
        // Without the RF patch the radio stays silent (no beacon).
        self.apply_rf_patch()?;
        // The chip drops off the bus around the start: any USB error from
        // here on is reported as a disconnect so the caller reopens it (and
        // fails there if the dongle is really gone).
        if let Err(e) = self.dev_mode(regs::DEV_MODE_LOAD_IVB) {
            return usb_drop(e);
        }
        if let Err(e) = self.keepalive(FIRMWARE_START_DELAY) {
            return usb_drop(e);
        }
        match self.wait_firmware_started() {
            Ok(()) => Ok(FirmwareStart::Running),
            Err(e) => usb_drop(e),
        }
    }

    /// Wait until the firmware reports it is running (`FCE_DMA_ADDR` bit 0).
    pub fn wait_firmware_started(&self) -> Result<()> {
        if self.poll(regs::FCE_DMA_ADDR | regs::CFG, 0x01, 0x01)? {
            log::info!("firmware running");
            Ok(())
        } else {
            Err(Mt76Error::Timeout("firmware start"))
        }
    }

    /// Read `FCE_DMA_ADDR` every [`KEEPALIVE_PERIOD`] for about `total`,
    /// instead of an idle sleep (see [`KEEPALIVE_PERIOD`]).
    fn keepalive(&self, total: Duration) -> Result<()> {
        let rounds = total.as_millis() / KEEPALIVE_PERIOD.as_millis();
        for _ in 0..rounds {
            self.read_reg(regs::FCE_DMA_ADDR | regs::CFG)?;
            self.sleep(KEEPALIVE_PERIOD);
        }
        Ok(())
    }

    /// Stop the MAC and drain what the previous session left on the IN
    /// endpoints before resetting the firmware (xone `xone_mt76_quiesce`).
    fn quiesce(&self) -> Result<()> {
        self.write_reg(regs::MAC_SYS_CTRL, 0)?;
        self.sleep(QUIESCE_SETTLE);
        // Init time only: no allocation constraint here.
        let mut buf = vec![0u8; BulkIn::Wlan.transfer_len()];
        for ep in [BulkIn::Wlan, BulkIn::Event] {
            let deadline = Instant::now() + DRAIN_MAX;
            let mut drained = 0usize;
            while Instant::now() < deadline {
                match self.usb.bulk_in(ep, &mut buf, DRAIN_READ_TIMEOUT) {
                    Ok(n) => drained += n,
                    Err(UsbError::Timeout) => break,
                    Err(e) => return Err(e.into()),
                }
            }
            if drained > 0 {
                log::debug!("drained {drained} stale bytes from {ep:?}");
            }
        }
        Ok(())
    }

    fn dev_mode(&self, value: u16) -> Result<()> {
        self.usb.control_out(regs::vend::DEV_MODE, value, 0, &[])?;
        Ok(())
    }

    /// Power-on RF patch: clear bit 19 of `RF_PATCH` (CFG).
    fn apply_rf_patch(&self) -> Result<()> {
        let addr = regs::RF_PATCH | regs::CFG;
        let value = self.read_reg(addr)?;
        self.write_reg(addr, value & !(1 << 19))
    }

    /// xow reset: RF patch, reset IVB, wait for `FCE_DMA_ADDR` bit 31, then
    /// let the MCU settle: mainline mt76x2u waits 5-10 ms after the same
    /// vendor reset (`mt76x2u_mcu_load_firmware`, `mt76x2/usb_mcu.c`, ISC).
    /// Without it the first MAC register write stalls (seen on hardware after
    /// mt76x2u released the dongle).
    fn reset_firmware(&self) -> Result<()> {
        self.apply_rf_patch()?;
        self.dev_mode(regs::DEV_MODE_RESET_IVB)?;
        if !self.poll(regs::FCE_DMA_ADDR | regs::CFG, 0x8000_0000, 0x8000_0000)? {
            return Err(Mt76Error::Timeout("firmware reset"));
        }
        self.sleep(FIRMWARE_RESET_DELAY);
        Ok(())
    }

    fn send_firmware(&mut self, fw: &Firmware<'_>) -> Result<()> {
        // Configure DMA, enable FCE and packet DMA.
        self.write_reg(
            regs::USB_U3DMA_CFG | regs::CFG,
            regs::USB_DMA_CFG_TX_BULK_EN | regs::USB_DMA_CFG_RX_BULK_EN,
        )?;
        self.write_reg(regs::FCE_PSE_CTRL, 0x01)?;
        self.write_reg(regs::TX_CPU_FROM_FCE_BASE_PTR, 0x0040_0230)?;
        self.write_reg(regs::TX_CPU_FROM_FCE_MAX_COUNT, 0x01)?;
        self.write_reg(regs::TX_CPU_FROM_FCE_CPU_DESC_IDX, 0x01)?;
        self.write_reg(regs::FCE_PDMA_GLOBAL_CONF, 0x44)?;
        self.write_reg(regs::FCE_SKIP_FS, 0x03)?;

        self.send_firmware_part(regs::FW_ILM_OFFSET, fw.ilm())?;
        self.send_firmware_part(regs::FW_DLM_OFFSET, fw.dlm())
    }

    fn send_firmware_part(&mut self, offset: u32, data: &[u8]) -> Result<()> {
        let mut pos = 0u32;
        for chunk in data.chunks(regs::FW_CHUNK_SIZE) {
            // Chunk length fits in u32 (<= FW_CHUNK_SIZE).
            let padded = chunk.len().next_multiple_of(4) as u32;
            self.write_reg(regs::FCE_DMA_ADDR | regs::CFG, offset + pos)?;
            self.write_reg(regs::FCE_DMA_LEN | regs::CFG, padded << 16)?;
            let msg = self
                .msg
                .begin()
                .put(chunk)
                .finish(command_info(regs::cmd::PACKET_TX, 0));
            self.usb.bulk_out(msg)?;
            let complete = 0xc000_0000 | (padded << 16);
            if !self.poll(regs::FCE_DMA_LEN | regs::CFG, u32::MAX, complete)? {
                return Err(Mt76Error::Timeout("firmware chunk DMA"));
            }
            pos += padded;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
