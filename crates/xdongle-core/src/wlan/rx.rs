//! Decoding of the messages received on the bulk IN endpoints.
//!
//! One USB transfer holds one message: `info u32` + payload + 4-byte trailer.
//! Port of xone `xone_dongle_process_message`, `xone_dongle_process_wlan` and
//! `xone_dongle_process_frame` (`transport/dongle.c`, GPL-2.0-or-later,
//! <https://github.com/dlundqvist/xone>). See `.docs/PROTOCOL.md` §1 and §4.
//!
//! Everything borrows the receive buffer: no allocation.

use crate::mt76::message::{HDR_LEN, RxInfo, event, port};

use super::{MacAddr, mac_at};

/// Size of the RX wireless information preceding every received frame.
pub const RXWI_LEN: usize = 32;
/// `rxinfo` flag: 2 bytes of padding after the 802.11 header.
const RXINFO_L2PAD: u32 = 1 << 14;
/// Length of a 3-address 802.11 header.
const HDR_3ADDR_LEN: usize = 24;

/// 802.11 frame control values (type + subtype, protocol version 0).
pub mod fc {
    /// Type/subtype mask.
    pub const TYPE_MASK: u16 = 0x00fc;
    /// Frame type mask.
    pub const FTYPE_MASK: u16 = 0x000c;
    /// Management frames.
    pub const FTYPE_MGMT: u16 = 0x0000;
    /// Data frames.
    pub const FTYPE_DATA: u16 = 0x0008;
    /// Association request.
    pub const ASSOC_REQ: u16 = 0x0000;
    /// Association response.
    pub const ASSOC_RESP: u16 = 0x0010;
    /// Probe request.
    pub const PROBE_REQ: u16 = 0x0040;
    /// Beacon.
    pub const BEACON: u16 = 0x0080;
    /// Disassociation.
    pub const DISASSOC: u16 = 0x00a0;
    /// Reserved management subtype used by Microsoft for client commands.
    pub const RESERVED: u16 = 0x0070;
    /// QoS data.
    pub const QOS_DATA: u16 = 0x0088;
    /// QoS subtype bit of data frames.
    pub const STYPE_QOS: u16 = 0x0080;
    /// Frame to the distribution system.
    pub const TODS: u16 = 1 << 8;
    /// Frame from the distribution system.
    pub const FROMDS: u16 = 1 << 9;
}

/// Commands carried by reserved management frames (`data[1]`).
pub mod client_cmd {
    /// Controller asks to pair.
    pub const PAIR_REQ: u8 = 0x01;
    /// Answer to a pairing request.
    pub const PAIR_RESP: u8 = 0x02;
    /// Controller asks to enable encryption.
    pub const ENABLE_ENCRYPTION: u8 = 0x10;
}

/// A decoded IN message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Message<'a> {
    /// Response to an MCU command sent with a sequence number.
    CommandResponse {
        /// Sequence number of the command.
        seq: u8,
        /// `CMD_DONE`, `CMD_ERROR` or `CMD_RETRY`.
        evt: u8,
    },
    /// The dongle button was pressed.
    Button,
    /// The chip lost a client.
    ClientLost {
        /// WCID of the client (1..16 expected, not checked).
        wcid: u8,
    },
    /// A received 802.11 frame.
    Frame(Frame<'a>),
    /// Another MCU event (channels, core dump…).
    Event {
        /// Event type.
        evt: u8,
    },
    /// Nothing to do (xone ignores these too).
    Ignored,
}

/// A received 802.11 frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Frame<'a> {
    /// QoS data from a client: GIP packets.
    Data {
        /// WCID the chip attached to the frame (0 = unknown sender).
        wcid: u8,
        /// Sender (`addr2`).
        source: MacAddr,
        /// Frame body.
        payload: &'a [u8],
    },
    /// Association request.
    AssociationRequest {
        /// Receiver (`addr1`): must be our address.
        destination: MacAddr,
        /// Sender (`addr2`).
        source: MacAddr,
    },
    /// Disassociation.
    Disassociation {
        /// WCID of the sender.
        wcid: u8,
        /// Sender (`addr2`).
        source: MacAddr,
    },
    /// Microsoft client command (reserved management frame).
    ClientCommand {
        /// WCID of the sender.
        wcid: u8,
        /// Sender (`addr2`).
        source: MacAddr,
        /// Command ([`client_cmd`]).
        command: u8,
        /// Bytes after the command.
        data: &'a [u8],
    },
    /// Unhandled management frame (beacons of other devices, probe
    /// requests…). Kept apart for pairing diagnostics.
    Management {
        /// Frame control field.
        frame_control: u16,
        /// Receiver (`addr1`).
        destination: MacAddr,
        /// Sender (`addr2`).
        source: MacAddr,
    },
    /// Any other frame (control frames, non-QoS data…).
    Other {
        /// Frame control field.
        frame_control: u16,
    },
}

