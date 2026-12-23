//! Dispatch job specification, validation, and registry modules.

pub mod exec;
pub mod notify;
pub mod spec;

use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::api::playbook::AutomationEvent;
use crate::pane::PaneId;
pub use notify::{
    fire_dispatch_callbacks, post_loopback_webhook, run_dispatch_hook, write_dispatch_status_file,
    write_dispatch_status_file_at,
};
pub use spec::{
    DISPATCH_SPEC_VERSION, DispatchBatchSpec, DispatchJobSpec, DispatchKind, DispatchPlacement,
    MAX_DISPATCH_BATCH_JOBS, OnDoneSpec, WorktreeTarget, validate_env_map,
    validate_loopback_webhook,
};

/// Lifecycle state of a dispatched job.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DispatchState {
    Running,
    Succeeded,
    Failed,
    Cancelled,
}

impl DispatchState {
    /// Lowercase wire string for JSON payloads.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }
}

/// Runtime tracking record for a dispatched pane/job.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DispatchJob {
    pub job_id: String,
    pub batch_id: String,
    pub pane_id: PaneId,
    pub pane_key: String,
    pub coords: String,
    pub session: String,
    pub kind: DispatchKind,
    pub placement: DispatchPlacement,
    pub state: DispatchState,
    pub exit_code: Option<i32>,
    pub status_path: PathBuf,
    pub worktree_slug: Option<String>,
    pub worktree_repo: Option<PathBuf>,
    pub on_done: Option<OnDoneSpec>,
    pub started_at_ms: u64,
    pub finished_at_ms: Option<u64>,
}

/// Unified operation executed through `Action::Dispatch` and `WindowManager::dispatch_apply`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DispatchOp {
    Spawn(Box<DispatchJobSpec>),
    Batch(DispatchBatchSpec),
    Status { job_id: String },
    List,
    Cancel { job_id: String, signal_only: bool },
}

const DISPATCH_EVENT_RING_CAP: usize = 512;

/// Per-job completion tracking baseline stored alongside `DispatchJob`.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct JobWatchState {
    pub(crate) initial_blocks: usize,
    pub(crate) initial_last_exit: Option<i32>,
    pub(crate) saw_osc133_exec: bool,
    pub(crate) saw_agent_working: bool,
}

/// Per-`WindowManager` registry of dispatched jobs and pane-to-job lookups.
#[derive(Debug, Default)]
pub struct DispatchRegistry {
    jobs: BTreeMap<String, DispatchJob>,
    by_pane: BTreeMap<(String, PaneId), String>,
    watches: BTreeMap<String, JobWatchState>,
    outbox: VecDeque<AutomationEvent>,
    next_batch_seq: u64,
}

