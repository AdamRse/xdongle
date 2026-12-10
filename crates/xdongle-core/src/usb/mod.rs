//! USB transport of the dongle.
//!
//! The rest of the library only talks to the hardware through
//! [`UsbTransport`], so every layer above can be tested with
//! [`mock::MockTransport`].
//!
//! Endpoint layout from xone (`transport/mt76.c`) and xow (`dongle/usb.cpp`),
//! GPL-2.0-or-later; see `.docs/PROTOCOL.md` §1.

use std::time::Duration;

pub mod mock;
mod nusb_impl;

pub use nusb_impl::{DongleInfo, NusbTransport, interface_driver, list_dongles};

/// Interface number used by the dongle (only one interface).
pub const INTERFACE: u8 = 0;
/// Bulk OUT endpoint carrying every outgoing message (MCU, firmware, WLAN).
pub const EP_OUT: u8 = 0x04;
/// Bulk IN endpoint carrying WLAN packets (controller data).
pub const EP_WLAN_IN: u8 = 0x84;
/// Bulk IN endpoint carrying MCU events and command responses.
pub const EP_EVENT_IN: u8 = 0x85;
/// Timeout of vendor control transfers (xone: 1000 ms).
pub const CONTROL_TIMEOUT: Duration = Duration::from_millis(1000);

/// Bulk IN endpoints of the dongle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BulkIn {
    /// EP `0x84`: WLAN packets.
    Wlan,
    /// EP `0x85`: MCU events and command responses.
    Event,
}

impl BulkIn {
    /// Endpoint address.
    pub const fn address(self) -> u8 {
        match self {
            Self::Wlan => EP_WLAN_IN,
            Self::Event => EP_EVENT_IN,
        }
    }

    /// Size of one IN transfer buffer: xone sizes (`0x8400`, `0x654`) rounded
    /// up to a multiple of the 512-byte max packet size. Callers of
    /// [`UsbTransport::bulk_in`] must provide at least this many bytes.
    pub const fn transfer_len(self) -> usize {
        match self {
            Self::Wlan => 0x8400,
            Self::Event => 0x800,
        }
    }
}

/// USB errors.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum UsbError {
    /// No data within the timeout. Not fatal for bulk IN.
    #[error("USB transfer timed out")]
    Timeout,
    /// The dongle was unplugged (or re-enumerated, e.g. after firmware start).
    #[error("dongle disconnected")]
    Disconnected,
    /// The endpoint stalled.
    #[error("USB endpoint stalled")]
    Stall,
    /// No supported dongle found.
    #[error("no supported dongle found")]
    NotFound,
    /// Not allowed to open the device (udev rule missing, or run with sudo).
    #[error("permission denied on the dongle device node")]
    PermissionDenied,
    /// Another program holds the interface.
    #[error("dongle interface busy (used by another program)")]
    Busy,
    /// The caller buffer is smaller than the transfer.
    #[error("buffer too small: {got} bytes, {needed} needed")]
    BufferTooSmall {
        /// Required size.
        needed: usize,
        /// Provided size.
        got: usize,
    },
    /// Any other failure.
    #[error("USB error: {0}")]
    Other(String),
}

/// Low-level access to the dongle.
///
/// Implementations must be usable from several threads: one reader per bulk
/// IN endpoint plus writers. Bulk IN reads on the same endpoint must not be
/// issued concurrently (each endpoint has a single dedicated reader thread).
pub trait UsbTransport: Send + Sync {
    /// Vendor/device control IN request; fills `buf`, returns the length read.
    fn control_in(
        &self,
        request: u8,
        value: u16,
        index: u16,
        buf: &mut [u8],
    ) -> Result<usize, UsbError>;

    /// Vendor/device control OUT request.
    fn control_out(&self, request: u8, value: u16, index: u16, data: &[u8])
    -> Result<(), UsbError>;

    /// Send one message on the bulk OUT endpoint ([`EP_OUT`]).
    fn bulk_out(&self, data: &[u8]) -> Result<(), UsbError>;

    /// Receive one transfer from a bulk IN endpoint into `buf` (at least
    /// [`BulkIn::transfer_len`] bytes). Returns the received length, or
    /// [`UsbError::Timeout`] if nothing arrived within `timeout`.
    fn bulk_in(&self, ep: BulkIn, buf: &mut [u8], timeout: Duration) -> Result<usize, UsbError>;
}

impl<T: UsbTransport + ?Sized> UsbTransport for std::sync::Arc<T> {
    fn control_in(
        &self,
        request: u8,
        value: u16,
        index: u16,
        buf: &mut [u8],
    ) -> Result<usize, UsbError> {
        (**self).control_in(request, value, index, buf)
    }

    fn control_out(
        &self,
        request: u8,
        value: u16,
        index: u16,
        data: &[u8],
    ) -> Result<(), UsbError> {
        (**self).control_out(request, value, index, data)
    }

    fn bulk_out(&self, data: &[u8]) -> Result<(), UsbError> {
        (**self).bulk_out(data)
    }

    fn bulk_in(&self, ep: BulkIn, buf: &mut [u8], timeout: Duration) -> Result<usize, UsbError> {
        (**self).bulk_in(ep, buf, timeout)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn in_buffers_are_packet_aligned() {
        for ep in [BulkIn::Wlan, BulkIn::Event] {
            assert_eq!(ep.transfer_len() % 512, 0);
        }
        assert!(BulkIn::Event.transfer_len() >= 0x654);
        assert_eq!(BulkIn::Wlan.address(), 0x84);
        assert_eq!(BulkIn::Event.address(), 0x85);
    }
}
