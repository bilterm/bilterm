//! When the restore may type into a pane (`restore_run`).
//!
//! A queued command can wait minutes for its turn, and by then a person or an API caller may be
//! using the pane. It is typed only when, at that moment: nothing has written to the pane since
//! it was queued (a launch, and `:restore now` / `all`, restart that count), the pane's shell is
//! in front and at its prompt, no password prompt or echo-off is active, no full-screen program
//! is up, nothing is being composed in the prompt editor, and the pane is not read-only.
//!
//! A shell that had to be opened somewhere else because its directory did not answer is never typed
//! into: the command would run in the wrong place. Its job is parked at once.
//!
//! Input ends the job for good. Everything else defers it without using up an attempt, and after
//! [`GIVE_UP_MS`] the job is parked for the person to launch.
//!
//! "At its prompt": the shell's OSC 133 mark when it sends them; otherwise output quiet for
//! [`QUIET_MS`] (or no output at all for [`SILENT_MS`]).
//!
//! Where the foreground cannot be probed (Windows, remote panes) the program-in-front check is
//! skipped and the rest applies; there an agent quitting back to the shell is not seen, so only
//! the shell's own exit can lead to a retry.

use super::WindowManager;
use crate::pane::CompositePane;
use crate::vt::Osc133Phase;
use crate::wm::restore_sched::JobState;

/// Output quiet this long after some output: the shell is waiting.
pub(super) const QUIET_MS: u64 = 1_500;
/// A shell that printed nothing this long is taken as waiting.
pub(super) const SILENT_MS: u64 = 25_000;
/// A job that was never safe to type for this long is parked.
const GIVE_UP_MS: u64 = 300_000;

/// Why a pane whose shell is not where it should be is left alone.
const STRANDED: &str = "its directory did not respond, so the shell is somewhere else";

/// What one job's pane looked like when it was armed and last checked.
#[derive(Debug)]
pub(super) struct Watch {
    /// `CompositePane::input_seq` when queued or launched: any change is a person or API caller.
    input_seq: u64,
    output_seq: u64,
    /// When `output_seq` was first seen at its current value.
    quiet_since: Option<u64>,
    waiting_since: Option<u64>,
}

impl Watch {
    pub(super) fn arm(pane: &CompositePane) -> Self {
        Self { input_seq: pane.input_seq(), output_seq: pane.output_seq(), quiet_since: None, waiting_since: None }
    }

    /// Whether something wrote to the pane since it was armed.
    pub(super) fn input_since(&self, pane: &CompositePane) -> bool {
        pane.input_seq() != self.input_seq
    }
}

/// Whether the shell still sits in the stand-in for a directory that did not answer. Changing
/// directory ends it.
pub(super) fn stranded(pane: &CompositePane) -> bool {
    let held = || pane.held_cwd.lock().is_ok_and(|h| h.is_some());
    // `saved_cwd` forgets the stand-in once the shell has left it.
    held() && {
        pane.saved_cwd();
        held()
    }
}

/// The quiet rule for a shell that sends no prompt marks.
pub(super) fn quiet_ready(output_seq: u64, quiet_since_ms: u64, now_ms: u64) -> bool {
    let quiet = now_ms.saturating_sub(quiet_since_ms);
    quiet >= SILENT_MS || (output_seq > 0 && quiet >= QUIET_MS)
}

/// Why nothing may be typed into `pane` right now, whoever asks. `shell_front` is `None` when
/// the foreground cannot be probed.
fn unsafe_to_type(pane: &mut CompositePane, shell_front: Option<bool>, command: &str) -> Option<&'static str> {
    // Only a local PTY can report echo coming back on; elsewhere the screen is all there is.
    if pane.has_pty() {
        pane.refresh_line_discipline();
    }
    let draft = pane.prompt().text();
    let password = pane.canvas_cursor_line_looks_like_password_prompt() || (pane.has_pty() && pane.is_password_prompt());
    if pane.is_read_only() {
        Some("the pane is read-only")
    } else if stranded(pane) {
        Some(STRANDED)
    } else if password {
        Some("a password is being asked for")
    } else if pane.vt().is_alternate_screen() || shell_front == Some(false) {
        Some("a program is in front")
    } else if !draft.trim().is_empty() && draft != command {
        Some("something is being typed in the prompt")
    } else {
        None
    }
}

