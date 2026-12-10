//! [`UsbTransport`] backed by `nusb` (pure Rust usbfs access, no libusb).
//!
//! Opening sequence and endpoint usage follow xow (`dongle/usb.cpp`) and xone
//! (`transport/mt76.c`), GPL-2.0-or-later.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use nusb::transfer::{
    Buffer, Bulk, ControlIn, ControlOut, ControlType, In, Out, Recipient, TransferError,
};
use nusb::{Endpoint, MaybeFuture};

use super::{BulkIn, CONTROL_TIMEOUT, EP_OUT, INTERFACE, UsbError, UsbTransport};
use crate::model::{DongleModel, find_model};

/// IN transfers kept in flight per endpoint (xone keeps 12; a few are enough
/// for a handful of controllers and keep memory low).
const IN_FLIGHT: usize = 4;
/// Timeout of a bulk OUT message.
const OUT_TIMEOUT: Duration = Duration::from_millis(1000);
/// Initial capacity of the bulk OUT buffer: firmware chunk (`0x3800`) plus
/// header/padding/trailer. Grown on demand (never during input handling).
const OUT_INITIAL_LEN: usize = 0x3800 + 16;

/// A supported dongle found during enumeration. Built without opening the
/// device, so it works without root.
#[derive(Debug, Clone)]
pub struct DongleInfo {
    /// Model description.
    pub model: &'static DongleModel,
    /// USB bus number.
    pub bus: u8,
    /// Device address on the bus.
    pub address: u8,
    /// Port chain (stable physical location).
    pub ports: Vec<u8>,
    /// Serial number string, if cached by the kernel.
    pub serial: Option<String>,
    /// Sysfs directory of the device.
    pub sysfs_path: PathBuf,
    /// Kernel driver currently bound to the dongle interface (e.g. `mt76x2u`).
    pub kernel_driver: Option<String>,
    info: nusb::DeviceInfo,
}

impl DongleInfo {
    /// usbfs device node (`/dev/bus/usb/BBB/DDD`).
    pub fn device_node(&self) -> PathBuf {
        PathBuf::from(format!("/dev/bus/usb/{:03}/{:03}", self.bus, self.address))
    }

    /// Port chain formatted like sysfs (`1-6`, `1-2.3`).
    pub fn location(&self) -> String {
        let ports: Vec<String> = self.ports.iter().map(u8::to_string).collect();
        format!("{}-{}", self.bus, ports.join("."))
    }
}

/// Name of the kernel driver bound to `interface` of the USB device at
/// `sysfs_path`, read from the `<dev>:1.<iface>/driver` symlink.
pub fn interface_driver(sysfs_path: &Path, interface: u8) -> Option<String> {
    let dev = sysfs_path.file_name()?.to_str()?;
    let link = sysfs_path
        .join(format!("{dev}:1.{interface}"))
        .join("driver");
    let target = std::fs::read_link(link).ok()?;
    Some(target.file_name()?.to_str()?.to_owned())
}

/// List the supported dongles currently plugged in (read-only, no root).
pub fn list_dongles() -> Result<Vec<DongleInfo>, UsbError> {
    let devices = nusb::list_devices().wait().map_err(map_error)?;
    Ok(devices
        .filter_map(|info| {
            let model = find_model(info.vendor_id(), info.product_id())?;
            let sysfs_path = info.sysfs_path().to_path_buf();
            Some(DongleInfo {
                model,
                bus: info.busnum(),
                address: info.device_address(),
                ports: info.port_chain().to_vec(),
                serial: info.serial_number().map(str::to_owned),
                kernel_driver: interface_driver(&sysfs_path, INTERFACE),
                sysfs_path,
                info,
            })
        })
        .collect())
}

fn map_error(e: nusb::Error) -> UsbError {
    match e.kind() {
        nusb::ErrorKind::Disconnected => UsbError::Disconnected,
        nusb::ErrorKind::PermissionDenied => UsbError::PermissionDenied,
        nusb::ErrorKind::Busy => UsbError::Busy,
        nusb::ErrorKind::NotFound => UsbError::NotFound,
        _ => UsbError::Other(e.to_string()),
    }
}

fn map_transfer(e: TransferError) -> UsbError {
    match e {
        TransferError::Cancelled => UsbError::Timeout,
        TransferError::Disconnected => UsbError::Disconnected,
        TransferError::Stall => UsbError::Stall,
        other => UsbError::Other(other.to_string()),
    }
}

struct OutEndpoint {
    ep: Endpoint<Bulk, Out>,
    /// Reused between messages: no allocation once large enough.
    buffer: Option<Buffer>,
}

struct InEndpoint {
    ep: Endpoint<Bulk, In>,
    len: usize,
    started: bool,
}

/// Real dongle, opened through usbfs.
pub struct NusbTransport {
    device: nusb::Device,
    // Keeps the interface claimed for the lifetime of the transport.
    _interface: nusb::Interface,
    out: Mutex<OutEndpoint>,
    wlan_in: Mutex<InEndpoint>,
    event_in: Mutex<InEndpoint>,
}

fn lock<T>(m: &Mutex<T>) -> Result<MutexGuard<'_, T>, UsbError> {
    m.lock()
        .map_err(|_| UsbError::Other("USB endpoint lock poisoned".into()))
}

