//! Core library of Xdongle: USB transport, MT76 radio, Wi-Fi association and
//! GIP protocol for the Xbox One wireless dongle.
//!
//! This crate contains no service logic so it can be embedded in other software.

pub mod firmware;
pub mod gip;
pub mod model;
pub mod mt76;
pub mod usb;
pub mod wlan;

/// Library version, as declared in `Cargo.toml`.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_is_set() {
        assert!(!VERSION.is_empty());
    }
}
