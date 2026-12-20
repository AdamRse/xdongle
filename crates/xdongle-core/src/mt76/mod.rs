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
pub mod client;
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
    /// The chip stopped answering USB transfers (hung MCU): only a power
    /// cycle of the dongle (unplug and replug) brings it back.
    #[error("the dongle does not answer")]
    Unresponsive,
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
mod tests;
