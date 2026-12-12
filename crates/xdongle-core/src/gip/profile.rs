//! Model-specific buttons: Share (Series controllers) and paddles (Elite).
//!
//! From xone (`driver/gamepad.c`: `gip_gamepad_query_paddles`,
//! `gip_gamepad_op_input`, `gip_gamepad_op_firmware`), GPL-2.0-or-later,
//! <https://github.com/dlundqvist/xone>. See `.docs/PROTOCOL.md` §5.
//!
//! - Share: declared by an interface of IDENTIFY; its byte is counted from
//!   the end of the input packet (shifted by the "DLI" counters).
//! - Paddles: by product id and firmware version; in the input packet, or
//!   in the FIRMWARE packet (`0x0c`) for Elite 2 firmware 5.11 and later.

use super::report::{Announce, GUID_DLI, GUID_SHARE, Identify, extra};

/// Microsoft vendor id: paddles are only read on its controllers (xone).
pub const VENDOR_MICROSOFT: u16 = 0x045e;
/// Product id of the Elite controller.
pub const PID_ELITE: u16 = 0x02e3;
/// Product id of the Elite Series 2 controller (the only one with paddles
/// in xone; the Core variant is not handled).
pub const PID_ELITE_2: u16 = 0x0b00;

/// Share byte position, counted from the end of the input packet.
const SHARE_FROM_END: usize = 18;
/// Size of the DLI counters after the Share byte (two `u32`).
const DLI_LEN: usize = 8;
/// Smallest FIRMWARE packet carrying the paddles (xone
/// `gip_gamepad_pkt_firmware`: 14 unknown bytes, paddles, profile).
const FIRMWARE_MIN_LEN: usize = 16;
/// Paddle byte in the FIRMWARE packet.
const FIRMWARE_PADDLES: usize = 14;

/// Where the paddles of a controller are reported.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Paddles {
    /// No paddles.
    #[default]
    None,
    /// Elite: input byte 28, own bit order.
    Elite,
    /// Elite 2, firmware up to 4.x: input byte 14.
    Elite2V4,
    /// Elite 2, firmware 5.0 to 5.10: input byte 18.
    Elite2V510,
    /// Elite 2, firmware 5.11 and later: FIRMWARE packet, after the
    /// "extra data" packet ([`super::OutPacket::extra_data`]).
    Elite2V511,
}

impl Paddles {
    /// Paddles of the announced controller (xone compares the firmware
    /// major and minor only).
    pub fn of(a: &Announce) -> Self {
        if a.vendor_id != VENDOR_MICROSOFT {
            return Self::None;
        }
        match a.product_id {
            PID_ELITE => Self::Elite,
            PID_ELITE_2 => match (a.firmware[0], a.firmware[1]) {
                (..=4, _) => Self::Elite2V4,
                (5, ..=10) => Self::Elite2V510,
                _ => Self::Elite2V511,
            },
            _ => Self::None,
        }
    }

    /// Whether the controller has paddles.
    pub fn any(self) -> bool {
        self != Self::None
    }

    /// Whether the "extra data" packet must be sent at init.
    pub fn needs_extra_data(self) -> bool {
        self == Self::Elite2V511
    }
}

/// Elite paddle bits (P1..P4 = bits 0..3) to [`extra`] bits
/// (xone: GRIPR = P2, GRIPR2 = P4, GRIPL = P1, GRIPL2 = P3).
fn elite_paddles(raw: u8) -> u8 {
    let bit = |b: u8, to: u8| if raw & (1 << b) != 0 { to } else { 0 };
    bit(1, extra::GRIP_R) | bit(3, extra::GRIP_R2) | bit(0, extra::GRIP_L) | bit(2, extra::GRIP_L2)
}

/// Model-specific buttons of a controller.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Profile {
    /// Share byte position from the end of the input packet.
    share_from_end: Option<usize>,
    /// Paddles.
    pub paddles: Paddles,
}

impl Profile {
    /// Profile of the controller announced as `a`, identified as `id`
    /// (`None`: no IDENTIFY, so no Share button).
    pub fn new(a: &Announce, id: Option<&Identify<'_>>) -> Self {
        let share_from_end = id.filter(|i| i.has_interface(&GUID_SHARE)).map(|i| {
            if i.has_interface(&GUID_DLI) {
                SHARE_FROM_END + DLI_LEN
            } else {
                SHARE_FROM_END
            }
        });
        Self {
            share_from_end,
            paddles: Paddles::of(a),
        }
    }

    /// Whether the controller has a Share button.
    pub fn has_share(&self) -> bool {
        self.share_from_end.is_some()
    }

    /// [`extra`] bits of input packet `data`; `prev` (the last bits) keeps
    /// the paddles reported by FIRMWARE packets.
    pub fn input_extra(&self, data: &[u8], prev: u8) -> u8 {
        let share = self
            .share_from_end
            .and_then(|off| data.len().checked_sub(off))
            .and_then(|at| data.get(at))
            .map_or(0, |&b| if b != 0 { extra::SHARE } else { 0 });
        let paddles = match self.paddles {
            Paddles::None => 0,
            Paddles::Elite => data.get(28).map_or(0, |&b| elite_paddles(b)),
            Paddles::Elite2V4 => data.get(14).map_or(0, |&b| b & extra::PADDLES),
            Paddles::Elite2V510 => data.get(18).map_or(0, |&b| b & extra::PADDLES),
            Paddles::Elite2V511 => prev & extra::PADDLES,
        };
        share | paddles
    }

    /// [`extra`] bits after FIRMWARE packet `data`; `None` if it carries
    /// no paddles for this controller.
    pub fn firmware_extra(&self, data: &[u8], prev: u8) -> Option<u8> {
        if self.paddles != Paddles::Elite2V511 || data.len() < FIRMWARE_MIN_LEN {
            return None;
        }
        Some((prev & !extra::PADDLES) | (data[FIRMWARE_PADDLES] & extra::PADDLES))
    }
}

#[cfg(test)]
mod tests;
