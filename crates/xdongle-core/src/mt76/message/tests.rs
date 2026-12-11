use super::*;

#[test]
fn command_info_fields() {
    // LED_MODE_OP (16), no sequence.
    assert_eq!(command_info(16, 0), 0x5100_0000);
    // CALIBRATION_OP (31), seq 3.
    assert_eq!(command_info(31, 3), 0x51f3_0000);
    // Firmware chunk.
    assert_eq!(command_info(0, 0), 0x5000_0000);
    assert_eq!(wlan_info(), 0x0508_0000);
}

#[test]
fn finish_pads_and_appends_trailer() {
    let mut m = MessageBuf::with_capacity(16);
    let out = m.begin().put(&[1, 2, 3, 4, 5]).finish(command_info(16, 1));
    assert_eq!(
        out,
        [0x08, 0x00, 0x01, 0x51, 1, 2, 3, 4, 5, 0, 0, 0, 0, 0, 0, 0]
    );
    let out = m.begin().put_u32(2).finish(command_info(16, 0));
    assert_eq!(out, [4, 0, 0, 0x51, 2, 0, 0, 0, 0, 0, 0, 0]);
    let out = m.begin().finish(command_info(1, 0));
    assert_eq!(out.len(), 8);
}

#[test]
fn no_reallocation_within_capacity() {
    let mut m = MessageBuf::with_capacity(0x3800);
    let cap = m.buf.capacity();
    m.begin().put(&[0u8; 0x3800 - 1]).finish(0);
    assert_eq!(m.buf.capacity(), cap);
}

#[test]
fn parses_rx_info() {
    // Response DONE, seq 5, CPU_RX port, len 0.
    let info = (1u32 << 27) | (5 << 16);
    let mut data = info.to_le_bytes().to_vec();
    data.extend_from_slice(&[0; 4]);
    let rx = RxInfo::parse(&data).unwrap();
    assert_eq!(rx.seq, 5);
    assert_eq!(rx.evt, event::CMD_DONE);
    assert_eq!(rx.port, port::CPU_RX);
    assert!(rx.is_command_response());

    // Button event: not a response.
    let rx = RxInfo::from_word((1 << 27) | (u32::from(event::BUTTON) << 20) | (1 << 16));
    assert!(!rx.is_command_response());
    assert_eq!(rx.evt, event::BUTTON);

    // WLAN frame with length and self_gen.
    let rx = RxInfo::from_word(0x8000 | 0x123);
    assert_eq!(rx.port, port::WLAN);
    assert_eq!(rx.len, 0x123);
    assert!(rx.self_gen);

    assert!(RxInfo::parse(&[0; 7]).is_none());
}
