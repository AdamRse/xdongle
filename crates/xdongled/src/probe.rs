//! `--probe`: read-only diagnostic. Never opens the USB interface, never
//! detaches the kernel driver.

use std::fs::OpenOptions;
use std::io::{self, Write};
use std::path::Path;

use crate::pair;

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

/// Files of one installation method, relative to `/`. The first three make
/// the service; the last one is the mt76x2u rule.
struct Layout {
    name: &'static str,
    files: [&'static str; 4],
    fix: &'static str,
}

/// Files written by `scripts/install.sh`.
const INSTALLED: [&str; 4] = [
    "usr/local/bin/xdongled",
    "etc/udev/rules.d/70-xdongle.rules",
    "etc/systemd/system/xdongled.service",
    "etc/modprobe.d/xdongle-mt76x2u.conf",
];

/// Files of the Debian package (`scripts/build-deb.sh`).
const PACKAGED: [&str; 4] = [
    "usr/bin/xdongled",
    "usr/lib/udev/rules.d/70-xdongle.rules",
    "usr/lib/systemd/system/xdongled.service",
    "usr/lib/modprobe.d/xdongle-mt76x2u.conf",
];

const LAYOUTS: [Layout; 2] = [
    Layout {
        name: "Debian package",
        files: PACKAGED,
        fix: "sudo apt install --reinstall xdongle",
    },
    Layout {
        name: "scripts/install.sh",
        files: INSTALLED,
        fix: "./scripts/install.sh",
    },
];

/// Hint printed when the firmware is missing or wrong.
const FETCH_HINT: &str =
    "sudo xdongle-fetch-firmware --all (package) or ./scripts/fetch-firmware.sh";

/// Run the probe, print the report on stdout. Returns `true` if everything
/// needed to run the service is in place.
pub fn run(firmware_override: Option<&Path>) -> anyhow::Result<bool> {
    let dongles = usb::list_dongles()?;
    let stdout = io::stdout();
    let mut r = Report {
        out: stdout.lock(),
        failed: false,
    };

    let installed = installation(&mut r, Path::new("/"))?;
    service(&mut r)?;
    if dongles.is_empty() {
        r.line(Status::Fail, "No supported dongle found")?;
        r.detail("Plug it in and check `lsusb | grep 045e`.")?;
        return Ok(false);
    }

    for d in &dongles {
        dongle(&mut r, d)?;
        kernel_driver(&mut r, d)?;
        firmware(&mut r, d, firmware_override)?;
        access(&mut r, &d.device_node(), "USB device", installed)?;
    }
    access(
        &mut r,
        Path::new("/dev/uinput"),
        "uinput (virtual controllers)",
        installed,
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
        return r.detail(&format!("Install it with: {FETCH_HINT}"));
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
                ))?;
                if h.is_published_for(d.model) {
                    return Ok(());
                }
                r.line(
                    Status::Warn,
                    &format!(
                        "Firmware: not the one published for this dongle (expected build {})",
                        d.model.firmware_build
                    ),
                )?;
                r.detail(&format!("It may work; if not: {FETCH_HINT}"))
            }
            Err(e) => r.line(Status::Fail, &format!("Firmware {}: {e}", path.display())),
        },
        Err(e) => {
            r.line(Status::Fail, &format!("Firmware: {e}"))?;
            r.detail(&format!("Reinstall it with: {FETCH_HINT}"))
        }
    }
}

/// Check the files of the package or of `scripts/install.sh` under `root`;
/// `true` if one of them is complete.
fn installation<W: Write>(r: &mut Report<W>, root: &Path) -> io::Result<bool> {
    let mut partial = None;
    for layout in &LAYOUTS {
        let missing: Vec<&str> = layout
            .files
            .into_iter()
            .filter(|f| !root.join(f).exists())
            .collect();
        if missing.is_empty() {
            r.line(
                Status::Ok,
                &format!(
                    "Service installed ({}; starts when the dongle is plugged in)",
                    layout.name
                ),
            )?;
            return Ok(true);
        }
        // The mt76x2u rule may predate the service (manual fallback).
        if partial.is_none() && !layout.files[..3].iter().all(|f| missing.contains(f)) {
            partial = Some((layout, missing));
        }
    }
    match partial {
        Some((layout, missing)) => {
            r.line(
                Status::Fail,
                &format!("Service partly installed ({})", layout.name),
            )?;
            for f in missing {
                r.detail(&format!("missing: /{f}"))?;
            }
            r.detail(&format!("Fix: {}", layout.fix))?;
        }
        None => {
            r.line(Status::Warn, "Service not installed")?;
            r.detail(
                "Install the xdongle package or run ./scripts/install.sh to start it automatically.",
            )?;
        }
    }
    Ok(false)
}

