//! Launch-slot pacing for session-host spawns (I3a of `docs/plans/session-isolation.md`).
//!
//! Limits concurrent daemon/host launches so a burst of new sessions cannot thrash CPU, PTY
//! allocation, or socket setup. [`LocalLaunchPacer`] is the in-process fallback (concurrency = 1
//! with optional inter-launch spacing). Supervisor IPC lease integration arrives in I3b, where
//! callers will acquire a cross-process [`LaunchSlotLease`] over the supervisor socket while
//! keeping the same [`LaunchPacer`] trait.

use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// RAII lease representing one acquired launch slot. Releases the slot on drop.
pub struct LaunchSlotLease {
    slot_id: u64,
    release: Option<Box<dyn FnOnce() + Send>>,
}

impl LaunchSlotLease {
    /// Creates a lease with a release callback invoked on drop.
    pub fn new(slot_id: u64, release: impl FnOnce() + Send + 'static) -> Self {
        Self {
            slot_id,
            release: Some(Box::new(release)),
        }
    }

    /// Monotonic identifier assigned to this lease.
    pub fn slot_id(&self) -> u64 {
        self.slot_id
    }
}

impl std::fmt::Debug for LaunchSlotLease {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LaunchSlotLease")
            .field("slot_id", &self.slot_id)
            .finish()
    }
}

impl Drop for LaunchSlotLease {
    fn drop(&mut self) {
        if let Some(release) = self.release.take() {
            release();
        }
    }
}

/// Abstract launch pacer gating concurrent host spawns behind [`LaunchSlotLease`].
pub trait LaunchPacer: Send + Sync {
    /// Attempts to acquire a slot immediately without blocking.
    fn try_acquire(&self) -> Option<LaunchSlotLease>;

    /// Acquires a slot, waiting up to `timeout`. Returns `None` if the deadline expires first.
    fn acquire_timeout(&self, timeout: Duration) -> Option<LaunchSlotLease>;
}

struct LocalPacerState {
    in_flight: bool,
    next_slot_id: u64,
    last_release: Option<Instant>,
}

/// Single-slot (`concurrency = 1`) in-process fallback pacer with optional inter-launch spacing.
#[derive(Clone)]
pub struct LocalLaunchPacer {
    min_spacing: Duration,
    inner: Arc<(Mutex<LocalPacerState>, Condvar)>,
}

impl Default for LocalLaunchPacer {
    fn default() -> Self {
        Self::new(Duration::ZERO)
    }
}

impl std::fmt::Debug for LocalLaunchPacer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let state = self.inner.0.lock().unwrap_or_else(|e| e.into_inner());
        f.debug_struct("LocalLaunchPacer")
            .field("min_spacing", &self.min_spacing)
            .field("in_flight", &state.in_flight)
            .field("next_slot_id", &state.next_slot_id)
            .finish()
    }
}

impl LocalLaunchPacer {
    /// Creates a fallback pacer enforcing `concurrency = 1` and at least `min_spacing` between
    /// the release of one slot and acquisition of the next.
    pub fn new(min_spacing: Duration) -> Self {
        Self {
            min_spacing,
            inner: Arc::new((
                Mutex::new(LocalPacerState {
                    in_flight: false,
                    next_slot_id: 1,
                    last_release: None,
                }),
                Condvar::new(),
            )),
        }
    }

    /// Configured minimum delay between consecutive launches.
    pub fn min_spacing(&self) -> Duration {
        self.min_spacing
    }

    /// Returns whether a launch slot is currently held.
    pub fn is_busy(&self) -> bool {
        self.inner.0.lock().unwrap_or_else(|e| e.into_inner()).in_flight
    }

    fn spacing_remaining(&self, state: &LocalPacerState, now: Instant) -> Duration {
        let Some(last) = state.last_release else {
            return Duration::ZERO;
        };
        let elapsed = now.saturating_duration_since(last);
        self.min_spacing.saturating_sub(elapsed)
    }

    fn make_lease(&self, state: &mut LocalPacerState) -> LaunchSlotLease {
        state.in_flight = true;
        let slot_id = state.next_slot_id;
        state.next_slot_id = state.next_slot_id.saturating_add(1);
        let inner = Arc::clone(&self.inner);
        LaunchSlotLease::new(slot_id, move || {
            let mut st = inner.0.lock().unwrap_or_else(|e| e.into_inner());
            st.in_flight = false;
            st.last_release = Some(Instant::now());
            inner.1.notify_all();
        })
    }
}

impl LaunchPacer for LocalLaunchPacer {
    fn try_acquire(&self) -> Option<LaunchSlotLease> {
        let mut state = self.inner.0.lock().unwrap_or_else(|e| e.into_inner());
        if state.in_flight || !self.spacing_remaining(&state, Instant::now()).is_zero() {
            return None;
        }
        Some(self.make_lease(&mut state))
    }

    fn acquire_timeout(&self, timeout: Duration) -> Option<LaunchSlotLease> {
        let deadline = Instant::now().checked_add(timeout);
        let mut state = self.inner.0.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            let now = Instant::now();
            let remaining = deadline.map(|d| d.saturating_duration_since(now));
            let sleep_for = if !state.in_flight {
                let wait = self.spacing_remaining(&state, now);
                if wait.is_zero() {
                    return Some(self.make_lease(&mut state));
                }
                match remaining {
                    Some(rem) => wait.min(rem),
                    None => wait,
                }
            } else {
                remaining.unwrap_or(Duration::from_secs(60))
            };
            if deadline.is_some_and(|d| now >= d) {
                return None;
            }
            let (next_state, _) = self
                .inner
                .1
                .wait_timeout(state, sleep_for)
                .unwrap_or_else(|e| e.into_inner());
            state = next_state;
        }
    }
}
