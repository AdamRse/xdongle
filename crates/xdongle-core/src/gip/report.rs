//! Decoding of the packets sent by controllers. No allocation.
//!
//! Layouts from xone (`bus/protocol.c`: `gip_pkt_announce`,
//! `gip_pkt_status`, `gip_pkt_virtual_key`; `driver/gamepad.c`:
//! `gip_gamepad_pkt_input`) and xow (`controller/gip.h`),
//! GPL-2.0-or-later. See `.docs/PROTOCOL.md` §5.

use std::fmt;

use crate::wlan::MacAddr;

fn le16(d: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([d[at], d[at + 1]])
}

/// ANNOUNCE (`0x02`): identity of the device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Announce {
    /// Device address.
    pub address: MacAddr,
    /// USB vendor id.
    pub vendor_id: u16,
    /// USB product id (model).
    pub product_id: u16,
    /// Firmware version (major, minor, build, revision).
    pub firmware: [u16; 4],
    /// Hardware version.
    pub hardware: [u16; 4],
}

impl Announce {
    /// Exact length of the packet (xone checks it).
    pub const LEN: usize = 28;

    /// Decode; `None` if the length is not [`Announce::LEN`].
    pub fn parse(d: &[u8]) -> Option<Self> {
        if d.len() != Self::LEN {
            return None;
        }
        let mut address = [0u8; 6];
        address.copy_from_slice(&d[..6]);
        let versions = |at: usize| [0, 1, 2, 3].map(|i| le16(d, at + 2 * i));
        Some(Self {
            address,
            vendor_id: le16(d, 8),
            product_id: le16(d, 10),
            firmware: versions(12),
            hardware: versions(20),
        })
    }

    /// Model name for the logs (by product id, as xpad/xone).
    pub fn model(&self) -> &'static str {
        match self.product_id {
            0x02d1 | 0x02dd => "Xbox One Controller",
            0x02e3 => "Xbox One Elite Controller",
            0x02ea => "Xbox One S Controller",
            0x0b12 | 0x0b13 => "Xbox Series X|S Controller",
            0x0b00 | 0x0b05 | 0x0b22 => "Xbox Elite Series 2 Controller",
            _ => "Xbox Controller",
        }
    }
}

/// Battery kind (xone `GIP_BATT_TYPE_*`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BatteryKind {
    /// No battery (wired / charging, xow).
    None,
    /// AA batteries.
    Standard,
    /// Play & Charge kit.
    Kit,
    /// Unknown value.
    Unknown,
}

/// Battery state from STATUS.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Battery {
    /// Kind.
    pub kind: BatteryKind,
    /// Level: 0 low, 1 normal, 2 high, 3 full.
    pub level: u8,
}

impl fmt::Display for Battery {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let level = ["low", "normal", "high", "full"][usize::from(self.level & 3)];
        match self.kind {
            BatteryKind::None => write!(f, "no battery"),
            BatteryKind::Standard => write!(f, "batteries {level}"),
            BatteryKind::Kit => write!(f, "charge kit {level}"),
            BatteryKind::Unknown => write!(f, "battery {level}"),
        }
    }
}

/// STATUS (`0x03`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Status {
    /// Cleared when the device goes away (powered off).
    pub connected: bool,
    /// Battery.
    pub battery: Battery,
}

impl Status {
    /// Minimum length (xone).
    pub const MIN_LEN: usize = 4;

    /// Decode; `None` if too short.
    pub fn parse(d: &[u8]) -> Option<Self> {
        if d.len() < Self::MIN_LEN {
            return None;
        }
        let s = d[0];
        let kind = match (s >> 2) & 3 {
            0 => BatteryKind::None,
            1 => BatteryKind::Standard,
            2 => BatteryKind::Kit,
            _ => BatteryKind::Unknown,
        };
        Some(Self {
            connected: s & 0x80 != 0,
            battery: Battery { kind, level: s & 3 },
        })
    }
}

