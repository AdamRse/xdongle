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
