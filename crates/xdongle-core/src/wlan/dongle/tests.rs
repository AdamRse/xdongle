use super::*;
use crate::mt76::message::port;
use crate::mt76::regs;
use crate::mt76::testing::{FakeChip, command_cmd, command_seq};
use crate::usb::mock::{MockTransport, Op};
use crate::wlan::rx::fc;
use crate::wlan::rx::tests::{CTRL, DONGLE, message, wlan_frame};

struct Setup {
    chip: FakeChip,
    dongle: Dongle<Arc<MockTransport>>,
    rx: RxHandler,
}

/// Dongle on a fake chip whose MCU answers through the response signal
/// directly (stands for the reader thread).
fn setup() -> Setup {
    let chip = FakeChip::new();
    let mut mt = chip.mt76();
    mt.set_address(DONGLE);
    let dongle = Dongle::new(mt);
    let signal = Arc::clone(&dongle.shared.responses);
    chip.mock.set_bulk_out_handler(Box::new(move |msg| {
        let seq = command_seq(msg);
        if msg[3] & 0xc0 == 0x40 && seq != 0 {
            signal.notify(seq);
        }
        None
    }));
    let rx = dongle.rx_handler();
    Setup { chip, dongle, rx }
}

/// MCU commands sent, as (cmd, payload) without padding concerns.
fn commands(chip: &FakeChip) -> Vec<(u8, Vec<u8>)> {
    chip.mock
        .take_ops()
        .into_iter()
        .filter_map(|op| match op {
            Op::BulkOut(d) if d[3] & 0xc0 == 0x40 => {
                Some((command_cmd(&d), d[4..d.len() - 4].to_vec()))
            }
            Op::BulkOut(d) => Some((0xff, d[4..d.len() - 4].to_vec())),
            _ => None,
        })
        .collect()
}

fn leds(cmds: &[(u8, Vec<u8>)]) -> Vec<u8> {
    cmds.iter()
        .filter(|(c, _)| *c == regs::cmd::LED_MODE_OP)
        .map(|(_, p)| p[0])
        .collect()
}

fn rx_filter_writes(ops: &[Op]) -> Vec<u32> {
    ops.iter()
        .filter_map(|op| match op {
            Op::ControlOut {
                request: 0x06,
                index: 0x1400,
                data,
                ..
            } => Some(u32::from_le_bytes([data[0], data[1], data[2], data[3]])),
            _ => None,
        })
        .collect()
}

#[test]
fn responses_are_signalled_and_waiting_is_on() {
    let s = setup();
    assert!(s.dongle.mt.waits_responses());
    let m = message(port::CPU_RX, event::CMD_DONE, 3, &[]);
    assert_eq!(s.rx.handle(&m), Ok(Rx::Done));
}

#[test]
fn pairing_on_then_timeout() {
    let mut s = setup();
    let t0 = Instant::now();
    s.dongle.handle(Event::PairCommand, t0).unwrap();
    assert!(s.dongle.is_pairing());
    let ops = s.chip.mock.ops();
    assert_eq!(rx_filter_writes(&ops), [regs::RX_FILTER_PROMISCUOUS]);
    let cmds = commands(&s.chip);
    assert_eq!(leds(&cmds), [LedMode::Blink as u8]);
    // Beacon with the pairing flag.
    let beacon = cmds
        .iter()
        .find(|(c, _)| *c == regs::cmd::BURST_WRITE)
        .unwrap();
    assert_eq!(beacon.1[4 + 20 + 36 + 10], 1);

    // Again: nothing sent.
    s.dongle.handle(Event::Button, t0).unwrap();
    assert!(commands(&s.chip).is_empty());

    assert_eq!(s.dongle.next_deadline(), Some(t0 + PAIR_SCAN_INTERVAL));
    s.dongle.tick(t0 + PAIRING_TIMEOUT).unwrap();
    assert!(!s.dongle.is_pairing());
    let ops = s.chip.mock.ops();
    assert_eq!(rx_filter_writes(&ops), [regs::RX_FILTER_NORMAL]);
    assert_eq!(leds(&commands(&s.chip)), [LedMode::Off as u8]);
    assert_eq!(s.dongle.next_deadline(), None);
}

