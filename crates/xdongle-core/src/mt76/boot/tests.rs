use super::*;
use crate::mt76::testing::FakeChip;
use crate::usb::mock::Op;

/// Synthetic image: ILM spans two chunks, DLM needs padding.
fn image() -> Vec<u8> {
    let ilm = regs::FW_CHUNK_SIZE + 100;
    let dlm = 10;
    let mut v = vec![0u8; 32];
    v[0..4].copy_from_slice(&(ilm as u32).to_le_bytes());
    v[4..8].copy_from_slice(&(dlm as u32).to_le_bytes());
    v[16..32].copy_from_slice(b"201509162123____");
    v.extend((0..ilm).map(|i| i as u8));
    v.extend(std::iter::repeat_n(0xaa, dlm));
    v
}

fn cfg_writes(ops: &[Op], index: u16) -> Vec<u32> {
    ops.iter()
        .filter_map(|op| match op {
            Op::ControlOut {
                request: regs::vend::WRITE_CFG,
                index: i,
                data,
                ..
            } if *i == index => Some(u32::from_le_bytes([data[0], data[1], data[2], data[3]])),
            _ => None,
        })
        .collect()
}

fn dev_mode_op(value: u16) -> Op {
    Op::ControlOut {
        request: regs::vend::DEV_MODE,
        value,
        index: 0,
        data: Vec::new(),
    }
}

fn dev_modes(ops: &[Op]) -> Vec<u16> {
    ops.iter()
        .filter_map(|op| match op {
            Op::ControlOut {
                request: regs::vend::DEV_MODE,
                value,
                ..
            } => Some(*value),
            _ => None,
        })
        .collect()
}

#[test]
fn uploads_chunks_and_starts_firmware() {
    let data = image();
    let fw = Firmware::parse(&data).unwrap();
    let chip = FakeChip::new();
    chip.set_cfg(regs::RF_PATCH, 0x0008_0001);
    let mut mt = chip.mt76();
    assert_eq!(mt.load_firmware(&fw).unwrap(), FirmwareStart::Running);

    let ops = chip.mock.take_ops();
    // DMA addresses: ILM chunks, DLM, then cleared.
    assert_eq!(
        cfg_writes(&ops, 0x0230),
        [0x080000, 0x080000 + 0x3800, 0x110800, 0]
    );
    // Padded lengths << 16 (DLM 10 -> 12).
    assert_eq!(
        cfg_writes(&ops, 0x0234),
        [0x3800 << 16, 100 << 16, 12 << 16]
    );
    // RF patch cleared bit 19, kept the rest.
    assert_eq!(cfg_writes(&ops, 0x0130), [0x0000_0001]);
    // No reset, only IVB load.
    assert_eq!(dev_modes(&ops), [regs::DEV_MODE_LOAD_IVB]);

    let chunks: Vec<&Vec<u8>> = ops
        .iter()
        .filter_map(|op| match op {
            Op::BulkOut(d) => Some(d),
            _ => None,
        })
        .collect();
    assert_eq!(chunks.len(), 3);
    // info: TYPE=cmd, port CPU_TX, cmd 0, seq 0, padded length.
    assert_eq!(&chunks[0][..4], &[0x00, 0x38, 0x00, 0x50]);
    assert_eq!(&chunks[0][4..8], &[0, 1, 2, 3]);
    assert_eq!(chunks[0].len(), 4 + 0x3800 + 4);
    assert_eq!(&chunks[2][..4], &[12, 0, 0, 0x50]);
    assert_eq!(
        &chunks[2][4..],
        &[
            0xaa, 0xaa, 0xaa, 0xaa, 0xaa, 0xaa, 0xaa, 0xaa, 0xaa, 0xaa, 0, 0, 0, 0, 0, 0
        ]
    );
    // DMA config written first.
    assert_eq!(
        ops[1],
        Op::ControlOut {
            request: regs::vend::WRITE_CFG,
            value: 0,
            index: 0x9018,
            data: (0x00c0_0000u32).to_le_bytes().to_vec()
        }
    );
}

#[test]
fn resets_running_firmware_then_uploads() {
    let data = image();
    let fw = Firmware::parse(&data).unwrap();
    let chip = FakeChip::new();
    // E.g. MediaTek firmware left by mt76x2u.
    chip.set_cfg(regs::FCE_DMA_ADDR, 0x01);
    let mut mt = chip.mt76();
    assert_eq!(mt.load_firmware(&fw).unwrap(), FirmwareStart::Running);
    let ops = chip.mock.take_ops();
    assert_eq!(
        dev_modes(&ops),
        [regs::DEV_MODE_RESET_IVB, regs::DEV_MODE_LOAD_IVB]
    );
    // RF patch applied before the reset and before the start.
    assert_eq!(cfg_writes(&ops, 0x0130).len(), 2);
    assert_eq!(cfg_writes(&ops, 0x0234).len(), 3);
}

