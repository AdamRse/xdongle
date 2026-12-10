//! MT76 (MT7612U) layer of the dongle: registers, EFUSE, MCU commands,
//! firmware upload and radio initialisation.
//!
//! Everything goes through [`UsbTransport`], so the whole sequence can be
//! checked against [`crate::usb::mock::MockTransport`].
//!
//! Logic follows xone (`transport/mt76.c`, GPL-2.0-or-later,
//! <https://github.com/dlundqvist/xone>) and xow (`dongle/mt76.cpp`,
//! GPL-2.0-or-later). See `.docs/PROTOCOL.md` §1-§3.

use std::sync::Arc;
use std::time::Duration;

use crate::usb::{BulkIn, UsbError, UsbTransport};

mod boot;
mod client;
mod mcu;
pub mod message;
pub mod radio;
pub mod regs;
#[cfg(test)]
#[allow(dead_code)] // helpers shared by several test modules
pub(crate) mod testing;

pub use boot::{FIRMWARE_RESET_DELAY, FIRMWARE_START_DELAY, FirmwareStart, bring_up};
pub use client::MAX_CLIENT_DATA;
pub use mcu::{Bandwidth, Channel, LedMode, RESPONSE_TIMEOUT, ResponseSignal};

use message::MessageBuf;
use regs::{CFG, vend};

/// Attempts of a register poll (xone `XONE_MT_POLL_RETRIES`).
const POLL_RETRIES: usize = 50;
/// Delay between two polls (xone: 10-20 ms).
const POLL_DELAY: Duration = Duration::from_millis(10);