/// Report whether a service process runs.
fn service<W: Write>(r: &mut Report<W>) -> io::Result<()> {
    match pair::find_services(Path::new("/proc"), std::process::id()) {
        Ok(pids) if !pids.is_empty() => {
            r.line(Status::Ok, &format!("Service running (pid {pids:?})"))
        }
        Ok(_) => {
            r.line(Status::Warn, "Service not running")?;
            r.detail("It starts when the dongle is plugged in; see `systemctl status xdongled`.")
        }
        Err(e) => r.line(Status::Warn, &format!("Cannot list processes: {e}")),
    }
}

/// Check read/write access by opening the node. Opening a usbfs node does
/// not claim any interface, so the kernel driver is left untouched.
fn access<W: Write>(r: &mut Report<W>, node: &Path, what: &str, installed: bool) -> io::Result<()> {
    match OpenOptions::new().read(true).write(true).open(node) {
        Ok(_) => r.line(
            Status::Ok,
            &format!("Access to {what}: {} is writable", node.display()),
        ),
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied && installed => {
            r.line(
                Status::Warn,
                &format!("Access to {what}: root only ({})", node.display()),
            )?;
            r.detail("Expected: the installed service runs as root; `sudo` for a manual run.")
        }
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
            r.line(
                Status::Fail,
                &format!("Access to {what}: permission denied on {}", node.display()),
            )?;
            r.detail(
                "Install the service (xdongle package or ./scripts/install.sh) or run with sudo.",
            )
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
        access(&mut r, Path::new("/nonexistent/xdongle"), "test", true).unwrap();
        assert!(r.failed);
    }

    #[test]
    fn installation_ignores_a_lone_mt76x2u_rule() {
        let root = std::env::temp_dir().join(format!("xdongle-probe1-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let path = root.join(INSTALLED[3]);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "").unwrap();
        let mut r = Report {
            out: Vec::new(),
            failed: false,
        };
        assert!(!installation(&mut r, &root).unwrap());
        assert!(!r.failed);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn installation_reports_missing_files() {
        let root = std::env::temp_dir().join(format!("xdongle-probe-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut r = Report {
            out: Vec::new(),
            failed: false,
        };
        assert!(!installation(&mut r, &root).unwrap());
        assert!(!r.failed, "nothing installed is only a warning");

        for f in &INSTALLED[..2] {
            let path = root.join(f);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "").unwrap();
        }
        assert!(!installation(&mut r, &root).unwrap());
        assert!(r.failed);

        for f in &INSTALLED[2..] {
            let path = root.join(f);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "").unwrap();
        }
        let mut r = Report {
            out: Vec::new(),
            failed: false,
        };
        assert!(installation(&mut r, &root).unwrap());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn installation_accepts_the_package() {
        let root = std::env::temp_dir().join(format!("xdongle-probe2-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut r = Report {
            out: Vec::new(),
            failed: false,
        };
        let path = root.join(PACKAGED[0]);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "").unwrap();
        assert!(!installation(&mut r, &root).unwrap());
        assert!(r.failed, "a partial package is an error");

        for f in &PACKAGED[1..] {
            let path = root.join(f);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "").unwrap();
        }
        let mut r = Report {
            out: Vec::new(),
            failed: false,
        };
        assert!(installation(&mut r, &root).unwrap());
        let text = String::from_utf8(r.out).unwrap();
        assert!(text.contains("Debian package"), "{text}");
        std::fs::remove_dir_all(&root).unwrap();
    }
}
