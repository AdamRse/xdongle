use super::*;
use crate::mt76::Mt76Error;
use crate::mt76::testing::{FakeChip, command_cmd, command_seq};
use crate::usb::mock::Op;

fn payload(msg: &[u8]) -> &[u8] {
    &msg[4..msg.len() - 4]
}

fn commands(ops: &[Op]) -> Vec<Vec<u8>> {
    ops.iter()
        .filter_map(|op| match op {
            Op::BulkOut(d) => Some(d.clone()),
            _ => None,
        })
        .collect()
}

fn multi_writes(ops: &[Op]) -> Vec<(u16, u32)> {
    ops.iter()
        .filter_map(|op| match op {
            Op::ControlOut {
                request: regs::vend::MULTI_WRITE,
                index,
                data,
                ..
            } if *index != regs::EFUSE_CTRL as u16 => Some((
                *index,
                u32::from_le_bytes([data[0], data[1], data[2], data[3]]),
            )),
            _ => None,
        })
        .collect()
}

/// Real EFUSE values of the user's dongle are unknown; use plausible
/// ones: MAC from SPECS, power tables favouring channel 0x24.
fn chip() -> FakeChip {
    let chip = FakeChip::new();
    chip.set_efuse(0x04, &[0x62, 0x45, 0xb4, 0xf2, 0x8d, 0xfc]);
    // 2.4 GHz table read at block 0x50 + 4: bytes 0x54..0x5c.
    chip.set_efuse(0x58, &[0x10, 0, 0, 0]);
    // 5 GHz group 1 (0x67 -> bytes 0x64..0x6c): target [5] = 0x69.
    chip.set_efuse(0x69, &[0x18, 0, 0]);
    chip.set_efuse(0x6a, &[0xc2]); // band 1: +2
    chip
}

