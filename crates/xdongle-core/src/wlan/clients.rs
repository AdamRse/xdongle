//! Table of the wireless clients (controllers) known to the dongle.
//!
//! Port of the client bookkeeping of xone (`transport/dongle.c`,
//! GPL-2.0-or-later, <https://github.com/dlundqvist/xone>): 16 WCID slots,
//! an association id telling successive clients of a slot apart, and a short
//! quarantine of freed slots (a late "client lost" event of the chip carries
//! only the WCID).

use std::time::{Duration, Instant};

use super::MacAddr;

/// Number of client slots (WCID 1..16).
pub const MAX_CLIENTS: usize = 16;
/// A slot freed behind the chip's back is not reused for this long if
/// another one is free (xone `XONE_DONGLE_REAP_QUARANTINE`).
pub const REAP_QUARANTINE: Duration = Duration::from_millis(1000);

/// One associated client.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Client {
    /// Client address.
    pub address: MacAddr,
    /// Identifies this association (never 0).
    pub assoc_id: u32,
    /// When the client associated.
    pub associated_at: Instant,
    /// The client sent data (GIP traffic started).
    pub gip_started: bool,
}

/// The 16 client slots.
#[derive(Debug, Default)]
pub struct ClientTable {
    slots: [Option<Client>; MAX_CLIENTS],
    reaped_at: [Option<Instant>; MAX_CLIENTS],
    last_assoc_id: u32,
}

/// Slot index of `wcid`, if in 1..16.
fn index(wcid: u8) -> Option<usize> {
    let i = usize::from(wcid).checked_sub(1)?;
    (i < MAX_CLIENTS).then_some(i)
}

/// WCID of slot `i`.
fn wcid(i: usize) -> u8 {
    // i < MAX_CLIENTS.
    (i + 1) as u8
}

impl ClientTable {
    /// Empty table.
    pub fn new() -> Self {
        Self::default()
    }

    /// Client of `wcid`.
    pub fn get(&self, wcid: u8) -> Option<&Client> {
        self.slots.get(index(wcid)?)?.as_ref()
    }

    /// WCID of the client with `address`.
    pub fn find(&self, address: &MacAddr) -> Option<u8> {
        self.slots
            .iter()
            .position(|s| s.is_some_and(|c| c.address == *address))
            .map(wcid)
    }

    /// Number of clients.
    pub fn len(&self) -> usize {
        self.slots.iter().flatten().count()
    }

    /// No client.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// `(wcid, client)` pairs.
    pub fn iter(&self) -> impl Iterator<Item = (u8, &Client)> {
        self.slots
            .iter()
            .enumerate()
            .filter_map(|(i, s)| s.as_ref().map(|c| (wcid(i), c)))
    }

    /// Association id of the client in `wcid`, if any and, when given, if
    /// its address is `address` (xone `xone_dongle_get_assoc_id`). 0 = none.
    pub fn assoc_id(&self, wcid: u8, address: Option<&MacAddr>) -> u32 {
        match self.get(wcid) {
            Some(c) if address.is_none_or(|a| *a == c.address) => c.assoc_id,
            _ => 0,
        }
    }

    /// Add a client in a free slot, preferably one not freed just now
    /// (xone `xone_dongle_create_client`). Returns its WCID, `None` if full.
    pub fn insert(&mut self, address: MacAddr, now: Instant) -> Option<u8> {
        let i = (0..MAX_CLIENTS)
            .find(|&i| self.slots[i].is_none() && !self.quarantined(i, now))
            .or_else(|| (0..MAX_CLIENTS).find(|&i| self.slots[i].is_none()))?;
        // 0 means "no client".
        self.last_assoc_id = self.last_assoc_id.wrapping_add(1).max(1);
        self.slots[i] = Some(Client {
            address,
            assoc_id: self.last_assoc_id,
            associated_at: now,
            gip_started: false,
        });
        Some(wcid(i))
    }

    /// Remove the client of `wcid`.
    pub fn remove(&mut self, wcid: u8) -> Option<Client> {
        self.slots.get_mut(index(wcid)?)?.take()
    }

    /// Remember that `wcid` was freed without the chip asking for it.
    pub fn mark_reaped(&mut self, wcid: u8, now: Instant) {
        if let Some(i) = index(wcid) {
            self.reaped_at[i] = Some(now);
        }
    }

    fn quarantined(&self, i: usize, now: Instant) -> bool {
        self.reaped_at[i].is_some_and(|t| now.saturating_duration_since(t) < REAP_QUARANTINE)
    }

    /// Data received from `address` with `wcid`: accept it only if the slot
    /// holds that client. Returns its association id, `None` if rejected.
    pub fn accept_data(&self, wcid: u8, address: &MacAddr) -> Option<u32> {
        self.get(wcid)
            .filter(|c| c.address == *address)
            .map(|c| c.assoc_id)
    }

    /// The client of association `assoc_id` in `wcid` sent a valid GIP
    /// packet. Returns `true` the first time.
    pub fn mark_gip_started(&mut self, wcid: u8, assoc_id: u32) -> bool {
        match index(wcid).and_then(|i| self.slots[i].as_mut()) {
            Some(c) if c.assoc_id == assoc_id && !c.gip_started => {
                c.gip_started = true;
                true
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests;
