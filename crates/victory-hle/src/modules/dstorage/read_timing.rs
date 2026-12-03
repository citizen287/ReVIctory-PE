//! Optional attribution of archive-read waits. The older READING timer
//! includes shared-window mutex waits, copies and host I/O together.
//! VICTORY_DSTORAGE_READ_TIMING=1 separates slot-lock waits from actual
//! host-read call spans. Those spans include OS/cache waits, not just disk
//! service time. Off by default; no clock queries or counter updates then.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Instant;

#[derive(Default)]
struct Counts {
    lock_calls: AtomicU64,
    lock_ns: AtomicU64,
    host_calls: AtomicU64,
    host_ns: AtomicU64,
    host_bytes: AtomicU64,
    host_errors: AtomicU64,
    hits: AtomicU64,
    exact: AtomicU64,
    fills: AtomicU64,
    bypasses: AtomicU64,
}

static COUNTS: Counts = Counts {
    lock_calls: AtomicU64::new(0), lock_ns: AtomicU64::new(0),
    host_calls: AtomicU64::new(0), host_ns: AtomicU64::new(0),
    host_bytes: AtomicU64::new(0), host_errors: AtomicU64::new(0),
    hits: AtomicU64::new(0), exact: AtomicU64::new(0), fills: AtomicU64::new(0),
    bypasses: AtomicU64::new(0),
};

fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_DSTORAGE_READ_TIMING").is_some_and(|v| v == "1"))
}

pub(super) fn start() -> Option<Instant> { enabled().then(Instant::now) }

pub(super) fn locked(started: Option<Instant>) -> bool {
    let Some(started) = started else { return false; };
    COUNTS.lock_calls.fetch_add(1, Relaxed);
    COUNTS.lock_ns.fetch_add(started.elapsed().as_nanos() as u64, Relaxed);
    true
}

pub(super) enum Access { Hit, Exact, Fill, Bypass }

pub(super) fn access(sampled: bool, kind: Access) {
    if !sampled { return; }
    match kind { Access::Hit => &COUNTS.hits, Access::Exact => &COUNTS.exact, Access::Fill => &COUNTS.fills, Access::Bypass => &COUNTS.bypasses }
        .fetch_add(1, Relaxed);
}

impl Counts {
    fn host(&self, nanos: u64, result: &std::io::Result<usize>) {
        self.host_calls.fetch_add(1, Relaxed);
        self.host_ns.fetch_add(nanos, Relaxed);
        match result {
            Ok(bytes) => { self.host_bytes.fetch_add(*bytes as u64, Relaxed); }
            Err(_) => { self.host_errors.fetch_add(1, Relaxed); }
        }
    }

    fn take(&self) -> [u64; 10] {
        [&self.lock_calls, &self.lock_ns, &self.host_calls, &self.host_ns, &self.host_bytes,
         &self.host_errors, &self.hits, &self.exact, &self.fills, &self.bypasses].map(|v| v.swap(0, Relaxed))
    }
}

pub(super) fn host_done(started: Option<Instant>, result: &std::io::Result<usize>) {
    if let Some(started) = started { COUNTS.host(started.elapsed().as_nanos() as u64, result); }
}

pub(super) fn log() {
    if !enabled() { return; }
    // Concurrent counters can cross an interval boundary independently;
    // totals over several intervals are more useful than one ratio.
    let [locks, lock_ns, reads, read_ns, bytes, errors, hits, exact, fills, collision_bypasses] = COUNTS.take();
    tracing::info!(locks, lock_ms = lock_ns as f64 / 1e6, host_reads = reads,
        host_read_ms = read_ns as f64 / 1e6, host_read_bytes = bytes, errors,
        hits, exact, fills, collision_bypasses, "dstorage read timing (VICTORY_DSTORAGE_READ_TIMING=1)");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_timing_counts_returned_bytes_errors_and_resets_without_changing_results() {
        let counts = Counts::default();
        for (ns, result) in [(10, Ok(123)), (20, Ok(0)), (30, Err(std::io::ErrorKind::UnexpectedEof.into()))] {
            counts.host(ns, &result);
        }
        assert_eq!(counts.take(), [0, 0, 3, 60, 123, 1, 0, 0, 0, 0]);
        assert_eq!(counts.take(), [0; 10]);
    }
}
