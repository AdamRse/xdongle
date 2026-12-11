use super::*;
use crate::mt76::testing::{FakeChip, command_cmd, command_seq};
use crate::mt76::{RESPONSE_TIMEOUT, ResponseSignal};
use crate::usb::mock::Op;
use crate::usb::{BulkIn, UsbTransport};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const CTRL: MacAddr = [0x7e, 0xed, 0x80, 0x11, 0x22, 0x33];
const US: MacAddr = [0x62, 0x45, 0xb4, 0xf2, 0x8d, 0xfc];

fn bulk(ops: &[Op]) -> Vec<Vec<u8>> {
    ops.iter()
        .filter_map(|op| match op {
            Op::BulkOut(d) => Some(d.clone()),
            _ => None,
        })
        .collect()
}

fn chip() -> (FakeChip, Mt76<Arc<crate::usb::mock::MockTransport>>) {
    let chip = FakeChip::new();
    let mut mt = chip.mt76();
    mt.address = US;
    (chip, mt)
}

#[test]
fn pairing_response_frame() {
    let (chip, mut mt) = chip();
    mt.pair_client(&CTRL).unwrap();
    let out = bulk(&chip.mock.take_ops());
    let m = &out[0];
    // info: WLAN port, 802.11, WIV, EDCA; length 20 + 35 padded to 56.
    assert_eq!(m[..4], (wlan_info() | 56).to_le_bytes());
    // TXWI: density 4, OFDM, ACK requested, WCID 0xff, frame length 35.
    assert_eq!(m[4..12], [0xa0, 0, 0, 0x20, 0x01, 0xff, 35, 0]);
    let f = &m[24..];
    assert_eq!(f[..2], [0x70, 0]);
    assert_eq!(f[4..10], CTRL);
    assert_eq!(f[10..16], US);
    assert_eq!(f[16..22], US);
    assert_eq!(
        f[24..35],
        [
            0x70, 0x02, 0x00, 0x45, 0x55, 0x01, 0x0f, 0x8f, 0xff, 0x87, 0x1f
        ]
    );
    assert_eq!(m.len(), 4 + 56 + 4);
}

#[test]
fn association_sequence() {
    let (chip, mut mt) = chip();
    mt.associate_client(3, &CTRL).unwrap();
    let out = bulk(&chip.mock.take_ops());
    assert_eq!(out.len(), 3);
    // BURST_WRITE of the address at 0x1800 + 3 * 8.
    assert_eq!(command_cmd(&out[0]), regs::cmd::BURST_WRITE);
    assert_eq!(out[0][4..8], (0x1818u32 + 0x41_0000).to_le_bytes());
    assert_eq!(out[0][8..14], CTRL);
    // ADD_CLIENT with WCID - 1.
    assert_eq!(command_cmd(&out[1]), regs::cmd::INIT_GAIN_OP);
    assert_eq!(out[1][4..16], [1, 0, 0, 0, 2, 0, 0, 0, 0x40, 0x1f, 0, 0]);
    // Association response: header + status 0x0110 + AID 0x0f00 + 8 zeros.
    let f = &out[2][24..];
    assert_eq!(f[..2], [0x10, 0]);
    assert_eq!(f[4..10], CTRL);
    assert_eq!(f[24..30], [0, 0, 0x10, 0x01, 0x00, 0x0f]);
    assert_eq!(f[30..38], [0; 8]);
    assert_eq!(out[2][10], 38);
}

#[test]
fn removal_sequence() {
    let (chip, mut mt) = chip();
    mt.remove_client(16).unwrap();
    let out = bulk(&chip.mock.take_ops());
    assert_eq!(out[0][4..12], [2, 0, 0, 0, 15, 0, 0, 0]);
    let addrs: Vec<u32> = out[1..]
        .iter()
        .map(|m| u32::from_le_bytes([m[4], m[5], m[6], m[7]]) - 0x41_0000)
        .collect();
    assert_eq!(addrs, [0x1880, 0xa080, 0xa840, 0x8200]);
    assert!(mt.remove_client(0).is_err());
    assert!(mt.remove_client(17).is_err());
}