/// Whether the shell is at its prompt.
fn at_prompt(pane: &CompositePane, watch: &mut Watch, now_ms: u64) -> bool {
    let seq = pane.output_seq();
    if seq != watch.output_seq {
        watch.output_seq = seq;
        watch.quiet_since = Some(now_ms);
    }
    let since = *watch.quiet_since.get_or_insert(now_ms);
    if pane.vt().shell_reports_osc133() {
        return !matches!(pane.vt().osc133_phase(), None | Some(Osc133Phase::CommandExecuted));
    }
    // A model-only pane has no shell to wait for.
    pane.has_no_transport() || quiet_ready(seq, since, now_ms)
}

impl WindowManager {
    /// Checks every waiting job: drops the ones a person or API caller took over, parks the ones
    /// that never became ready, and holds the rest back from this poll.
    pub(super) fn restore_gate(&mut self, now_ms: u64) -> bool {
        let trickle = self.config.restore.background == crate::config::restore::RestoreBackground::Trickle;
        let waiting = self.restore_run.sched.panes_in(|s| matches!(s, JobState::Queued | JobState::Retrying { .. }));
        let mut held = std::collections::BTreeSet::new();
        let mut changed = false;
        for key in waiting {
            let (session, id) = self.restore_split(key);
            let eligible = trickle || session == self.config.history_session;
            let Some(mut watch) = self.restore_run.watch.remove(&key) else { continue };
            let command = self.restore_run.sched.command_of(key).unwrap_or("").to_string();
            let queued = self.restore_run.sched.state_of(key) == Some(JobState::Queued);
            let shell_front = self.restore_fg_state(key);
            let Some(pane) = self.restore_pane_mut(key) else { continue };
            if watch.input_since(pane) {
                pane.set_status_message(Some(format!("restore: the pane was used, so `{command}` was not run")));
                self.restore_forget(key);
                self.restore_run.skipped += 1;
                changed = true;
                continue;
            }
            if !eligible {
                self.restore_run.watch.insert(key, watch);
                continue;
            }
            let exited = pane.has_exited() || pane.held_exited_shell().is_some();
            let why = if exited && queued {
                if pane.respawn_shell_in_place().is_err() {
                    pane.set_status_message(Some(format!("✖ restore: shell of #{id} could not be restarted")));
                    changed = true;
                }
                Some("the shell is starting")
            } else {
                unsafe_to_type(pane, shell_front, &command).or_else(|| (!at_prompt(pane, &mut watch, now_ms)).then_some("the shell is not at its prompt"))
            };
            match why {
                None => watch.waiting_since = None,
                Some(why) => {
                    held.insert(key);
                    let waited = now_ms.saturating_sub(*watch.waiting_since.get_or_insert(now_ms));
                    if why == STRANDED || (queued && waited >= GIVE_UP_MS) {
                        self.restore_park(key, &command, why);
                        changed = true;
                    }
                }
            }
            self.restore_run.watch.insert(key, watch);
        }
        self.restore_run.sched.set_held(held);
        changed
    }

    /// Why `:restore now` must not type into the pane (input before the request does not count).
    pub(super) fn restore_refusal(&mut self, key: usize) -> Option<&'static str> {
        let command = self.restore_run.sched.command_of(key).unwrap_or("").to_string();
        let shell_front = self.restore_fg_state(key);
        let pane = self.restore_pane_mut(key)?;
        // An exited shell is restarted by the launch itself.
        if pane.has_exited() || pane.held_exited_shell().is_some() {
            return pane.is_read_only().then_some("the pane is read-only");
        }
        unsafe_to_type(pane, shell_front, &command)
    }

    /// Restarts the input count of `key` (queued again, or about to be typed into).
    pub(super) fn restore_arm(&mut self, key: usize) {
        if let Some(watch) = self.restore_pane(key).map(Watch::arm) {
            self.restore_run.watch.insert(key, watch);
        }
    }

    /// Parks a job whose freshly restarted shell could not start in its directory.
    pub(super) fn restore_park_stranded(&mut self, key: usize, command: &str) {
        self.restore_park(key, command, STRANDED);
    }

    fn restore_park(&mut self, key: usize, command: &str, why: &str) {
        self.restore_run.sched.park(key);
        let mut pretyped = false;
        if let Some(pane) = self.restore_pane_mut(key) {
            if pane.prompt().text().trim().is_empty() {
                pane.prompt_mut().set_text(command);
                pretyped = true;
            }
            pane.set_status_message(Some(format!("⏸ parked: `{command}` ({why})  :restore now to run it")));
        }
        if pretyped {
            self.restore_run.pretyped.insert(key);
        }
    }
}