impl DispatchRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get(&self, job_id: &str) -> Option<&DispatchJob> {
        self.jobs.get(job_id)
    }

    pub fn get_mut(&mut self, job_id: &str) -> Option<&mut DispatchJob> {
        self.jobs.get_mut(job_id)
    }

    pub fn job_for_pane(&self, session: &str, pane_id: PaneId) -> Option<&DispatchJob> {
        self.by_pane
            .get(&(session.to_string(), pane_id))
            .and_then(|id| self.jobs.get(id))
    }

    pub fn job_for_pane_mut(&mut self, session: &str, pane_id: PaneId) -> Option<&mut DispatchJob> {
        let id = self.by_pane.get(&(session.to_string(), pane_id))?.clone();
        self.jobs.get_mut(&id)
    }

    pub fn iter(&self) -> impl Iterator<Item = &DispatchJob> {
        self.jobs.values()
    }

    pub fn len(&self) -> usize {
        self.jobs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.jobs.is_empty()
    }

    pub fn has_active(&self, job_id: &str) -> bool {
        self.jobs
            .get(job_id)
            .is_some_and(|j| j.state == DispatchState::Running)
    }

    /// Re-keys the job bound to a window that moved between sessions.
    pub(crate) fn move_pane(&mut self, from: (&str, PaneId), to: (&str, PaneId), pane_key: Option<String>) {
        let Some(job_id) = self.by_pane.remove(&(from.0.to_string(), from.1)) else {
            return;
        };
        if let Some(job) = self.jobs.get_mut(&job_id) {
            job.session = to.0.to_string();
            job.pane_id = to.1;
            if let Some(key) = pane_key {
                job.pane_key = key;
            }
            // The old coordinates point at the source session.
            job.coords.clear();
        }
        self.by_pane.insert((to.0.to_string(), to.1), job_id);
    }

    pub fn insert(&mut self, job: DispatchJob) {
        if let Some(prev) = self.jobs.insert(job.job_id.clone(), job.clone()) {
            let prev_key = (prev.session, prev.pane_id);
            if self.by_pane.get(&prev_key).map(String::as_str) == Some(prev.job_id.as_str()) {
                self.by_pane.remove(&prev_key);
            }
        }
        self.by_pane
            .insert((job.session, job.pane_id), job.job_id.clone());
        self.watches.remove(&job.job_id);
    }

    pub(crate) fn set_watch(&mut self, job_id: &str, watch: JobWatchState) {
        self.watches.insert(job_id.to_string(), watch);
    }

    pub(crate) fn watch_mut(&mut self, job_id: &str) -> &mut JobWatchState {
        self.watches.entry(job_id.to_string()).or_default()
    }

    pub fn remove(&mut self, job_id: &str) -> Option<DispatchJob> {
        let job = self.jobs.remove(job_id)?;
        let key = (job.session.clone(), job.pane_id);
        if self.by_pane.get(&key).map(String::as_str) == Some(job_id) {
            self.by_pane.remove(&key);
        }
        self.watches.remove(job_id);
        Some(job)
    }

    pub fn alloc_batch_id(&mut self) -> String {
        self.next_batch_seq = self.next_batch_seq.saturating_add(1);
        format!("batch-{}", self.next_batch_seq)
    }

    pub(crate) fn push_event(&mut self, ev: AutomationEvent) {
        if self.outbox.len() >= DISPATCH_EVENT_RING_CAP {
            self.outbox.pop_front();
        }
        self.outbox.push_back(ev);
    }

    pub(crate) fn take_events(&mut self) -> Vec<AutomationEvent> {
        self.outbox.drain(..).collect()
    }

    /// Marks a still-running job finalized, clears pane/watch indices, and returns its snapshot.
    pub(crate) fn finalize_job(
        &mut self,
        job_id: &str,
        state: DispatchState,
        exit_code: Option<i32>,
    ) -> Option<DispatchJob> {
        let job = self.jobs.get_mut(job_id)?;
        if job.state != DispatchState::Running {
            return None;
        }
        job.state = state;
        job.exit_code = exit_code;
        job.finished_at_ms = Some(exec::now_ms());
        let snap = job.clone();
        let key = (snap.session.clone(), snap.pane_id);
        if self.by_pane.get(&key).map(String::as_str) == Some(job_id) {
            self.by_pane.remove(&key);
        }
        self.watches.remove(job_id);
        Some(snap)
    }

    /// Clears pane/watch indices for an already-finalized job and returns its snapshot.
    pub(crate) fn take_finalized_handles(&mut self, job_id: &str) -> Option<DispatchJob> {
        let snap = self.jobs.get(job_id)?.clone();
        let key = (snap.session.clone(), snap.pane_id);
        if self.by_pane.get(&key).map(String::as_str) == Some(job_id) {
            self.by_pane.remove(&key);
        }
        self.watches.remove(job_id);
        Some(snap)
    }

    /// Finalizes any still-running job owning `(session, pane_id)` when that pane is removed.
    pub(crate) fn finalize_for_pane(
        &mut self,
        session: &str,
        pane_id: PaneId,
        state: DispatchState,
        exit_code: Option<i32>,
    ) -> Option<DispatchJob> {
        let job_id = self.by_pane.get(&(session.to_string(), pane_id))?.clone();
        self.finalize_job(&job_id, state, exit_code)
    }
}