#[test]
fn pairing_scan_rotates_only_when_quiet() {
    let mut s = setup();
    let t0 = Instant::now();
    s.dongle.handle(Event::PairCommand, t0).unwrap();
    commands(&s.chip);

    // Quiet for 2 s: next channel (index 0 -> 1, channel 6).
    let t1 = t0 + PAIR_SCAN_INTERVAL;
    s.dongle.tick(t1).unwrap();
    let cmds = commands(&s.chip);
    assert_eq!(cmds.len(), 2);
    assert_eq!(cmds[0].0, regs::cmd::SWITCH_CHANNEL_OP);
    assert_eq!(cmds[0].1[0], 6);
    assert_eq!(s.dongle.mt.channel_index(), Some(1));
    // Beacon rewritten: pairing flag and new channel.
    assert_eq!(cmds[1].0, regs::cmd::BURST_WRITE);
    assert_eq!(cmds[1].1[4 + 20 + 36 + 10], 1);
    assert_eq!(cmds[1].1[4 + 20 + 36 + 14], 6);

    // Something heard: no rotation.
    s.dongle
        .shared
        .set_last_rx(t1 + Duration::from_millis(1500));
    s.dongle.tick(t1 + PAIR_SCAN_INTERVAL).unwrap();
    assert!(commands(&s.chip).is_empty());

    // A client: no rotation either.
    s.dongle
        .handle(Event::Associate { address: CTRL }, t1)
        .unwrap();
    commands(&s.chip);
    s.dongle.tick(t1 + PAIR_SCAN_INTERVAL * 4).unwrap();
    assert!(
        commands(&s.chip)
            .iter()
            .all(|(c, _)| *c != regs::cmd::SWITCH_CHANNEL_OP)
    );
}

#[test]
fn channel_scan_can_be_disabled() {
    let mut s = setup();
    s.dongle.set_channel_scan(false);
    let t0 = Instant::now();
    s.dongle.handle(Event::PairCommand, t0).unwrap();
    commands(&s.chip);
    assert_eq!(s.dongle.next_deadline(), Some(t0 + PAIRING_TIMEOUT));
    s.dongle.tick(t0 + PAIR_SCAN_INTERVAL * 3).unwrap();
    assert!(commands(&s.chip).is_empty());
}

#[test]
fn pairing_request_answers_and_stops_pairing() {
    let mut s = setup();
    let t0 = Instant::now();
    s.dongle.handle(Event::Button, t0).unwrap();
    commands(&s.chip);
    let m = wlan_frame(fc::RESERVED, 0, DONGLE, CTRL, &[0x70, 0x01]);
    let Rx::Event(ev) = s.rx.handle(&m).unwrap() else {
        unreachable!()
    };
    assert_eq!(ev, Event::PairClient { address: CTRL });
    s.dongle.handle(ev, t0).unwrap();
    let cmds = commands(&s.chip);
    // Pairing response (WLAN frame), then pairing off, LED off.
    assert_eq!(cmds[0].0, 0xff);
    assert_eq!(cmds[0].1[20 + 24..20 + 26], [0x70, 0x02]);
    assert!(!s.dongle.is_pairing());
    assert_eq!(leds(&cmds), [LedMode::Off as u8]);
}

#[test]
fn association_data_and_disassociation() {
    let mut s = setup();
    let t0 = Instant::now();
    // Requests for another adapter or from invalid addresses: ignored.
    let other = wlan_frame(fc::ASSOC_REQ, 0, [0x62, 0x45, 0, 0, 0, 1], CTRL, &[]);
    assert_eq!(s.rx.handle(&other), Ok(Rx::Done));
    let bad = wlan_frame(fc::ASSOC_REQ, 0, DONGLE, [0xff; 6], &[]);
    assert_eq!(s.rx.handle(&bad), Ok(Rx::Done));

    let m = wlan_frame(fc::ASSOC_REQ, 0, DONGLE, CTRL, &[]);
    let Rx::Event(ev) = s.rx.handle(&m).unwrap() else {
        unreachable!()
    };
    s.dongle.handle(ev, t0).unwrap();
    assert_eq!(s.dongle.client_count(), 1);
    let cmds = commands(&s.chip);
    assert_eq!(cmds[1].0, regs::cmd::INIT_GAIN_OP);
    assert_eq!(cmds[1].1[..5], [1, 0, 0, 0, 0]);
    assert_eq!(leds(&cmds), [LedMode::On as u8]);

    // Data from the client, and from a stranger using its WCID.
    let gip = [0x02, 0x20, 0x01, 0x1c];
    let m = wlan_frame(fc::QOS_DATA, 1, DONGLE, CTRL, &gip);
    assert_eq!(
        s.rx.handle(&m),
        Ok(Rx::Data {
            wcid: 1,
            assoc_id: 1,
            payload: &gip
        })
    );
    s.rx.gip_started(1, 1);
    let m = wlan_frame(fc::QOS_DATA, 1, DONGLE, [2, 0, 0, 0, 0, 9], &gip);
    assert_eq!(s.rx.handle(&m), Ok(Rx::Done));

    // Same controller associating again after talking: kept.
    s.dongle
        .handle(Event::Associate { address: CTRL }, t0 + REASSOC_MIN_AGE)
        .unwrap();
    assert!(commands(&s.chip).is_empty());

    // Disassociation from someone else: ignored; from the client: removed.
    let m = wlan_frame(fc::DISASSOC, 1, DONGLE, [2, 0, 0, 0, 0, 9], &[0, 0]);
    assert_eq!(s.rx.handle(&m), Ok(Rx::Done));
    let m = wlan_frame(fc::DISASSOC, 1, DONGLE, CTRL, &[0, 0]);
    let Rx::Event(ev) = s.rx.handle(&m).unwrap() else {
        unreachable!()
    };
    assert_eq!(
        ev,
        Event::Disassociate {
            wcid: 1,
            assoc_id: 1
        }
    );
    s.dongle.handle(ev, t0).unwrap();
    assert_eq!(s.dongle.client_count(), 0);
    let cmds = commands(&s.chip);
    assert_eq!(cmds[0].1[..5], [2, 0, 0, 0, 0]);
    assert_eq!(leds(&cmds), [LedMode::Off as u8]);

    // A stale event for the old association does nothing.
    s.dongle.handle(ev, t0).unwrap();
    assert!(commands(&s.chip).is_empty());
}

