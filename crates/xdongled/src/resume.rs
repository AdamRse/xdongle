//! Detect a system suspend/resume without D-Bus: `CLOCK_BOOTTIME` keeps
//! counting while suspended, `CLOCK_MONOTONIC` does not, so their
//! difference grows by the time spent asleep.

use std::time::Duration;

use rustix::time::{ClockId, clock_gettime};

/// Smaller jumps are scheduling noise, not a suspend.
const THRESHOLD: Duration = Duration::from_secs(1);

/// Time spent suspended since boot (boot time minus monotonic time).
pub fn suspended_total() -> Duration {
    let boot = clock_gettime(ClockId::Boottime);
    let mono = clock_gettime(ClockId::Monotonic);
    to_duration(boot.tv_sec, boot.tv_nsec).saturating_sub(to_duration(mono.tv_sec, mono.tv_nsec))
}

fn to_duration(secs: i64, nanos: i64) -> Duration {
    Duration::new(
        u64::try_from(secs).unwrap_or(0),
        u32::try_from(nanos).unwrap_or(0),
    )
}

/// Tells when the system went through a suspend since the last check.
#[derive(Debug)]
pub struct SuspendWatch {
    last: Duration,
}

impl SuspendWatch {
    /// Start watching from `suspended` (see [`suspended_total`]).
    pub fn new(suspended: Duration) -> Self {
        Self { last: suspended }
    }

    /// `true` if the system was suspended between the previous call and
    /// this one (`suspended` read now).
    pub fn resumed(&mut self, suspended: Duration) -> bool {
        let jumped = suspended.saturating_sub(self.last) >= THRESHOLD;
        self.last = suspended;
        jumped
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_only_real_jumps() {
        let mut w = SuspendWatch::new(Duration::from_secs(10));
        assert!(!w.resumed(Duration::from_secs(10)));
        assert!(!w.resumed(Duration::from_millis(10_300)));
        assert!(w.resumed(Duration::from_secs(40)));
        assert!(!w.resumed(Duration::from_secs(40)));
    }

    #[test]
    fn reads_the_clocks() {
        let a = suspended_total();
        let b = suspended_total();
        // Nobody suspends during a test (reads are not atomic: tiny noise).
        assert!(a.abs_diff(b) < THRESHOLD);
    }
}
