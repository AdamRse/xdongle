use super::*;
use crate::gip::report::tests::announce_bytes;
use crate::gip::{Announce, cmd};

fn announce() -> Announce {
    Announce::parse(&announce_bytes()).unwrap()
}

/// Run `f` and return the (wcid, command, data) of the packets sent.
fn sent(f: impl FnOnce(&mut dyn FnMut(u8, OutPacket))) -> Vec<(u8, u8, Vec<u8>)> {
    let mut out = Vec::new();
    f(&mut |w, p: OutPacket| {
        let b = p.as_bytes();
        out.push((w, b[0], b[4..].to_vec()));
    });
    out
}

#[test]
fn handshake_with_identify() {
    let mut h = Host::new();
    let t0 = Instant::now();
    let s = sent(|send| {
        h.handle(3, 7, HostEvent::Announce(announce()), t0, &mut |w, p| {
            send(w, p)
        })
    });
    assert_eq!(s, [(3, cmd::IDENTIFY, vec![])]);
    assert_eq!(h.next_deadline(), Some(t0 + IDENTIFY_TIMEOUT));

    let t1 = t0 + Duration::from_millis(100);
    h.handle(3, 7, HostEvent::Identified, t1, &mut |_, _| {});
    assert_eq!(h.next_deadline(), Some(t1 + POWER_ON_DELAY));
    // Not yet.
    assert!(sent(|send| assert_eq!(h.tick(t1, &mut |w, p| send(w, p)), 0)).is_empty());

    let s = sent(|send| assert_eq!(h.tick(t1 + POWER_ON_DELAY, &mut |w, p| send(w, p)), 1));
    assert_eq!(
        s,
        [
            (3, cmd::POWER, vec![0x00]),
            (3, cmd::LED, vec![0x00, 0x01, 0x14]),
            (3, cmd::RUMBLE, vec![0, 0x0f, 0, 0, 0, 0, 0xff, 0, 0xeb]),
        ]
    );
    assert_eq!(h.phase(3), Some(Phase::Ready));
    assert_eq!(h.next_deadline(), None);
}

#[test]
fn sequence_numbers_increase() {
    let mut h = Host::new();
    let t0 = Instant::now();
    let mut seqs = Vec::new();
    let mut send = |_, p: OutPacket| seqs.push(p.as_bytes()[2]);
    h.handle(1, 1, HostEvent::Announce(announce()), t0, &mut send);
    h.handle(1, 1, HostEvent::Identified, t0, &mut send);
    h.tick(t0 + POWER_ON_DELAY, &mut send);
    assert_eq!(seqs, [1, 2, 3, 4]);
}

#[test]
fn falls_back_without_identify() {
    let mut h = Host::new();
    let t0 = Instant::now();
    h.handle(2, 1, HostEvent::Announce(announce()), t0, &mut |_, _| {});
    let s = sent(|send| assert_eq!(h.tick(t0 + IDENTIFY_TIMEOUT, &mut |w, p| send(w, p)), 1));
    assert_eq!(s.len(), 3);
    assert_eq!(h.phase(2), Some(Phase::Ready));
}

#[test]
fn stale_events_are_ignored() {
    let mut h = Host::new();
    let t0 = Instant::now();
    h.handle(2, 5, HostEvent::Announce(announce()), t0, &mut |_, _| {});
    // Identified / powered off from an older association of the slot.
    h.handle(2, 4, HostEvent::Identified, t0, &mut |_, _| {});
    h.handle(2, 4, HostEvent::PoweredOff, t0, &mut |_, _| {});
    assert!(matches!(h.phase(2), Some(Phase::Identifying { .. })));
    h.handle(2, 5, HostEvent::PoweredOff, t0, &mut |_, _| {});
    assert_eq!(h.phase(2), None);
    // Out of range WCIDs do nothing.
    h.handle(0, 1, HostEvent::Announce(announce()), t0, &mut |_, _| {});
    h.handle(17, 1, HostEvent::Announce(announce()), t0, &mut |_, _| {});
    assert_eq!(h.next_deadline(), None);
}

#[test]
fn acknowledgments_are_forwarded() {
    let mut h = Host::new();
    let p = OutPacket::identify(0, 9);
    let s = sent(|send| {
        h.handle(4, 1, HostEvent::Send(p), Instant::now(), &mut |w, p| {
            send(w, p)
        })
    });
    assert_eq!(s, [(4, cmd::IDENTIFY, vec![])]);
}

#[test]
fn powers_everything_off() {
    let mut h = Host::new();
    let t0 = Instant::now();
    h.handle(1, 1, HostEvent::Announce(announce()), t0, &mut |_, _| {});
    h.handle(5, 2, HostEvent::Announce(announce()), t0, &mut |_, _| {});
    h.remove(1);
    let s = sent(|send| assert_eq!(h.power_off_all(&mut |w, p| send(w, p)), 1));
    assert_eq!(s, [(5, cmd::POWER, vec![0x04])]);
    assert_eq!(h.phase(5), None);
}

#[test]
fn retain_drops_departed_clients() {
    let mut h = Host::new();
    let t0 = Instant::now();
    h.handle(1, 1, HostEvent::Announce(announce()), t0, &mut |_, _| {});
    h.handle(2, 2, HostEvent::Announce(announce()), t0, &mut |_, _| {});
    h.retain(|w, a| w == 2 && a == 2);
    assert_eq!(h.phase(1), None);
    assert!(h.phase(2).is_some());
}
