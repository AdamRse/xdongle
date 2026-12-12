//! GIP (Gaming Input Protocol): the protocol spoken by Xbox controllers over
//! the dongle's data frames.
//!
//! Based on xone (`bus/protocol.c`, `driver/gamepad.c`) and xow
//! (`controller/gip.cpp`, `controller/controller.cpp`), GPL-2.0-or-later,
//! <https://github.com/dlundqvist/xone>, <https://github.com/medusalix/xow>.
//! See `.docs/PROTOCOL.md` §5.
//!
//! - [`header`]: header codec, iteration over the packets of a frame;
//! - [`packet`]: outgoing packets (fixed size, no allocation);
//! - [`report`]: decoding of the packets sent by controllers;
//! - [`profile`]: model-specific buttons (Share, Elite paddles);
//! - [`receiver`]: per-client reception (chunks, acknowledgments);
//! - [`host`]: host side of the handshake (identify, power, LED…);
//! - [`rumble`]: force-feedback effects mixed into motor levels.

pub mod header;
pub mod host;
pub mod packet;
pub mod profile;
pub mod receiver;
pub mod report;
pub mod rumble;

pub use header::{Header, HeaderError, Packets};
pub use host::{Host, HostEvent, Phase};
pub use packet::{OutPacket, Sequence};
pub use profile::{Paddles, Profile};
pub use receiver::{Notice, ReceiveError, Receiver};
pub use report::{Announce, Battery, Identify, InputReport, Status};
pub use rumble::{Effect, FfEvent, Mixer};

/// Command ids.
pub mod cmd {
    /// Acknowledgment (internal).
    pub const ACK: u8 = 0x01;
    /// Device announce (internal).
    pub const ANNOUNCE: u8 = 0x02;
    /// Status, battery (internal).
    pub const STATUS: u8 = 0x03;
    /// Identification request / descriptor (internal).
    pub const IDENTIFY: u8 = 0x04;
    /// Power mode (internal).
    pub const POWER: u8 = 0x05;
    /// Authentication (internal, not supported).
    pub const AUTHENTICATE: u8 = 0x06;
    /// Guide button (internal).
    pub const VIRTUAL_KEY: u8 = 0x07;
    /// Rumble.
    pub const RUMBLE: u8 = 0x09;
    /// Guide button LED (internal).
    pub const LED: u8 = 0x0a;
    /// Firmware data, Elite 2 paddles.
    pub const FIRMWARE: u8 = 0x0c;
    /// "Extra data" sent to Elite 2 controllers with firmware 5.11 and
    /// later, so they report their paddles (xone `gip_init_extra_data`).
    pub const EXTRA_DATA: u8 = 0x4d;
    /// Extended command, serial number (internal).
    pub const EXTENDED: u8 = 0x1e;
    /// Input report.
    pub const INPUT: u8 = 0x20;
}

/// Header option bits.
pub mod opt {
    /// Client id (0 = controller, > 0 = accessory).
    pub const CLIENT_ID: u8 = 0x0f;
    /// The sender wants an acknowledgment.
    pub const ACK: u8 = 1 << 4;
    /// System command.
    pub const INTERNAL: u8 = 1 << 5;
    /// First chunk of a chunked packet.
    pub const CHUNK_START: u8 = 1 << 6;
    /// Chunked packet (carries a chunk offset).
    pub const CHUNK: u8 = 1 << 7;
}

/// Power modes (`POWER` payload).
pub mod power {
    /// On.
    pub const ON: u8 = 0x00;
    /// Sleep.
    pub const SLEEP: u8 = 0x01;
    /// Off.
    pub const OFF: u8 = 0x04;
    /// Reset.
    pub const RESET: u8 = 0x07;
}

/// Longest packet sent unchunked (xone `GIP_PKT_MAX_LENGTH`).
pub const MAX_PACKET_DATA: usize = 58;
