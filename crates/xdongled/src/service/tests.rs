use super::*;

use std::sync::mpsc::SyncSender;
use xdongle_core::mt76::Mt76;
use xdongle_core::usb::mock::{MockTransport, Op};

use crate::gamepad::testing::FakeBackend;

fn pads() -> Mutex<Controllers<FakeBackend>> {
    Mutex::new(Controllers::new(FakeBackend::default()))
}

/// Dongle on a mock whose MCU never answers (commands time out once,
/// then stop waiting).
fn mock_dongle() -> (Arc<MockTransport>, Dongle<Arc<MockTransport>>) {
    let m = Arc::new(MockTransport::new());
    let mt = Mt76::new(Arc::clone(&m));
    let mut dongle = Dongle::new(mt);
    // Use up the single response timeout before the test starts.
    let _ = dongle.start();
    m.take_ops();
    (m, dongle)
}

fn led_commands(ops: &[Op]) -> Vec<u8> {
    ops.iter()
        .filter_map(|op| match op {
            // LED_MODE_OP = 16: info byte 3 = 0x51, byte 2 high nibble 0.
            Op::BulkOut(d) if d[3] == 0x51 && d[2] & 0xf0 == 0 => Some(d[4]),
            _ => None,
        })
        .collect()
}

fn send(tx: &SyncSender<Msg>, msgs: &[Msg]) {
    for m in msgs {
        tx.send(*m).unwrap();
    }
}

#[test]
fn loop_pairs_on_sigusr1_and_stops_on_sigterm() {
    let (m, mut dongle) = mock_dongle();
    let (tx, rx) = mpsc::sync_channel(8);
    send(&tx, &[Msg::Signal(SIGUSR1), Msg::Signal(SIGTERM)]);
    assert_eq!(
        event_loop(
            &mut dongle,
            &mut Host::new(),
            &pads(),
            &rx,
            None,
            &mut || false
        ),
        End::Stopped
    );
    assert!(dongle.is_pairing());
    // Pairing LED (blink = 0).
    assert_eq!(led_commands(&m.take_ops()), [0]);
}

#[test]
fn loop_pairs_on_control_request() {
    let (_m, mut dongle) = mock_dongle();
    let (tx, rx) = mpsc::sync_channel(8);
    send(&tx, &[Msg::Pair, Msg::Signal(SIGINT)]);
    assert_eq!(
        event_loop(
            &mut dongle,
            &mut Host::new(),
            &pads(),
            &rx,
            None,
            &mut || false
        ),
        End::Stopped
    );
    assert!(dongle.is_pairing());
}

#[test]
fn loop_ends_when_unplugged() {
    let (m, mut dongle) = mock_dongle();
    let (tx, rx) = mpsc::sync_channel(8);
    send(&tx, &[Msg::Disconnected]);
    assert_eq!(
        event_loop(
            &mut dongle,
            &mut Host::new(),
            &pads(),
            &rx,
            None,
            &mut || false
        ),
        End::Unplugged
    );

    // A USB disconnect while running an event ends the loop too.
    m.push_bulk_out_error(UsbError::Disconnected);
    send(&tx, &[Msg::Dongle(Event::Button)]);
    assert_eq!(
        event_loop(
            &mut dongle,
            &mut Host::new(),
            &pads(),
            &rx,
            None,
            &mut || false
        ),
        End::Unplugged
    );
}

#[test]
fn loop_survives_command_errors() {
    let (m, mut dongle) = mock_dongle();
    let (tx, rx) = mpsc::sync_channel(8);
    m.push_bulk_out_error(UsbError::Stall);
    send(&tx, &[Msg::Dongle(Event::Button), Msg::Signal(SIGINT)]);
    assert_eq!(
        event_loop(
            &mut dongle,
            &mut Host::new(),
            &pads(),
            &rx,
            None,
            &mut || false
        ),
        End::Stopped
    );
}

#[test]
fn errors_carry_hints() {
    let msg = explain(Mt76Error::Usb(UsbError::PermissionDenied)).to_string();
    assert!(msg.contains("sudo xdongled"));
    let msg = explain(Mt76Error::Timeout("firmware start")).to_string();
    assert!(msg.contains("firmware start"));
    assert!(msg.contains("mt76x2u-guard.sh install"));
    let msg = explain(Mt76Error::InvalidArgument("x")).to_string();
    assert!(!msg.contains("hint"));
}

#[test]
fn timeouts_stop_the_service_for_good() {
    for e in [
        Mt76Error::Unresponsive,
        Mt76Error::Timeout("firmware start"),
        Mt76Error::Usb(UsbError::Timeout),
    ] {
        let err = explain(e);
        assert!(err.is::<Unavailable>());
        assert!(err.to_string().contains("unplug the dongle for 10 s"));
    }
    assert!(!explain(Mt76Error::Usb(UsbError::Busy)).is::<Unavailable>());
    assert!(!retryable(&Mt76Error::Unresponsive));
}

#[test]
fn gip_events_of_unknown_clients_are_dropped() {
    let (m, mut dongle) = mock_dongle();
    let (tx, rx) = mpsc::sync_channel(8);
    let mut host = Host::new();
    let ack = OutPacket::identify(0, 1);
    send(
        &tx,
        &[
            Msg::Gip {
                wcid: 1,
                assoc_id: 1,
                event: HostEvent::Send(ack),
            },
            Msg::Signal(SIGTERM),
        ],
    );
    assert_eq!(
        event_loop(&mut dongle, &mut host, &pads(), &rx, None, &mut || false),
        End::Stopped
    );
    assert!(m.take_ops().is_empty());
    assert_eq!(host.next_deadline(), None);
}

#[test]
fn loop_ends_on_resume() {
    let (_m, mut dongle) = mock_dongle();
    let (tx, rx) = mpsc::sync_channel(8);
    send(&tx, &[Msg::Dongle(Event::Button)]);
    let mut checks = 0;
    let end = event_loop(
        &mut dongle,
        &mut Host::new(),
        &pads(),
        &rx,
        None,
        &mut || {
            checks += 1;
            checks == 2
        },
    );
    assert_eq!(end, End::Resumed);
}

#[test]
fn wait_finds_dongle_and_drops_stale_messages() {
    let (tx, rx) = mpsc::sync_channel(8);
    send(
        &tx,
        &[Msg::Disconnected, Msg::Pair, Msg::Dongle(Event::Button)],
    );
    let mut polls = 0;
    let wait = wait_dongle(&rx, Duration::from_secs(5), || {
        polls += 1;
        polls == 2
    });
    assert_eq!(wait, Wait::Found);
    assert!(rx.try_recv().is_err());
}

#[test]
fn wait_stops_on_signal_or_gives_up() {
    let (tx, rx) = mpsc::sync_channel(8);
    send(&tx, &[Msg::Disconnected, Msg::Signal(SIGTERM)]);
    assert_eq!(
        wait_dongle(&rx, Duration::from_secs(5), || true),
        Wait::Stopped
    );
    assert_eq!(wait_dongle(&rx, Duration::ZERO, || false), Wait::Gone);
}

#[test]
fn only_timeouts_are_retried() {
    assert!(retryable(&Mt76Error::Timeout("x")));
    assert!(retryable(&Mt76Error::Usb(UsbError::Timeout)));
    assert!(!retryable(&Mt76Error::Usb(UsbError::Disconnected)));
    assert!(!retryable(&Mt76Error::Usb(UsbError::PermissionDenied)));
}
