//! `xdongled --pair`: ask the running service to start pairing.
//!
//! The service listens to `SIGUSR1`; this finds it in `/proc` and signals
//! it. Signalling a service started as root needs root as well.

use std::io;
use std::path::Path;

use anyhow::{Context, anyhow};
use rustix::io::Errno;
use rustix::process::{Pid, Signal, kill_process};

/// Process name of the service.
const NAME: &str = "xdongled";

/// Send the pairing request.
pub fn run() -> anyhow::Result<()> {
    let pids =
        find_services(Path::new("/proc"), std::process::id()).context("cannot list processes")?;
    if pids.is_empty() {
        return Err(anyhow!(
            "xdongled is not running: start it first (`sudo xdongled`)"
        ));
    }
    for pid in pids {
        let target = i32::try_from(pid)
            .ok()
            .and_then(Pid::from_raw)
            .ok_or_else(|| anyhow!("invalid pid {pid}"))?;
        kill_process(target, Signal::USR1).map_err(|e| match e {
            Errno::PERM => {
                anyhow!("not allowed to signal the service (pid {pid}): run `sudo xdongled --pair`")
            }
            e => anyhow!("cannot signal the service (pid {pid}): {e}"),
        })?;
        log::debug!("SIGUSR1 sent to pid {pid}");
    }
    println!(
        "Pairing requested: the dongle LED blinks for up to 60 s; press the pairing \
         button of the controller."
    );
    Ok(())
}

/// Pids of running services in `proc_dir`, except `me` and other
/// one-shot commands (`--pair`, `--probe`), which would die of `SIGUSR1`.
fn find_services(proc_dir: &Path, me: u32) -> io::Result<Vec<u32>> {
    let mut pids = Vec::new();
    for entry in std::fs::read_dir(proc_dir)? {
        let entry = entry?;
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|s| s.parse::<u32>().ok())
        else {
            continue;
        };
        if pid == me {
            continue;
        }
        // Processes may exit while we look: skip unreadable entries.
        let Ok(comm) = std::fs::read_to_string(entry.path().join("comm")) else {
            continue;
        };
        if comm.trim_end() != NAME {
            continue;
        }
        let cmdline = std::fs::read(entry.path().join("cmdline")).unwrap_or_default();
        let one_shot = cmdline
            .split(|&b| b == 0)
            .any(|arg| matches!(arg, b"--pair" | b"--probe"));
        if !one_shot {
            pids.push(pid);
        }
    }
    pids.sort_unstable();
    Ok(pids)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn proc_entry(root: &Path, pid: u32, comm: &str, cmdline: &[u8]) {
        let dir = root.join(pid.to_string());
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("comm"), format!("{comm}\n")).unwrap();
        fs::write(dir.join("cmdline"), cmdline).unwrap();
    }

    #[test]
    fn finds_only_running_services() {
        let root = std::env::temp_dir().join(format!("xdongle-proc-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        proc_entry(&root, 10, "xdongled", b"./xdongled\0-v\0");
        proc_entry(&root, 11, "xdongled", b"xdongled\0--pair\0");
        proc_entry(&root, 12, "xdongled", b"xdongled\0--probe\0");
        proc_entry(&root, 13, "bash", b"bash\0");
        proc_entry(&root, 14, "xdongled", b"xdongled\0");
        proc_entry(&root, 20, "xdongled", b"xdongled\0");
        fs::create_dir_all(root.join("self")).unwrap();
        fs::write(root.join("uptime"), "1").unwrap();
        // A process that vanished (no comm).
        fs::create_dir_all(root.join("30")).unwrap();
        assert_eq!(find_services(&root, 20).unwrap(), [10, 14]);
        fs::remove_dir_all(&root).unwrap();
    }
}
