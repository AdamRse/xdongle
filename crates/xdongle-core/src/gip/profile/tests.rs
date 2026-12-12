use super::*;
use crate::gip::report::tests::{announce_bytes, identify_bytes};

fn announce(pid: u16, major: u16, minor: u16) -> Announce {
    let mut d = announce_bytes();
    d[10..12].copy_from_slice(&pid.to_le_bytes());
    d[12..14].copy_from_slice(&major.to_le_bytes());
    d[14..16].copy_from_slice(&minor.to_le_bytes());
    Announce::parse(&d).unwrap()
}

const GAMEPAD: &str = "Windows.Xbox.Input.Gamepad";

#[test]
fn paddles_by_model_and_firmware() {
    assert_eq!(Paddles::of(&announce(0x02ea, 5, 17)), Paddles::None);
    assert_eq!(Paddles::of(&announce(0x0b12, 5, 17)), Paddles::None);
    assert_eq!(Paddles::of(&announce(0x02e3, 1, 0)), Paddles::Elite);
    assert_eq!(Paddles::of(&announce(0x0b00, 4, 300)), Paddles::Elite2V4);
    assert_eq!(Paddles::of(&announce(0x0b00, 5, 0)), Paddles::Elite2V510);
    assert_eq!(Paddles::of(&announce(0x0b00, 5, 10)), Paddles::Elite2V510);
    assert_eq!(Paddles::of(&announce(0x0b00, 5, 11)), Paddles::Elite2V511);
    assert_eq!(Paddles::of(&announce(0x0b00, 6, 0)), Paddles::Elite2V511);
    // Elite 2 Core: not handled (as xone).
    assert_eq!(Paddles::of(&announce(0x0b22, 5, 17)), Paddles::None);
    // Other vendor with the same product id.
    let mut a = announce(0x0b00, 5, 17);
    a.vendor_id = 0x0e6f;
    assert_eq!(Paddles::of(&a), Paddles::None);
    assert!(Paddles::Elite2V511.needs_extra_data());
    assert!(!Paddles::Elite2V510.needs_extra_data());
}

#[test]
fn one_s_has_nothing_extra() {
    let d = identify_bytes(&[GAMEPAD], &[[1; 16]]);
    let id = Identify::parse(&d);
    let p = Profile::new(&announce(0x02ea, 5, 17), id.as_ref());
    assert!(!p.has_share());
    assert!(!p.paddles.any());
    assert_eq!(p.input_extra(&[0xff; 30], 0), 0);
    assert_eq!(p.firmware_extra(&[0xff; 16], 0), None);
}

#[test]
fn share_from_the_end() {
    let d = identify_bytes(&[GAMEPAD], &[GUID_SHARE]);
    let id = Identify::parse(&d);
    let p = Profile::new(&announce(0x0b12, 5, 17), id.as_ref());
    assert!(p.has_share());
    let mut input = [0u8; 32];
    assert_eq!(p.input_extra(&input, 0), 0);
    input[32 - 18] = 1;
    assert_eq!(p.input_extra(&input, 0), extra::SHARE);
    // Too short for the Share byte: released, no panic.
    assert_eq!(p.input_extra(&input[..14], 0), 0);
}

#[test]
fn share_shifted_by_dli() {
    let d = identify_bytes(&[GAMEPAD], &[GUID_DLI, GUID_SHARE]);
    let id = Identify::parse(&d);
    let p = Profile::new(&announce(0x0b12, 5, 17), id.as_ref());
    let mut input = [0u8; 40];
    input[40 - 18] = 1;
    assert_eq!(p.input_extra(&input, 0), 0);
    input[40 - 26] = 1;
    assert_eq!(p.input_extra(&input, 0), extra::SHARE);
}

#[test]
fn no_identify_no_share() {
    let p = Profile::new(&announce(0x0b12, 5, 17), None);
    assert!(!p.has_share());
}

#[test]
fn elite_paddle_order() {
    let p = Profile::new(&announce(0x02e3, 4, 0), None);
    let mut input = [0u8; 29];
    for (raw, want) in [
        (0b0001, extra::GRIP_L),
        (0b0010, extra::GRIP_R),
        (0b0100, extra::GRIP_L2),
        (0b1000, extra::GRIP_R2),
        (0b1111, extra::PADDLES),
    ] {
        input[28] = raw;
        assert_eq!(p.input_extra(&input, 0), want, "raw {raw:#06b}");
    }
    assert_eq!(p.input_extra(&input[..28], 0), 0);
}

#[test]
fn elite_2_paddles_in_input() {
    let v4 = Profile::new(&announce(0x0b00, 4, 0), None);
    let v510 = Profile::new(&announce(0x0b00, 5, 10), None);
    let mut input = [0u8; 30];
    input[14] = 0xf1;
    input[18] = 0x02;
    assert_eq!(v4.input_extra(&input, 0), extra::GRIP_R);
    assert_eq!(v510.input_extra(&input, 0), extra::GRIP_R2);
}

#[test]
fn elite_2_paddles_in_firmware_packet() {
    let p = Profile::new(&announce(0x0b00, 5, 11), None);
    let mut fw = [0u8; 16];
    fw[14] = 0b1001;
    let e = p.firmware_extra(&fw, 0);
    assert_eq!(e, Some(extra::GRIP_R | extra::GRIP_L2));
    // Input packets keep the paddles of the last FIRMWARE packet.
    assert_eq!(
        p.input_extra(&[0u8; 30], e.unwrap_or(0)),
        extra::GRIP_R | extra::GRIP_L2
    );
    assert_eq!(p.firmware_extra(&fw[..15], 0), None);
    fw[14] = 0;
    assert_eq!(p.firmware_extra(&fw, e.unwrap_or(0)), Some(0));
}