#[test]
fn init_radio_full_sequence() {
    let chip = chip();
    let mut mt = chip.mt76();
    mt.init_radio().unwrap();
    assert!(!mt.waits_responses());
    assert_eq!(mt.address(), [0x62, 0x45, 0xb4, 0xf2, 0x8d, 0xfc]);

    let ops = chip.mock.take_ops();
    let cmds = commands(&ops);

    // Every command but Q_SELECT waited for a response.
    assert_eq!(command_cmd(&cmds[0]), regs::cmd::FUN_SET_OP);
    assert_eq!(command_seq(&cmds[0]), 0);
    assert!(cmds[1..].iter().all(|c| command_seq(c) != 0));
    assert_eq!(command_cmd(&cmds[1]), regs::cmd::POWER_SAVING_OP);
    assert_eq!(command_cmd(&cmds[2]), regs::cmd::LOAD_CR);
    assert_eq!(payload(&cmds[2]), [2, 0, 0, 0]);

    // Register table written in order right after LOAD_CR.
    let writes = multi_writes(&ops);
    let table: Vec<(u16, u32)> = regs::INIT_REGISTERS
        .iter()
        .map(|&(a, v)| (a as u16, v))
        .collect();
    assert_eq!(&writes[..table.len()], &table[..]);

    // Key clearing: 17 * 3 WCID bursts + 2 * 32 shared key bursts + 2 modes.
    let bursts: Vec<&Vec<u8>> = cmds
        .iter()
        .filter(|c| command_cmd(c) == regs::cmd::BURST_WRITE)
        .collect();
    let clear = 17 * 3 + 2 * 32 + 2;
    assert!(
        bursts[..clear]
            .iter()
            .all(|b| payload(b)[4..].iter().all(|&x| x == 0))
    );
    assert_eq!(
        &payload(bursts[0])[..4],
        &(0xa800u32 + 0x410000).to_le_bytes()
    );
    // Then MAC + BSSID.
    assert_eq!(
        payload(bursts[clear]),
        [
            0x08, 0x10, 0x41, 0x00, 0x62, 0x45, 0xb4, 0xf2, 0x8d, 0xfc, 0, 0
        ]
    );
    assert_eq!(
        &payload(bursts[clear + 1])[..4],
        &0x0041_1010u32.to_le_bytes()
    );

    // Calibrations: temp sensor, RXDCOC, RC.
    let cals: Vec<&[u8]> = cmds
        .iter()
        .filter(|c| command_cmd(c) == regs::cmd::CALIBRATION_OP)
        .map(|c| payload(c))
        .collect();
    assert_eq!(
        cals,
        [
            &[2, 0, 0, 0, 0, 0, 0, 0][..],
            &[3, 0, 0, 0, 1, 0, 0, 0],
            &[4, 0, 0, 0, 0, 0, 0, 0]
        ]
    );

    // 12 channel switches during evaluation + 2 for the selected one.
    let switches: Vec<&[u8]> = cmds
        .iter()
        .filter(|c| command_cmd(c) == regs::cmd::SWITCH_CHANNEL_OP)
        .map(|c| payload(c))
        .collect();
    assert_eq!(switches.len(), 14);
    // Channel 0x24: power 0x18 + 2, bw 40.
    assert_eq!(switches[3][0], 0x24);
    assert_eq!(switches[3][16..19], [1, 0x1a, 1]);
    // Selected: 0x24 with scan, then without.
    assert_eq!(switches[12][0], 0x24);
    assert_eq!(switches[12][18], 1);
    assert_eq!(switches[13][18], 0);
    assert_eq!(mt.channel().unwrap().index, 0x24);
    assert!(!mt.channel().unwrap().scan);

    // Microsoft commands: MAC, idle time, channel candidates.
    let ms: Vec<&[u8]> = cmds
        .iter()
        .filter(|c| command_cmd(c) == regs::cmd::INIT_GAIN_OP)
        .map(|c| payload(c))
        .collect();
    assert_eq!(ms.len(), 3);
    assert_eq!(
        &ms[0][..10],
        [0, 0, 0, 0, 0x62, 0x45, 0xb4, 0xf2, 0x8d, 0xfc]
    );
    assert_eq!(ms[1], [5, 0, 0, 0, 64, 0, 0, 0]);
    let cand: Vec<u32> = ms[2]
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| u32::from_le_bytes(*c))
        .collect();
    assert_eq!(
        cand,
        [
            7, 1, 0x24, 11, 0x01, 0x06, 0x0b, 0x28, 0x2c, 0x30, 0x95, 0x99, 0x9d, 0xa1, 0xa5
        ]
    );

    // WoW reset, then beacon and its timer last.
    let wow: Vec<&[u8]> = cmds
        .iter()
        .filter(|c| command_cmd(c) == regs::cmd::WOW_FEATURE)
        .map(|c| payload(c))
        .collect();
    assert_eq!(
        wow,
        [&[3, 0, 0, 0, 0, 0, 0, 0][..], &[1, 0, 0, 0, 0, 0x24, 0, 0]]
    );
    let last = cmds.last().unwrap();
    assert_eq!(command_cmd(last), regs::cmd::BURST_WRITE);
    assert_eq!(&payload(last)[..4], &(0xc000u32 + 0x410000).to_le_bytes());
    assert_eq!(*multi_writes(&ops).last().unwrap(), (0x1114, 0x001f_0640));
}

#[test]
fn non_microsoft_address_is_forced() {
    let chip = chip();
    chip.set_efuse(0x04, &[0x6c, 0x5d, 0x3a, 1, 2, 3]);
    let mut mt = chip.mt76();
    mt.init_radio().unwrap();
    assert_eq!(mt.address(), [0x62, 0x45, 0xbd, 1, 2, 3]);
}

#[test]
fn init_continues_without_mcu_responses() {
    let chip = chip();
    chip.set_mcu_responds(false);
    let mut mt = chip.mt76();
    mt.init_radio().unwrap();
    // Only the first waiting command carried a sequence number.
    let cmds = commands(&chip.mock.take_ops());
    assert_eq!(cmds.iter().filter(|c| command_seq(c) != 0).count(), 1);
}