/// Malformed IN message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum RxError {
    /// Shorter than its fixed headers.
    #[error("message too short ({0} bytes)")]
    TooShort(usize),
    /// Malformed reserved management frame.
    #[error("malformed client command")]
    BadClientCommand,
}

/// Decode one IN transfer.
pub fn parse_message(data: &[u8]) -> Result<Message<'_>, RxError> {
    let info = RxInfo::parse(data).ok_or(RxError::TooShort(data.len()))?;
    if info.is_command_response() {
        return Ok(Message::CommandResponse {
            seq: info.seq,
            evt: info.evt,
        });
    }
    // Other messages with sequence number 1 are ignored (xone).
    if info.seq == 0x01 {
        return Ok(Message::Ignored);
    }
    let body = &data[HDR_LEN..data.len() - HDR_LEN];
    match info.port {
        port::WLAN => parse_wlan(body),
        port::CPU_RX => match info.evt {
            event::BUTTON => Ok(Message::Button),
            event::PACKET_RX => parse_wlan(body),
            event::CLIENT_LOST => body
                .first()
                .map(|&wcid| Message::ClientLost { wcid })
                .ok_or(RxError::TooShort(data.len())),
            evt => Ok(Message::Event { evt }),
        },
        _ => Ok(Message::Ignored),
    }
}

/// Decode RXWI + 802.11 frame.
fn parse_wlan(data: &[u8]) -> Result<Message<'_>, RxError> {
    if data.len() < RXWI_LEN {
        return Err(RxError::TooShort(data.len()));
    }
    let rxinfo = u32::from_le_bytes([data[0], data[1], data[2], data[3]]);
    let ctl = u32::from_le_bytes([data[4], data[5], data[6], data[7]]);
    let wcid = (ctl & 0xff) as u8;
    let mpdu_len = ((ctl >> 16) & 0x3fff) as usize;
    let frame = &data[RXWI_LEN..];

    // Not even a frame control field: nothing to decode.
    let Some(&[fc0, fc1]) = frame.first_chunk::<2>() else {
        return Ok(Message::Ignored);
    };
    let frame_control = u16::from_le_bytes([fc0, fc1]);
    let Some(hdr_len) = header_len(frame_control) else {
        return Ok(Message::Frame(Frame::Other { frame_control }));
    };

    // Padding between header and body: `body_at` is where the body starts
    // in `frame`, `avail` the frame length without the padding.
    let (body_at, avail) = if rxinfo & RXINFO_L2PAD != 0 {
        if frame.len() < hdr_len + 2 {
            return Err(RxError::TooShort(data.len()));
        }
        (hdr_len + 2, frame.len() - 2)
    } else {
        (hdr_len, frame.len())
    };
    // RXWI claiming more than delivered: usually our own beacon looping
    // back (xone). Header-less frames are dropped as well.
    if mpdu_len > avail || mpdu_len < hdr_len {
        return Ok(Message::Ignored);
    }
    let payload = &frame[body_at..body_at + (mpdu_len - hdr_len)];
    let source = mac_at(frame, 10);

    let decoded = match frame_control & fc::TYPE_MASK {
        fc::QOS_DATA => Frame::Data {
            wcid,
            source,
            payload,
        },
        fc::ASSOC_REQ => Frame::AssociationRequest {
            destination: mac_at(frame, 4),
            source,
        },
        fc::DISASSOC => Frame::Disassociation { wcid, source },
        fc::RESERVED => match payload {
            [0x70, command, data @ ..] => Frame::ClientCommand {
                wcid,
                source,
                command: *command,
                data,
            },
            _ => return Err(RxError::BadClientCommand),
        },
        _ if frame_control & fc::FTYPE_MASK == fc::FTYPE_MGMT => Frame::Management {
            frame_control,
            destination: mac_at(frame, 4),
            source,
        },
        _ => Frame::Other { frame_control },
    };
    Ok(Message::Frame(decoded))
}

/// 802.11 header length of management and data frames
/// (`ieee80211_hdrlen`); `None` for control and extension frames.
pub fn header_len(frame_control: u16) -> Option<usize> {
    match frame_control & fc::FTYPE_MASK {
        fc::FTYPE_MGMT => Some(HDR_3ADDR_LEN),
        fc::FTYPE_DATA => {
            let mut len = HDR_3ADDR_LEN;
            if frame_control & (fc::TODS | fc::FROMDS) == fc::TODS | fc::FROMDS {
                len += 6;
            }
            if frame_control & fc::STYPE_QOS != 0 {
                len += 2;
            }
            Some(len)
        }
        _ => None,
    }
}

#[cfg(test)]
pub(crate) mod tests;
