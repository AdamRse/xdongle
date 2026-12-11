use super::testing::{Ev, FakePad};
use super::*;

const KEY: u16 = EventType::KEY.0;
const ABS: u16 = EventType::ABSOLUTE.0;

fn pad() -> Gamepad<FakePad> {
    Gamepad::new(FakePad::default())
}

fn emitted(g: &Gamepad<FakePad>) -> &[Vec<Ev>] {
    &g.pad().emitted
}

#[test]
fn identical_reports_emit_nothing() {
    let mut g = pad();
    g.input(&InputReport::default()).unwrap();
    assert!(emitted(&g).is_empty());

    let r = InputReport {
        buttons: button::A,
        ..InputReport::default()
    };
    // The controller sends each state three times.
    for _ in 0..3 {
        g.input(&r).unwrap();
    }
    assert_eq!(emitted(&g), [vec![(KEY, KeyCode::BTN_SOUTH.0, 1)]]);
}

#[test]
fn buttons_map_as_xpad() {
    let mut g = pad();
    let all = BUTTONS.iter().fold(0, |m, (bit, _)| m | bit);
    g.input(&InputReport {
        buttons: all,
        ..InputReport::default()
    })
    .unwrap();
    let codes: Vec<u16> = emitted(&g)[0].iter().map(|e| e.1).collect();
    assert_eq!(
        codes,
        [
            KeyCode::BTN_SOUTH.0, // A
            KeyCode::BTN_EAST.0,  // B
            0x133,                // BTN_X
            0x134,                // BTN_Y
            KeyCode::BTN_TL.0,
            KeyCode::BTN_TR.0,
            KeyCode::BTN_SELECT.0, // View
            KeyCode::BTN_START.0,  // Menu
            KeyCode::BTN_THUMBL.0,
            KeyCode::BTN_THUMBR.0,
        ]
    );
    assert!(emitted(&g)[0].iter().all(|e| e.0 == KEY && e.2 == 1));

    g.input(&InputReport::default()).unwrap();
    assert_eq!(emitted(&g)[1].len(), BUTTONS.len());
    assert!(emitted(&g)[1].iter().all(|e| e.2 == 0));
}

#[test]
fn axes_and_inverted_y() {
    let mut g = pad();
    g.input(&InputReport {
        left_trigger: 1023,
        right_trigger: 512,
        left_x: -32768,
        left_y: -32768,
        right_x: 32767,
        right_y: 32767,
        buttons: 0,
    })
    .unwrap();
    assert_eq!(
        emitted(&g),
        [vec![
            (ABS, Abs::ABS_X.0, -32768),
            (ABS, Abs::ABS_Y.0, 32767),
            (ABS, Abs::ABS_RX.0, 32767),
            (ABS, Abs::ABS_RY.0, -32768),
            (ABS, Abs::ABS_Z.0, 1023),
            (ABS, Abs::ABS_RZ.0, 512),
        ]]
    );
}

#[test]
fn dpad_is_a_hat() {
    let mut g = pad();
    g.input(&InputReport {
        buttons: button::UP | button::RIGHT,
        ..InputReport::default()
    })
    .unwrap();
    g.input(&InputReport {
        buttons: button::DOWN | button::LEFT,
        ..InputReport::default()
    })
    .unwrap();
    assert_eq!(
        emitted(&g),
        [
            vec![(ABS, Abs::ABS_HAT0X.0, 1), (ABS, Abs::ABS_HAT0Y.0, -1)],
            vec![(ABS, Abs::ABS_HAT0X.0, -1), (ABS, Abs::ABS_HAT0Y.0, 1)],
        ]
    );
}

#[test]
fn guide_only_on_change() {
    let mut g = pad();
    g.guide(false).unwrap();
    g.guide(true).unwrap();
    g.guide(true).unwrap();
    g.guide(false).unwrap();
    assert_eq!(
        emitted(&g),
        [
            vec![(KEY, KeyCode::BTN_MODE.0, 1)],
            vec![(KEY, KeyCode::BTN_MODE.0, 0)],
        ]
    );
}

#[test]
fn identity_from_announce() {
    let a = Announce {
        address: [0; 6],
        vendor_id: 0x045e,
        product_id: 0x02ea,
        firmware: [3, 1, 1221, 0],
        hardware: [1284, 1, 1, 1],
    };
    assert_eq!(name(&a), "Microsoft Xbox One S Controller");
    assert_eq!(version(&a), 0x0301);
    let other = Announce {
        product_id: 0x1234,
        ..a
    };
    assert_eq!(name(&other), "Microsoft Xbox Controller");
}

#[test]
fn rest_values_match_the_initial_report() {
    // The device starts with these values: a first all-zero report must not
    // emit anything (Y at rest is !0 = −1).
    let rest = axes(&InputReport::default());
    assert_eq!(rest[1], (Abs::ABS_Y, -1));
    assert!(rest.iter().all(|(c, v)| {
        let (min, max, _, _) = range(*c);
        (min..=max).contains(v)
    }));
}
