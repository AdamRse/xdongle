//! Latency added by xdongled to controller data (step 07): from the end of
//! the USB read to the end of the virtual gamepad write. Always on: a clock
//! read (vDSO) and a few relaxed atomics per frame, no allocation. The time
//! between the USB completion and the reader thread waking up is not seen.

use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// Upper bounds of the histogram buckets, in µs; one more bucket above.
const BOUNDS_US: [u64; 5] = [50, 100, 250, 500, 1000];

/// Shared counters, updated by the reader threads.
#[derive(Debug, Default)]
pub struct Latency {
    count: AtomicU64,
    sum_ns: AtomicU64,
    max_ns: AtomicU64,
    buckets: [AtomicU64; BOUNDS_US.len() + 1],
}

impl Latency {
    /// Record one frame.
    pub fn record(&self, d: Duration) {
        let ns = u64::try_from(d.as_nanos()).unwrap_or(u64::MAX);
        let us = ns / 1000;
        let i = BOUNDS_US
            .iter()
            .position(|&b| us < b)
            .unwrap_or(BOUNDS_US.len());
        self.count.fetch_add(1, Ordering::Relaxed);
        self.sum_ns.fetch_add(ns, Ordering::Relaxed);
        self.max_ns.fetch_max(ns, Ordering::Relaxed);
        if let Some(b) = self.buckets.get(i) {
            b.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// Current totals.
    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            count: self.count.load(Ordering::Relaxed),
            sum_ns: self.sum_ns.load(Ordering::Relaxed),
            max_ns: self.max_ns.load(Ordering::Relaxed),
            buckets: std::array::from_fn(|i| self.buckets[i].load(Ordering::Relaxed)),
        }
    }
}

/// Totals at one point in time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Snapshot {
    /// Frames recorded.
    pub count: u64,
    sum_ns: u64,
    max_ns: u64,
    buckets: [u64; BOUNDS_US.len() + 1],
}

impl fmt::Display for Snapshot {
    /// `latency: N frames, mean X µs, max Y µs; <50 µs a%, … ≥1000 µs f%`
    /// (parsed by `scripts/perf-test.sh`).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.count == 0 {
            return write!(f, "latency: no controller data");
        }
        write!(
            f,
            "latency: {} frames, mean {:.1} µs, max {:.1} µs;",
            self.count,
            self.sum_ns as f64 / self.count as f64 / 1000.0,
            self.max_ns as f64 / 1000.0
        )?;
        for (i, n) in self.buckets.iter().enumerate() {
            let pct = *n as f64 * 100.0 / self.count as f64;
            match BOUNDS_US.get(i) {
                Some(b) => write!(f, " <{b} µs {pct:.1}%,")?,
                None => write!(f, " ≥{} µs {pct:.1}%", BOUNDS_US[BOUNDS_US.len() - 1])?,
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_and_formats() {
        let l = Latency::default();
        assert_eq!(l.snapshot().to_string(), "latency: no controller data");
        l.record(Duration::from_micros(20));
        l.record(Duration::from_micros(60));
        l.record(Duration::from_micros(40));
        l.record(Duration::from_millis(3));
        let s = l.snapshot();
        assert_eq!(s.count, 4);
        assert_eq!(
            s.to_string(),
            "latency: 4 frames, mean 780.0 µs, max 3000.0 µs; <50 µs 50.0%, \
             <100 µs 25.0%, <250 µs 0.0%, <500 µs 0.0%, <1000 µs 0.0%, ≥1000 µs 25.0%"
        );
    }

    #[test]
    fn record_does_not_allocate() {
        let l = Latency::default();
        let n = crate::alloc_count::allocations(|| l.record(Duration::from_micros(7)));
        assert_eq!(n, 0);
    }
}
