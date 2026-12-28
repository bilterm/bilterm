//! "Exited" is reported at most once per PTY (`RESP-01`).
//!
//! Two things can end a PTY for the pane: the reader thread seeing EOF/EIO, and the writer
//! thread failing a write. Whichever is drained first is the exit; the other is not repeated,
//! in the same poll or any later one.

use super::PtyEvent;
use std::task::Poll;
use std::time::{Duration, Instant};

/// After settle has suppressed duplicate exits, defer only the notification,
/// never the accompanying output. Each drain probes the child at most once.
pub(super) fn resolve_status(
    events: &mut Vec<PtyEvent>,
    deadline: &mut Option<Instant>,
    now: Instant,
    probe: impl FnOnce() -> Poll<Option<i32>>,
) {
    if deadline.is_none() {
        let Some(index) = events.iter().position(|ev| matches!(ev, PtyEvent::Exited(None))) else {
            return;
        };
        events.remove(index);
        *deadline = Some(now + Duration::from_millis(50));
    }
    let code = match probe() {
        Poll::Ready(code) => code.and_then(|c| u32::try_from(c).ok()),
        Poll::Pending if deadline.is_some_and(|end| now < end) => return,
        Poll::Pending => None,
    };
    *deadline = None;
    events.push(PtyEvent::Exited(code));
}

/// Finishes one `drain_events` batch. `write_failure` is the writer's error, passed only once
/// the output queue was drained empty (so the exit never overtakes output queued before it).
/// Returns `true` when an `Exited` was synthesised for the write failure.
pub(super) fn settle(events: &mut Vec<PtyEvent>, exit_reported: &mut bool, write_failure: Option<&str>) -> bool {
    let mut kept_exit = *exit_reported;
    events.retain(|e| {
        if !matches!(e, PtyEvent::Exited(_)) {
            return true;
        }
        let first = !kept_exit;
        kept_exit = true;
        first
    });
    let synthesise = !kept_exit && write_failure.is_some();
    if synthesise {
        events.push(PtyEvent::Exited(None));
        kept_exit = true;
    }
    *exit_reported = kept_exit;
    synthesise
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deferred_exit_delivers_output_now_and_status_exactly_once() {
        let now = Instant::now();
        let mut deadline = None;
        let mut reported = false;
        let mut events = vec![out(b"last"), PtyEvent::Exited(None)];
        settle(&mut events, &mut reported, None);
        resolve_status(&mut events, &mut deadline, now, || Poll::Pending);
        assert_eq!(events, [out(b"last")]);
        let mut sibling = vec![out(b"ready")];
        resolve_status(&mut sibling, &mut None, now, || panic!("no exit"));
        assert_eq!(sibling, [out(b"ready")]);
        events = vec![PtyEvent::Exited(None)];
        settle(&mut events, &mut reported, Some("EIO"));
        resolve_status(&mut events, &mut deadline, now, || Poll::Ready(Some(7)));
        assert_eq!(events, [PtyEvent::Exited(Some(7))]);
        events.clear();
        resolve_status(&mut events, &mut deadline, now, || panic!("already delivered"));
        assert!(events.is_empty());
    }

    #[test]
    fn deferred_exit_has_a_fixed_deadline() {
        let now = Instant::now();
        let mut deadline = None;
        let mut events = vec![PtyEvent::Exited(None)];
        for ms in [0, 49] {
            resolve_status(&mut events, &mut deadline, now + Duration::from_millis(ms), || Poll::Pending);
            assert!(events.is_empty());
        }
        resolve_status(&mut events, &mut deadline, now + Duration::from_millis(50), || Poll::Pending);
        assert_eq!(events, [PtyEvent::Exited(None)]);
        assert!(deadline.is_none());
    }

    fn out(b: &[u8]) -> PtyEvent {
        PtyEvent::Output(b.to_vec())
    }

    #[test]
    fn write_failure_is_reported_once_after_queued_output() {
        let mut reported = false;
        let mut ev = vec![out(b"a")];
        assert!(settle(&mut ev, &mut reported, Some("EIO")));
        assert_eq!(ev, vec![out(b"a"), PtyEvent::Exited(None)]);
        let mut later = Vec::new();
        assert!(!settle(&mut later, &mut reported, Some("EIO")));
        assert!(later.is_empty(), "no second exit on later polls");
    }

    #[test]
    fn reader_exit_drained_in_an_earlier_poll_suppresses_the_synthesised_one() {
        let mut reported = false;
        let mut first = vec![out(b"a"), PtyEvent::Exited(Some(3))];
        assert!(!settle(&mut first, &mut reported, None));
        assert_eq!(first.len(), 2);
        assert!(reported);
        // The writer fails afterwards (the review's case): nothing more is reported.
        let mut second = Vec::new();
        assert!(!settle(&mut second, &mut reported, Some("EIO")));
        assert!(second.is_empty());
    }

    #[test]
    fn reader_exit_in_the_same_poll_wins_and_a_late_reader_exit_is_dropped() {
        let mut reported = false;
        let mut ev = vec![PtyEvent::Exited(Some(0))];
        assert!(!settle(&mut ev, &mut reported, Some("EIO")));
        assert_eq!(ev, vec![PtyEvent::Exited(Some(0))]);
        // Synthesised first, reader's EOF arrives in a later poll: dropped, output kept.
        let mut reported = false;
        let mut a = Vec::new();
        assert!(settle(&mut a, &mut reported, Some("EIO")));
        let mut b = vec![out(b"tail"), PtyEvent::Exited(None)];
        assert!(!settle(&mut b, &mut reported, Some("EIO")));
        assert_eq!(b, vec![out(b"tail")]);
    }

    #[test]
    fn no_failure_and_no_exit_reports_nothing() {
        let mut reported = false;
        let mut ev = vec![out(b"x")];
        assert!(!settle(&mut ev, &mut reported, None));
        assert_eq!(ev, vec![out(b"x")]);
        assert!(!reported);
    }
}
