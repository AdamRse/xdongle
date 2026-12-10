//! Wi-Fi layer of the dongle: received frame decoding, controller pairing
//! and association.
//!
//! Logic follows xone (`transport/dongle.c`, GPL-2.0-or-later,
//! <https://github.com/dlundqvist/xone>). See `.docs/PROTOCOL.md` §4.

pub mod clients;
pub mod dongle;
pub mod rx;

pub use dongle::{Dongle, Event, Rx, RxHandler};

/// 802.11 MAC address.
pub type MacAddr = [u8; 6];

/// Copy the address at `at` (caller checked the length).
fn mac_at(data: &[u8], at: usize) -> MacAddr {
    let mut mac = [0u8; 6];
    mac.copy_from_slice(&data[at..at + 6]);
    mac
}

/// Unicast and non-zero (`is_valid_ether_addr`).
pub fn is_valid_unicast(mac: &MacAddr) -> bool {
    mac[0] & 0x01 == 0 && *mac != [0; 6]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unicast_check() {
        assert!(is_valid_unicast(&[0x7e, 0xed, 0x80, 1, 2, 3]));
        assert!(!is_valid_unicast(&[0; 6]));
        assert!(!is_valid_unicast(&[0xff; 6]));
        assert!(!is_valid_unicast(&[0x01, 0, 0x5e, 0, 0, 1]));
    }
}
