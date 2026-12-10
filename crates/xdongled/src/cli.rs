//! Command line parsing.

use std::path::PathBuf;

/// What the program should do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// Run the service (default).
    Run,
    /// Read-only diagnostic of the dongle setup.
    Probe,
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
    /// Verbosity (`-v` = debug, `-vv` = trace).
    pub verbose: u8,
}

/// Usage text.
pub const USAGE: &str = "\
Usage: xdongled [options]

Userspace driver for the Xbox One wireless dongle.

Without option: initialise the dongle and keep it running until Ctrl+C
(or SIGTERM). Needs root for now (`sudo xdongled`).

Options:
  --probe              check the dongle, kernel driver, firmware and access
                       rights, without touching the device (read-only)
  --firmware <file>    use this firmware file instead of the default locations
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
        verbose: 0,
    };
    while let Some(arg) = parser.next()? {
        match arg {
            Long("probe") => out.command = Command::Probe,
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
mod tests {
    use super::*;

    #[test]
    fn defaults_to_run() {
        let a = parse::<[&str; 0]>([]).unwrap();
        assert_eq!(a.command, Command::Run);
        assert_eq!(a.firmware, None);
        assert_eq!(a.verbose, 0);
    }

    #[test]
    fn parses_probe_with_options() {
        let a = parse(["--probe", "--firmware", "/tmp/fw.bin", "-vv"]).unwrap();
        assert_eq!(a.command, Command::Probe);
        assert_eq!(a.firmware, Some(PathBuf::from("/tmp/fw.bin")));
        assert_eq!(a.verbose, 2);
        let a = parse(["--firmware=/x.bin", "--verbose"]).unwrap();
        assert_eq!(a.firmware, Some(PathBuf::from("/x.bin")));
        assert_eq!(a.verbose, 1);
    }

    #[test]
    fn help_and_version() {
        assert_eq!(parse(["-h"]).unwrap().command, Command::Help);
        assert_eq!(
            parse(["--probe", "--version"]).unwrap().command,
            Command::Version
        );
    }

    #[test]
    fn rejects_unknown_and_missing_values() {
        assert!(parse(["--nope"]).is_err());
        assert!(parse(["--firmware"]).is_err());
        assert!(parse(["extra"]).is_err());
    }
}
