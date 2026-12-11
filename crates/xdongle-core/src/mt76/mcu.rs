//! MCU commands sent on the bulk OUT endpoint, with optional wait for the
//! response on the event endpoint.
//!
//! From xone (`__xone_mt76_send_command` and the command helpers,
//! `transport/mt76.c`, GPL-2.0-or-later): the MCU has no flow control, so
//! during initialisation every command carries a sequence number and the next
//! one is only sent once the MCU answered. If an answer is missing, waiting is
//! disabled for the rest of the sequence (as xone does).

use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use super::message::{RxInfo, command_info, event};
use super::{Mt76, Result, regs};
use crate::usb::{BulkIn, UsbError, UsbTransport};

/// Maximum wait for a command response (xone: 1000 ms).
pub const RESPONSE_TIMEOUT: Duration = Duration::from_millis(1000);

/// Dongle LED modes (`LED_MODE_OP`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum LedMode {
    /// Blinking (pairing).
    Blink = 0x00,
    /// Steady (at least one controller).
    On = 0x01,
    /// Off.
    Off = 0x02,
}

/// Channel bandwidth.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Bandwidth {
    /// 20 MHz.
    Bw20 = 0,
    /// 40 MHz.
    Bw40 = 1,
    /// 80 MHz.
    Bw80 = 2,
}

/// A radio channel and its settings (xone `struct xone_mt76_channel`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Channel {
    /// Channel number.
    pub index: u8,
    /// Sub-band used to pick the power offset.
    pub band: u8,
    /// Bandwidth.
    pub bandwidth: Bandwidth,
    /// 5 GHz calibration group (power table).
    pub group: u8,
    /// Scan flag of `SWITCH_CHANNEL_OP` (purpose unknown).
    pub scan: bool,
    /// TX power (0.5 dB steps), read from EFUSE.
    pub power: u8,
}

/// Hands command responses from the event endpoint reader to the thread
/// waiting for them, once the endpoint is read continuously (after init).
/// Same role as xone's `resp_seq` + `resp_wait`.
#[derive(Debug, Default)]
pub struct ResponseSignal {
    /// Sequence number of the last response (0 = none since the reset).
    seq: Mutex<u8>,
    cond: Condvar,
}

impl ResponseSignal {
    /// New signal, no response yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// Called by the event endpoint reader for every command response.
    pub fn notify(&self, seq: u8) {
        *self.seq.lock().unwrap_or_else(PoisonError::into_inner) = seq;
        self.cond.notify_all();
    }

    fn reset(&self) {
        *self.seq.lock().unwrap_or_else(PoisonError::into_inner) = 0;
    }

    /// Wait until the response to `seq` arrives; `false` on timeout.
    fn wait(&self, seq: u8, timeout: Duration) -> bool {
        let guard = self.seq.lock().unwrap_or_else(PoisonError::into_inner);
        let (guard, _) = self
            .cond
            .wait_timeout_while(guard, timeout, |s| *s != seq)
            .unwrap_or_else(PoisonError::into_inner);
        *guard == seq
    }
}

impl<T: UsbTransport> Mt76<T> {
    /// Send an MCU command made of `parts`. Waits for the response when
    /// `wait` is set and response waiting is enabled.
    pub(super) fn command_parts(&mut self, cmd: u8, parts: &[&[u8]], wait: bool) -> Result<()> {
        let seq = if wait && cmd != regs::cmd::PACKET_TX && self.wait_resp {
            // 4-bit sequence number, 0 means "no response".
            self.seq = self.seq % 15 + 1;
            self.seq
        } else {
            0
        };
        self.msg.begin();
        for p in parts {
            self.msg.put(p);
        }
        let data = self.msg.finish(command_info(cmd, seq));
        if seq != 0
            && let Some(signal) = &self.responses
        {
            signal.reset();
        }
        self.usb.bulk_out(data)?;
        if seq != 0 && !self.wait_response(seq)? {
            log::warn!("no response to MCU command {cmd}, not waiting anymore");
            self.wait_resp = false;
            self.missed_resp = true;
        }
        Ok(())
    }

    /// Send an MCU command, waiting for its response if enabled.
    pub(super) fn command(&mut self, cmd: u8, payload: &[u8]) -> Result<()> {
        self.command_parts(cmd, &[payload], true)
    }

