//! Firmware upload and start.
//!
//! Upload from xone (`xone_mt76_send_firmware`, `xone_mt76_load_firmware`,
//! `transport/mt76.c`, GPL-2.0-or-later). Reset of an already running
//! firmware from xow (`Mt76::loadFirmware`, `dongle/mt76.cpp`,
//! GPL-2.0-or-later): reset the IVB then upload again. xone only restarts the
//! resident firmware, which is wrong when `mt76x2u` loaded MediaTek's generic
//! firmware first (see `.docs/PROTOCOL.md` §2).

use std::time::Duration;

use super::message::command_info;
use super::{Mt76, Mt76Error, Result, regs};
use crate::firmware::Firmware;
use crate::usb::{UsbError, UsbTransport};

/// Delay after the firmware start: the chip briefly drops off the USB bus
/// (xone: 500 ms).
pub const FIRMWARE_START_DELAY: Duration = Duration::from_millis(500);

/// Delay after the firmware reset before touching MAC registers (mainline
/// mt76x2u: 5-10 ms; doubled for margin).
pub const FIRMWARE_RESET_DELAY: Duration = Duration::from_millis(20);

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
        mt.wait_firmware_started()?;
    }
    mt.init_radio()?;
    Ok(mt)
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
    pub fn load_firmware(&mut self, fw: &Firmware<'_>) -> Result<FirmwareStart> {
        if self.firmware_running()? {
            log::info!("a firmware is already running: resetting it");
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
        self.sleep(FIRMWARE_START_DELAY);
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
mod tests {
    use super::*;
    use crate::mt76::testing::FakeChip;
    use crate::usb::mock::Op;

    /// Synthetic image: ILM spans two chunks, DLM needs padding.
    fn image() -> Vec<u8> {
        let ilm = regs::FW_CHUNK_SIZE + 100;
        let dlm = 10;
        let mut v = vec![0u8; 32];
        v[0..4].copy_from_slice(&(ilm as u32).to_le_bytes());
        v[4..8].copy_from_slice(&(dlm as u32).to_le_bytes());
        v[16..32].copy_from_slice(b"201509162123____");
        v.extend((0..ilm).map(|i| i as u8));
        v.extend(std::iter::repeat_n(0xaa, dlm));
        v
    }

    fn cfg_writes(ops: &[Op], index: u16) -> Vec<u32> {
        ops.iter()
            .filter_map(|op| match op {
                Op::ControlOut {
                    request: regs::vend::WRITE_CFG,
                    index: i,
                    data,
                    ..
                } if *i == index => Some(u32::from_le_bytes([data[0], data[1], data[2], data[3]])),
                _ => None,
            })
            .collect()
    }

    fn dev_modes(ops: &[Op]) -> Vec<u16> {
        ops.iter()
            .filter_map(|op| match op {
                Op::ControlOut {
                    request: regs::vend::DEV_MODE,
                    value,
                    ..
                } => Some(*value),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn uploads_chunks_and_starts_firmware() {
        let data = image();
        let fw = Firmware::parse(&data).unwrap();
        let chip = FakeChip::new();
        chip.set_cfg(regs::RF_PATCH, 0x0008_0001);
        let mut mt = chip.mt76();
        assert_eq!(mt.load_firmware(&fw).unwrap(), FirmwareStart::Running);

        let ops = chip.mock.take_ops();
        // DMA addresses: ILM chunks, DLM, then cleared.
        assert_eq!(
            cfg_writes(&ops, 0x0230),
            [0x080000, 0x080000 + 0x3800, 0x110800, 0]
        );
        // Padded lengths << 16 (DLM 10 -> 12).
        assert_eq!(
            cfg_writes(&ops, 0x0234),
            [0x3800 << 16, 100 << 16, 12 << 16]
        );
        // RF patch cleared bit 19, kept the rest.
        assert_eq!(cfg_writes(&ops, 0x0130), [0x0000_0001]);
        // No reset, only IVB load.
        assert_eq!(dev_modes(&ops), [regs::DEV_MODE_LOAD_IVB]);

        let chunks: Vec<&Vec<u8>> = ops
            .iter()
            .filter_map(|op| match op {
                Op::BulkOut(d) => Some(d),
                _ => None,
            })
            .collect();
        assert_eq!(chunks.len(), 3);
        // info: TYPE=cmd, port CPU_TX, cmd 0, seq 0, padded length.
        assert_eq!(&chunks[0][..4], &[0x00, 0x38, 0x00, 0x50]);
        assert_eq!(&chunks[0][4..8], &[0, 1, 2, 3]);
        assert_eq!(chunks[0].len(), 4 + 0x3800 + 4);
        assert_eq!(&chunks[2][..4], &[12, 0, 0, 0x50]);
        assert_eq!(
            &chunks[2][4..],
            &[
                0xaa, 0xaa, 0xaa, 0xaa, 0xaa, 0xaa, 0xaa, 0xaa, 0xaa, 0xaa, 0, 0, 0, 0, 0, 0
            ]
        );
        // DMA config written first.
        assert_eq!(
            ops[1],
            Op::ControlOut {
                request: regs::vend::WRITE_CFG,
                value: 0,
                index: 0x9018,
                data: (0x00c0_0000u32).to_le_bytes().to_vec()
            }
        );
    }

    #[test]
    fn resets_running_firmware_then_uploads() {
        let data = image();
        let fw = Firmware::parse(&data).unwrap();
        let chip = FakeChip::new();
        // E.g. MediaTek firmware left by mt76x2u.
        chip.set_cfg(regs::FCE_DMA_ADDR, 0x01);
        let mut mt = chip.mt76();
        assert_eq!(mt.load_firmware(&fw).unwrap(), FirmwareStart::Running);
        let ops = chip.mock.take_ops();
        assert_eq!(
            dev_modes(&ops),
            [regs::DEV_MODE_RESET_IVB, regs::DEV_MODE_LOAD_IVB]
        );
        // RF patch applied before the reset and before the start.
        assert_eq!(cfg_writes(&ops, 0x0130).len(), 2);
        assert_eq!(cfg_writes(&ops, 0x0234).len(), 3);
    }

    thread_local! {
        static SLEEPS: std::cell::RefCell<Vec<Duration>> = const { std::cell::RefCell::new(Vec::new()) };
    }

    fn record_sleep(d: Duration) {
        SLEEPS.with(|s| s.borrow_mut().push(d));
    }

    #[test]
    fn waits_after_reset_before_mac_writes() {
        let data = image();
        let fw = Firmware::parse(&data).unwrap();
        let chip = FakeChip::new();
        chip.set_cfg(regs::FCE_DMA_ADDR, 0x01);
        let mut mt = chip.mt76();
        mt.set_sleep(record_sleep);
        SLEEPS.with(|s| s.borrow_mut().clear());
        mt.load_firmware(&fw).unwrap();
        let sleeps = SLEEPS.with(|s| s.borrow().clone());
        assert_eq!(sleeps.first(), Some(&FIRMWARE_RESET_DELAY));
        // The delay comes before the first MULTI_WRITE (FCE_PSE_CTRL).
        let ops = chip.mock.ops();
        let reset = ops
            .iter()
            .position(|op| {
                matches!(
                    op,
                    Op::ControlOut {
                        request: regs::vend::DEV_MODE,
                        ..
                    }
                )
            })
            .unwrap();
        let first_mac = ops
            .iter()
            .position(|op| {
                matches!(
                    op,
                    Op::ControlOut {
                        request: regs::vend::MULTI_WRITE,
                        ..
                    }
                )
            })
            .unwrap();
        assert!(reset < first_mac);
    }

    #[test]
    fn reports_disconnect_after_start() {
        let data = image();
        let fw = Firmware::parse(&data).unwrap();
        let chip = FakeChip::new();
        chip.set_disconnect_after_ivb(true);
        let mut mt = chip.mt76();
        assert_eq!(mt.load_firmware(&fw).unwrap(), FirmwareStart::Disconnected);
    }

    #[test]
    fn start_timeout() {
        let chip = FakeChip::new();
        let mt = chip.mt76();
        assert_eq!(
            mt.wait_firmware_started(),
            Err(Mt76Error::Timeout("firmware start"))
        );
        chip.set_cfg(regs::FCE_DMA_ADDR, 0x01);
        assert_eq!(mt.wait_firmware_started(), Ok(()));
    }

    fn no_sleep(_: Duration) {}

    #[test]
    fn bring_up_reopens_after_disconnect() {
        let data = image();
        let fw = Firmware::parse(&data).unwrap();
        let first = FakeChip::new();
        first.set_disconnect_after_ivb(true);
        // Re-enumerated device: firmware already started.
        let second = FakeChip::new();
        second.set_cfg(regs::FCE_DMA_ADDR, 0x01);
        let mut calls = Vec::new();
        let mut open = |reconnect: bool| {
            calls.push(reconnect);
            Ok(std::sync::Arc::clone(if reconnect {
                &second.mock
            } else {
                &first.mock
            }))
        };
        let mt = bring_up_with(&mut open, &fw, no_sleep).unwrap();
        assert_eq!(calls, [false, true]);
        assert!(!mt.missed_response());
        // The radio was initialised on the reopened device only.
        assert!(!second.mock.ops().iter().any(|op| matches!(
            op,
            Op::ControlOut {
                request: regs::vend::DEV_MODE,
                ..
            }
        )));
        assert!(second.mock.ops().len() > 300);
    }

    #[test]
    fn bring_up_without_disconnect_opens_once() {
        let data = image();
        let fw = Firmware::parse(&data).unwrap();
        let chip = FakeChip::new();
        let mut calls = 0;
        let mut open = |_| {
            calls += 1;
            Ok(std::sync::Arc::clone(&chip.mock))
        };
        bring_up_with(&mut open, &fw, no_sleep).unwrap();
        assert_eq!(calls, 1);
    }

    #[test]
    fn bring_up_propagates_open_errors() {
        let data = image();
        let fw = Firmware::parse(&data).unwrap();
        let mut open = |_| -> std::result::Result<
            std::sync::Arc<crate::usb::mock::MockTransport>,
            UsbError,
        > { Err(UsbError::PermissionDenied) };
        assert_eq!(
            bring_up_with(&mut open, &fw, no_sleep).err(),
            Some(Mt76Error::Usb(UsbError::PermissionDenied))
        );
    }

    #[test]
    fn dma_timeout_aborts_upload() {
        let data = image();
        let fw = Firmware::parse(&data).unwrap();
        let chip = FakeChip::new();
        let mut mt = chip.mt76();
        // The fake answers DMA_LEN with the completion bit; break it.
        chip.mock
            .set_control_in_handler(Box::new(|_, _, _| Some(Ok(vec![0; 4]))));
        assert_eq!(
            mt.load_firmware(&fw),
            Err(Mt76Error::Timeout("firmware chunk DMA"))
        );
    }
}
