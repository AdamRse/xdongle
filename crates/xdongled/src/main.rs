//! Xdongle service entry point.

#[cfg(test)]
mod alloc_count;
mod capture;
mod cli;
mod control;
mod controllers;
mod ff;
mod gamepad;
mod pair;
mod probe;
mod readers;
mod resume;
mod service;
mod stats;

use std::process::ExitCode;

use cli::Command;

fn init_logs(verbose: u8) {
    // -v raises Xdongle's own logs only; -vv also shows the USB library.
    let default = match verbose {
        0 => "info",
        1 => "info,xdongled=debug,xdongle_core=debug",
        2 => "info,xdongled=trace,xdongle_core=trace,nusb=debug",
        _ => "trace",
    };
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or(default))
        .format_timestamp(None)
        .init();
}

fn main() -> ExitCode {
    let args = match cli::parse(std::env::args_os().skip(1)) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("xdongled: {e}\n\n{}", cli::USAGE);
            return ExitCode::from(2);
        }
    };
    init_logs(args.verbose);

    match args.command {
        Command::Help => {
            print!("{}", cli::USAGE);
            ExitCode::SUCCESS
        }
        Command::Version => {
            println!("xdongled {}", xdongle_core::VERSION);
            ExitCode::SUCCESS
        }
        Command::Probe => match probe::run(args.firmware.as_deref()) {
            Ok(true) => ExitCode::SUCCESS,
            Ok(false) => ExitCode::FAILURE,
            Err(e) => {
                log::error!("{e:#}");
                ExitCode::FAILURE
            }
        },
        Command::Pair => match pair::run() {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                log::error!("{e:#}");
                ExitCode::FAILURE
            }
        },
        Command::Run => match service::run(
            args.firmware.as_deref(),
            args.capture.as_deref(),
            !args.no_pair_scan,
            !args.no_rumble,
        ) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                log::error!("{e:#}");
                if e.is::<service::Unavailable>() {
                    ExitCode::from(service::EXIT_UNAVAILABLE)
                } else {
                    ExitCode::FAILURE
                }
            }
        },
    }
}
