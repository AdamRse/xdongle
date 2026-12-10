//! `--capture <file>`: record what controllers send, for the protocol tests
//! of the next steps.
//!
//! Text format, one line per record:
//! - `<seconds> rx <wcid> <hex>`: data frame body (GIP packets) of a client;
//! - `# <text>`: context (associations, pairing…).

use std::fmt;
use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::path::Path;
use std::sync::{Mutex, PoisonError};
use std::time::Instant;

/// Hexadecimal display of bytes, without allocation.
pub struct Hex<'a>(pub &'a [u8]);

impl fmt::Display for Hex<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for b in self.0 {
            write!(f, "{b:02x}")?;
        }
        Ok(())
    }
}

/// Capture file shared by the reader threads and the event loop.
pub struct Capture {
    out: Mutex<BufWriter<File>>,
    start: Instant,
}

impl Capture {
    /// Create (or truncate) the file and write its header.
    pub fn create(path: &Path) -> io::Result<Self> {
        let file = File::create(path)?;
        let c = Self {
            out: Mutex::new(BufWriter::new(file)),
            start: Instant::now(),
        };
        c.write(format_args!(
            "# xdongled {} capture: <seconds> rx <wcid> <hex>\n",
            xdongle_core::VERSION
        ));
        Ok(c)
    }

    /// Record a data frame body from client `wcid`.
    pub fn data(&self, wcid: u8, payload: &[u8]) {
        let t = self.start.elapsed().as_secs_f64();
        self.write(format_args!("{t:.3} rx {wcid} {}\n", Hex(payload)));
    }

    /// Record a context line.
    pub fn note(&self, text: fmt::Arguments<'_>) {
        let t = self.start.elapsed().as_secs_f64();
        self.write(format_args!("# {t:.3} {text}\n"));
    }

    fn write(&self, line: fmt::Arguments<'_>) {
        let mut out = self.out.lock().unwrap_or_else(PoisonError::into_inner);
        // Flushed at every line: the file stays usable if the service dies.
        if let Err(e) = out.write_fmt(line).and_then(|()| out.flush()) {
            log::warn!("capture write failed: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_lines() {
        let path = std::env::temp_dir().join(format!("xdongle-capture-{}.txt", std::process::id()));
        let c = Capture::create(&path).unwrap();
        c.note(format_args!("client {} connected", 1));
        c.data(1, &[0x02, 0x20, 0xab]);
        drop(c);
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert!(lines[0].starts_with("# xdongled "));
        assert!(lines[1].starts_with("# 0.") && lines[1].ends_with(" client 1 connected"));
        assert!(lines[2].starts_with("0.") && lines[2].ends_with(" rx 1 0220ab"));
    }

    #[test]
    fn hex() {
        assert_eq!(Hex(&[0, 0x0f, 0xff]).to_string(), "000fff");
        assert_eq!(Hex(&[]).to_string(), "");
    }
}