impl NusbTransport {
    /// Open the dongle and claim its interface, **detaching the kernel
    /// driver** (`mt76x2u`) from this device only.
    pub fn open(dongle: &DongleInfo) -> Result<Self, UsbError> {
        let device = dongle.info.open().wait().map_err(map_error)?;
        let interface = device
            .detach_and_claim_interface(INTERFACE)
            .wait()
            .map_err(map_error)?;
        let out = interface.endpoint::<Bulk, Out>(EP_OUT).map_err(map_error)?;
        let wlan = interface
            .endpoint::<Bulk, In>(BulkIn::Wlan.address())
            .map_err(map_error)?;
        let event = interface
            .endpoint::<Bulk, In>(BulkIn::Event.address())
            .map_err(map_error)?;
        let buffer = Some(out.allocate(OUT_INITIAL_LEN));
        log::info!(
            "claimed dongle {:04x} at {} (kernel driver was {})",
            dongle.model.product_id,
            dongle.location(),
            dongle.kernel_driver.as_deref().unwrap_or("none")
        );
        Ok(Self {
            device,
            _interface: interface,
            out: Mutex::new(OutEndpoint { ep: out, buffer }),
            wlan_in: Mutex::new(InEndpoint {
                ep: wlan,
                len: BulkIn::Wlan.transfer_len(),
                started: false,
            }),
            event_in: Mutex::new(InEndpoint {
                ep: event,
                len: BulkIn::Event.transfer_len(),
                started: false,
            }),
        })
    }
}

impl UsbTransport for NusbTransport {
    fn control_in(
        &self,
        request: u8,
        value: u16,
        index: u16,
        buf: &mut [u8],
    ) -> Result<usize, UsbError> {
        let length = u16::try_from(buf.len()).map_err(|_| UsbError::BufferTooSmall {
            needed: usize::from(u16::MAX),
            got: buf.len(),
        })?;
        // nusb returns a Vec: control transfers are only used during
        // initialisation and occasional state changes, never per input.
        let data = self
            .device
            .control_in(
                ControlIn {
                    control_type: ControlType::Vendor,
                    recipient: Recipient::Device,
                    request,
                    value,
                    index,
                    length,
                },
                CONTROL_TIMEOUT,
            )
            .wait()
            .map_err(map_transfer)?;
        let n = data.len().min(buf.len());
        buf[..n].copy_from_slice(&data[..n]);
        Ok(n)
    }

    fn control_out(
        &self,
        request: u8,
        value: u16,
        index: u16,
        data: &[u8],
    ) -> Result<(), UsbError> {
        if data.len() > usize::from(u16::MAX) {
            return Err(UsbError::Other("control data too long".into()));
        }
        self.device
            .control_out(
                ControlOut {
                    control_type: ControlType::Vendor,
                    recipient: Recipient::Device,
                    request,
                    value,
                    index,
                    data,
                },
                CONTROL_TIMEOUT,
            )
            .wait()
            .map_err(map_transfer)
    }

    fn bulk_out(&self, data: &[u8]) -> Result<(), UsbError> {
        let mut out = lock(&self.out)?;
        let mut buffer = match out.buffer.take() {
            Some(b) if b.capacity() >= data.len() => b,
            _ => out.ep.allocate(data.len()),
        };
        buffer.clear();
        buffer.extend_from_slice(data);
        let completion = out.ep.transfer_blocking(buffer, OUT_TIMEOUT);
        out.buffer = Some(completion.buffer);
        completion.status.map_err(map_transfer)
    }

    fn bulk_in(&self, ep: BulkIn, buf: &mut [u8], timeout: Duration) -> Result<usize, UsbError> {
        let needed = ep.transfer_len();
        if buf.len() < needed {
            return Err(UsbError::BufferTooSmall {
                needed,
                got: buf.len(),
            });
        }
        let mut guard = lock(match ep {
            BulkIn::Wlan => &self.wlan_in,
            BulkIn::Event => &self.event_in,
        })?;
        let state = &mut *guard;
        if !state.started {
            for _ in 0..IN_FLIGHT {
                let b = state.ep.allocate(state.len);
                state.ep.submit(b);
            }
            state.started = true;
        }
        let Some(completion) = state.ep.wait_next_complete(timeout) else {
            return Err(UsbError::Timeout);
        };
        let result = completion.status.map(|()| {
            let n = completion.actual_len.min(buf.len());
            buf[..n].copy_from_slice(&completion.buffer[..n]);
            n
        });
        match result {
            Err(TransferError::Disconnected) => {
                // Do not resubmit to a gone device.
                state.started = false;
                Err(UsbError::Disconnected)
            }
            other => {
                // Same buffer goes back in flight: no allocation.
                state.ep.submit(completion.buffer);
                other.map_err(map_transfer)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_interface_driver_from_sysfs() {
        let root = std::env::temp_dir().join(format!("xdongle-sysfs-{}", std::process::id()));
        let dev = root.join("1-6");
        let iface = dev.join("1-6:1.0");
        std::fs::create_dir_all(&iface).unwrap();
        assert_eq!(interface_driver(&dev, 0), None);
        std::os::unix::fs::symlink("../../bus/usb/drivers/mt76x2u", iface.join("driver")).unwrap();
        assert_eq!(interface_driver(&dev, 0).as_deref(), Some("mt76x2u"));
        assert_eq!(interface_driver(&dev, 1), None);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn maps_errors() {
        assert_eq!(map_transfer(TransferError::Cancelled), UsbError::Timeout);
        assert_eq!(
            map_transfer(TransferError::Disconnected),
            UsbError::Disconnected
        );
        assert_eq!(map_transfer(TransferError::Stall), UsbError::Stall);
    }

    /// Enumeration only (no open): must not fail without the dongle or root.
    #[test]
    fn list_dongles_does_not_fail() {
        for d in list_dongles().unwrap() {
            assert!(d.device_node().starts_with("/dev/bus/usb/"));
        }
    }
}