    /// Read the event endpoint until the response to `seq` arrives.
    /// Returns `false` on timeout. Other messages are dropped (logged).
    fn wait_response(&mut self, seq: u8) -> Result<bool> {
        if let Some(signal) = &self.responses {
            return Ok(signal.wait(seq, RESPONSE_TIMEOUT));
        }
        let deadline = Instant::now() + RESPONSE_TIMEOUT;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Ok(false);
            }
            let n = match self.usb.bulk_in(BulkIn::Event, &mut self.resp, remaining) {
                Ok(n) => n,
                Err(UsbError::Timeout) => return Ok(false),
                Err(e) => return Err(e.into()),
            };
            let Some(info) = RxInfo::parse(&self.resp[..n]) else {
                continue;
            };
            if info.is_command_response() {
                if info.evt != event::CMD_DONE {
                    log::debug!("MCU response {}: event {}", info.seq, info.evt);
                }
                if info.seq == seq {
                    return Ok(true);
                }
            } else {
                log::trace!(
                    "dropped message while waiting (port {}, event {:#04x})",
                    info.port,
                    info.evt
                );
            }
        }
    }

    /// Once the event endpoint is read continuously by another thread
    /// (after init), commands wait for their responses through `signal`,
    /// which that reader feeds. Waiting is re-enabled unless a response was
    /// already missed (xone keeps waiting at runtime as well).
    pub fn attach_responses(&mut self, signal: Arc<ResponseSignal>) {
        self.responses = Some(signal);
        self.wait_resp = !self.missed_resp;
    }

    /// Enable or disable waiting for command responses.
    pub fn set_wait_responses(&mut self, wait: bool) {
        self.wait_resp = wait;
    }

    /// Whether a command response was missed since the driver was created.
    /// With Microsoft's firmware every command is answered: a miss hints at
    /// an unresponsive MCU or a foreign firmware.
    pub fn missed_response(&self) -> bool {
        self.missed_resp
    }

    /// Whether commands still wait for responses.
    pub fn waits_responses(&self) -> bool {
        self.wait_resp
    }

    /// `FUN_SET_OP`. `Q_SELECT` selects where responses go, so it never
    /// waits for one (like mt76).
    pub fn select_function(&mut self, func: u32, value: u32) -> Result<()> {
        self.command_parts(
            regs::cmd::FUN_SET_OP,
            &[&func.to_le_bytes(), &value.to_le_bytes()],
            func != regs::FUNC_Q_SELECT,
        )
    }

    /// `POWER_SAVING_OP` ([`regs::RADIO_ON`] / [`regs::RADIO_OFF`]).
    pub fn set_power_mode(&mut self, mode: u32) -> Result<()> {
        self.command(regs::cmd::POWER_SAVING_OP, &mode.to_le_bytes())
    }

    /// `LOAD_CR`.
    pub fn load_cr(&mut self, mode: u8) -> Result<()> {
        self.command(regs::cmd::LOAD_CR, &[mode, 0, 0, 0])
    }

    /// `BURST_WRITE`: write `data` to chip memory at `addr`.
    pub fn burst_write(&mut self, addr: u32, data: &[u8]) -> Result<()> {
        let idx = (addr + regs::MCU_MEMMAP_WLAN).to_le_bytes();
        self.command_parts(regs::cmd::BURST_WRITE, &[&idx, data], true)
    }

    /// Command of Microsoft's firmware (sent as `INIT_GAIN_OP`).
    pub fn ms_command(&mut self, id: u32, data: &[u8]) -> Result<()> {
        self.command_parts(regs::cmd::INIT_GAIN_OP, &[&id.to_le_bytes(), data], true)
    }

    /// `LED_MODE_OP`.
    pub fn set_led_mode(&mut self, mode: LedMode) -> Result<()> {
        self.command(regs::cmd::LED_MODE_OP, &(mode as u32).to_le_bytes())
    }

    /// `SWITCH_CHANNEL_OP` (xone `struct xone_mt76_msg_switch_channel`).
    pub fn switch_channel(&mut self, chan: &Channel) -> Result<()> {
        let mut msg = [0u8; 20];
        msg[0] = chan.index;
        // Select TX and RX stream 1.
        msg[4..6].copy_from_slice(&0x0101u16.to_le_bytes());
        msg[16] = chan.bandwidth as u8;
        msg[17] = chan.power;
        msg[18] = u8::from(chan.scan);
        self.command(regs::cmd::SWITCH_CHANNEL_OP, &msg)
    }

    /// `CALIBRATION_OP`.
    pub fn calibrate(&mut self, calibration: u32, value: u32) -> Result<()> {
        self.command_parts(
            regs::cmd::CALIBRATION_OP,
            &[&calibration.to_le_bytes(), &value.to_le_bytes()],
            true,
        )
    }

    /// `WOW_FEATURE` traffic routing.
    pub fn set_wow_traffic(&mut self, traffic: u8) -> Result<()> {
        self.command_parts(
            regs::cmd::WOW_FEATURE,
            &[&regs::WOW_TRAFFIC.to_le_bytes(), &[traffic]],
            true,
        )
    }

    /// `WOW_FEATURE` enable/disable on `channel`.
    pub fn set_wow_enable(&mut self, enable: bool, channel: u8) -> Result<()> {
        self.command_parts(
            regs::cmd::WOW_FEATURE,
            &[
                &regs::WOW_ENABLE.to_le_bytes(),
                &[u8::from(enable), channel],
            ],
            true,
        )
    }
}

#[cfg(test)]
mod tests;
