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

/// A client handshaken at `t0` (ready at `t0 + POWER_ON_DELAY`).
fn ready_host(t0: Instant) -> Host {
    let mut h = Host::new();
    h.handle(2, 5, HostEvent::Announce(announce()), t0, &mut |_, _| {});
    h.handle(2, 5, HostEvent::Identified, t0, &mut |_, _| {});
    h.tick(t0 + POWER_ON_DELAY, &mut |_, _| {});
    h
}

fn rumble(id: u8, strong: u16, length_ms: u16) -> [HostEvent; 2] {
    use crate::gip::rumble::{Effect, FfEvent};
    [
        HostEvent::Ff(FfEvent::Upload {
            id,
            effect: Effect {
                strong,
                weak: 0,
                length_ms,
                delay_ms: 0,
            },
        }),
        HostEvent::Ff(FfEvent::Play { id, count: 1 }),
    ]
}

#[test]
fn rumble_is_sent_and_stops_after_its_length() {
    let t0 = Instant::now();
    let t = t0 + POWER_ON_DELAY + Duration::from_millis(100);
    let mut h = ready_host(t0);
    let s = sent(|send| {
        for ev in rumble(0, 0xffff, 500) {
            h.handle(2, 5, ev, t, &mut |w, p| send(w, p));
        }
    });
    assert_eq!(
        s,
        [(2, cmd::RUMBLE, vec![0, 0x0f, 0, 0, 100, 0, 0xff, 0, 0xeb])]
    );
    let end = t + Duration::from_millis(500);
    assert_eq!(h.next_deadline(), Some(end));
    assert!(
        sent(|send| {
            h.tick(end - Duration::from_millis(1), &mut |w, p| send(w, p));
        })
        .is_empty()
    );
    let s = sent(|send| {
        h.tick(end, &mut |w, p| send(w, p));
    });
    assert_eq!(
        s,
        [(2, cmd::RUMBLE, vec![0, 0x0f, 0, 0, 0, 0, 0xff, 0, 0xeb])]
    );
    assert_eq!(h.next_deadline(), None);
}

#[test]
fn rumble_updates_are_coalesced_every_10_ms() {
    let t0 = Instant::now();
    let t = t0 + POWER_ON_DELAY + Duration::from_millis(100);
    let mut h = ready_host(t0);
    let mut s = sent(|send| {
        for ev in rumble(0, 0xffff, 0) {
            h.handle(2, 5, ev, t, &mut |w, p| send(w, p));
        }
        // Two more updates within 10 ms: only the last one is sent.
        for (ms, strong) in [(2, 0x8000), (5, 0x4000)] {
            let [up, _] = rumble(0, strong, 0);
            h.handle(2, 5, up, t + Duration::from_millis(ms), &mut |w, p| {
                send(w, p)
            });
        }
    });
    assert_eq!(s.len(), 1);
    assert_eq!(h.next_deadline(), Some(t + RUMBLE_INTERVAL));
    s = sent(|send| {
        h.tick(t + RUMBLE_INTERVAL, &mut |w, p| send(w, p));
    });
    assert_eq!(
        s,
        [(2, cmd::RUMBLE, vec![0, 0x0f, 0, 0, 25, 0, 0xff, 0, 0xeb])]
    );
    assert_eq!(h.next_deadline(), None);
}

#[test]
fn rumble_waits_for_the_init_and_ignores_other_associations() {
    let t0 = Instant::now();
    let mut h = Host::new();
    h.handle(2, 5, HostEvent::Announce(announce()), t0, &mut |_, _| {});
    let s = sent(|send| {
        for ev in rumble(0, 0xffff, 0) {
            h.handle(2, 5, ev, t0, &mut |w, p| send(w, p));
            h.handle(2, 6, ev, t0, &mut |w, p| send(w, p));
        }
    });
    assert!(s.is_empty(), "not ready yet");
    h.handle(2, 5, HostEvent::Identified, t0, &mut |_, _| {});
    let ready = t0 + POWER_ON_DELAY;
    let s = sent(|send| {
        h.tick(ready, &mut |w, p| send(w, p));
    });
    // Init (power, LED, rumble stop), then the pending rumble 10 ms later.
    assert_eq!(s.len(), 3);
    assert_eq!(h.next_deadline(), Some(ready + RUMBLE_INTERVAL));
    let s = sent(|send| {
        h.tick(ready + RUMBLE_INTERVAL, &mut |w, p| send(w, p));
    });
    assert_eq!(
        s,
        [(2, cmd::RUMBLE, vec![0, 0x0f, 0, 0, 100, 0, 0xff, 0, 0xeb])]
    );
}

#[test]
fn effects_survive_a_new_announce_of_the_same_controller() {
    let t0 = Instant::now();
    let mut h = ready_host(t0);
    let t = t0 + POWER_ON_DELAY;
    for ev in rumble(0, 0xffff, 0) {
        h.handle(2, 5, ev, t, &mut |_, _| {});
    }
    h.handle(2, 5, HostEvent::Announce(announce()), t, &mut |_, _| {});
    h.handle(2, 5, HostEvent::Identified, t, &mut |_, _| {});
    let s = sent(|send| {
        h.tick(t + POWER_ON_DELAY, &mut |w, p| send(w, p));
    });
    // Init only (stop), the effect comes 10 ms later.
    assert_eq!(s.len(), 3);
    assert_eq!(
        h.next_deadline(),
        Some(t + POWER_ON_DELAY + RUMBLE_INTERVAL)
    );
}

#[test]
fn extra_data_for_elite_2_firmware_5_11() {
    let mut a = announce();
    a.product_id = crate::gip::profile::PID_ELITE_2;
    a.firmware = [5, 11, 0, 0];
    let mut h = Host::new();
    let t0 = Instant::now();
    h.handle(1, 1, HostEvent::Announce(a), t0, &mut |_, _| {});
    h.handle(1, 1, HostEvent::Identified, t0, &mut |_, _| {});
    let s = sent(|send| assert_eq!(h.tick(t0 + POWER_ON_DELAY, &mut |w, p| send(w, p)), 1));
    let cmds: Vec<u8> = s.iter().map(|p| p.1).collect();
    assert_eq!(cmds, [cmd::POWER, cmd::EXTRA_DATA, cmd::LED, cmd::RUMBLE]);
    assert_eq!(s[1].2, [0x07, 0x00]);

    // Older firmware: not sent.
    a.firmware = [5, 10, 0, 0];
    h.handle(2, 2, HostEvent::Announce(a), t0, &mut |_, _| {});
    h.handle(2, 2, HostEvent::Identified, t0, &mut |_, _| {});
    let s = sent(|send| assert_eq!(h.tick(t0 + POWER_ON_DELAY, &mut |w, p| send(w, p)), 1));
    assert_eq!(s.len(), 3);
}

#[test]
fn extra_data_packet_bytes() {
    let p = OutPacket::extra_data(0, 9);
    assert_eq!(p.as_bytes(), [0x4d, 0x10, 9, 2, 0x07, 0x00]);
}
