//! Commands acting on wireless clients (controllers) while the dongle runs:
//! pairing response, association, removal, data packets, channel changes.
//!
//! Port of xone `xone_mt76_send_wlan`, `xone_mt76_pair_client`,
//! `xone_mt76_associate_client`, `xone_mt76_remove_client`
//! (`transport/mt76.c`) and `xone_dongle_prep_packet` (`transport/dongle.c`),
//! GPL-2.0-or-later, <https://github.com/dlundqvist/xone>. See
//! `.docs/PROTOCOL.md` §4.

use super::message::{HDR_LEN, wlan_info};
use super::radio::Txwi;
use super::{Mt76, Mt76Error, Result, regs};
use crate::usb::UsbTransport;
use crate::wlan::MacAddr;
use crate::wlan::rx::{client_cmd, fc};

/// Largest message sent to the dongle (xone `XONE_DONGLE_LEN_CMD_PKT`).
pub const MAX_MESSAGE_LEN: usize = 0x654;
/// Length of a 3-address 802.11 header.
const HDR_3ADDR_LEN: usize = 24;
/// Length of a QoS data header.
const QOS_HDR_LEN: usize = 26;
/// Per-packet info preceding the TXWI of a client data packet.
const PACKET_INFO_LEN: usize = 8;
/// Bytes before the GIP data in a client data packet.
const DATA_PREFIX_LEN: usize = PACKET_INFO_LEN + Txwi::LEN + QOS_HDR_LEN + 2;
/// Largest GIP payload of [`Mt76::send_client_data`].
pub const MAX_CLIENT_DATA: usize = MAX_MESSAGE_LEN - 2 * HDR_LEN - DATA_PREFIX_LEN;
/// Highest WCID of a client (16 clients, WCID 0 unused).
pub const MAX_WCID: u8 = 16;
/// TXWI MPDU density field (`GENMASK(7, 5)`) set to 4 µs
/// (`IEEE80211_HT_MPDU_DENSITY_4` = 5).
const TXWI_FLAGS_MPDU_DENSITY_4: u16 = 5 << 5;
/// Queue of a client data packet (xone `XONE_DONGLE_QUEUE_DATA`).
const QUEUE_DATA: u8 = 0x00;
/// Payload of the pairing response, after the command bytes (xone).
const PAIR_RESP_DATA: [u8; 9] = [0x00, 0x45, 0x55, 0x01, 0x0f, 0x8f, 0xff, 0x87, 0x1f];
/// Status code and association id of the association response (xone).
const ASSOC_STATUS: u16 = 0x0110;
const ASSOC_AID: u16 = 0x0f00;

/// TXWI of frames that expect an acknowledgment.
fn acked_txwi(wcid: u8, len: usize) -> Txwi {
    Txwi {
        flags: TXWI_FLAGS_MPDU_DENSITY_4,
        rate: Txwi::RATE_OFDM,
        ack_ctl: Txwi::ACK_CTL_REQ,
        wcid,
        // Bounded by MAX_MESSAGE_LEN.
        len_ctl: len as u16,
    }
}

/// 3-address management header from us to `dest`.
fn mgmt_header(frame_control: u16, dest: &MacAddr, us: &MacAddr) -> [u8; HDR_3ADDR_LEN] {
    let mut h = [0u8; HDR_3ADDR_LEN];
    h[..2].copy_from_slice(&frame_control.to_le_bytes());
    h[4..10].copy_from_slice(dest);
    h[10..16].copy_from_slice(us);
    h[16..22].copy_from_slice(us);
    h
}

fn check_wcid(wcid: u8) -> Result<u32> {
    if (1..=MAX_WCID).contains(&wcid) {
        Ok(u32::from(wcid))
    } else {
        Err(Mt76Error::InvalidArgument("WCID out of 1..16"))
    }
}

impl<T: UsbTransport> Mt76<T> {
    /// Send an 802.11 frame through the WLAN port, not tied to a client
    /// (xone `xone_mt76_send_wlan`).
    pub fn send_wlan(&mut self, frame: &[u8]) -> Result<()> {
        if frame.len() > MAX_MESSAGE_LEN - 2 * HDR_LEN - Txwi::LEN {
            return Err(Mt76Error::InvalidArgument("WLAN frame too long"));
        }
        let txwi = acked_txwi(0xff, frame.len()).to_bytes();
        let data = self.msg.begin().put(&txwi).put(frame).finish(wlan_info());
        self.usb.bulk_out(data)?;
        Ok(())
    }

