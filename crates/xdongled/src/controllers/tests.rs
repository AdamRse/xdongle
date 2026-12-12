use super::*;
use crate::gamepad::testing::FakeBackend;
use xdongle_core::gip::report::button;
use xdongle_core::gip::{OutPacket, cmd, opt};

/// Packet bytes, built with the host encoder (data ≤ 58 bytes).
fn pkt(command: u8, options: u8, seq: u8, data: &[u8]) -> Vec<u8> {
    OutPacket::new(command, options, seq, data)
        .unwrap()
        .as_bytes()
        .to_vec()
}

fn announce() -> Vec<u8> {
    let mut d = vec![0x7e, 0xed, 1, 2, 3, 4, 0, 0, 0x5e, 0x04, 0xea, 0x02];
    d.extend_from_slice(&[0; 16]);
    d
}

fn run(c: &mut Controllers<FakeBackend>, wcid: u8, assoc: u32, frame: &[u8]) -> Vec<HostEvent> {
    let mut ev = Vec::new();
    c.process(wcid, assoc, frame, &mut |e| ev.push(e)).unwrap();
    ev
}

#[test]
fn announce_and_status() {
    let mut c = Controllers::new(FakeBackend::default());
    let frame = pkt(cmd::ANNOUNCE, opt::INTERNAL | opt::ACK, 1, &announce());
    let ev = run(&mut c, 2, 1, &frame);
    assert_eq!(ev.len(), 2);
    assert!(matches!(ev[0], HostEvent::Send(_)));
    assert!(matches!(ev[1], HostEvent::Announce(a) if a.product_id == 0x02ea));

    let ev = run(
        &mut c,
        2,
        1,
        &pkt(cmd::STATUS, opt::INTERNAL, 2, &[0x86, 0, 0, 0]),
    );
    assert!(ev.is_empty());
    let ev = run(
        &mut c,
        2,
        1,
        &pkt(cmd::STATUS, opt::INTERNAL, 3, &[0x06, 0, 0, 0]),
    );
    assert_eq!(ev, [HostEvent::PoweredOff]);
}

#[test]
fn inputs_produce_no_event() {
    let mut c = Controllers::new(FakeBackend::default());
    let mut input = vec![0u8; 14];
    input[0] = 0x10;
    let ev = run(&mut c, 1, 1, &pkt(cmd::INPUT, 0, 1, &input));
    assert!(ev.is_empty());
    assert_eq!(c.slots[0].input.buttons, 0x10);
    // New association in the slot: state reset.
    run(&mut c, 1, 2, &[]);
    assert_eq!(c.slots[0].input.buttons, 0);
}

#[test]
fn bad_wcid_and_errors() {
    let mut c = Controllers::new(FakeBackend::default());
    let frame = pkt(cmd::INPUT, 0, 1, &[0; 14]);
    assert_eq!(c.process(0, 1, &frame, &mut |_| {}), Ok(0));
    assert_eq!(c.process(17, 1, &frame, &mut |_| {}), Ok(0));
    assert!(
        c.process(1, 1, &pkt(cmd::INPUT, 0, 1, &[0; 3]), &mut |_| {})
            .is_err()
    );
}

/// Frames captured from the user's Xbox One S controller (`045e:02ea`,
/// firmware 3.1.1221.0) in step 04, in order: chunked IDENTIFY (218 bytes,
/// 4 chunks + empty completion), INPUT (RB held, A pressed), STATUS,
/// Guide down/up (VIRTUAL_KEY with ACK).
const REAL: [&str; 10] = [
    "04f0013ada011000010000000000000000000000da009b0016003b003c0045004d006a0000000000000000000901000000010001000100020001000300020000",
    "04a001ba003a000200010002000200020003000300010000080102030406070c1e07010405060a0c1e011a0057696e646f77732e58626f782e496e7075742e47",
    "04a001ba0074616d657061640356ff7697fd9b8145ad45b645bba526d62c402e08df07e145a5aba3127af197b5e71ff3b88673e940a9f82f21263acfb7021700",
    "04b0012cae01200e000100100000000000000000000000000000001700093c00010008000000000000000000000000000000",
    "04a00100da01",
    "2000010e0020000000004310dffb2307b3f9",
    "2000020e1020000000004310dffb2307b3f9",
    "0320010486010000",
    "07300102015b",
    "07300202005b",
];

fn unhex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

#[test]
fn replays_the_real_capture() {
    let mut c = Controllers::new(FakeBackend::default());
    let mut ev = Vec::new();
    for f in REAL {
        let n = c.process(1, 1, &unhex(f), &mut |e| ev.push(e)).unwrap();
        assert_eq!(n, 1, "{f}");
    }
    let acks: Vec<Vec<u8>> = ev
        .iter()
        .filter_map(|e| match e {
            HostEvent::Send(p) => Some(p.as_bytes().to_vec()),
            _ => None,
        })
        .collect();
    assert_eq!(
        acks,
        [
            // First IDENTIFY chunk: 58 received, 160 remaining.
            unhex("012001090004203a000000a000"),
            // Last chunk (ACK flag): 218 received.
            unhex("01200109000420da0000000000"),
            // Guide down / up: 2 bytes.
            unhex("01200109000720020000000000"),
            unhex("01200209000720020000000000"),
        ]
    );
    assert!(ev.contains(&HostEvent::Identified));
    let s = &c.slots[0];
    assert_eq!(s.input.buttons, button::A | button::RB);
    assert_eq!((s.input.left_x, s.input.left_y), (0x1043, -1057));
    assert_eq!(
        s.battery.map(|b| b.to_string()).as_deref(),
        Some("batteries high")
    );
    assert!(!s.guide);
}

