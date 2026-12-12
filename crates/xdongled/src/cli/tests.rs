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
fn parses_pair_and_capture() {
    assert_eq!(parse(["--pair"]).unwrap().command, Command::Pair);
    let a = parse(["--capture", "/tmp/c.txt", "-v"]).unwrap();
    assert_eq!(a.command, Command::Run);
    assert_eq!(a.capture, Some(PathBuf::from("/tmp/c.txt")));
    assert!(!a.no_pair_scan);
    assert!(parse(["--no-pair-scan"]).unwrap().no_pair_scan);
    assert!(!a.no_rumble);
    assert!(parse(["--no-rumble"]).unwrap().no_rumble);
    assert!(parse(["--capture"]).is_err());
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
