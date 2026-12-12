//! Microsoft dongle firmware: header parsing, validation and lookup.
//!
//! Format from xone (`transport/mt76.c`, `xone_mt76_load_firmware`,
//! GPL-2.0-or-later) and xow (`dongle/mt76.cpp`, GPL-2.0-or-later):
//! a 32-byte header followed by the ILM then the DLM sections.

use std::fmt;
use std::path::{Path, PathBuf};

use crate::model::DongleModel;

/// Size of the firmware header, in bytes.
pub const HEADER_LEN: usize = 32;

/// Directories searched for `xdongle_<pid>.bin`, in order.
pub const FIRMWARE_DIRS: [&str; 2] = [
    "/usr/local/lib/firmware/xdongle",
    "/usr/lib/firmware/xdongle",
];

/// Errors raised while loading a firmware file.
#[derive(Debug, thiserror::Error)]
pub enum FirmwareError {
    /// The file is smaller than the header.
    #[error("firmware too short: {len} bytes, header needs {HEADER_LEN}")]
    TooShort {
        /// Actual size.
        len: usize,
    },
    /// The size does not match the header (`32 + ILM + DLM`).
    #[error("firmware size mismatch: header announces {expected} bytes, file has {actual}")]
    SizeMismatch {
        /// Size computed from the header.
        expected: usize,
        /// Actual size.
        actual: usize,
    },
    /// The file could not be read.
    #[error("cannot read firmware {path}: {source}")]
    Io {
        /// Path of the file.
        path: PathBuf,
        /// Underlying error.
        #[source]
        source: std::io::Error,
    },
    /// No firmware file found in any search location.
    #[error(
        "no firmware found for dongle {pid:04x} (run xdongle-fetch-firmware or scripts/fetch-firmware.sh)"
    )]
    NotFound {
        /// Product id of the dongle.
        pid: u16,
    },
}

/// Parsed firmware header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FirmwareHeader {
    /// Length of the ILM section.
    pub ilm_len: u32,
    /// Length of the DLM section.
    pub dlm_len: u32,
    /// Build version.
    pub build_version: u16,
    /// Firmware version.
    pub fw_version: u16,
    /// Build time, ASCII (e.g. `201509162123____`).
    pub build_time: [u8; 16],
}

impl FirmwareHeader {
    /// Total file size announced by the header.
    pub fn total_len(&self) -> usize {
        HEADER_LEN + self.ilm_len as usize + self.dlm_len as usize
    }

    /// Build time as text (non printable bytes replaced by `?`).
    pub fn build_time_str(&self) -> BuildTime<'_> {
        BuildTime(&self.build_time)
    }

    /// Whether this is the firmware Microsoft published for `model` (same
    /// build time). `false` means a file meant for another dongle model, or
    /// an unknown version: it may still work, but it is worth a warning.
    pub fn is_published_for(&self, model: &DongleModel) -> bool {
        self.build_time.as_slice() == model.firmware_build.as_bytes()
    }
}

/// Display helper for [`FirmwareHeader::build_time`].
pub struct BuildTime<'a>(&'a [u8; 16]);

impl fmt::Display for BuildTime<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for &b in self.0 {
            let c = if b.is_ascii_graphic() { b as char } else { '?' };
            write!(f, "{c}")?;
        }
        Ok(())
    }
}

/// A validated firmware image borrowing the raw file content.
#[derive(Debug, Clone, Copy)]
pub struct Firmware<'a> {
    header: FirmwareHeader,
    data: &'a [u8],
}

fn u32_at(data: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([data[off], data[off + 1], data[off + 2], data[off + 3]])
}

fn u16_at(data: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([data[off], data[off + 1]])
}

impl<'a> Firmware<'a> {
    /// Parse and validate a firmware image.
    pub fn parse(data: &'a [u8]) -> Result<Self, FirmwareError> {
        if data.len() < HEADER_LEN {
            return Err(FirmwareError::TooShort { len: data.len() });
        }
        let mut build_time = [0u8; 16];
        build_time.copy_from_slice(&data[16..32]);
        let header = FirmwareHeader {
            ilm_len: u32_at(data, 0),
            dlm_len: u32_at(data, 4),
            build_version: u16_at(data, 8),
            fw_version: u16_at(data, 10),
            build_time,
        };
        let expected = header.total_len();
        if expected != data.len() {
            return Err(FirmwareError::SizeMismatch {
                expected,
                actual: data.len(),
            });
        }
        Ok(Self { header, data })
    }

    /// Parsed header.
    pub fn header(&self) -> &FirmwareHeader {
        &self.header
    }

    /// ILM section (uploaded at chip offset `0x080000`).
    pub fn ilm(&self) -> &'a [u8] {
        let end = HEADER_LEN + self.header.ilm_len as usize;
        &self.data[HEADER_LEN..end]
    }

    /// DLM section (uploaded at chip offset `0x110800`).
    pub fn dlm(&self) -> &'a [u8] {
        let start = HEADER_LEN + self.header.ilm_len as usize;
        &self.data[start..]
    }
}

/// Candidate firmware paths for a model, in search order.
///
/// `override_path` (CLI `--firmware`) comes first; then the Xdongle
/// directories; then files installed by xone and xow so they can be reused.
pub fn search_paths(model: &DongleModel, override_path: Option<&Path>) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Some(p) = override_path {
        paths.push(p.to_path_buf());
    }
    let name = model.firmware_file_name();
    for dir in FIRMWARE_DIRS {
        paths.push(Path::new(dir).join(&name));
    }
    paths.push(PathBuf::from(format!(
        "/lib/firmware/xone_dongle_{:04x}.bin",
        model.product_id
    )));
    // xow only ships the firmware of the two retail adapters.
    if matches!(model.product_id, 0x02e6 | 0x02fe) {
        paths.push(PathBuf::from("/lib/firmware/xow_dongle.bin"));
    }
    paths
}

/// Return the first existing path among `candidates`.
pub fn find_existing(candidates: &[PathBuf]) -> Option<&Path> {
    candidates
        .iter()
        .map(PathBuf::as_path)
        .find(|p| p.is_file())
}

/// Read a firmware file and validate it. Returns the raw bytes; use
/// [`Firmware::parse`] to access the sections.
pub fn load(path: &Path) -> Result<Vec<u8>, FirmwareError> {
    let data = std::fs::read(path).map_err(|source| FirmwareError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    Firmware::parse(&data)?;
    Ok(data)
}

#[cfg(test)]
mod tests;
