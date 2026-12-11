use super::*;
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

fn run(c: &mut Controllers, wcid: u8, assoc: u32, frame: &[u8]) -> Vec<HostEvent> {
    let mut ev = Vec::new();
    c.process(wcid, assoc, frame, &mut |e| ev.push(e)).unwrap();
    ev
}

#[test]
fn announce_and_status() {
    let mut c = Controllers::new();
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
    let mut c = Controllers::new();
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
    let mut c = Controllers::new();
    let frame = pkt(cmd::INPUT, 0, 1, &[0; 14]);
    assert_eq!(c.process(0, 1, &frame, &mut |_| {}), Ok(0));
    assert_eq!(c.process(17, 1, &frame, &mut |_| {}), Ok(0));
    assert!(
        c.process(1, 1, &pkt(cmd::INPUT, 0, 1, &[0; 3]), &mut |_| {})
            .is_err()
    );
}
