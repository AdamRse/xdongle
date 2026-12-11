use super::*;
use crate::mt76::testing::{FakeChip, command_seq};
use crate::usb::mock::Op;

fn bulk(ops: &[Op]) -> Vec<Vec<u8>> {
    ops.iter()
        .filter_map(|op| match op {
            Op::BulkOut(d) => Some(d.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn commands_without_waiting_use_seq_zero() {
    let chip = FakeChip::new();
    let mut mt = chip.mt76();
    mt.set_led_mode(LedMode::Blink).unwrap();
    mt.set_power_mode(regs::RADIO_OFF).unwrap();
    let out = bulk(&chip.mock.take_ops());
    assert_eq!(
        out,
        [
            vec![4, 0, 0x00, 0x51, 0, 0, 0, 0, 0, 0, 0, 0],
            vec![4, 0, 0x40, 0x51, 0x30, 0, 0, 0, 0, 0, 0, 0],
        ]
    );
}

#[test]
fn waiting_uses_rolling_sequence_numbers() {
    let chip = FakeChip::new();
    let mut mt = chip.mt76();
    mt.set_wait_responses(true);
    for _ in 0..16 {
        mt.load_cr(regs::CR_MODE_RF_BBP).unwrap();
    }
    let seqs: Vec<u8> = bulk(&chip.mock.take_ops())
        .iter()
        .map(|m| command_seq(m))
        .collect();
    let expected: Vec<u8> = (1..=15).chain([1]).collect();
    assert_eq!(seqs, expected);
    assert!(mt.waits_responses());
}

#[test]
fn q_select_never_waits() {
    let chip = FakeChip::new();
    let mut mt = chip.mt76();
    mt.set_wait_responses(true);
    mt.select_function(regs::FUNC_Q_SELECT, 1).unwrap();
    let out = bulk(&chip.mock.take_ops());
    assert_eq!(command_seq(&out[0]), 0);
    assert_eq!(
        out[0],
        [8, 0, 0x10, 0x50, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0]
    );
}

#[test]
fn missing_response_stops_waiting() {
    let chip = FakeChip::new();
    chip.set_mcu_responds(false);
    let mut mt = chip.mt76();
    mt.set_wait_responses(true);
    mt.calibrate(regs::CAL_RC, 0).unwrap();
    assert!(!mt.waits_responses());
    assert!(mt.missed_response());
    mt.calibrate(regs::CAL_RC, 0).unwrap();
    let out = bulk(&chip.mock.take_ops());
    assert_eq!(command_seq(&out[0]), 1);
    assert_eq!(command_seq(&out[1]), 0);
}

#[test]
fn unrelated_events_are_skipped_while_waiting() {
    let chip = FakeChip::new();
    // Button event queued before the response.
    let button = ((1u32 << 27) | (u32::from(event::BUTTON) << 20)).to_le_bytes();
    let mut msg = button.to_vec();
    msg.extend_from_slice(&[0; 4]);
    chip.mock.push_bulk_in(BulkIn::Event, Ok(msg));
    let mut mt = chip.mt76();
    mt.set_wait_responses(true);
    mt.load_cr(regs::CR_MODE_RF_BBP).unwrap();
    assert!(mt.waits_responses());
    assert!(!mt.missed_response());
}

#[test]
fn usb_errors_propagate() {
    let chip = FakeChip::new();
    chip.mock.push_bulk_out_error(UsbError::Disconnected);
    let mut mt = chip.mt76();
    assert_eq!(
        mt.set_led_mode(LedMode::On),
        Err(UsbError::Disconnected.into())
    );
}

#[test]
fn payload_layouts() {
    let chip = FakeChip::new();
    let mut mt = chip.mt76();
    mt.burst_write(regs::MAC_ADDR_DW0, &[0x62, 0x45, 1, 2, 3, 4])
        .unwrap();
    mt.ms_command(regs::ms::SET_IDLE_TIME, &64u32.to_le_bytes())
        .unwrap();
    mt.switch_channel(&Channel {
        index: 0x24,
        band: 1,
        bandwidth: Bandwidth::Bw40,
        group: 1,
        scan: true,
        power: 0x1a,
    })
    .unwrap();
    mt.set_wow_enable(false, 0x24).unwrap();
    let out = bulk(&chip.mock.take_ops());
    // BURST_WRITE (8): addr + 0x410000, 6 bytes padded to 8.
    assert_eq!(
        out[0],
        [
            12, 0, 0x80, 0x50, 0x08, 0x10, 0x41, 0x00, 0x62, 0x45, 1, 2, 3, 4, 0, 0, 0, 0, 0, 0
        ]
    );
    // INIT_GAIN_OP (3).
    assert_eq!(
        out[1],
        [8, 0, 0x30, 0x50, 5, 0, 0, 0, 64, 0, 0, 0, 0, 0, 0, 0]
    );
    // SWITCH_CHANNEL_OP (30), 20-byte payload.
    assert_eq!(&out[2][..4], [20, 0, 0xe0, 0x51]);
    assert_eq!(
        &out[2][4..24],
        [
            0x24, 0, 0, 0, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0x1a, 1, 0
        ]
    );
    // WOW_FEATURE (24): enable=1 (feature id), 0, channel; padded.
    assert_eq!(
        out[3],
        [8, 0, 0x80, 0x51, 1, 0, 0, 0, 0, 0x24, 0, 0, 0, 0, 0, 0]
    );
}