#[test]
fn client_lost_event() {
    let mut s = setup();
    let t0 = Instant::now();
    s.dongle
        .handle(Event::Associate { address: CTRL }, t0)
        .unwrap();
    let m = message(port::CPU_RX, event::CLIENT_LOST, 0, &[1, 0, 0, 0]);
    assert_eq!(
        s.rx.handle(&m),
        Ok(Rx::Event(Event::Disassociate {
            wcid: 1,
            assoc_id: 1
        }))
    );
    let m = message(port::CPU_RX, event::CLIENT_LOST, 0, &[2, 0, 0, 0]);
    assert_eq!(s.rx.handle(&m), Ok(Rx::Done));
}

#[test]
fn silent_clients_are_dropped() {
    let mut s = setup();
    let t0 = Instant::now();
    s.dongle
        .handle(Event::Associate { address: CTRL }, t0)
        .unwrap();
    // Associating again quickly: kept.
    s.dongle
        .handle(Event::Associate { address: CTRL }, t0)
        .unwrap();
    assert_eq!(s.dongle.client_count(), 1);
    commands(&s.chip);
    // Later, still silent: dropped and associated in a new slot.
    s.dongle
        .handle(Event::Associate { address: CTRL }, t0 + REASSOC_MIN_AGE)
        .unwrap();
    assert_eq!(s.dongle.shared.clients().find(&CTRL), Some(2));

    assert_eq!(
        s.dongle.next_deadline(),
        Some(t0 + REASSOC_MIN_AGE + HANDSHAKE_TIMEOUT)
    );
    s.dongle
        .tick(t0 + REASSOC_MIN_AGE + HANDSHAKE_TIMEOUT)
        .unwrap();
    assert_eq!(s.dongle.client_count(), 0);
    assert_eq!(s.dongle.next_deadline(), None);
}

#[test]
fn start_turns_the_led_off() {
    let mut s = setup();
    s.dongle.start().unwrap();
    assert_eq!(leds(&commands(&s.chip)), [LedMode::Off as u8]);
    assert_eq!(s.dongle.next_deadline(), None);
}

#[test]
fn data_to_client_and_shutdown() {
    let mut s = setup();
    let t0 = Instant::now();
    assert!(s.dongle.send_client_data(1, &[1]).is_err());
    s.dongle
        .handle(Event::Associate { address: CTRL }, t0)
        .unwrap();
    commands(&s.chip);
    s.dongle.send_client_data(1, &[1, 2, 3]).unwrap();
    let cmds = commands(&s.chip);
    assert_eq!(cmds[0].0, regs::cmd::PACKET_TX);
    s.dongle.shutdown().unwrap();
    let cmds = commands(&s.chip);
    assert_eq!(cmds[0].1[..5], [2, 0, 0, 0, 0]);
    let last: Vec<u8> = cmds.iter().rev().take(2).map(|(c, _)| *c).collect();
    assert_eq!(last, [regs::cmd::POWER_SAVING_OP, regs::cmd::LED_MODE_OP]);
    assert_eq!(s.dongle.client_count(), 0);
}
