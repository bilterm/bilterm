//! UI-facing side of the paced restore (R3): the tile label every renderer shows, one-gesture
//! launches (banner click, drawer / AGENTS list Enter), and the wave start / finish toasts.
//!
//! Child module of `restore_run` so it reads the private scheduler state; nothing here is a new
//! launch path: every gesture ends in [`WindowManager::apply`] with `Action::RestoreNow`, so the API
//! write gate is asked.

use super::*;
use crate::action::Action;

/// How long `✔ resumed` stays on a tile after the pane's launch.
const RESUMED_SHOW_MS: u64 = 20_000;
/// How long the wave toasts stay on the focused pane's status row.
const WAVE_TOAST_MS: u64 = 8_000;

/// A restore wave being summarised: announced when it starts, summarised when the queue drains.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Wave;

impl WindowManager {
    /// Queue state of a pane for its tile: `⏳ #3 queued`, `▶ starting`, `⏸ parked`, `↻ retrying`,
    /// `✖ failed (3/3)`, and `✔ resumed` for a short while after a launch settled.
    pub fn restore_tile_label(&self, pane: PaneId) -> Option<String> {
        let pane = self.restore_here(pane);
        let sched = &self.restore_run.sched;
        let st = sched.state_of(pane)?;
        let now_ms = self.restore_run.last_ms;
        Some(match st {
            JobState::Queued => {
                let inp = self.restore_inputs_for_status(now_ms);
                let pos = sched.status(&inp).into_iter().find(|j| j.pane == pane).and_then(|j| j.position).unwrap_or(0);
                format!("⏳ #{pos} queued")
            }
            JobState::Retrying { .. } => "↻ retrying".to_string(),
            JobState::Parked => "⏸ parked".to_string(),
            JobState::Starting => "▶ starting".to_string(),
            JobState::Failed => format!("✖ failed ({}/3)", sched.attempts_of(pane).clamp(1, 3)),
            JobState::Started => {
                let at = sched.launched_ms_of(pane)?;
                if now_ms.saturating_sub(at) > RESUMED_SHOW_MS {
                    return None;
                }
                "✔ resumed".to_string()
            }
        })
    }

    /// Whether one gesture (click, Enter) can launch `pane` now: parked, queued, retrying or failed.
    pub fn restore_launchable(&self, pane: PaneId) -> bool {
        matches!(
            self.restore_run.sched.state_of(self.restore_here(pane)),
            Some(JobState::Parked | JobState::Queued | JobState::Retrying { .. } | JobState::Failed)
        )
    }

    /// Panes the restore holds back (parked, or still waiting in the queue), in pane order.
    pub fn restore_pending_panes(&self) -> Vec<PaneId> {
        let keys = self.restore_run.sched.panes_in(|s| matches!(s, JobState::Parked | JobState::Queued | JobState::Retrying { .. }));
        keys.into_iter().map(|k| self.restore_split(k)).filter(|(s, _)| *s == self.config.history_session).map(|(_, p)| p).collect()
    }

    /// Number of parked panes (the `Ctrl+X Insert` chord is a no-op message without any).
    pub fn restore_parked_count(&self) -> usize {
        self.restore_run.sched.summary().parked
    }

    /// Launches `pane` through `:restore now <pane>` when it is launchable; `true` when it did.
    /// A second call while it is starting does nothing, so a double click launches exactly once.
    pub(crate) fn restore_launch_gesture(&mut self, pane: PaneId) -> bool {
        if !self.restore_launchable(pane) {
            return false;
        }
        let launch = Action::RestoreNow(Some(pane));
        let refused = self.is_api_origin() && self.config_write_denied(&launch).is_some();
        let _ = self.apply(launch);
        !refused
    }

    /// Starts tracking a wave when work is pending; `announce` shows the start toast.
    pub(super) fn restore_wave_begin(&mut self, announce: bool) {
        let sum = self.restore_run.sched.summary();
        // Jobs of the session in front; others start when focused.
        let queued: Vec<PaneId> = self
            .restore_run
            .sched
            .panes_in(|s| matches!(s, JobState::Queued | JobState::Retrying { .. }))
            .into_iter()
            .filter(|k| self.restore_split(*k).0 == self.config.history_session)
            .collect();
        let waiting = queued.len();
        if waiting == 0 && sum.parked == 0 {
            return;
        }
        if waiting > 0 && self.restore_run.wave.is_none() {
            self.restore_run.wave = Some(Wave);
        }
        if !announce {
            return;
        }
        let sched = &self.restore_run.sched;
        let agents = sched.panes_in(|s| *s == JobState::Queued).into_iter().filter(|p| queued.contains(p) && sched.class_of(*p) == Some(LaunchClass::Agent)).count();
        let others = waiting.saturating_sub(agents);
        let conc = self.restore_sched_config().agent_concurrency.max(1);
        let mut msg = if agents > 0 {
            let mut m = format!("restoring {agents} agent{}, {conc} at a time", if agents == 1 { "" } else { "s" });
            if others > 0 {
                m.push_str(&format!(" (+{others} other pane{})", if others == 1 { "" } else { "s" }));
            }
            m
        } else if waiting > 0 {
            format!("restoring {waiting} pane{}", if waiting == 1 { "" } else { "s" })
        } else {
            "restore".to_string()
        };
        if sum.parked > 0 {
            msg.push_str(&format!("; {} parked: click the \u{23f8} chip, Enter, or Ctrl+X Insert launches", sum.parked));
        }
        if waiting == 0
            && sum.parked == 1
            && self.active_pane().prompt().manual_raw_override
            && self.active_pane().status_message().is_some_and(|m| m.contains("parked"))
        {
            return;
        }
        self.active_pane_mut().set_status_toast(msg, WAVE_TOAST_MS);
    }

    /// Ends the wave with a summary toast once nothing is queued, retrying or starting.
    pub(super) fn restore_wave_check(&mut self) -> bool {
        if self.restore_run.wave.is_none() || !self.restore_run.sched.is_drained_for(&self.config.history_session) {
            return false;
        }
        self.restore_run.wave = None;
        let sum = self.restore_run.sched.summary();
        let mut msg = format!("restore done: {} resumed, {} parked", sum.started, sum.parked);
        if sum.failed > 0 {
            msg.push_str(&format!(", {} failed", sum.failed));
        }
        let skipped = std::mem::take(&mut self.restore_run.skipped);
        if skipped > 0 {
            msg.push_str(&format!(", {skipped} not run (pane in use)"));
        }
        self.active_pane_mut().set_status_toast(msg, WAVE_TOAST_MS);
        true
    }
}