thread_local! {
    static SLEEPS: std::cell::RefCell<Vec<Duration>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn record_sleep(d: Duration) {
    SLEEPS.with(|s| s.borrow_mut().push(d));
}

#[test]
fn waits_after_reset_before_mac_writes() {
    let data = image();
    let fw = Firmware::parse(&data).unwrap();
    let chip = FakeChip::new();
    chip.set_cfg(regs::FCE_DMA_ADDR, 0x01);
    let mut mt = chip.mt76();
    mt.set_sleep(record_sleep);
    SLEEPS.with(|s| s.borrow_mut().clear());
    mt.load_firmware(&fw).unwrap();
    let sleeps = SLEEPS.with(|s| s.borrow().clone());
    // Quiesce settle, then the reset delay.
    assert_eq!(sleeps[..2], [QUIESCE_SETTLE, FIRMWARE_RESET_DELAY]);
    // The delay comes before the first MULTI_WRITE after the reset
    // (FCE_PSE_CTRL); the only one before is the MAC stop.
    let ops = chip.mock.ops();
    let reset = ops
        .iter()
        .position(|op| {
            matches!(
                op,
                Op::ControlOut {
                    request: regs::vend::DEV_MODE,
                    ..
                }
            )
        })
        .unwrap();
    let multi: Vec<usize> = ops
        .iter()
        .enumerate()
        .filter(|(_, op)| {
            matches!(
                op,
                Op::ControlOut {
                    request: regs::vend::MULTI_WRITE,
                    ..
                }
            )
        })
        .map(|(i, _)| i)
        .collect();
    assert!(multi[0] < reset && reset < multi[1]);
}

#[test]
fn quiesces_before_reset() {
    let data = image();
    let fw = Firmware::parse(&data).unwrap();
    let chip = FakeChip::new();
    chip.set_cfg(regs::FCE_DMA_ADDR, 0x01);
    // Stale data left by the previous session on both endpoints.
    chip.mock.push_bulk_in(BulkIn::Wlan, Ok(vec![1; 64]));
    chip.mock.push_bulk_in(BulkIn::Event, Ok(vec![2; 16]));
    chip.mock.push_bulk_in(BulkIn::Event, Ok(vec![3; 16]));
    let mut mt = chip.mt76();
    mt.load_firmware(&fw).unwrap();
    let ops = chip.mock.ops();
    let reset = ops
        .iter()
        .position(|op| *op == dev_mode_op(regs::DEV_MODE_RESET_IVB))
        .unwrap();
    let mac_stop = ops
        .iter()
        .position(|op| {
            matches!(
                op,
                Op::ControlOut {
                    request: regs::vend::MULTI_WRITE,
                    index: 0x1004,
                    data,
                    ..
                } if data[..] == [0, 0, 0, 0]
            )
        })
        .unwrap();
    let reads: Vec<usize> = ops
        .iter()
        .enumerate()
        .filter(|(_, op)| matches!(op, Op::BulkIn(_)))
        .map(|(i, _)| i)
        .collect();
    // Every queued packet read, plus one empty read per endpoint.
    assert_eq!(reads.len(), 5);
    assert!(mac_stop < reads[0] && reads[4] < reset);
}

#[test]
fn cold_start_skips_quiesce() {
    let data = image();
    let fw = Firmware::parse(&data).unwrap();
    let chip = FakeChip::new();
    let mut mt = chip.mt76();
    mt.load_firmware(&fw).unwrap();
    assert!(!chip.mock.ops().iter().any(|op| matches!(op, Op::BulkIn(_))));
}

#[test]
fn keeps_reading_while_firmware_starts() {
    let data = image();
    let fw = Firmware::parse(&data).unwrap();
    let chip = FakeChip::new();
    let mut mt = chip.mt76();
    mt.set_sleep(record_sleep);
    SLEEPS.with(|s| s.borrow_mut().clear());
    mt.load_firmware(&fw).unwrap();
    let sleeps = SLEEPS.with(|s| s.borrow().clone());
    // No idle gap: only short sleeps between reads.
    assert!(sleeps.iter().all(|d| *d <= Duration::from_millis(20)));
    let ops = chip.mock.ops();
    let ivb = ops
        .iter()
        .position(|op| *op == dev_mode_op(regs::DEV_MODE_LOAD_IVB))
        .unwrap();
    let reads = ops[ivb..]
        .iter()
        .filter(|op| matches!(op, Op::ControlIn { .. }))
        .count();
    // About 500 ms / 15 ms keepalive reads, then the start poll.
    assert!(reads > 30);
}

#[test]
fn silent_chip_is_unresponsive() {
    let data = image();
    let fw = Firmware::parse(&data).unwrap();
    let chip = FakeChip::new();
    chip.mock.push_control_in(Err(UsbError::Timeout));
    let mut mt = chip.mt76();
    assert!(matches!(
        mt.load_firmware(&fw),
        Err(Mt76Error::Unresponsive)
    ));
    // Nothing sent to a chip that does not answer.
    assert!(
        !chip
            .mock
            .ops()
            .iter()
            .any(|op| matches!(op, Op::ControlOut { .. }))
    );
}

#[test]
fn bring_up_reports_hung_chip_after_reopen() {
    let data = image();
    let fw = Firmware::parse(&data).unwrap();
    let first = FakeChip::new();
    first.set_disconnect_after_ivb(true);
    // Same device, no longer answering (B01: no re-enumeration happened).
    let second = FakeChip::new();
    second.mock.push_control_in(Err(UsbError::Timeout));
    let mut open = |reconnect: bool| {
        Ok(std::sync::Arc::clone(if reconnect {
            &second.mock
        } else {
            &first.mock
        }))
    };
    assert!(matches!(
        bring_up_with(&mut open, &fw, no_sleep),
        Err(Mt76Error::Unresponsive)
    ));
}

#[test]
fn reports_disconnect_after_start() {
    let data = image();
    let fw = Firmware::parse(&data).unwrap();
    let chip = FakeChip::new();
    chip.set_disconnect_after_ivb(true);
    let mut mt = chip.mt76();
    assert_eq!(mt.load_firmware(&fw).unwrap(), FirmwareStart::Disconnected);
}

#[test]
fn start_timeout() {
    let chip = FakeChip::new();
    let mt = chip.mt76();
    assert_eq!(
        mt.wait_firmware_started(),
        Err(Mt76Error::Timeout("firmware start"))
    );
    chip.set_cfg(regs::FCE_DMA_ADDR, 0x01);
    assert_eq!(mt.wait_firmware_started(), Ok(()));
}

fn no_sleep(_: Duration) {}

#[test]
fn bring_up_reopens_after_disconnect() {
    let data = image();
    let fw = Firmware::parse(&data).unwrap();
    let first = FakeChip::new();
    first.set_disconnect_after_ivb(true);
    // Re-enumerated device: firmware already started.
    let second = FakeChip::new();
    second.set_cfg(regs::FCE_DMA_ADDR, 0x01);
    let mut calls = Vec::new();
    let mut open = |reconnect: bool| {
        calls.push(reconnect);
        Ok(std::sync::Arc::clone(if reconnect {
            &second.mock
        } else {
            &first.mock
        }))
    };
    let mt = bring_up_with(&mut open, &fw, no_sleep).unwrap();
    assert_eq!(calls, [false, true]);
    assert!(!mt.missed_response());
    // The radio was initialised on the reopened device only.
    assert!(!second.mock.ops().iter().any(|op| matches!(
        op,
        Op::ControlOut {
            request: regs::vend::DEV_MODE,
            ..
        }
    )));
    assert!(second.mock.ops().len() > 300);
}

#[test]
fn bring_up_without_disconnect_opens_once() {
    let data = image();
    let fw = Firmware::parse(&data).unwrap();
    let chip = FakeChip::new();
    let mut calls = 0;
    let mut open = |_| {
        calls += 1;
        Ok(std::sync::Arc::clone(&chip.mock))
    };
    bring_up_with(&mut open, &fw, no_sleep).unwrap();
    assert_eq!(calls, 1);
}

#[test]
fn bring_up_propagates_open_errors() {
    let data = image();
    let fw = Firmware::parse(&data).unwrap();
    let mut open = |_| -> std::result::Result<
        std::sync::Arc<crate::usb::mock::MockTransport>,
        UsbError,
    > { Err(UsbError::PermissionDenied) };
    assert_eq!(
        bring_up_with(&mut open, &fw, no_sleep).err(),
        Some(Mt76Error::Usb(UsbError::PermissionDenied))
    );
}

#[test]
fn dma_timeout_aborts_upload() {
    let data = image();
    let fw = Firmware::parse(&data).unwrap();
    let chip = FakeChip::new();
    let mut mt = chip.mt76();
    // The fake answers DMA_LEN with the completion bit; break it.
    chip.mock
        .set_control_in_handler(Box::new(|_, _, _| Some(Ok(vec![0; 4]))));
    assert_eq!(
        mt.load_firmware(&fw),
        Err(Mt76Error::Timeout("firmware chunk DMA"))
    );
}
