//! `--probe`: read-only diagnostic. Never opens the USB interface, never
//! detaches the kernel driver.

use std::fs::OpenOptions;
use std::io::{self, Write};
use std::path::Path;

use xdongle_core::firmware::{self, Firmware};
use xdongle_core::usb::{self, DongleInfo};

/// Outcome of a check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Status {
    Ok,
    Warn,
    Fail,
}

impl Status {
    fn tag(self) -> &'static str {
        match self {
            Self::Ok => "[ OK ]",
            Self::Warn => "[WARN]",
            Self::Fail => "[FAIL]",
        }
    }
}

struct Report<W: Write> {
    out: W,
    failed: bool,
}

impl<W: Write> Report<W> {
    fn line(&mut self, status: Status, text: &str) -> io::Result<()> {
        if status == Status::Fail {
            self.failed = true;
        }
        writeln!(self.out, "{} {text}", status.tag())
    }

    fn detail(&mut self, text: &str) -> io::Result<()> {
        writeln!(self.out, "       {text}")
    }
}

/// Run the probe, print the report on stdout. Returns `true` if everything
/// needed to run the service is in place.
pub fn run(firmware_override: Option<&Path>) -> anyhow::Result<bool> {
    let dongles = usb::list_dongles()?;
    let stdout = io::stdout();
    let mut r = Report {
        out: stdout.lock(),
        failed: false,
    };

    if dongles.is_empty() {
        r.line(Status::Fail, "No supported dongle found")?;
        r.detail("Plug it in and check `lsusb | grep 045e`.")?;
        return Ok(false);
    }

    for d in &dongles {
        dongle(&mut r, d)?;
        kernel_driver(&mut r, d)?;
        firmware(&mut r, d, firmware_override)?;
        access(&mut r, &d.device_node(), "USB device")?;
    }
    access(
        &mut r,
        Path::new("/dev/uinput"),
        "uinput (virtual controllers)",
    )?;

    writeln!(r.out)?;
    if r.failed {
        writeln!(r.out, "Some checks failed: see the hints above.")?;
    } else {
        writeln!(r.out, "All checks passed.")?;
    }
    Ok(!r.failed)
}

fn dongle<W: Write>(r: &mut Report<W>, d: &DongleInfo) -> io::Result<()> {
    r.line(
        Status::Ok,
        &format!(
            "Dongle {:04x}:{:04x} — {}",
            xdongle_core::model::VENDOR_ID,
            d.model.product_id,
            d.model.name
        ),
    )?;
    r.detail(&format!(
        "port {} (bus {:03}, device {:03}), serial {}",
        d.location(),
        d.bus,
        d.address,
        d.serial.as_deref().unwrap_or("unknown")
    ))?;
    if !d.model.tested {
        r.line(
            Status::Warn,
            "This model has not been tested yet: please report the result",
        )?;
    }
    Ok(())
}

fn kernel_driver<W: Write>(r: &mut Report<W>, d: &DongleInfo) -> io::Result<()> {
    match d.kernel_driver.as_deref() {
        None => r.line(Status::Ok, "Kernel driver: none bound"),
        Some("mt76x2u") => {
            r.line(
                Status::Ok,
                "Kernel driver: mt76x2u (dongle seen as a Wi-Fi adapter)",
            )?;
            r.detail("xdongled will detach it from this dongle only at startup.")
        }
        Some("xone-dongle") | Some("xone_dongle") => {
            r.line(Status::Warn, "Kernel driver: xone is driving the dongle")?;
            r.detail("Uninstall xone or stop it before using xdongled.")
        }
        Some("usbfs") => r.line(
            Status::Warn,
            "Kernel driver: usbfs (another userspace program, e.g. xow or xdongled, holds it)",
        ),
        Some(other) => {
            r.line(Status::Warn, &format!("Kernel driver: {other}"))?;
            r.detail("xdongled will detach it at startup.")
        }
    }
}

fn firmware<W: Write>(
    r: &mut Report<W>,
    d: &DongleInfo,
    override_path: Option<&Path>,
) -> io::Result<()> {
    let candidates = firmware::search_paths(d.model, override_path);
    let Some(path) = firmware::find_existing(&candidates) else {
        r.line(Status::Fail, "Firmware: not found. Searched:")?;
        for c in &candidates {
            r.detail(&c.display().to_string())?;
        }
        return r.detail("Install it with: ./scripts/fetch-firmware.sh");
    };
    match firmware::load(path) {
        Ok(data) => match Firmware::parse(&data) {
            Ok(fw) => {
                let h = fw.header();
                r.line(
                    Status::Ok,
                    &format!("Firmware: {} ({} bytes)", path.display(), data.len()),
                )?;
                r.detail(&format!(
                    "build {}, ILM {} bytes, DLM {} bytes",
                    h.build_time_str(),
                    h.ilm_len,
                    h.dlm_len
                ))
            }
            Err(e) => r.line(Status::Fail, &format!("Firmware {}: {e}", path.display())),
        },
        Err(e) => {
            r.line(Status::Fail, &format!("Firmware: {e}"))?;
            r.detail("Reinstall it with: ./scripts/fetch-firmware.sh")
        }
    }
}

/// Check read/write access by opening the node. Opening a usbfs node does
/// not claim any interface, so the kernel driver is left untouched.
fn access<W: Write>(r: &mut Report<W>, node: &Path, what: &str) -> io::Result<()> {
    match OpenOptions::new().read(true).write(true).open(node) {
        Ok(_) => r.line(
            Status::Ok,
            &format!("Access to {what}: {} is writable", node.display()),
        ),
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
            r.line(
                Status::Fail,
                &format!("Access to {what}: permission denied on {}", node.display()),
            )?;
            r.detail("Run with sudo for now; the udev rule (step 06) will fix this.")
        }
        Err(e) => r.line(
            Status::Fail,
            &format!("Access to {what}: {}: {e}", node.display()),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn report_tracks_failures() {
        let mut r = Report {
            out: Vec::new(),
            failed: false,
        };
        r.line(Status::Ok, "a").unwrap();
        r.line(Status::Warn, "b").unwrap();
        assert!(!r.failed);
        r.line(Status::Fail, "c").unwrap();
        r.detail("d").unwrap();
        assert!(r.failed);
        let text = String::from_utf8(r.out).unwrap();
        assert_eq!(text, "[ OK ] a\n[WARN] b\n[FAIL] c\n       d\n");
    }

    #[test]
    fn access_reports_missing_node() {
        let mut r = Report {
            out: Vec::new(),
            failed: false,
        };
        access(&mut r, Path::new("/nonexistent/xdongle"), "test").unwrap();
        assert!(r.failed);
    }
}