fn announce_frame(seq: u8) -> Vec<u8> {
    pkt(cmd::ANNOUNCE, opt::INTERNAL | opt::ACK, seq, &announce())
}

fn input_frame(seq: u8, buttons: u16) -> Vec<u8> {
    let mut d = vec![0; 14];
    d[..2].copy_from_slice(&buttons.to_le_bytes());
    pkt(cmd::INPUT, 0, seq, &d)
}

const KEY: u16 = 0x01;
const BTN_SOUTH: u16 = 0x130;
const BTN_MODE: u16 = 0x13c;

#[test]
fn announce_creates_one_gamepad_fed_by_inputs() {
    let mut c = Controllers::new(FakeBackend::default());
    assert!(c.pad(1).is_none());
    run(&mut c, 1, 1, &announce_frame(1));
    run(&mut c, 1, 1, &announce_frame(2));
    assert_eq!(c.backend.created, 1);
    assert_eq!(
        c.pad(1).map(|p| p.name.as_str()),
        Some("Microsoft Xbox One S Controller")
    );

    // Each state arrives three times: one write only.
    for seq in 3..6 {
        run(&mut c, 1, 1, &input_frame(seq, button::A));
    }
    run(
        &mut c,
        1,
        1,
        &pkt(cmd::VIRTUAL_KEY, opt::INTERNAL, 6, &[1, 0x5b]),
    );
    let pad = c.pad(1).unwrap();
    assert_eq!(
        pad.emitted,
        [vec![(KEY, BTN_SOUTH, 1)], vec![(KEY, BTN_MODE, 1)]]
    );
}

#[test]
fn gamepad_removed_when_turned_off_or_replaced() {
    let mut c = Controllers::new(FakeBackend::default());
    run(&mut c, 1, 1, &announce_frame(1));
    run(
        &mut c,
        1,
        1,
        &pkt(cmd::STATUS, opt::INTERNAL, 2, &[0x06, 0, 0, 0]),
    );
    assert!(c.pad(1).is_none());

    run(&mut c, 1, 1, &announce_frame(3));
    assert!(c.pad(1).is_some());
    // Another controller in the same slot: the old gamepad goes away.
    run(&mut c, 1, 2, &input_frame(1, 0));
    assert!(c.pad(1).is_none());
    assert_eq!(c.backend.created, 2);
}

#[test]
fn retain_removes_departed_clients() {
    let mut c = Controllers::new(FakeBackend::default());
    run(&mut c, 1, 1, &announce_frame(1));
    run(&mut c, 3, 7, &announce_frame(1));
    c.retain(|w| if w == 3 { 7 } else { 0 });
    assert!(c.pad(1).is_none());
    assert!(c.pad(3).is_some());
}

#[test]
fn reception_goes_on_without_uinput() {
    let mut c = Controllers::new(FakeBackend {
        fail: true,
        ..FakeBackend::default()
    });
    let ev = run(&mut c, 1, 1, &announce_frame(1));
    assert!(matches!(ev[1], HostEvent::Announce(_)));
    assert!(c.pad(1).is_none());
    run(&mut c, 1, 1, &input_frame(2, button::A));
}

#[test]
fn rumble_requests_carry_the_association_and_gamepad_changes_wake_the_ff_thread() {
    use crate::ff::Waker;
    use xdongle_core::gip::rumble::FfEvent;

    let mut c = Controllers::new(FakeBackend::default());
    let waker = Waker::new().unwrap();
    c.set_waker(waker.clone());
    run(&mut c, 2, 9, &announce_frame(1));
    assert!(waker.clear(), "gamepad created");
    assert!(!waker.clear());

    c.pad_mut(2).unwrap().ff = vec![FfEvent::Gain(0x1234), FfEvent::Play { id: 0, count: 1 }];
    let mut got = Vec::new();
    c.ff_read(2, &mut |a, ev| got.push((a, ev)));
    assert_eq!(
        got,
        [
            (9, FfEvent::Gain(0x1234)),
            (9, FfEvent::Play { id: 0, count: 1 })
        ]
    );
    // Unknown clients: nothing.
    c.ff_read(5, &mut |_, _| unreachable!());
    c.ff_read(0, &mut |_, _| unreachable!());
    assert!(!waker.clear());

    // A failing device is removed.
    c.pad_mut(2).unwrap().ff_fail = true;
    c.ff_read(2, &mut |_, _| {});
    assert!(c.pad(2).is_none());
    assert!(waker.clear(), "gamepad removed");

    // Removal by retain wakes too.
    run(&mut c, 3, 4, &announce_frame(1));
    assert!(waker.clear());
    c.retain(|_| 0);
    assert!(c.pad(3).is_none());
    assert!(waker.clear());
    // Fake pads have nothing to watch.
    let mut fds = Vec::new();
    c.ff_fds(&mut fds);
    assert!(fds.is_empty());
}
