//! Says so in the log when the main loop stops answering.
//!
//! The loop holds a [`busy`] guard while it handles something; waiting for the next event is not
//! busy, so an idle loop is never reported. A thread wakes every [`POLL`] and logs one warning
//! when the same piece of work has run for [`STALL`], and one line when it ends.
//!
//! Suspend and resume: `Instant` is `CLOCK_MONOTONIC` on Linux and `CLOCK_UPTIME_RAW` on macOS,
//! neither of which counts time asleep. A process that was stopped (`Ctrl+Z`, `SIGSTOP`, a
//! debugger, a frozen cgroup) is told apart because the watchdog thread itself oversleeps: it
//! then starts the measurement over.

use std::cell::Cell;
use std::sync::{Mutex, MutexGuard, Once, PoisonError};
use std::time::{Duration, Instant};

const POLL: Duration = Duration::from_millis(500);
/// How long one piece of work may take before it is reported.
pub const STALL: Duration = Duration::from_secs(2);
const LABEL_CAP: usize = 80;

struct Work {
    since: Option<Instant>,
    label: String,
    reported: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Report {
    Stalled { operation: String, busy: Duration },
    Recovered { operation: String, busy: Duration },
}

/// The bookkeeping, apart from the clock and the log so tests can drive it.
pub struct Watch {
    work: Mutex<Work>,
    seen: Mutex<Option<Instant>>,
}

impl Watch {
    pub const fn new() -> Self {
        Self {
            work: Mutex::new(Work {
                since: None,
                label: String::new(),
                reported: false,
            }),
            seen: Mutex::new(None),
        }
    }

    fn work(&self) -> MutexGuard<'_, Work> {
        self.work.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn set_label(work: &mut Work, label: &str) {
        work.label.clear();
        work.label
            .extend(label.chars().filter(|c| !c.is_control()).take(LABEL_CAP));
    }

    pub fn begin(&self, label: &str, now: Instant) {
        let mut work = self.work();
        work.since = Some(now);
        work.reported = false;
        Self::set_label(&mut work, label);
    }

    /// The work under way ended; a report when it had been declared stalled.
    pub fn end(&self, now: Instant) -> Option<Report> {
        let mut work = self.work();
        let since = work.since.take()?;
        std::mem::take(&mut work.reported).then(|| Report::Recovered {
            operation: work.label.clone(),
            busy: now.saturating_duration_since(since),
        })
    }

    /// One look by the watchdog thread.
    pub fn check(&self, now: Instant) -> Option<Report> {
        let overslept = {
            let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
            let last = seen.replace(now);
            last.is_some_and(|l| now.saturating_duration_since(l) > POLL * 3)
        };
        let mut work = self.work();
        if overslept && !work.reported && work.since.is_some() {
            work.since = Some(now);
        }
        let busy = now.saturating_duration_since(work.since?);
        if work.reported || busy < STALL {
            return None;
        }
        work.reported = true;
        Some(Report::Stalled {
            operation: work.label.clone(),
            busy,
        })
    }
}

impl Default for Watch {
    fn default() -> Self {
        Self::new()
    }
}

static WATCH: Watch = Watch::new();

thread_local! {
    static DEPTH: Cell<u32> = const { Cell::new(0) };
}

fn log(report: &Report) {
    match report {
        Report::Stalled { operation, busy } => tracing::warn!(
            operation = %operation,
            busy_ms = busy.as_millis() as u64,
            "main loop stalled"
        ),
        Report::Recovered { operation, busy } => tracing::warn!(
            operation = %operation,
            busy_ms = busy.as_millis() as u64,
            "main loop recovered"
        ),
    }
}

/// Marks the calling thread as working until dropped. Nested guards are part of the outer one.
#[must_use]
pub struct Busy(());

pub fn busy(operation: &str) -> Busy {
    static THREAD: Once = Once::new();
    THREAD.call_once(|| {
        let _ = std::thread::Builder::new()
            .name("stall-watchdog".into())
            .spawn(|| {
                loop {
                    std::thread::sleep(POLL);
                    if let Some(report) = WATCH.check(Instant::now()) {
                        log(&report);
                    }
                }
            });
    });
    DEPTH.with(|d| {
        if d.get() == 0 {
            WATCH.begin(operation, Instant::now());
        }
        d.set(d.get() + 1);
    });
    Busy(())
}

impl Drop for Busy {
    fn drop(&mut self) {
        DEPTH.with(|d| {
            d.set(d.get().saturating_sub(1));
            if d.get() == 0
                && let Some(report) = WATCH.end(Instant::now())
            {
                log(&report);
            }
        });
    }
}

/// The method of a JSON-RPC line, for the log (never its parameters).
pub fn rpc_method(line: &str) -> &str {
    line.split_once("\"method\"")
        .and_then(|(_, rest)| rest.split('"').nth(1))
        .unwrap_or("rpc request")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(start: Instant, ms: u64) -> Instant {
        start + Duration::from_millis(ms)
    }

    /// Looks every 500 ms from `from` to `to`.
    fn poll(w: &Watch, start: Instant, from: u64, to: u64) -> Vec<Report> {
        (from..=to)
            .step_by(500)
            .filter_map(|ms| w.check(at(start, ms)))
            .collect()
    }

    #[test]
    fn one_warning_per_stall_and_one_line_on_recovery() {
        let (w, t) = (Watch::new(), Instant::now());
        w.begin("pane.spawn", t);
        let seen = poll(&w, t, 0, 6000);
        assert_eq!(
            seen,
            [Report::Stalled {
                operation: "pane.spawn".into(),
                busy: Duration::from_secs(2)
            }]
        );
        assert_eq!(
            w.end(at(t, 6200)),
            Some(Report::Recovered {
                operation: "pane.spawn".into(),
                busy: Duration::from_millis(6200)
            })
        );
    }

    #[test]
    fn idle_and_quick_work_are_silent() {
        let (w, t) = (Watch::new(), Instant::now());
        assert!(poll(&w, t, 0, 5000).is_empty(), "idle");
        w.begin("draw", at(t, 5000));
        assert!(poll(&w, t, 5500, 6500).is_empty());
        assert_eq!(w.end(at(t, 6600)), None);
    }

    #[test]
    fn a_stopped_process_is_not_a_stall() {
        let (w, t) = (Watch::new(), Instant::now());
        w.begin("tick", t);
        assert!(poll(&w, t, 0, 500).is_empty());
        // The whole process was stopped for a minute: the watchdog thread overslept too.
        assert_eq!(w.check(at(t, 60_000)), None);
        assert_eq!(w.end(at(t, 60_100)), None);
    }

    #[test]
    fn only_the_method_of_a_request_is_kept() {
        assert_eq!(
            rpc_method(r#"{"id":1,"method": "pane.spawn","params":{"cwd":"/x"}}"#),
            "pane.spawn"
        );
        assert_eq!(rpc_method("junk"), "rpc request");
    }
}
