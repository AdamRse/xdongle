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
pub(crate) mod tests {
    use super::*;

    pub const CTRL: MacAddr = [0x7e, 0xed, 0x80, 0x11, 0x22, 0x33];
    pub const DONGLE: MacAddr = [0x62, 0x45, 0xb4, 0xf2, 0x8d, 0xfc];

    /// Wrap `body` in info + trailer.
    pub fn message(port: u8, evt: u8, seq: u8, body: &[u8]) -> Vec<u8> {
        let info = (u32::from(port) << 27)
            | (u32::from(evt) << 20)
            | (u32::from(seq) << 16)
            | body.len() as u32;
        let mut m = info.to_le_bytes().to_vec();
        m.extend_from_slice(body);
        m.extend_from_slice(&[0; 4]);
        m
    }

    /// RXWI + 802.11 header + body, as received on the WLAN port.
    pub fn wlan_frame(fc: u16, wcid: u8, addr1: MacAddr, addr2: MacAddr, body: &[u8]) -> Vec<u8> {
        let hdr_len = header_len(fc).unwrap();
        let mut hdr = vec![0u8; hdr_len];
        hdr[..2].copy_from_slice(&fc.to_le_bytes());
        hdr[4..10].copy_from_slice(&addr1);
        hdr[10..16].copy_from_slice(&addr2);
        hdr[16..22].copy_from_slice(&addr1);
        let mpdu = (hdr_len + body.len()) as u32;
        let mut f = vec![0u8; RXWI_LEN];
        f[4..8].copy_from_slice(&(u32::from(wcid) | (mpdu << 16)).to_le_bytes());
        f.extend_from_slice(&hdr);
        f.extend_from_slice(body);
        message(port::WLAN, 0, 0, &f)
    }

    #[test]
    fn command_responses_and_events() {
        assert_eq!(
            parse_message(&message(port::CPU_RX, event::CMD_RETRY, 4, &[])),
            Ok(Message::CommandResponse { seq: 4, evt: 2 })
        );
        assert_eq!(
            parse_message(&message(port::CPU_RX, event::BUTTON, 0, &[])),
            Ok(Message::Button)
        );
        assert_eq!(
            parse_message(&message(port::CPU_RX, event::CLIENT_LOST, 0, &[3, 0, 0, 0])),
            Ok(Message::ClientLost { wcid: 3 })
        );
        assert_eq!(
            parse_message(&message(port::CPU_RX, event::CLIENT_LOST, 0, &[])),
            Err(RxError::TooShort(8))
        );
        assert_eq!(
            parse_message(&message(port::CPU_RX, event::COREDUMP, 0, &[])),
            Ok(Message::Event { evt: 0x0d })
        );
        // Sequence 1 without being a response: ignored.
        assert_eq!(
            parse_message(&message(port::CPU_RX, event::BUTTON, 1, &[])),
            Ok(Message::Ignored)
        );
        assert_eq!(parse_message(&[0; 7]), Err(RxError::TooShort(7)));
    }

    #[test]
    fn qos_data_payload() {
        let gip = [0x02, 0x20, 0x01, 0x1c, 0xaa, 0xbb];
        let m = wlan_frame(fc::QOS_DATA | fc::TODS, 1, DONGLE, CTRL, &gip);
        assert_eq!(
            parse_message(&m),
            Ok(Message::Frame(Frame::Data {
                wcid: 1,
                source: CTRL,
                payload: &gip
            }))
        );
    }

    #[test]
    fn l2pad_is_skipped() {
        let gip = [0x20, 0x00, 0x05, 0x0e];
        let mut m = wlan_frame(fc::QOS_DATA, 2, DONGLE, CTRL, &[]);
        // Set L2PAD, insert 2 padding bytes after the 26-byte header.
        m[4 + 1] |= (RXINFO_L2PAD >> 8) as u8;
        let mpdu_end = m.len() - 4;
        m.splice(mpdu_end..mpdu_end, [0xee, 0xee].iter().chain(&gip).copied());
        // MPDU length excludes the padding.
        let ctl = (2u32) | ((26 + gip.len() as u32) << 16);
        m[8..12].copy_from_slice(&ctl.to_le_bytes());
        assert_eq!(
            parse_message(&m),
            Ok(Message::Frame(Frame::Data {
                wcid: 2,
                source: CTRL,
                payload: &gip
            }))
        );
    }

