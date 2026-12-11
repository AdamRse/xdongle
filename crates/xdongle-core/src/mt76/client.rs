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
mod tests;
