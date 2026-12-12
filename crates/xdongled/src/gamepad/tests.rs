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
        extra: 0,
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

/// Real uinput round trip, as a game would do it: needs write access to
/// `/dev/uinput` and the created event node (`cargo test -- --ignored`).
#[test]
#[ignore = "needs /dev/uinput"]
fn real_uinput_rumble_round_trip() {
    use evdev::{FFEffectData, FFReplay, FFTrigger};
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    let announce = xdongle_core::gip::Announce::parse(&{
        let mut d = vec![0x7e, 0xed, 1, 2, 3, 4, 0, 0, 0x5e, 0x04, 0xea, 0x02];
        d.extend_from_slice(&[0; 16]);
        d
    })
    .unwrap();
    let mut pad = Uinput { rumble: true }
        .create(&announce, &xdongle_core::gip::Profile::default())
        .unwrap();
    let node = pad
        .dev
        .enumerate_dev_nodes_blocking()
        .unwrap()
        .flatten()
        .next()
        .unwrap();

    // The game: upload, play, stop, erase (each upload/erase blocks until
    // the device answers).
    let (tx, rx) = mpsc::channel();
    let game = std::thread::spawn(move || {
        // udev grants access (uaccess ACL) shortly after creation.
        let start = Instant::now();
        let mut dev = loop {
            match evdev::Device::open(&node) {
                Ok(d) => break d,
                Err(e) if start.elapsed() > Duration::from_secs(2) => {
                    unreachable!("cannot open {}: {e}", node.display())
                }
                Err(_) => std::thread::sleep(Duration::from_millis(20)),
            }
        };
        let mut effect = dev
            .upload_ff_effect(FFEffectData {
                direction: 0,
                trigger: FFTrigger::default(),
                replay: FFReplay {
                    length: 500,
                    delay: 20,
                },
                kind: FFEffectKind::Rumble {
                    strong_magnitude: 0xffff,
                    weak_magnitude: 0x8000,
                },
            })
            .unwrap();
        effect.play(2).unwrap();
        effect.stop().unwrap();
        tx.send(effect.id()).unwrap();
        drop(effect);
    });

    let mut got = Vec::new();
    let until = Instant::now() + Duration::from_secs(5);
    while Instant::now() < until && !matches!(got.last(), Some(FfEvent::Erase { .. })) {
        pad.ff_read(&mut |ev| got.push(ev)).unwrap();
        std::thread::sleep(Duration::from_millis(5));
    }
    game.join().unwrap();
    let id = u8::try_from(rx.recv().unwrap()).unwrap();
    let effect = Effect {
        strong: 0xffff,
        weak: 0x8000,
        length_ms: 500,
        delay_ms: 20,
    };
    let got: Vec<_> = got
        .into_iter()
        .filter(|e| !matches!(e, FfEvent::Gain(_)))
        .collect();
    assert_eq!(
        got,
        [
            FfEvent::Upload { id, effect },
            FfEvent::Play { id, count: 2 },
            FfEvent::Play { id, count: 0 },
            // The kernel stops an effect before erasing it.
            FfEvent::Play { id, count: 0 },
            FfEvent::Erase { id },
        ]
    );
}

/// Real uinput: the Share and paddle codes are accepted by the kernel and
/// listed by the device (`cargo test -- --ignored`).
#[test]
#[ignore = "needs /dev/uinput"]
fn real_uinput_share_and_paddles() {
    use std::time::{Duration, Instant};
    use xdongle_core::gip::report::GUID_SHARE;
    use xdongle_core::gip::{Identify, Profile};

    let announce = Announce::parse(&{
        let mut d = vec![
            0x7e, 0xed, 1, 2, 3, 4, 0, 0, 0x5e, 0x04, 0x00, 0x0b, 5, 0, 11, 0,
        ];
        d.extend_from_slice(&[0; 12]);
        d
    })
    .unwrap();
    let mut desc = vec![0u8; 32];
    desc[26] = 16;
    desc[28] = 20;
    desc.extend_from_slice(&[1, 1, 0, b'G', 1]);
    desc.extend_from_slice(&GUID_SHARE);
    let profile = Profile::new(&announce, Identify::parse(&desc).as_ref());
    assert!(profile.has_share() && profile.paddles.any());

    let mut pad = Uinput { rumble: false }
        .create(&announce, &profile)
        .unwrap();
    let node = pad
        .dev
        .enumerate_dev_nodes_blocking()
        .unwrap()
        .flatten()
        .next()
        .unwrap();
    let start = Instant::now();
    let dev = loop {
        match evdev::Device::open(&node) {
            Ok(d) => break d,
            Err(e) if start.elapsed() > Duration::from_secs(2) => {
                unreachable!("cannot open {}: {e}", node.display())
            }
            Err(_) => std::thread::sleep(Duration::from_millis(20)),
        }
    };
    let keys = dev.supported_keys().unwrap();
    for (_, code) in EXTRA {
        assert!(keys.contains(code), "{code:?}");
    }
    pad.emit(&[key(KeyCode::KEY_RECORD, true), key(EXTRA[0].1, true)])
        .unwrap();
}
