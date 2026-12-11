use super::*;
use std::sync::mpsc;
use xdongle_core::mt76::Mt76;
use xdongle_core::usb::mock::MockTransport;
use xdongle_core::wlan::Dongle;

use crate::gamepad::testing::FakeBackend;

fn fake() -> Arc<Mutex<Controllers<FakeBackend>>> {
    Arc::new(Mutex::new(Controllers::new(FakeBackend::default())))
}

/// Button event message (CPU_RX port, event 0x04).
fn button() -> Vec<u8> {
    let mut m = ((1u32 << 27) | (4 << 20)).to_le_bytes().to_vec();
    m.extend_from_slice(&[0; 4]);
    m
}

#[test]
fn events_are_forwarded_until_disconnect() {
    let m = Arc::new(MockTransport::new());
    let dongle = Dongle::new(Mt76::new(Arc::clone(&m)));
    let (tx, rx) = mpsc::sync_channel(8);
    m.push_bulk_in(BulkIn::Event, Ok(vec![0; 3]));
    m.push_bulk_in(BulkIn::Event, Ok(button()));
    m.push_bulk_in(BulkIn::Event, Err(UsbError::Disconnected));
    let readers = Readers::start(
        &m,
        &dongle.rx_handler(),
        &tx,
        None,
        &fake(),
        &Arc::default(),
    )
    .unwrap();
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(1)),
        Ok(Msg::Dongle(Event::Button))
    );
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(1)),
        Ok(Msg::Disconnected)
    );
    readers.stop();
}

/// ANNOUNCE of the user's controller, captured in step 04.
const ANNOUNCE: &str = "0220011c7eed80b6981200005e04ea0203000100c50400000405010001000100";

fn unhex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

/// Controller data as the chip delivers it: `EVT 0x0c` message on the
/// event endpoint, RXWI + QoS data header + GIP.
fn data_event(wcid: u8, source: [u8; 6], gip: &[u8]) -> Vec<u8> {
    let mpdu = (26 + gip.len()) as u32;
    let mut body = vec![0u8; 32];
    body[4..8].copy_from_slice(&(u32::from(wcid) | (mpdu << 16)).to_le_bytes());
    let mut hdr = [0u8; 26];
    hdr[0] = 0x88;
    hdr[10..16].copy_from_slice(&source);
    body.extend_from_slice(&hdr);
    body.extend_from_slice(gip);
    let info = (1u32 << 27) | (0x0c << 20) | body.len() as u32;
    let mut m = info.to_le_bytes().to_vec();
    m.extend_from_slice(&body);
    m.extend_from_slice(&[0; 4]);
    m
}

#[test]
fn controller_data_on_the_event_endpoint_reaches_gip() {
    let ctrl = [0x7e, 0xed, 0x80, 0xb6, 0x98, 0x12];
    let m = Arc::new(MockTransport::new());
    let mut dongle = Dongle::new(Mt76::new(Arc::clone(&m)));
    let _ = dongle.start();
    dongle
        .handle(
            Event::Associate { address: ctrl },
            std::time::Instant::now(),
        )
        .unwrap();
    let (tx, rx) = mpsc::sync_channel(8);
    m.push_bulk_in(BulkIn::Event, Ok(data_event(1, ctrl, &unhex(ANNOUNCE))));
    m.push_bulk_in(BulkIn::Event, Err(UsbError::Disconnected));
    let readers = Readers::start(
        &m,
        &dongle.rx_handler(),
        &tx,
        None,
        &fake(),
        &Arc::default(),
    )
    .unwrap();
    let msg = rx.recv_timeout(Duration::from_secs(1)).unwrap();
    let Msg::Gip {
        wcid: 1,
        assoc_id: 1,
        event: HostEvent::Announce(a),
    } = msg
    else {
        unreachable!("{msg:?}")
    };
    assert_eq!((a.vendor_id, a.product_id), (0x045e, 0x02ea));
    assert_eq!(a.firmware, [3, 1, 1221, 0]);
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(1)),
        Ok(Msg::Disconnected)
    );
    readers.stop();
}

/// GIP packet bytes, built with the host encoder.
fn pkt(command: u8, options: u8, seq: u8, data: &[u8]) -> Vec<u8> {
    xdongle_core::gip::OutPacket::new(command, options, seq, data)
        .unwrap()
        .as_bytes()
        .to_vec()
}

/// Input report `i`: every button and axis moves, so each report produces
/// events.
fn input(i: u16) -> Vec<u8> {
    let mut d = [0u8; 14];
    d[..2].copy_from_slice(&(i.wrapping_mul(0x1235) & 0xfff0).to_le_bytes());
    for (k, b) in d[2..].iter_mut().enumerate() {
        *b = (i as u8).wrapping_add(k as u8);
    }
    pkt(xdongle_core::gip::cmd::INPUT, 0, i as u8, &d)
}

#[test]
fn the_input_path_does_not_allocate() {
    use crate::alloc_count::allocations;
    use crate::gamepad::testing::CountingBackend;

    let ctrl = [0x7e, 0xed, 0x80, 0xb6, 0x98, 0x12];
    let m = Arc::new(MockTransport::new());
    let mut dongle = Dongle::new(Mt76::new(Arc::clone(&m)));
    let _ = dongle.start();
    dongle
        .handle(
            Event::Associate { address: ctrl },
            std::time::Instant::now(),
        )
        .unwrap();
    let (tx, rx) = mpsc::sync_channel(64);
    let controllers = Arc::new(Mutex::new(Controllers::new(CountingBackend)));
    let ctx = Ctx {
        usb: m,
        handler: dongle.rx_handler(),
        events: tx,
        capture: None,
        controllers: Arc::clone(&controllers),
        latency: Arc::default(),
        stop: Arc::new(AtomicBool::new(false)),
    };
    // Warm-up: ANNOUNCE creates the gamepad (allowed to allocate).
    assert!(dispatch(
        &ctx,
        BulkIn::Event,
        &data_event(1, ctrl, &unhex(ANNOUNCE)),
        Instant::now()
    ));
    assert!(matches!(rx.try_recv(), Ok(Msg::Gip { .. })));
    let frames: Vec<Vec<u8>> = (1..=500).map(|i| data_event(1, ctrl, &input(i))).collect();
    let n = allocations(|| {
        for f in &frames {
            assert!(dispatch(&ctx, BulkIn::Event, f, Instant::now()));
        }
    });
    assert_eq!(n, 0, "allocations on the input path");
    let c = controllers.lock().unwrap();
    assert!(
        c.pad(1).unwrap().events >= frames.len(),
        "inputs reached the gamepad"
    );
    assert!(rx.try_recv().is_err(), "inputs send no event");
    assert_eq!(ctx.latency.snapshot().count, 1 + frames.len() as u64);
}