/// Interface GUID of the Share button (Series controllers), wire order
/// (xone `gip_gamepad_guid_share`, `GUID_INIT` little-endian layout).
pub const GUID_SHARE: [u8; 16] = [
    0xfe, 0xd2, 0xdd, 0xec, 0x87, 0xd3, 0x94, 0x42, 0xbd, 0x96, 0x1a, 0x71, 0x2e, 0x3d, 0xc7, 0x7d,
];
/// Interface GUID "DLI" (shifts the Share byte, xone `gip_gamepad_guid_dli`).
pub const GUID_DLI: [u8; 16] = [
    0x6b, 0xe5, 0xf2, 0x87, 0xbb, 0xc3, 0xb1, 0x49, 0x82, 0x65, 0xff, 0xff, 0xf3, 0x77, 0x99, 0xee,
];

/// IDENTIFY (`0x04`) descriptor: only the classes and interfaces are read
/// (xone `gip_handle_pkt_identify`, `gip_parse_classes`,
/// `gip_parse_interfaces`). Offsets are relative to byte 16.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Identify<'a> {
    /// Descriptor after its 16-byte unknown header.
    body: &'a [u8],
    classes: usize,
    interfaces: usize,
}

impl<'a> Identify<'a> {
    /// Fixed part: 16 unknown bytes + 8 offsets.
    pub const MIN_LEN: usize = 32;
    const CLASSES_OFFSET: usize = 26;
    const INTERFACES_OFFSET: usize = 28;

    /// Check the descriptor; `None` if too short or if the class or
    /// interface lists are out of bounds.
    pub fn parse(d: &'a [u8]) -> Option<Self> {
        if d.len() < Self::MIN_LEN {
            return None;
        }
        let id = Self {
            body: &d[16..],
            classes: usize::from(le16(d, Self::CLASSES_OFFSET)),
            interfaces: usize::from(le16(d, Self::INTERFACES_OFFSET)),
        };
        // Walk both lists once: the iterators can then trust the bounds.
        let mut n = 0;
        for c in id.class_items() {
            c?;
            n += 1;
        }
        let guids = id.interface_bytes()?;
        (n > 0 && guids.len() % 16 == 0).then_some(id)
    }

    /// Class items, `None` for an out-of-bounds one.
    fn class_items(&self) -> impl Iterator<Item = Option<&'a [u8]>> + use<'a> {
        let body = self.body;
        let mut off = self.classes;
        let count = body.get(off).copied().unwrap_or(0);
        off += 1;
        (0..count).map(move |_| {
            let len = usize::from(u16::from_le_bytes([*body.get(off)?, *body.get(off + 1)?]));
            let item = body.get(off + 2..off + 2 + len).filter(|s| !s.is_empty())?;
            off += 2 + len;
            Some(item)
        })
    }

    fn interface_bytes(&self) -> Option<&'a [u8]> {
        if self.interfaces == 0 {
            return Some(&[]);
        }
        let count = usize::from(*self.body.get(self.interfaces)?);
        let start = self.interfaces + 1;
        self.body.get(start..start + 16 * count)
    }

    /// Class names (ASCII, e.g. `Windows.Xbox.Input.Gamepad`).
    pub fn classes(&self) -> impl Iterator<Item = &'a [u8]> + use<'a> {
        self.class_items().map_while(|c| c)
    }

    /// Interface GUIDs (wire order).
    pub fn interfaces(&self) -> impl Iterator<Item = &'a [u8; 16]> + use<'a> {
        self.interface_bytes()
            .unwrap_or(&[])
            .as_chunks::<16>()
            .0
            .iter()
    }

    /// Whether interface `guid` is listed.
    pub fn has_interface(&self, guid: &[u8; 16]) -> bool {
        self.interfaces().any(|g| g == guid)
    }
}

/// Key code of the Guide button in VIRTUAL_KEY (xone `GIP_VKEY_LEFT_WIN`).
pub const VKEY_GUIDE: u8 = 0x5b;

/// VIRTUAL_KEY (`0x07`): `Some(pressed)` for the Guide button, `None` for
/// anything else (xone accepts only 2 bytes and the Guide key).
pub fn parse_guide(d: &[u8]) -> Option<bool> {
    match d {
        [down, VKEY_GUIDE] => Some(*down != 0),
        _ => None,
    }
}

