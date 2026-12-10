//! Test support: a fake MT76 chip on top of [`MockTransport`].
//!
//! It emulates just enough of the hardware for the init sequences: register
//! storage, EFUSE reads, firmware DMA completion, firmware start/reset and
//! MCU command responses.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use super::{Mt76, regs};
use crate::usb::UsbError;
use crate::usb::mock::MockTransport;

/// Mutable state of the fake chip.
#[derive(Debug)]
pub struct ChipState {
    /// CFG registers.
    pub cfg: HashMap<u32, u32>,
    /// MAC/BBP registers.
    pub mac: HashMap<u32, u32>,
    /// EFUSE content.
    pub efuse: [u8; 512],
    efuse_block: usize,
    /// Answer MCU commands that carry a sequence number.
    pub mcu_responds: bool,
    /// Simulate the USB drop that follows the firmware start.
    pub disconnect_after_ivb: bool,
    /// The device is gone: control reads fail with `Disconnected`.
    pub disconnected: bool,
}

/// Fake chip; `mock` records every operation.
pub struct FakeChip {
    pub mock: Arc<MockTransport>,
    pub state: Arc<Mutex<ChipState>>,
}

fn lock(s: &Mutex<ChipState>) -> MutexGuard<'_, ChipState> {
    s.lock().unwrap_or_else(PoisonError::into_inner)
}

fn no_sleep(_: Duration) {}

/// Sequence number of an outgoing MCU message.
pub fn command_seq(msg: &[u8]) -> u8 {
    msg[2] & 0x0f
}

/// Command number of an outgoing MCU message.
pub fn command_cmd(msg: &[u8]) -> u8 {
    ((u32::from_le_bytes([msg[0], msg[1], msg[2], msg[3]]) >> 20) & 0x7f) as u8
}

impl FakeChip {
    /// Chip with empty EFUSE, no firmware, responsive MCU.
    pub fn new() -> Self {
        let mock = Arc::new(MockTransport::new());
        let state = Arc::new(Mutex::new(ChipState {
            cfg: HashMap::new(),
            mac: HashMap::new(),
            efuse: [0; 512],
            efuse_block: 0,
            mcu_responds: true,
            disconnect_after_ivb: false,
            disconnected: false,
        }));

        let s = Arc::clone(&state);
        mock.set_control_out_handler(Box::new(move |req, value, index, data| {
            let mut st = lock(&s);
            let addr = (u32::from(value) << 16) | u32::from(index);
            let val = match data {
                [a, b, c, d] => u32::from_le_bytes([*a, *b, *c, *d]),
                _ => 0,
            };
            match req {
                regs::vend::WRITE_CFG => {
                    st.cfg.insert(addr, val);
                }
                regs::vend::MULTI_WRITE => {
                    if addr == regs::EFUSE_CTRL {
                        st.efuse_block = ((val & regs::EFUSE_CTRL_AIN) >> 16) as usize;
                        // Read completes immediately.
                        st.mac.insert(addr, val & !regs::EFUSE_CTRL_KICK);
                    } else {
                        st.mac.insert(addr, val);
                    }
                }
                regs::vend::DEV_MODE => {
                    let fce = match value {
                        regs::DEV_MODE_LOAD_IVB => 0x01,
                        regs::DEV_MODE_RESET_IVB => 0x8000_0000,
                        _ => return,
                    };
                    st.cfg.insert(regs::FCE_DMA_ADDR, fce);
                    if value == regs::DEV_MODE_LOAD_IVB && st.disconnect_after_ivb {
                        st.disconnected = true;
                    }
                }
                _ => {}
            }
        }));

        let s = Arc::clone(&state);
        mock.set_control_in_handler(Box::new(move |req, value, index| {
            let st = lock(&s);
            if st.disconnected {
                return Some(Err(UsbError::Disconnected));
            }
            let addr = (u32::from(value) << 16) | u32::from(index);
            let val = match req {
                regs::vend::READ_CFG if addr == regs::FCE_DMA_LEN => {
                    0xc000_0000 | st.cfg.get(&addr).copied().unwrap_or(0)
                }
                regs::vend::READ_CFG => st.cfg.get(&addr).copied().unwrap_or(0),
                regs::vend::MULTI_READ
                    if (regs::EFUSE_DATA_BASE..regs::EFUSE_DATA_BASE + 16).contains(&addr) =>
                {
                    let off = st.efuse_block + (addr - regs::EFUSE_DATA_BASE) as usize;
                    let b = &st.efuse[off..off + 4];
                    u32::from_le_bytes([b[0], b[1], b[2], b[3]])
                }
                regs::vend::MULTI_READ => st.mac.get(&addr).copied().unwrap_or(0),
                _ => 0,
            };
            Some(Ok(val.to_le_bytes().to_vec()))
        }));

        let s = Arc::clone(&state);
        mock.set_bulk_out_handler(Box::new(move |msg| {
            if !lock(&s).mcu_responds || msg.len() < 4 {
                return None;
            }
            let seq = command_seq(msg);
            let is_cmd = msg[3] & 0xc0 == 0x40;
            (is_cmd && seq != 0).then(|| {
                // CPU_RX port, CMD_DONE, same sequence, empty payload.
                let info = (1u32 << 27) | (u32::from(seq) << 16);
                let mut r = info.to_le_bytes().to_vec();
                r.extend_from_slice(&[0; 4]);
                r
            })
        }));

        Self { mock, state }
    }

    /// Driver on this chip, without real delays.
    pub fn mt76(&self) -> Mt76<Arc<MockTransport>> {
        let mut mt = Mt76::new(Arc::clone(&self.mock));
        mt.set_sleep(no_sleep);
        mt
    }

    /// Enable or disable MCU responses.
    pub fn set_mcu_responds(&self, responds: bool) {
        lock(&self.state).mcu_responds = responds;
    }

    /// Drop off the bus right after the firmware start.
    pub fn set_disconnect_after_ivb(&self, enable: bool) {
        lock(&self.state).disconnect_after_ivb = enable;
    }

    /// Set a CFG register.
    pub fn set_cfg(&self, addr: u32, value: u32) {
        lock(&self.state).cfg.insert(addr, value);
    }

    /// Write EFUSE bytes at `addr`.
    pub fn set_efuse(&self, addr: usize, data: &[u8]) {
        lock(&self.state).efuse[addr..addr + data.len()].copy_from_slice(data);
    }
}
