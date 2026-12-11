use super::*;
use std::sync::Arc;

const T: Duration = Duration::from_millis(1);

#[test]
fn records_operations_in_order() {
    let m = MockTransport::new();
    m.control_out(0x46, 0x0000, 0x0230, &[1, 2, 3, 4]).unwrap();
    m.bulk_out(&[9, 9]).unwrap();
    let mut b = [0xffu8; 4];
    assert_eq!(m.control_in(0x47, 0, 0x0230, &mut b).unwrap(), 4);
    assert_eq!(b, [0; 4]);
    assert_eq!(
        m.take_ops(),
        [
            Op::ControlOut {
                request: 0x46,
                value: 0,
                index: 0x0230,
                data: vec![1, 2, 3, 4]
            },
            Op::BulkOut(vec![9, 9]),
            Op::ControlIn {
                request: 0x47,
                value: 0,
                index: 0x0230,
                len: 4
            },
        ]
    );
    assert!(m.ops().is_empty());
}

#[test]
fn replays_scripted_responses() {
    let m = MockTransport::new();
    m.push_control_in(Ok(vec![0x78, 0x56, 0x34, 0x12]));
    m.push_control_in(Err(UsbError::Stall));
    let mut b = [0u8; 4];
    m.control_in(0x07, 0, 0, &mut b).unwrap();
    assert_eq!(u32::from_le_bytes(b), 0x1234_5678);
    assert_eq!(m.control_in(0x07, 0, 0, &mut b), Err(UsbError::Stall));

    m.push_bulk_in(BulkIn::Event, Ok(vec![1, 2, 3]));
    m.push_bulk_in(BulkIn::Wlan, Err(UsbError::Disconnected));
    let mut buf = vec![0u8; BulkIn::Wlan.transfer_len()];
    assert_eq!(m.bulk_in(BulkIn::Event, &mut buf, T), Ok(3));
    assert_eq!(&buf[..3], &[1, 2, 3]);
    assert_eq!(
        m.bulk_in(BulkIn::Event, &mut buf, T),
        Err(UsbError::Timeout)
    );
    assert_eq!(
        m.bulk_in(BulkIn::Wlan, &mut buf, T),
        Err(UsbError::Disconnected)
    );

    m.push_bulk_out_error(UsbError::Disconnected);
    assert_eq!(m.bulk_out(&[0]), Err(UsbError::Disconnected));
    assert_eq!(m.bulk_out(&[0]), Ok(()));
}

#[test]
fn handlers_answer_when_queue_is_empty() {
    let m = MockTransport::new();
    m.set_control_in_handler(Box::new(|req, _, index| {
        (req == 0x47 && index == 0x0230).then(|| Ok(vec![1, 0, 0, 0]))
    }));
    m.set_bulk_out_handler(Box::new(|data| Some(data.to_vec())));
    let seen = Arc::new(Mutex::new(Vec::new()));
    let seen2 = Arc::clone(&seen);
    m.set_control_out_handler(Box::new(move |req, _, _, data| {
        seen2.lock().unwrap().push((req, data.to_vec()));
    }));
    m.control_out(0x46, 0, 0x0230, &[1, 0, 0, 0]).unwrap();
    assert_eq!(*seen.lock().unwrap(), [(0x46, vec![1, 0, 0, 0])]);
    m.push_control_in(Ok(vec![7, 0, 0, 0]));
    let mut b = [0u8; 4];
    m.control_in(0x47, 0, 0x0230, &mut b).unwrap();
    assert_eq!(b, [7, 0, 0, 0]);
    m.control_in(0x47, 0, 0x0230, &mut b).unwrap();
    assert_eq!(b, [1, 0, 0, 0]);
    m.control_in(0x07, 0, 0x1004, &mut b).unwrap();
    assert_eq!(b, [0; 4]);

    m.bulk_out(&[5, 6]).unwrap();
    let mut buf = vec![0u8; BulkIn::Event.transfer_len()];
    assert_eq!(m.bulk_in(BulkIn::Event, &mut buf, T), Ok(2));
    assert_eq!(&buf[..2], &[5, 6]);
}

#[test]
fn rejects_small_in_buffer() {
    let m = MockTransport::new();
    let mut b = [0u8; 64];
    assert!(matches!(
        m.bulk_in(BulkIn::Event, &mut b, T),
        Err(UsbError::BufferTooSmall { .. })
    ));
}

#[test]
fn usable_through_arc_dyn() {
    let m = Arc::new(MockTransport::new());
    let t: Arc<dyn UsbTransport> = m.clone();
    t.bulk_out(&[1]).unwrap();
    assert_eq!(m.ops(), [Op::BulkOut(vec![1])]);
}