/// Errors of the MT76 layer.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Mt76Error {
    /// USB failure.
    #[error(transparent)]
    Usb(#[from] UsbError),
    /// A register read returned fewer than 4 bytes.
    #[error("short read of register {addr:#06x}: {got} bytes")]
    ShortRead {
        /// Register address (without the CFG flag).
        addr: u32,
        /// Bytes received.
        got: usize,
    },
    /// The chip did not reach the expected state in time.
    #[error("timed out waiting for {0}")]
    Timeout(&'static str),
    /// Invalid argument passed by the caller.
    #[error("invalid argument: {0}")]
    InvalidArgument(&'static str),
}

/// Result of the MT76 layer.
pub type Result<T> = std::result::Result<T, Mt76Error>;

/// Driver of the MT76 chip of one dongle.
pub struct Mt76<T: UsbTransport> {
    usb: T,
    /// Outgoing message buffer, reused for every command.
    msg: MessageBuf,
    /// Event endpoint buffer used while waiting for command responses.
    resp: Vec<u8>,
    /// Last command sequence number (1..15).
    seq: u8,
    /// Wait for a response after each command (during initialisation).
    wait_resp: bool,
    /// A command response was missed (MCU unresponsive or foreign firmware).
    missed_resp: bool,
    /// Responses forwarded by the event endpoint reader (after init).
    responses: Option<Arc<ResponseSignal>>,
    /// Sleep function (replaced in tests).
    sleep: fn(Duration),
    /// Radio MAC address.
    address: [u8; 6],
    /// Channels with their EFUSE power.
    channels: [Channel; radio::NUM_CHANNELS],
    /// Index of the selected channel in `channels`.
    channel: Option<usize>,
}

impl<T: UsbTransport> Mt76<T> {
    /// Wrap an opened transport.
    pub fn new(usb: T) -> Self {
        Self {
            usb,
            msg: MessageBuf::with_capacity(regs::FW_CHUNK_SIZE),
            resp: vec![0; BulkIn::Event.transfer_len()],
            seq: 0,
            wait_resp: false,
            missed_resp: false,
            responses: None,
            sleep: std::thread::sleep,
            address: [0; 6],
            channels: radio::CHANNELS,
            channel: None,
        }
    }

    /// Replace the sleep function (tests run without real delays).
    #[doc(hidden)]
    pub fn set_sleep(&mut self, sleep: fn(Duration)) {
        self.sleep = sleep;
    }

    /// Set the radio address without the init sequence.
    #[cfg(test)]
    pub(crate) fn set_address(&mut self, address: [u8; 6]) {
        self.address = address;
    }

    /// Underlying transport.
    pub fn transport(&self) -> &T {
        &self.usb
    }

    /// Consume the driver and return the transport.
    pub fn into_transport(self) -> T {
        self.usb
    }

    fn sleep(&self, d: Duration) {
        (self.sleep)(d);
    }

    /// Read a 32-bit register. Add [`regs::CFG`] to `addr` for CFG registers.
    pub fn read_reg(&self, addr: u32) -> Result<u32> {
        let (req, addr) = split(addr, vend::READ_CFG, vend::MULTI_READ);
        let mut buf = [0u8; 4];
        let got = self
            .usb
            .control_in(req, (addr >> 16) as u16, addr as u16, &mut buf)?;
        if got != buf.len() {
            return Err(Mt76Error::ShortRead { addr, got });
        }
        Ok(u32::from_le_bytes(buf))
    }

    /// Write a 32-bit register. Add [`regs::CFG`] to `addr` for CFG registers.
    pub fn write_reg(&self, addr: u32, value: u32) -> Result<()> {
        let (req, addr) = split(addr, vend::WRITE_CFG, vend::MULTI_WRITE);
        self.usb
            .control_out(req, (addr >> 16) as u16, addr as u16, &value.to_le_bytes())?;
        Ok(())
    }

    /// Poll `addr` until `(value & mask) == expected`. Returns `false` after
    /// [`POLL_RETRIES`] attempts.
    pub fn poll(&self, addr: u32, mask: u32, expected: u32) -> Result<bool> {
        for _ in 0..POLL_RETRIES {
            if self.read_reg(addr)? & mask == expected {
                return Ok(true);
            }
            self.sleep(POLL_DELAY);
        }
        Ok(false)
    }

    /// Read `out.len()` (≤ 16) bytes of EFUSE at `addr`
    /// (xone `xone_mt76_read_efuse`).
    pub fn read_efuse(&self, addr: u16, out: &mut [u8]) -> Result<()> {
        if out.len() > 16 {
            return Err(Mt76Error::InvalidArgument(
                "EFUSE read longer than 16 bytes",
            ));
        }
        let mut ctrl = self.read_reg(regs::EFUSE_CTRL)?;
        ctrl &= !(regs::EFUSE_CTRL_AIN | regs::EFUSE_CTRL_MODE);
        ctrl |= regs::EFUSE_CTRL_KICK;
        ctrl |= (u32::from(addr & !0x0f) << 16) & regs::EFUSE_CTRL_AIN;
        // Mode 0 = MT_EE_READ.
        self.write_reg(regs::EFUSE_CTRL, ctrl)?;
        if !self.poll(regs::EFUSE_CTRL, regs::EFUSE_CTRL_KICK, 0)? {
            return Err(Mt76Error::Timeout("EFUSE read"));
        }
        // Block data offset, multiple of 32 bits.
        let base = u32::from(addr & 0x0c);
        for (i, chunk) in out.chunks_mut(4).enumerate() {
            let value = self.read_reg(regs::EFUSE_DATA_BASE + base + (i as u32) * 4)?;
            chunk.copy_from_slice(&value.to_le_bytes()[..chunk.len()]);
        }
        Ok(())
    }
}

/// Pick the vendor request for `addr` and strip the CFG flag.
fn split(addr: u32, cfg_req: u8, multi_req: u8) -> (u8, u32) {
    if addr & CFG != 0 {
        (cfg_req, addr & !CFG)
    } else {
        (multi_req, addr)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::usb::mock::{MockTransport, Op};

    fn no_sleep(_: Duration) {}

    fn mt() -> (Arc<MockTransport>, Mt76<Arc<MockTransport>>) {
        let m = Arc::new(MockTransport::new());
        let mut mt = Mt76::new(Arc::clone(&m));
        mt.set_sleep(no_sleep);
        (m, mt)
    }

    #[test]
    fn register_access_uses_cfg_or_multi_requests() {
        let (m, mt) = mt();
        m.push_control_in(Ok(vec![0x78, 0x56, 0x34, 0x12]));
        assert_eq!(mt.read_reg(regs::FCE_DMA_ADDR | CFG).unwrap(), 0x1234_5678);
        mt.write_reg(regs::MAC_SYS_CTRL, 0x0c).unwrap();
        mt.write_reg(regs::USB_U3DMA_CFG | CFG, 1).unwrap();
        mt.read_reg(0x0001_0148).unwrap();
        assert_eq!(
            m.take_ops(),
            [
                Op::ControlIn {
                    request: 0x47,
                    value: 0,
                    index: 0x0230,
                    len: 4
                },
                Op::ControlOut {
                    request: 0x06,
                    value: 0,
                    index: 0x1004,
                    data: vec![0x0c, 0, 0, 0]
                },
                Op::ControlOut {
                    request: 0x46,
                    value: 0,
                    index: 0x9018,
                    data: vec![1, 0, 0, 0]
                },
                Op::ControlIn {
                    request: 0x07,
                    value: 0x0001,
                    index: 0x0148,
                    len: 4
                },
            ]
        );
    }

    #[test]
    fn short_read_is_an_error() {
        let (m, mt) = mt();
        m.push_control_in(Ok(vec![1, 2]));
        assert_eq!(
            mt.read_reg(regs::MAC_SYS_CTRL),
            Err(Mt76Error::ShortRead {
                addr: 0x1004,
                got: 2
            })
        );
    }

    #[test]
    fn poll_gives_up_after_retries() {
        let (m, mt) = mt();
        m.push_control_in(Ok(vec![0, 0, 0, 0]));
        m.push_control_in(Ok(vec![1, 0, 0, 0]));
        assert!(mt.poll(regs::FCE_DMA_ADDR | CFG, 1, 1).unwrap());
        assert_eq!(m.take_ops().len(), 2);
        assert!(!mt.poll(regs::FCE_DMA_ADDR | CFG, 1, 1).unwrap());
        assert_eq!(m.take_ops().len(), POLL_RETRIES);
    }

    #[test]
    fn efuse_read_kicks_then_reads_block() {
        let (m, mt) = mt();
        // EFUSE_CTRL initial value with stale AIN/MODE bits.
        m.push_control_in(Ok(0x03ff_00c0u32.to_le_bytes().to_vec()));
        // Poll: KICK cleared.
        m.push_control_in(Ok(vec![0, 0, 0, 0]));
        m.push_control_in(Ok(vec![0x00, 0x00, 0x62, 0x45]));
        m.push_control_in(Ok(vec![0xb4, 0xf2, 0x8d, 0xfc]));
        let mut mac = [0u8; 6];
        mt.read_efuse(regs::efuse::MAC_ADDR, &mut mac).unwrap();
        assert_eq!(mac, [0x00, 0x00, 0x62, 0x45, 0xb4, 0xf2]);
        let ops = m.take_ops();
        assert_eq!(
            ops[1],
            Op::ControlOut {
                request: 0x06,
                value: 0,
                index: 0x0024,
                data: regs::EFUSE_CTRL_KICK.to_le_bytes().to_vec()
            }
        );
        // Data registers at EFUSE_DATA_BASE + (0x04 & 0x0c) = 0x2c, then 0x30.
        assert!(matches!(ops[3], Op::ControlIn { index: 0x002c, .. }));
        assert!(matches!(ops[4], Op::ControlIn { index: 0x0030, .. }));

        // Block address goes to AIN.
        m.push_control_in(Ok(vec![0; 4]));
        let mut trim = [0u8; 4];
        mt.read_efuse(regs::efuse::XTAL_TRIM_2, &mut trim).unwrap();
        let ops = m.take_ops();
        assert_eq!(
            ops[1],
            Op::ControlOut {
                request: 0x06,
                value: 0,
                index: 0x0024,
                data: (regs::EFUSE_CTRL_KICK | (0x90 << 16))
                    .to_le_bytes()
                    .to_vec()
            }
        );
        assert!(matches!(ops[3], Op::ControlIn { index: 0x0034, .. }));
    }

    #[test]
    fn efuse_timeout_and_bad_length() {
        let (m, mt) = mt();
        m.set_control_in_handler(Box::new(|_, _, _| {
            Some(Ok(regs::EFUSE_CTRL_KICK.to_le_bytes().to_vec()))
        }));
        let mut b = [0u8; 4];
        assert_eq!(
            mt.read_efuse(0, &mut b),
            Err(Mt76Error::Timeout("EFUSE read"))
        );
        let mut big = [0u8; 17];
        assert!(matches!(
            mt.read_efuse(0, &mut big),
            Err(Mt76Error::InvalidArgument(_))
        ));
    }
}