    /// Answer a pairing request from `addr` (xone `xone_mt76_pair_client`).
    pub fn pair_client(&mut self, addr: &MacAddr) -> Result<()> {
        let mut f = [0u8; HDR_3ADDR_LEN + 2 + PAIR_RESP_DATA.len()];
        f[..HDR_3ADDR_LEN].copy_from_slice(&mgmt_header(fc::RESERVED, addr, &self.address));
        f[HDR_3ADDR_LEN] = fc::RESERVED as u8;
        f[HDR_3ADDR_LEN + 1] = client_cmd::PAIR_RESP;
        f[HDR_3ADDR_LEN + 2..].copy_from_slice(&PAIR_RESP_DATA);
        self.send_wlan(&f)
    }

    /// Register client `wcid` (1..16) with address `addr` in the chip, then
    /// send the association response (xone `xone_mt76_associate_client`).
    pub fn associate_client(&mut self, wcid: u8, addr: &MacAddr) -> Result<()> {
        let n = check_wcid(wcid)?;
        self.burst_write(regs::wcid_addr(n), addr)?;
        self.ms_command(regs::ms::ADD_CLIENT, &[wcid - 1, 0, 0, 0, 0x40, 0x1f, 0, 0])?;

        // Header + capabilities (0) + status + AID + 8 zero bytes.
        let mut f = [0u8; HDR_3ADDR_LEN + 6 + 8];
        f[..HDR_3ADDR_LEN].copy_from_slice(&mgmt_header(fc::ASSOC_RESP, addr, &self.address));
        f[HDR_3ADDR_LEN + 2..HDR_3ADDR_LEN + 4].copy_from_slice(&ASSOC_STATUS.to_le_bytes());
        f[HDR_3ADDR_LEN + 4..HDR_3ADDR_LEN + 6].copy_from_slice(&ASSOC_AID.to_le_bytes());
        self.send_wlan(&f)
    }

    /// Forget client `wcid`: firmware entry, address, IV, attributes, key
    /// (xone `xone_mt76_remove_client`).
    pub fn remove_client(&mut self, wcid: u8) -> Result<()> {
        let n = check_wcid(wcid)?;
        self.ms_command(regs::ms::REMOVE_CLIENT, &[wcid - 1, 0, 0, 0])?;
        self.burst_write(regs::wcid_addr(n), &[0; 6])?;
        self.burst_write(regs::wcid_iv(n), &[0; 8])?;
        self.burst_write(regs::wcid_attr(n), &[0; 4])?;
        self.burst_write(regs::wcid_key(n), &[0; 32])
    }

    /// Send GIP data to client `wcid` at `addr` as a QoS data frame
    /// (`PACKET_TX`, xone `xone_dongle_prep_packet`). No allocation.
    pub fn send_client_data(&mut self, wcid: u8, addr: &MacAddr, gip: &[u8]) -> Result<()> {
        check_wcid(wcid)?;
        if gip.len() > MAX_CLIENT_DATA {
            return Err(Mt76Error::InvalidArgument("client packet too long"));
        }
        let info = [0, 0, QUEUE_DATA, wcid - 1, 0, 0, 0, 0];
        let txwi = acked_txwi(wcid - 1, QOS_HDR_LEN + gip.len()).to_bytes();
        let mut hdr = [0u8; QOS_HDR_LEN];
        // Frame sent from the AP (DS).
        hdr[..2].copy_from_slice(&(fc::QOS_DATA | fc::FROMDS).to_le_bytes());
        // Duration: time required to transmit (µs).
        hdr[2..4].copy_from_slice(&144u16.to_le_bytes());
        hdr[4..10].copy_from_slice(addr);
        hdr[10..16].copy_from_slice(&self.address);
        hdr[16..22].copy_from_slice(&self.address);
        self.command_parts(
            regs::cmd::PACKET_TX,
            &[&info, &txwi, &hdr, &[0, 0], gip],
            false,
        )
    }

    /// Index of the selected channel in [`Mt76::channels`].
    pub fn channel_index(&self) -> Option<usize> {
        self.channel
    }

    /// Channels with their power, in xone order.
    pub fn channels(&self) -> &[super::Channel] {
        &self.channels
    }

    /// Switch to channel number `index` of [`Mt76::channels`] (pairing scan,
    /// xone `xone_dongle_pairing_scan`). The beacon is not rewritten.
    pub fn set_channel(&mut self, index: usize) -> Result<()> {
        let chan = *self
            .channels
            .get(index)
            .ok_or(Mt76Error::InvalidArgument("channel index"))?;
        self.switch_channel(&chan)?;
        self.channel = Some(index);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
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
}
