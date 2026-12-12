use super::*;

fn effect(strong: u16, weak: u16, length_ms: u16, delay_ms: u16) -> Effect {
    Effect {
        strong,
        weak,
        length_ms,
        delay_ms,
    }
}

fn at(t0: Instant, ms: u64) -> Instant {
    t0 + Duration::from_millis(ms)
}

#[test]
fn nothing_plays_by_default() {
    let m = Mixer::new();
    let t0 = Instant::now();
    assert_eq!(m.levels(t0), (0, 0));
    assert_eq!(m.next_change(t0), None);
}

#[test]
fn infinite_effect_plays_until_stopped() {
    let mut m = Mixer::new();
    let t0 = Instant::now();
    m.apply(
        FfEvent::Upload {
            id: 0,
            effect: effect(0xffff, 0x8000, 0, 0),
        },
        t0,
    );
    assert_eq!(m.levels(t0), (0, 0), "uploaded, not played");
    m.apply(FfEvent::Play { id: 0, count: 1 }, t0);
    assert_eq!(m.levels(t0), (100, 50));
    assert_eq!(m.levels(at(t0, 60_000)), (100, 50));
    assert_eq!(m.next_change(t0), None);
    m.apply(FfEvent::Play { id: 0, count: 0 }, at(t0, 10));
    assert_eq!(m.levels(at(t0, 10)), (0, 0));
}

#[test]
fn delay_length_and_repeats() {
    let mut m = Mixer::new();
    let t0 = Instant::now();
    m.apply(
        FfEvent::Upload {
            id: 3,
            effect: effect(0xffff, 0, 100, 50),
        },
        t0,
    );
    m.apply(FfEvent::Play { id: 3, count: 2 }, t0);
    // Cycle: 50 ms off, 100 ms on, twice.
    assert_eq!(m.levels(at(t0, 10)), (0, 0));
    assert_eq!(m.next_change(at(t0, 10)), Some(at(t0, 50)));
    assert_eq!(m.levels(at(t0, 50)), (100, 0));
    assert_eq!(m.next_change(at(t0, 50)), Some(at(t0, 150)));
    assert_eq!(m.levels(at(t0, 160)), (0, 0));
    assert_eq!(m.next_change(at(t0, 160)), Some(at(t0, 200)));
    assert_eq!(m.levels(at(t0, 250)), (100, 0));
    assert_eq!(m.levels(at(t0, 300)), (0, 0));
    assert_eq!(m.next_change(at(t0, 300)), None);
    m.expire(at(t0, 300));
    assert_eq!(m.levels(at(t0, 300)), (0, 0));
}

#[test]
fn effects_add_up_saturated_and_scale_with_gain() {
    let mut m = Mixer::new();
    let t0 = Instant::now();
    for (id, e) in [
        (0, effect(0xc000, 0x2000, 0, 0)),
        (1, effect(0xc000, 0x2000, 0, 0)),
    ] {
        m.apply(FfEvent::Upload { id, effect: e }, t0);
        m.apply(FfEvent::Play { id, count: 1 }, t0);
    }
    assert_eq!(m.levels(t0), (100, 25));
    m.apply(FfEvent::Gain(0x8000), t0);
    assert_eq!(m.levels(t0), (50, 12));
}

#[test]
fn update_keeps_playing_and_erase_stops() {
    let mut m = Mixer::new();
    let t0 = Instant::now();
    m.apply(
        FfEvent::Upload {
            id: 1,
            effect: effect(0xffff, 0, 0, 0),
        },
        t0,
    );
    m.apply(FfEvent::Play { id: 1, count: 1 }, t0);
    m.apply(
        FfEvent::Upload {
            id: 1,
            effect: effect(0, 0xffff, 0, 0),
        },
        t0,
    );
    assert_eq!(m.levels(t0), (0, 100));
    m.apply(FfEvent::Erase { id: 1 }, t0);
    assert_eq!(m.levels(t0), (0, 0));
    // Playing an erased effect does nothing.
    m.apply(FfEvent::Play { id: 1, count: 1 }, t0);
    assert_eq!(m.levels(t0), (0, 0));
}

#[test]
fn out_of_range_ids_are_ignored() {
    let mut m = Mixer::new();
    let t0 = Instant::now();
    m.apply(
        FfEvent::Upload {
            id: 200,
            effect: effect(0xffff, 0xffff, 0, 0),
        },
        t0,
    );
    m.apply(FfEvent::Play { id: 200, count: 1 }, t0);
    m.apply(FfEvent::Erase { id: 200 }, t0);
    assert_eq!(m.levels(t0), (0, 0));
}
