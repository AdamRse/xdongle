use super::*;
use crate::gamepad::Uinput;
use std::sync::mpsc;
use std::time::{Duration, Instant};
use xdongle_core::gip::rumble::FfEvent;
use xdongle_core::gip::{OutPacket, cmd, opt};

/// Real uinput: a gamepad created by an ANNOUNCE, a game playing an
/// effect, the requests reaching the event loop queue
/// (`cargo test -- --ignored`).
#[test]
#[ignore = "needs /dev/uinput"]
fn requests_of_a_real_gamepad_reach_the_event_loop() {
    let (tx, rx) = mpsc::sync_channel(64);
    let pads = Arc::new(Mutex::new(Controllers::new(Uinput { rumble: true })));
    let ff = FfThread::start(&pads, &tx).unwrap();
    let mut data = vec![0x7e, 0xed, 1, 2, 3, 4, 0, 0, 0x5e, 0x04, 0xea, 0x02];
    data.extend_from_slice(&[0; 16]);
    let frame = OutPacket::new(cmd::ANNOUNCE, opt::INTERNAL, 1, &data).unwrap();
    pads.lock()
        .unwrap()
        .process(4, 77, frame.as_bytes(), &mut |_| {})
        .unwrap();

    // Find our node (udev grants access shortly after creation).
    let start = Instant::now();
    let mut dev = loop {
        let found = evdev::enumerate().find(|(_, d)| {
            d.name() == Some("Microsoft Xbox One S Controller") && d.supported_ff().is_some()
        });
        if let Some((_, d)) = found {
            break d;
        }
        assert!(start.elapsed() < Duration::from_secs(2), "device not found");
        std::thread::sleep(Duration::from_millis(20));
    };
    let mut effect = dev
        .upload_ff_effect(evdev::FFEffectData {
            direction: 0,
            trigger: evdev::FFTrigger::default(),
            replay: evdev::FFReplay {
                length: 0,
                delay: 0,
            },
            kind: evdev::FFEffectKind::Rumble {
                strong_magnitude: 0x4000,
                weak_magnitude: 0,
            },
        })
        .unwrap();
    effect.play(1).unwrap();

    let mut got = Vec::new();
    while got.len() < 2 {
        if let Msg::Gip {
            wcid: 4,
            assoc_id: 77,
            event: HostEvent::Ff(ev),
        } = rx.recv_timeout(Duration::from_secs(2)).unwrap()
            && !matches!(ev, FfEvent::Gain(_))
        {
            got.push(ev);
        }
    }
    assert!(matches!(got[0], FfEvent::Upload { .. }));
    assert!(matches!(got[1], FfEvent::Play { count: 1, .. }));
    drop(effect);
    drop(dev);
    // Removal wakes the thread, which lets the device go.
    pads.lock().unwrap().retain(|_| 0);
    ff.stop();
}
