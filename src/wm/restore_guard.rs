//! Boot guard (R5): right after a reboot, or on a machine that is already busy, the first launch
//! of a restore wave waits for the load to settle, at most [`MAX_WAIT_MS`]. Pure and
//! clock-injected; the scheduler's own load gate still applies afterwards.

/// Uptime below which a start counts as "just booted".
pub const FRESH_BOOT_SECS: u64 = 90;
/// Load per core above which the guard arms, and below which the machine counts as settled
/// (`loadavg > ncores / 2`).
pub const BUSY_LOAD: f64 = 0.5;
/// Quiet time required after a fresh boot (the load average is still ramping up from zero).
pub const BOOT_SETTLE_MS: u64 = 10_000;
/// Longest the guard ever holds the wave.
pub const MAX_WAIT_MS: u64 = 60_000;

/// State of one restore wave's guard.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BootGuard {
    /// Not looked at yet.
    #[default]
    Unchecked,
    Waiting { since_ms: u64, calm_since_ms: Option<u64>, settle_ms: u64 },
    Open,
}

impl BootGuard {
    /// Whether launches must wait at `now_ms`. Unknown uptime or load never arms the guard.
    pub fn holds(&mut self, now_ms: u64, uptime_secs: Option<u64>, load_per_core: Option<f64>) -> bool {
        let busy = load_per_core.is_some_and(|l| l > BUSY_LOAD);
        if *self == Self::Unchecked {
            let fresh = uptime_secs.is_some_and(|u| u < FRESH_BOOT_SECS);
            *self = if fresh || busy {
                let settle_ms = if fresh { BOOT_SETTLE_MS } else { 0 };
                Self::Waiting { since_ms: now_ms, calm_since_ms: None, settle_ms }
            } else {
                Self::Open
            };
        }
        let Self::Waiting { since_ms, calm_since_ms, settle_ms } = self else { return false };
        let calm = if busy { None } else { Some(calm_since_ms.unwrap_or(now_ms)) };
        *calm_since_ms = calm;
        let settled = calm.is_some_and(|c| now_ms.saturating_sub(c) >= *settle_ms);
        if settled || now_ms.saturating_sub(*since_ms) >= MAX_WAIT_MS {
            *self = Self::Open;
            return false;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// First time the guard lets launches through.
    fn opens_at(uptime: Option<u64>, load: impl Fn(u64) -> Option<f64>) -> u64 {
        let mut g = BootGuard::default();
        (0..=120_000).step_by(100).find(|t| !g.holds(*t, uptime, load(*t))).expect("never opens")
    }

    #[test]
    fn guard_table() {
        assert_eq!(opens_at(Some(3_600), |_| Some(0.1)), 0, "quiet, long up");
        assert_eq!(opens_at(None, |_| None), 0, "nothing known");
        assert_eq!(opens_at(Some(30), |_| Some(0.1)), BOOT_SETTLE_MS, "fresh boot");
        assert_eq!(opens_at(Some(3_600), |t| Some(if t < 7_000 { 0.9 } else { 0.2 })), 7_000, "busy then calm");
        assert_eq!(opens_at(Some(30), |t| Some(if t < 20_000 { 2.0 } else { 0.2 })), 30_000, "boot storm");
        assert_eq!(opens_at(Some(30), |_| Some(2.0)), MAX_WAIT_MS, "capped");
    }
}