#[test]
fn client_data_packet() {
    let (chip, mut mt) = chip();
    mt.set_wait_responses(true);
    let gip = [0x05, 0x20, 0x01, 0x01, 0x00];
    mt.send_client_data(2, &CTRL, &gip).unwrap();
    let out = bulk(&chip.mock.take_ops());
    let m = &out[0];
    // PACKET_TX never waits: sequence 0.
    assert_eq!(command_cmd(m), 0);
    assert_eq!(command_seq(m), 0);
    assert_eq!(m[4..12], [0, 0, 0, 1, 0, 0, 0, 0]);
    // TXWI: WCID - 1, length = 26 + GIP.
    assert_eq!(m[12..20], [0xa0, 0, 0, 0x20, 0x01, 1, 31, 0]);
    let hdr = &m[32..58];
    assert_eq!(hdr[..4], [0x88, 0x02, 144, 0]);
    assert_eq!(hdr[4..10], CTRL);
    assert_eq!(hdr[10..16], US);
    assert_eq!(m[58..60], [0, 0]);
    assert_eq!(m[60..65], gip);
    assert!(
        mt.send_client_data(2, &CTRL, &[0; MAX_CLIENT_DATA + 1])
            .is_err()
    );
    mt.send_client_data(2, &CTRL, &[0; MAX_CLIENT_DATA])
        .unwrap();
    let out = bulk(&chip.mock.take_ops());
    assert_eq!(out[0].len(), MAX_MESSAGE_LEN);
}

#[test]
fn channel_change() {
    let (chip, mut mt) = chip();
    mt.set_channel(3).unwrap();
    assert_eq!(mt.channel_index(), Some(3));
    assert_eq!(mt.channel().map(|c| c.index), Some(0x24));
    let out = bulk(&chip.mock.take_ops());
    assert_eq!(command_cmd(&out[0]), regs::cmd::SWITCH_CHANNEL_OP);
    assert!(mt.set_channel(12).is_err());
}

/// Reader thread feeding the signal from the event endpoint, as the
/// service does after init.
fn spawn_reader(
    chip: &FakeChip,
    signal: Arc<ResponseSignal>,
    stop: Arc<AtomicBool>,
) -> std::thread::JoinHandle<()> {
    let usb = Arc::clone(&chip.mock);
    std::thread::spawn(move || {
        let mut buf = vec![0u8; BulkIn::Event.transfer_len()];
        while !stop.load(Ordering::Relaxed) {
            if let Ok(n) = usb.bulk_in(BulkIn::Event, &mut buf, Duration::ZERO) {
                let info = crate::mt76::message::RxInfo::parse(&buf[..n]).unwrap();
                signal.notify(info.seq);
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    })
}

#[test]
fn runtime_commands_wait_through_the_signal() {
    let (chip, mut mt) = chip();
    let signal = Arc::new(ResponseSignal::new());
    let stop = Arc::new(AtomicBool::new(false));
    let reader = spawn_reader(&chip, Arc::clone(&signal), Arc::clone(&stop));
    mt.attach_responses(Arc::clone(&signal));
    assert!(mt.waits_responses());
    let start = Instant::now();
    mt.remove_client(1).unwrap();
    assert!(start.elapsed() < RESPONSE_TIMEOUT);
    assert!(mt.waits_responses());
    let seqs: Vec<u8> = bulk(&chip.mock.take_ops())
        .iter()
        .map(|m| command_seq(m))
        .collect();
    assert_eq!(seqs, [1, 2, 3, 4, 5]);

    // No answer: stop waiting after one timeout.
    chip.set_mcu_responds(false);
    mt.remove_client(1).unwrap();
    assert!(!mt.waits_responses());
    assert!(mt.missed_response());
    stop.store(true, Ordering::Relaxed);
    reader.join().unwrap();

    // A driver that missed a response does not wait again.
    mt.attach_responses(signal);
    assert!(!mt.waits_responses());
}