    #[test]
    fn mpdu_length_trims_and_filters() {
        let mut m = wlan_frame(fc::QOS_DATA, 1, DONGLE, CTRL, &[1, 2, 3, 4]);
        // Trailing garbage beyond MPDU_LEN is trimmed.
        let end = m.len() - 4;
        m.splice(end..end, [9, 9, 9, 9]);
        assert!(matches!(
            parse_message(&m),
            Ok(Message::Frame(Frame::Data {
                payload: &[1, 2, 3, 4],
                ..
            }))
        ));
        // MPDU_LEN larger than the transfer: own beacon echo, dropped.
        let mut m = wlan_frame(fc::QOS_DATA, 1, DONGLE, CTRL, &[1, 2]);
        m[10] = 0xff;
        assert_eq!(parse_message(&m), Ok(Message::Ignored));
    }

    #[test]
    fn management_frames() {
        let m = wlan_frame(fc::ASSOC_REQ, 0, DONGLE, CTRL, &[0; 4]);
        assert_eq!(
            parse_message(&m),
            Ok(Message::Frame(Frame::AssociationRequest {
                destination: DONGLE,
                source: CTRL
            }))
        );
        let m = wlan_frame(fc::DISASSOC, 5, DONGLE, CTRL, &[8, 0]);
        assert_eq!(
            parse_message(&m),
            Ok(Message::Frame(Frame::Disassociation {
                wcid: 5,
                source: CTRL
            }))
        );
        let m = wlan_frame(fc::RESERVED, 0, DONGLE, CTRL, &[0x70, 0x01, 0xab]);
        assert_eq!(
            parse_message(&m),
            Ok(Message::Frame(Frame::ClientCommand {
                wcid: 0,
                source: CTRL,
                command: client_cmd::PAIR_REQ,
                data: &[0xab]
            }))
        );
        let m = wlan_frame(fc::RESERVED, 0, DONGLE, CTRL, &[0x71]);
        assert_eq!(parse_message(&m), Err(RxError::BadClientCommand));
        // Beacon of another device.
        let m = wlan_frame(fc::BEACON, 0, [0xff; 6], CTRL, &[0; 12]);
        assert_eq!(
            parse_message(&m),
            Ok(Message::Frame(Frame::Management {
                frame_control: fc::BEACON,
                destination: [0xff; 6],
                source: CTRL
            }))
        );
        // Non-QoS data frame.
        let m = wlan_frame(0x0008, 0, DONGLE, CTRL, &[0; 4]);
        assert_eq!(
            parse_message(&m),
            Ok(Message::Frame(Frame::Other {
                frame_control: 0x0008
            }))
        );
    }

    #[test]
    fn packet_rx_event_carries_a_frame() {
        let m = wlan_frame(fc::QOS_DATA, 1, DONGLE, CTRL, &[7]);
        let mut ev = m.clone();
        // Same body, CPU_RX port + PACKET_RX event.
        let info = (1u32 << 27) | (u32::from(event::PACKET_RX) << 20);
        ev[..4].copy_from_slice(&info.to_le_bytes());
        assert_eq!(parse_message(&ev), parse_message(&m));
    }

    #[test]
    fn header_lengths() {
        assert_eq!(header_len(fc::QOS_DATA), Some(26));
        assert_eq!(header_len(fc::QOS_DATA | fc::TODS | fc::FROMDS), Some(32));
        assert_eq!(header_len(0x0008), Some(24));
        assert_eq!(header_len(fc::DISASSOC), Some(24));
        // ACK (control frame).
        assert_eq!(header_len(0x00d4), None);
    }

    #[test]
    fn short_frames() {
        // RXWI incomplete.
        assert_eq!(
            parse_message(&message(port::WLAN, 0, 0, &[0; 10])),
            Err(RxError::TooShort(10))
        );
        // RXWI only.
        assert_eq!(
            parse_message(&message(port::WLAN, 0, 0, &[0; RXWI_LEN])),
            Ok(Message::Ignored)
        );
        // Control frame.
        let mut body = vec![0u8; RXWI_LEN];
        body.extend_from_slice(&0x00d4u16.to_le_bytes());
        assert_eq!(
            parse_message(&message(port::WLAN, 0, 0, &body)),
            Ok(Message::Frame(Frame::Other {
                frame_control: 0x00d4
            }))
        );
    }
}