#[test]
fn beacon_layout() {
    let b = beacon(&[0x62, 0x45, 0xb4, 0xf2, 0x8d, 0xfc], 0x24, true);
    assert_eq!(b.len(), 76);
    assert_eq!(&b[..8], &[0x08, 0x00, 0x00, 0x20, 0x02, 0x00, 56, 0]);
    assert_eq!(&b[20..22], &[0x80, 0x00]);
    assert_eq!(&b[24..30], &[0xff; 6]);
    assert_eq!(&b[30..36], &[0x62, 0x45, 0xb4, 0xf2, 0x8d, 0xfc]);
    assert_eq!(&b[36..42], &[0x62, 0x45, 0xb4, 0xf2, 0x8d, 0xfc]);
    assert_eq!(&b[52..56], &[100, 0, 0x31, 0xc6]);
    assert_eq!(
        &b[56..],
        &[
            0, 0, 0xdd, 0x10, 0, 0x50, 0xf2, 0x11, 1, 0x10, 1, 0xa5, 0x30, 0x99, 0x24, 0, 0, 0, 0,
            0
        ]
    );
    assert_eq!(beacon(&[0; 6], 1, false)[66], 0);
}

#[test]
fn channel_power_offsets() {
    let c2g = CHANNELS[1]; // band 2, bw20 -> target [4], offset [6]
    assert_eq!(channel_power(&c2g, &[0, 0, 0, 0, 0x10, 0, 0x00, 0]), 0x10);
    assert_eq!(channel_power(&c2g, &[0, 0, 0, 0, 0x10, 0, 0xc3, 0]), 0x13);
    assert_eq!(channel_power(&c2g, &[0, 0, 0, 0, 0x10, 0, 0x83, 0]), 0x0d);
    assert_eq!(channel_power(&c2g, &[0, 0, 0, 0, 0x01, 0, 0x83, 0]), 0);
    let c5g = CHANNELS[9]; // band 2, bw80 -> target [5], offset [7]
    assert_eq!(channel_power(&c5g, &[0, 0, 0, 0, 0, 0x20, 0, 0xc1]), 0x21);
}

#[test]
fn crystal_trim() {
    // Fails the test if trim 1 is read when it should not be.
    let no_trim1 = || -> Result<[u8; 4]> { Err(Mt76Error::Timeout("trim1 must not be read")) };
    // Value 0x20, positive offset 3.
    assert_eq!(crystal_value([0, 0, 0x03, 0x20], no_trim1).unwrap(), 0x23);
    // Negative offset.
    assert_eq!(crystal_value([0, 0, 0x83, 0x20], no_trim1).unwrap(), 0x1d);
    // Offset byte 0xff ignored.
    assert_eq!(crystal_value([0, 0, 0xff, 0x20], no_trim1).unwrap(), 0x20);
    // No trim 2: fallback to trim 1, then default 0x14.
    assert_eq!(crystal_value([0; 4], || Ok([0, 0, 0x30, 0])).unwrap(), 0x30);
    assert_eq!(crystal_value([0; 4], || Ok([0; 4])).unwrap(), 0x14);
    // Clamped instead of wrapping.
    assert_eq!(crystal_value([0, 0, 0xa0, 0x10], no_trim1).unwrap(), 0);
}

#[test]
fn shutdown_turns_led_and_radio_off() {
    let chip = FakeChip::new();
    let mut mt = chip.mt76();
    mt.shutdown().unwrap();
    let cmds = commands(&chip.mock.take_ops());
    assert_eq!(command_cmd(&cmds[0]), regs::cmd::LED_MODE_OP);
    assert_eq!(payload(&cmds[0]), [2, 0, 0, 0]);
    assert_eq!(command_cmd(&cmds[1]), regs::cmd::POWER_SAVING_OP);
    assert_eq!(payload(&cmds[1]), [0x30, 0, 0, 0]);
}

#[test]
fn mac_format() {
    assert_eq!(
        MacFmt(&[0x62, 0x45, 0xb4, 0xf2, 0x8d, 0xfc]).to_string(),
        "62:45:b4:f2:8d:fc"
    );
}
