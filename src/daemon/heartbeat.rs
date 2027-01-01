//! Main-loop heartbeat for session hosts and daemons (I2 of `docs/plans/session-isolation.md`).
//!
//! The daemon's main loop bumps [`LoopHeartbeat`] with a single atomic store (zero filesystem I/O,
//! zero locks — preserves I0). A background flusher thread reads that timestamp and persists it to
//! the registry JSON. If the main loop stalls on a dead mount or mutex, the flushed timestamp
//! stops advancing even though the flusher thread itself is still alive.
//!
//! After [`NOT_RESPONDING_AFTER_MS`] (3 s) without a beat, `list_view` and status APIs mark the
//! host `"not-responding"` instead of `"running"`.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use crate::daemon::supervisor::now_ms;

/// Threshold after which a live host whose main loop has not beaten is `"not-responding"`.
pub const NOT_RESPONDING_AFTER_MS: u64 = 3_000;
/// How often the main loop bumps its in-memory atomic heartbeat timestamp when otherwise idle.
pub const MAIN_LOOP_BEAT_INTERVAL: Duration = Duration::from_millis(500);
/// How often the background thread flushes the main-loop beat and RSS to the registry file.
pub const HEARTBEAT_FLUSH_INTERVAL: Duration = Duration::from_millis(1_000);

/// Returns elapsed milliseconds since `last_heartbeat_ms`, or `None` when no beat was recorded (`0`).
#[inline]
pub fn heartbeat_age_ms(last_heartbeat_ms: u64, now_ms: u64) -> Option<u64> {
    (last_heartbeat_ms != 0).then(|| now_ms.saturating_sub(last_heartbeat_ms))
}

/// Returns `true` when a recorded heartbeat is at least [`NOT_RESPONDING_AFTER_MS`] old.
/// A timestamp of `0` means "unknown / never heartbeated" (legacy records and minimal test fixtures).
#[inline]
pub fn is_heartbeat_stale(last_heartbeat_ms: u64, now_ms: u64) -> bool {
    heartbeat_age_ms(last_heartbeat_ms, now_ms).is_some_and(|age| age >= NOT_RESPONDING_AFTER_MS)
}

/// Registry status label for a live daemon entry.
#[inline]
pub fn live_entry_status(last_heartbeat_ms: u64, abandoned: bool, now_ms: u64) -> &'static str {
    if abandoned {
        "abandoned"
    } else if is_heartbeat_stale(last_heartbeat_ms, now_ms) {
        "not-responding"
    } else {
        "running"
    }
}

/// Lock-free timestamp updated strictly by the daemon's main loop.
#[derive(Clone, Debug)]
pub struct LoopHeartbeat(Arc<AtomicU64>);

impl LoopHeartbeat {
    /// Creates a heartbeat initialized to the current wall-clock timestamp (ms).
    pub fn new() -> Self {
        Self(Arc::new(AtomicU64::new(now_ms())))
    }

    /// Creates a heartbeat initialized to `initial_ms` (deterministic tests).
    pub fn at(initial_ms: u64) -> Self {
        Self(Arc::new(AtomicU64::new(initial_ms)))
    }

    /// Records that the main loop just made progress. Zero I/O, never blocks.
    #[inline]
    pub fn beat(&self) {
        self.0.store(now_ms(), Ordering::Release);
    }

    /// Records an explicit timestamp (deterministic tests).
    #[inline]
    pub fn beat_at(&self, ms: u64) {
        self.0.store(ms, Ordering::Release);
    }

    /// Reads the latest timestamp recorded by the main loop.
    #[inline]
    pub fn last_beat_ms(&self) -> u64 {
        self.0.load(Ordering::Acquire)
    }
}

impl Default for LoopHeartbeat {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_timestamp_is_unknown_not_stale() {
        assert_eq!(heartbeat_age_ms(0, 10_000), None);
        assert!(!is_heartbeat_stale(0, 10_000));
        assert_eq!(live_entry_status(0, false, 10_000), "running");
    }

    #[test]
    fn stale_threshold_is_three_seconds() {
        let base = 1_000_000;
        assert_eq!(heartbeat_age_ms(base, base + 2_999), Some(2_999));
        assert!(!is_heartbeat_stale(base, base + 2_999));
        assert_eq!(live_entry_status(base, false, base + 2_999), "running");

        assert_eq!(heartbeat_age_ms(base, base + NOT_RESPONDING_AFTER_MS), Some(3_000));
        assert!(is_heartbeat_stale(base, base + NOT_RESPONDING_AFTER_MS));
        assert_eq!(live_entry_status(base, false, base + NOT_RESPONDING_AFTER_MS), "not-responding");
    }

    #[test]
    fn abandoned_beats_running_and_not_responding() {
        assert_eq!(live_entry_status(1_000, true, 1_001), "abandoned");
        assert_eq!(live_entry_status(1_000, true, 9_999), "abandoned");
        assert_eq!(live_entry_status(0, true, 9_999), "abandoned");
    }

    #[test]
    fn clock_skew_backwards_saturates_to_zero() {
        assert_eq!(heartbeat_age_ms(5_000, 4_000), Some(0));
        assert!(!is_heartbeat_stale(5_000, 4_000));
    }

    #[test]
    fn loop_heartbeat_shares_latest_main_loop_beat() {
        let hb = LoopHeartbeat::at(100);
        let reader = hb.clone();
        assert_eq!(reader.last_beat_ms(), 100);
        hb.beat_at(250);
        assert_eq!(reader.last_beat_ms(), 250);
        // Reader never synthesizes a newer timestamp when main loop stops beating.
        assert_eq!(reader.last_beat_ms(), 250);
    }
}
