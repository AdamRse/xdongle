//! Outgoing GIP packets: fixed-size, `Copy`, built without allocation.
//!
//! Packet contents from xone (`bus/protocol.c`: `gip_acknowledge_pkt`,
//! `gip_request_identification`, `gip_set_power_mode`, `gip_set_led_mode`;
//! `driver/gamepad.c`: `gip_gamepad_init_rumble`), GPL-2.0-or-later,
//! <https://github.com/dlundqvist/xone>. See `.docs/PROTOCOL.md` §5.

use super::header::{self, Header, MAX_HEADER_LEN};
use super::{MAX_PACKET_DATA, cmd, opt};

/// Default LED brightness (xone `GIP_LED_BRIGHTNESS_DEFAULT`).
pub const LED_BRIGHTNESS: u8 = 0x14;
/// LED mode: steady on.
pub const LED_ON: u8 = 0x01;

/// Host sequence counter: 1..255, 0 skipped (xone `data_sequence`).
#[derive(Debug, Clone, Default)]
pub struct Sequence(u8);

impl Sequence {
    /// New counter; the first number is 1.
    pub fn new() -> Self {
        Self(0)
    }

    /// Next number.
    pub fn take(&mut self) -> u8 {
        self.0 = self.0.wrapping_add(1).max(1);
        self.0
    }
}

/// A packet ready to send (header + data, ≤ 58 bytes of data).
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct OutPacket {
    buf: [u8; MAX_HEADER_LEN + MAX_PACKET_DATA],
    len: u8,
}

impl std::fmt::Debug for OutPacket {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "OutPacket(")?;
        for b in self.as_bytes() {
            write!(f, "{b:02x}")?;
        }
        write!(f, ")")
    }
}

impl OutPacket {
    /// Build a packet. `None` if `data` is longer than 58 bytes (sending
    /// chunks is not needed by the host so far).
    pub fn new(command: u8, options: u8, sequence: u8, data: &[u8]) -> Option<Self> {
        (data.len() <= MAX_PACKET_DATA).then(|| Self::build(command, options, sequence, data))
    }

    /// Build a packet whose data is known to fit (≤ 58 bytes).
    fn build(command: u8, options: u8, sequence: u8, data: &[u8]) -> Self {
        let mut buf = [0u8; MAX_HEADER_LEN + MAX_PACKET_DATA];
        let h = Header {
            command,
            options,
            sequence,
            // Bounded by MAX_PACKET_DATA.
            length: data.len() as u32,
            chunk_offset: 0,
        };
        let n = header::encode(&h, &mut buf);
        buf[n..n + data.len()].copy_from_slice(data);
        Self {
            buf,
            // At most MAX_HEADER_LEN + MAX_PACKET_DATA (< 256).
            len: (n + data.len()) as u8,
        }
    }

    /// Bytes to send.
    pub fn as_bytes(&self) -> &[u8] {
        &self.buf[..usize::from(self.len)]
    }

    /// Internal packet; `data` must fit (fixed, short contents).
    fn internal(command: u8, client: u8, sequence: u8, data: &[u8]) -> Self {
        Self::build(command, client | opt::INTERNAL, sequence, data)
    }

    /// Acknowledgment of a received packet (xone `gip_acknowledge_pkt`):
    /// echoes its sequence; `received` = bytes received so far (chunk
    /// offset + length), `remaining` = bytes still expected (chunks).
    pub fn ack(received: &Header, total_received: u32, remaining: u32) -> Self {
        let client = received.client_id();
        // Lengths are bounded by the 0xffff chunk buffer.
        let len = (total_received as u16).to_le_bytes();
        let rem = (remaining as u16).to_le_bytes();
        let data = [
            0,
            received.command,
            client | opt::INTERNAL,
            len[0],
            len[1],
            0,
            0,
            rem[0],
            rem[1],
        ];
        Self::internal(cmd::ACK, client, received.sequence, &data)
    }

    /// Identification request (empty IDENTIFY).
    pub fn identify(client: u8, sequence: u8) -> Self {
        Self::internal(cmd::IDENTIFY, client, sequence, &[])
    }

    /// Power mode (see [`super::power`]).
    pub fn power(client: u8, sequence: u8, mode: u8) -> Self {
        Self::internal(cmd::POWER, client, sequence, &[mode])
    }

    /// Guide button LED: steady, default brightness.
    pub fn led_on(client: u8, sequence: u8) -> Self {
        Self::internal(cmd::LED, client, sequence, &[0, LED_ON, LED_BRIGHTNESS])
    }

    /// Rumble stop sent at init: all motors, maximum duration, repeat 0xeb
    /// ("required for some exotic gamepads to start input", xone).
    pub fn rumble_init(client: u8, sequence: u8) -> Self {
        Self::rumble(client, sequence, 0, 0)
    }

    /// "Extra data" `[07 00]`, acknowledged, not internal (xone
    /// `gip_init_extra_data`): Elite 2 firmware 5.11 and later then send
    /// their paddles in FIRMWARE packets.
    pub fn extra_data(client: u8, sequence: u8) -> Self {
        Self::build(cmd::EXTRA_DATA, client | opt::ACK, sequence, &[0x07, 0x00])
    }

    /// Main motors at `left` / `right` (0..=100), trigger motors stopped,
    /// until the next rumble packet: duration 0xff, repeat 0xeb, as xone
    /// (`gip_gamepad_init_rumble`); effect timing is done by the host.
    pub fn rumble(client: u8, sequence: u8, left: u8, right: u8) -> Self {
        let data = [0, 0x0f, 0, 0, left, right, 0xff, 0, 0xeb];
        Self::build(cmd::RUMBLE, client, sequence, &data)
    }
}