/// Button bits of an input report.
pub mod button {
    /// Menu (Start).
    pub const MENU: u16 = 1 << 2;
    /// View (Select).
    pub const VIEW: u16 = 1 << 3;
    /// A.
    pub const A: u16 = 1 << 4;
    /// B.
    pub const B: u16 = 1 << 5;
    /// X.
    pub const X: u16 = 1 << 6;
    /// Y.
    pub const Y: u16 = 1 << 7;
    /// D-pad up.
    pub const UP: u16 = 1 << 8;
    /// D-pad down.
    pub const DOWN: u16 = 1 << 9;
    /// D-pad left.
    pub const LEFT: u16 = 1 << 10;
    /// D-pad right.
    pub const RIGHT: u16 = 1 << 11;
    /// Left bumper.
    pub const LB: u16 = 1 << 12;
    /// Right bumper.
    pub const RB: u16 = 1 << 13;
    /// Left stick click.
    pub const L3: u16 = 1 << 14;
    /// Right stick click.
    pub const R3: u16 = 1 << 15;

    /// Names, for the logs.
    pub const NAMES: [(u16, &str); 14] = [
        (A, "A"),
        (B, "B"),
        (X, "X"),
        (Y, "Y"),
        (LB, "LB"),
        (RB, "RB"),
        (VIEW, "View"),
        (MENU, "Menu"),
        (L3, "L3"),
        (R3, "R3"),
        (UP, "Up"),
        (DOWN, "Down"),
        (LEFT, "Left"),
        (RIGHT, "Right"),
    ];
}

/// Bits of [`InputReport::extra`]: Share and paddles, named after the
/// kernel codes they produce (xone `gip_gamepad_op_input`).
pub mod extra {
    /// Upper right paddle (Elite 2 P1).
    pub const GRIP_R: u8 = 1 << 0;
    /// Lower right paddle (Elite 2 P2).
    pub const GRIP_R2: u8 = 1 << 1;
    /// Upper left paddle (Elite 2 P3).
    pub const GRIP_L: u8 = 1 << 2;
    /// Lower left paddle (Elite 2 P4).
    pub const GRIP_L2: u8 = 1 << 3;
    /// All the paddles.
    pub const PADDLES: u8 = GRIP_R | GRIP_R2 | GRIP_L | GRIP_L2;
    /// Share button (Series controllers).
    pub const SHARE: u8 = 1 << 4;
}

/// INPUT (`0x20`): state of the gamepad.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct InputReport {
    /// Buttons ([`button`] bits).
    pub buttons: u16,
    /// Left trigger, 0..1023.
    pub left_trigger: u16,
    /// Right trigger, 0..1023.
    pub right_trigger: u16,
    /// Left stick X (right is positive).
    pub left_x: i16,
    /// Left stick Y as sent (up is positive; uinput inverts it).
    pub left_y: i16,
    /// Right stick X.
    pub right_x: i16,
    /// Right stick Y as sent.
    pub right_y: i16,
    /// Model-specific buttons ([`extra`] bits), filled by
    /// [`Profile`](super::profile::Profile); 0 after [`InputReport::parse`].
    pub extra: u8,
}

impl InputReport {
    /// Minimum length (xone, xow).
    pub const MIN_LEN: usize = 14;

    /// Decode; `None` if too short. Extra bytes (Share, paddles) ignored.
    pub fn parse(d: &[u8]) -> Option<Self> {
        if d.len() < Self::MIN_LEN {
            return None;
        }
        let s = |at| le16(d, at).cast_signed();
        Some(Self {
            buttons: le16(d, 0),
            left_trigger: le16(d, 2),
            right_trigger: le16(d, 4),
            left_x: s(6),
            left_y: s(8),
            right_x: s(10),
            right_y: s(12),
            extra: 0,
        })
    }
}

/// Display of pressed buttons: `A+LB`, or `none`.
pub struct Buttons(pub u16);

impl fmt::Display for Buttons {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut first = true;
        for (bit, name) in button::NAMES {
            if self.0 & bit != 0 {
                if !first {
                    f.write_str("+")?;
                }
                f.write_str(name)?;
                first = false;
            }
        }
        if first {
            f.write_str("none")?;
        }
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod tests;
