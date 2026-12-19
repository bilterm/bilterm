//! Dispatch job specification, validation, and registry modules.

pub mod exec;
pub mod spec;

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::pane::PaneId;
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

/// Per-`WindowManager` registry of dispatched jobs and pane-to-job lookups.
#[derive(Debug, Default)]
pub struct DispatchRegistry {
    jobs: BTreeMap<String, DispatchJob>,
    by_pane: BTreeMap<PaneId, String>,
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

    pub fn job_for_pane(&self, pane_id: PaneId) -> Option<&DispatchJob> {
        self.by_pane.get(&pane_id).and_then(|id| self.jobs.get(id))
    }

    pub fn job_for_pane_mut(&mut self, pane_id: PaneId) -> Option<&mut DispatchJob> {
        let id = self.by_pane.get(&pane_id)?.clone();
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

    pub fn insert(&mut self, job: DispatchJob) {
        if let Some(prev) = self.jobs.insert(job.job_id.clone(), job.clone())
            && self.by_pane.get(&prev.pane_id).map(String::as_str) == Some(prev.job_id.as_str())
        {
            self.by_pane.remove(&prev.pane_id);
        }
        self.by_pane.insert(job.pane_id, job.job_id);
    }

    pub fn remove(&mut self, job_id: &str) -> Option<DispatchJob> {
        let job = self.jobs.remove(job_id)?;
        if self.by_pane.get(&job.pane_id).map(String::as_str) == Some(job_id) {
            self.by_pane.remove(&job.pane_id);
        }
        Some(job)
    }

    pub fn alloc_batch_id(&mut self) -> String {
        self.next_batch_seq = self.next_batch_seq.saturating_add(1);
        format!("batch-{}", self.next_batch_seq)
    }

    /// Marks any still-running job owning `pane_id` as cancelled when its pane is removed.
    pub fn on_pane_removed(&mut self, pane_id: PaneId) {
        let Some(job_id) = self.by_pane.remove(&pane_id) else {
            return;
        };
        if let Some(job) = self.jobs.get_mut(&job_id)
            && job.state == DispatchState::Running
        {
            job.state = DispatchState::Cancelled;
            job.finished_at_ms = Some(exec::now_ms());
        }
    }
}
