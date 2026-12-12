//! Command line parsing.

use std::path::PathBuf;

/// What the program should do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// Run the service (default).
    Run,
    /// Read-only diagnostic of the dongle setup.
    Probe,
    /// Ask the running service to start pairing.
    Pair,
    /// Print usage.
    Help,
    /// Print version.
    Version,
}

/// Parsed command line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Args {
    /// Selected command.
    pub command: Command,
    /// Firmware file overriding the default search paths.
    pub firmware: Option<PathBuf>,
    /// File recording what controllers send.
    pub capture: Option<PathBuf>,
    /// Stay on one channel while pairing (no channel rotation).
    pub no_pair_scan: bool,
    /// Offer no rumble to the games.
    pub no_rumble: bool,
    /// Verbosity (`-v` = debug, `-vv` = trace).
    pub verbose: u8,
}

/// Usage text.
pub const USAGE: &str = "\
Usage: xdongled [options]

Userspace driver for the Xbox One wireless dongle.

Without option: initialise the dongle and keep it running until Ctrl+C
(or SIGTERM). Once installed (package or scripts/install.sh), systemd starts it when
the dongle is plugged in; by hand it needs root (`sudo xdongled`). Pairing
starts with the dongle button, `xdongled --pair` or SIGUSR1, and lasts 60 s.

Exit status: 0 stopped or dongle unplugged, 69 no dongle or no firmware,
1 other errors.

Options:
  --pair               ask the running service to pair a controller (no root
                       needed; falls back to SIGUSR1 without control socket)
  --probe              check the dongle, kernel driver, firmware and access
                       rights, without touching the device (read-only)
  --firmware <file>    use this firmware file instead of the default locations
  --capture <file>     record what controllers send into <file> (text)
  --no-pair-scan       stay on one radio channel while pairing (by default
                       the channel changes every 2 s until a controller answers)
  --no-rumble          disable vibrations: the virtual gamepads offer none
  -v, --verbose        more logs (repeat for trace); RUST_LOG also works
  -h, --help           show this help
  -V, --version        show the version
";

/// Parse arguments (without the program name).
pub fn parse<I>(args: I) -> Result<Args, lexopt::Error>
where
    I: IntoIterator,
    I::Item: Into<std::ffi::OsString>,
{
    use lexopt::prelude::*;

    let mut parser = lexopt::Parser::from_args(args);
    let mut out = Args {
        command: Command::Run,
        firmware: None,
        capture: None,
        no_pair_scan: false,
        no_rumble: false,
        verbose: 0,
    };
    while let Some(arg) = parser.next()? {
        match arg {
            Long("probe") => out.command = Command::Probe,
            Long("pair") => out.command = Command::Pair,
            Long("capture") => out.capture = Some(parser.value()?.into()),
            Long("no-pair-scan") => out.no_pair_scan = true,
            Long("no-rumble") => out.no_rumble = true,
            Long("firmware") => out.firmware = Some(parser.value()?.into()),
            Short('v') | Long("verbose") => out.verbose = out.verbose.saturating_add(1),
            Short('h') | Long("help") => return Ok(with_command(out, Command::Help)),
            Short('V') | Long("version") => return Ok(with_command(out, Command::Version)),
            _ => return Err(arg.unexpected()),
        }
    }
    Ok(out)
}

fn with_command(mut args: Args, command: Command) -> Args {
    args.command = command;
    args
}

#[cfg(test)]
mod tests;
