//! Transactional batch executor and `WindowManager` dispatch integration.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use crate::api::json::JsonValue;
use crate::pane::{CompositePane, PaneId};
use crate::pty::PtyConfig;
use crate::secure_fs::validate_safe_name;
use crate::swarm::{WorktreeSpec, ops};
use crate::wm::split_tree::{SplitDirection, SplitTree};
use crate::wm::{WindowManager, WorkspaceLayoutMode};

use super::{
    DISPATCH_SPEC_VERSION, DispatchBatchSpec, DispatchJob, DispatchJobSpec, DispatchKind,
    DispatchOp, DispatchPlacement, DispatchRegistry, DispatchState,
};

pub(super) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

const fn kind_str(kind: DispatchKind) -> &'static str {
    match kind {
        DispatchKind::Build => "build",
        DispatchKind::Agent => "agent",
    }
}

const fn placement_str(placement: DispatchPlacement) -> &'static str {
    match placement {
        DispatchPlacement::SplitH => "split_h",
        DispatchPlacement::SplitV => "split_v",
        DispatchPlacement::Tab => "tab",
        DispatchPlacement::Float => "float",
        DispatchPlacement::Minimized => "minimized",
    }
}

impl DispatchJob {
    /// Serializes this job record into the shared RPC/command JSON representation.
    pub fn to_json(&self) -> JsonValue {
        JsonValue::obj([
            ("job_id", JsonValue::String(self.job_id.clone())),
            ("batch_id", JsonValue::String(self.batch_id.clone())),
            ("pane_id", JsonValue::Number(self.pane_id as i64)),
            ("pane_key", JsonValue::String(self.pane_key.clone())),
            ("coords", JsonValue::String(self.coords.clone())),
            ("session", JsonValue::String(self.session.clone())),
            ("kind", JsonValue::String(kind_str(self.kind).into())),
            (
                "placement",
                JsonValue::String(placement_str(self.placement).into()),
            ),
            ("state", JsonValue::String(self.state.as_str().into())),
            (
                "exit_code",
                self.exit_code
                    .map_or(JsonValue::Null, |c| JsonValue::Number(i64::from(c))),
            ),
            (
                "status_path",
                JsonValue::String(self.status_path.to_string_lossy().into_owned()),
            ),
            (
                "worktree_slug",
                self.worktree_slug
                    .clone()
                    .map_or(JsonValue::Null, JsonValue::String),
            ),
            ("started_at_ms", JsonValue::Number(self.started_at_ms as i64)),
            (
                "finished_at_ms",
                self.finished_at_ms
                    .map_or(JsonValue::Null, |t| JsonValue::Number(t as i64)),
            ),
        ])
    }
}

struct SpawnedPane {
    session: String,
    pane_id: PaneId,
}

fn resolve_status_path(job: &DispatchJobSpec) -> Result<PathBuf, String> {
    let file_name = match job.status_file.as_deref() {
        Some(raw) => {
            let stem = raw.strip_suffix(".json").unwrap_or(raw);
            validate_safe_name(stem).map_err(|e| format!("invalid status_file {raw:?}: {e}"))?;
            format!("{stem}.json")
        }
        None => format!("{}.json", job.job_id),
    };
    let base = crate::secure_fs::private_runtime_dir()
        .map_err(|e| format!("failed to resolve private runtime dir: {e}"))?;
    Ok(base.join("dispatch").join(file_name))
}

impl WindowManager {
    /// Read-only access to the workspace dispatch registry.
    pub fn dispatch(&self) -> &DispatchRegistry {
        &self.dispatch
    }

    /// Looks up a dispatched job by `job_id`.
    pub fn dispatch_job(&self, job_id: &str) -> Option<&DispatchJob> {
        self.dispatch.get(job_id)
    }

    /// Executes a `DispatchOp` invoked through `Action::Dispatch` and records JSON/error output.
    pub(crate) fn apply_dispatch_action(&mut self, op: DispatchOp) -> bool {
        match self.dispatch_apply(op) {
            Ok(val) => {
                self.set_command_data(val.to_json_string());
            }
            Err(err) => {
                self.record_automation_error(err.clone());
                self.active_pane_mut()
                    .set_status_message(Some(format!("Dispatch error: {err}")));
            }
        }
        false
    }

    /// Executes one dispatch operation and returns the structured JSON response.
    pub fn dispatch_apply(&mut self, op: DispatchOp) -> Result<JsonValue, String> {
        match op {
            DispatchOp::Spawn(job) => {
                let batch = DispatchBatchSpec {
                    version: DISPATCH_SPEC_VERSION,
                    batch_id: None,
                    best_effort: false,
                    jobs: vec![*job],
                };
                let res = self.execute_dispatch_batch(batch)?;
                res.get("jobs")
                    .and_then(JsonValue::as_array)
                    .and_then(|arr| arr.first().cloned())
                    .ok_or_else(|| "dispatch spawn produced no job record".to_string())
            }
            DispatchOp::Batch(batch) => self.execute_dispatch_batch(batch),
            DispatchOp::Status { job_id } => self
                .dispatch
                .get(&job_id)
                .map(DispatchJob::to_json)
                .ok_or_else(|| format!("unknown dispatch job {job_id:?}")),
            DispatchOp::List => Ok(JsonValue::obj([(
                "jobs",
                JsonValue::Array(self.dispatch.iter().map(DispatchJob::to_json).collect()),
            )])),
            DispatchOp::Cancel {
                job_id,
                signal_only,
            } => self.cancel_dispatch_job(&job_id, signal_only),
        }
    }

    fn cancel_dispatch_job(
        &mut self,
        job_id: &str,
        signal_only: bool,
    ) -> Result<JsonValue, String> {
        let (pane_id, job_session, was_running) = {
            let job = self
                .dispatch
                .get(job_id)
                .ok_or_else(|| format!("unknown dispatch job {job_id:?}"))?;
            (
                job.pane_id,
                job.session.clone(),
                job.state == DispatchState::Running,
            )
        };
        if was_running {
            let prev_session = self.config.history_session.clone();
            let prev_focus = self.z_stack.top();
            let switched = job_session != prev_session;
            if switched {
                if !self
                    .window_manage
                    .background_sessions
                    .contains_key(&job_session)
                {
                    return Err(format!(
                        "cannot cancel job {job_id:?}: target session {job_session:?} is not live"
                    ));
                }
                self.switch_or_create_session(&job_session)
                    .map_err(|e| e.to_string())?;
            }
            if signal_only {
                let Some(pane) = self.panes.get(&pane_id) else {
                    if switched {
                        self.restore_session_and_focus(&prev_session, prev_focus);
                    }
                    return Err(format!(
                        "cannot signal job {job_id:?}: pane #{pane_id} not found in session {job_session:?}"
                    ));
                };
                if pane.is_read_only() {
                    if switched {
                        self.restore_session_and_focus(&prev_session, prev_focus);
                    }
                    return Err(format!("pane #{pane_id} is locked read-only (PROT)"));
                }
                if pane.is_injection_password_locked() {
                    if switched {
                        self.restore_session_and_focus(&prev_session, prev_focus);
                    }
                    return Err(format!(
                        "pane #{pane_id} is in !ECHO LOCK password prompt; interrupt refused"
                    ));
                }
                let write_res = self
                    .panes
                    .get_mut(&pane_id)
                    .expect("pane verified present")
                    .write_input(b"\x03");
                if switched {
                    self.restore_session_and_focus(&prev_session, prev_focus);
                }
                write_res.map_err(|e| format!("failed to signal job {job_id:?}: {e}"))?;
                self.finalize_dispatch_job(job_id, DispatchState::Cancelled, None);
            } else if !self.panes.contains_key(&pane_id) {
                if switched {
                    self.restore_session_and_focus(&prev_session, prev_focus);
                }
                return Err(format!(
                    "cannot cancel job {job_id:?}: pane #{pane_id} not found in session {job_session:?}"
                ));
            } else if self.panes.len() > 1 {
                if let Some(job) = self.dispatch.get_mut(job_id) {
                    job.state = DispatchState::Cancelled;
                    job.finished_at_ms = Some(now_ms());
                }
                let removed = self.remove_pane(pane_id);
                if switched {
                    self.restore_session_and_focus(&prev_session, prev_focus);
                }
                if !removed {
                    if let Some(job) = self.dispatch.get_mut(job_id) {
                        job.state = DispatchState::Running;
                        job.finished_at_ms = None;
                    }
                    return Err(format!(
                        "failed to remove pane #{pane_id} for job {job_id:?}"
                    ));
                }
                self.emit_finalized_dispatch_job(job_id);
            } else if switched {
                self.restore_session_and_focus(&prev_session, prev_focus);
                self.delete_session(&job_session)?;
                self.finalize_dispatch_job(job_id, DispatchState::Cancelled, None);
            } else if let Some(other_session) = self
                .window_manage
                .background_sessions
                .keys()
                .next()
                .cloned()
            {
                self.switch_or_create_session(&other_session)
                    .map_err(|e| e.to_string())?;
                self.delete_session(&job_session)?;
                self.finalize_dispatch_job(job_id, DispatchState::Cancelled, None);
            } else {
                return Err(format!(
                    "cannot remove sole pane #{pane_id} for job {job_id:?}; use signal_only: true"
                ));
            }
        }
        self.dispatch
            .get(job_id)
            .map(DispatchJob::to_json)
            .ok_or_else(|| format!("unknown dispatch job {job_id:?}"))
    }

    fn validate_dispatch_job_runtime(&self, job: &DispatchJobSpec) -> Result<(), String> {
        if self.dispatch.has_active(&job.job_id) {
            return Err(format!(
                "dispatch job {:?} is already running",
                job.job_id
            ));
        }
        if !self.model_only_panes() && job.remote.is_some() {
            return Err(format!(
                "job {:?}: remote dispatch is not yet implemented",
                job.job_id
            ));
        }
        if job.remote.is_none()
            && job.worktree.is_none()
            && let Some(ref cwd) = job.cwd
            && !crate::fs_guard::may_be_dir(Path::new(cwd))
        {
            return Err(format!(
                "job {:?}: cwd {cwd:?} is not an existing directory",
                job.job_id
            ));
        }
        Ok(())
    }

    fn execute_dispatch_batch(&mut self, batch: DispatchBatchSpec) -> Result<JsonValue, String> {
        batch.validate(self.config.api.allow_dispatch_hooks)?;
        if !batch.best_effort {
            for job in &batch.jobs {
                self.validate_dispatch_job_runtime(job)?;
            }
        }

        let batch_id = batch
            .batch_id
            .clone()
            .unwrap_or_else(|| self.dispatch.alloc_batch_id());
        let orig_session = self.config.history_session.clone();
        let orig_focus = self.z_stack.top();
        let orig_layout_mode = self.layout_mode;

        let mut spawned_panes: Vec<SpawnedPane> = Vec::new();
        let mut spawned_jobs: Vec<String> = Vec::new();
        let mut created_worktrees: Vec<WorktreeSpec> = Vec::new();
        let mut created_sessions: Vec<String> = Vec::new();
        let mut saved_session_layouts: BTreeMap<String, WorkspaceLayoutMode> = BTreeMap::new();
        let mut results: Vec<JsonValue> = Vec::new();
        let mut errors: Vec<JsonValue> = Vec::new();
        let mut last_focused: Option<(String, PaneId)> = None;

        for job in &batch.jobs {
            let (restore_session, restore_focus) = match last_focused {
                Some((ref s, p)) => (s.clone(), Some(p)),
                None => (orig_session.clone(), orig_focus),
            };
            match self.execute_one_dispatch_job(&batch_id, job, &restore_session, restore_focus) {
                Ok((record, spawned_pane, wt_spec, created_session, pre_job_layout_mode)) => {
                    if created_session.is_none() && record.session != orig_session {
                        saved_session_layouts
                            .entry(record.session.clone())
                            .or_insert(pre_job_layout_mode);
                    }
                    if job.focus {
                        last_focused = Some((record.session.clone(), record.pane_id));
                    }
                    spawned_jobs.push(record.job_id.clone());
                    spawned_panes.push(spawned_pane);
                    if let Some(wt) = wt_spec {
                        created_worktrees.push(wt);
                    }
                    if let Some(sess) = created_session
                        && !created_sessions.contains(&sess)
                    {
                        created_sessions.push(sess);
                    }
                    results.push(record.to_json());
                }
                Err(err) => {
                    if !batch.best_effort {
                        self.rollback_dispatch_batch(
                            spawned_jobs,
                            spawned_panes,
                            created_worktrees,
                            created_sessions,
                            saved_session_layouts,
                            &orig_session,
                            orig_focus,
                            orig_layout_mode,
                        );
                        return Err(err);
                    }
                    errors.push(JsonValue::obj([
                        ("job_id", JsonValue::String(job.job_id.clone())),
                        ("error", JsonValue::String(err)),
                    ]));
                }
            }
        }

        match last_focused {
            Some((ref fs, fp)) => self.restore_session_and_focus(fs, Some(fp)),
            None => self.restore_session_and_focus(&orig_session, orig_focus),
        }

        Ok(JsonValue::obj([
            ("batch_id", JsonValue::String(batch_id)),
            ("best_effort", JsonValue::Bool(batch.best_effort)),
            ("jobs", JsonValue::Array(results)),
            ("errors", JsonValue::Array(errors)),
        ]))
    }

    fn cleanup_failed_job_state(
        &mut self,
        pane_id: Option<PaneId>,
        created_wt: Option<WorktreeSpec>,
        created_session: Option<String>,
        restore_session: &str,
        restore_focus: Option<PaneId>,
        pre_job_layout_mode: WorkspaceLayoutMode,
    ) {
        if let Some(pid) = pane_id
            && !self.remove_pane(pid)
            && self.panes.len() == 1
            && self.panes.contains_key(&pid)
            && created_session.is_none()
        {
            self.enter_empty_session();
        }
        if let Some(wt) = created_wt {
            let _ = wt.cleanup(true);
        }
        self.layout_mode = pre_job_layout_mode;
        self.restore_session_and_focus(restore_session, restore_focus);
        if let Some(sess) = created_session
            && sess != self.config.history_session
        {
            let _ = self.delete_session(&sess);
        }
    }

    #[allow(clippy::type_complexity)]
    fn execute_one_dispatch_job(
        &mut self,
        batch_id: &str,
        job: &DispatchJobSpec,
        restore_session: &str,
        restore_focus: Option<PaneId>,
    ) -> Result<
        (
            DispatchJob,
            SpawnedPane,
            Option<WorktreeSpec>,
            Option<String>,
            WorkspaceLayoutMode,
        ),
        String,
    > {
        self.validate_dispatch_job_runtime(job)?;
        let status_path = resolve_status_path(job)?;

        let created_session = if let Some(ref target_session) = job.session
            && target_session != &self.config.history_session
        {
            let (resolved, _, created) = self
                .switch_or_create_session(target_session)
                .map_err(|e| e.to_string())?;
            created.then_some(resolved)
        } else {
            None
        };
        let target_session = self.config.history_session.clone();
        // Capture layout_mode after switching so rollback restores the target session's own mode.
        let pre_job_layout_mode = self.layout_mode;

        let created_wt = if let Some(ref wt) = job.worktree {
            let start_dir = job
                .cwd
                .as_deref()
                .map(PathBuf::from)
                .unwrap_or_else(|| self.active_pane().resolve_cwd());
            let repo = match ops::repo_root(&start_dir) {
                Ok(r) => r,
                Err(e) => {
                    self.cleanup_failed_job_state(
                        None,
                        None,
                        created_session,
                        restore_session,
                        restore_focus,
                        pre_job_layout_mode,
                    );
                    return Err(e.to_string());
                }
            };
            let mut spec = match WorktreeSpec::new(&repo, &wt.slug) {
                Ok(s) => s,
                Err(e) => {
                    self.cleanup_failed_job_state(
                        None,
                        None,
                        created_session,
                        restore_session,
                        restore_focus,
                        pre_job_layout_mode,
                    );
                    return Err(e.to_string());
                }
            };
            if let Some(ref branch) = wt.branch {
                spec.branch = branch.clone();
            }
            if let Err(e) = spec.create() {
                self.cleanup_failed_job_state(
                    None,
                    None,
                    created_session,
                    restore_session,
                    restore_focus,
                    pre_job_layout_mode,
                );
                return Err(e.to_string());
            }
            Some(spec)
        } else {
            None
        };

        let direction = match job.placement {
            DispatchPlacement::SplitH => SplitDirection::Horizontal,
            DispatchPlacement::SplitV
            | DispatchPlacement::Tab
            | DispatchPlacement::Float
            | DispatchPlacement::Minimized => SplitDirection::Vertical,
        };
        let pane_cwd = if let Some(ref wt) = created_wt {
            Some(wt.path.clone())
        } else if job.remote.is_none() {
            job.cwd.as_ref().map(PathBuf::from)
        } else {
            None
        };

        let pane_id = match self.spawn_dispatch_pane(direction, pane_cwd, &job.env) {
            Ok(id) => id,
            Err(e) => {
                self.cleanup_failed_job_state(
                    None,
                    created_wt,
                    created_session,
                    restore_session,
                    restore_focus,
                    pre_job_layout_mode,
                );
                return Err(e.to_string());
            }
        };

        let setup_res: Result<(), String> = (|| {
            if let Some(ref title) = job.title
                && let Some(pane) = self.panes.get_mut(&pane_id)
            {
                pane.set_title(title.clone());
            }
            match job.placement {
                DispatchPlacement::SplitH | DispatchPlacement::SplitV => {}
                DispatchPlacement::Tab => {
                    self.layout_mode = WorkspaceLayoutMode::Tabbed;
                    self.reflow_default_viewport();
                }
                DispatchPlacement::Float => {
                    self.float_window_quiet(pane_id)?;
                    self.reflow_default_viewport();
                }
                DispatchPlacement::Minimized => {
                    self.tray_minimize_quiet(pane_id)?;
                    self.after_tray_change();
                }
            }
            if job.remote.is_some() {
                return Ok(());
            }
            match job.kind {
                DispatchKind::Build => {
                    if let Some(ref cmd) = job.command
                        && !self.model_only_panes()
                    {
                        let pane = self
                            .panes
                            .get_mut(&pane_id)
                            .ok_or_else(|| "spawned dispatch pane vanished".to_string())?;
                        pane.submit_command(cmd).map_err(|e| e.to_string())?;
                    }
                }
                DispatchKind::Agent => {
                    let agent = job.agent.as_deref().unwrap_or("claude");
                    if !self.model_only_panes() {
                        let pane = self
                            .panes
                            .get_mut(&pane_id)
                            .ok_or_else(|| "spawned dispatch pane vanished".to_string())?;
                        pane.inject_prompt(agent).map_err(|e| e.to_string())?;
                    }
                    if let Some(ref prompt) = job.prompt
                        && !prompt.is_empty()
                    {
                        self.prompt_queue_mut()
                            .enqueue(pane_id, prompt.clone())
                            .map_err(|e| format!("{e:?}"))?;
                    }
                }
            }
            Ok(())
        })();

        if let Err(err) = setup_res {
            self.cleanup_failed_job_state(
                Some(pane_id),
                created_wt,
                created_session,
                restore_session,
                restore_focus,
                pre_job_layout_mode,
            );
            return Err(err);
        }

        let job_record = DispatchJob {
            job_id: job.job_id.clone(),
            batch_id: batch_id.to_string(),
            pane_id,
            pane_key: self.pane_key(pane_id).unwrap_or_default(),
            coords: self
                .coord_of(pane_id)
                .map(|c| c.to_path())
                .unwrap_or_default(),
            session: target_session.clone(),
            kind: job.kind,
            placement: job.placement,
            state: DispatchState::Running,
            exit_code: None,
            status_path,
            worktree_slug: created_wt.as_ref().map(|w| w.slug.clone()),
            worktree_repo: created_wt.as_ref().map(|w| w.repo_root.clone()),
            on_done: job.on_done.clone(),
            started_at_ms: now_ms(),
            finished_at_ms: None,
        };
        let watch = self.panes.get(&pane_id).map_or_else(
            super::JobWatchState::default,
            |pane| {
                let blocks = pane.vt().command_blocks();
                super::JobWatchState {
                    initial_blocks: blocks.len(),
                    initial_last_exit: blocks.last().and_then(|b| b.exit_code),
                    saw_osc133_exec: false,
                    saw_agent_working: false,
                }
            },
        );
        self.dispatch.insert(job_record.clone());
        self.dispatch.set_watch(&job_record.job_id, watch);

        if !job.focus {
            self.restore_session_and_focus(restore_session, restore_focus);
        }

        Ok((
            job_record,
            SpawnedPane {
                session: target_session,
                pane_id,
            },
            created_wt,
            created_session,
            pre_job_layout_mode,
        ))
    }

    #[allow(clippy::too_many_arguments)]
    fn rollback_dispatch_batch(
        &mut self,
        spawned_jobs: Vec<String>,
        spawned_panes: Vec<SpawnedPane>,
        created_worktrees: Vec<WorktreeSpec>,
        created_sessions: Vec<String>,
        saved_session_layouts: BTreeMap<String, WorkspaceLayoutMode>,
        orig_session: &str,
        orig_focus: Option<PaneId>,
        orig_layout_mode: WorkspaceLayoutMode,
    ) {
        for job_id in spawned_jobs.into_iter().rev() {
            self.dispatch.remove(&job_id);
        }
        for sp in spawned_panes.into_iter().rev() {
            if self.config.history_session != sp.session {
                let _ = self.switch_or_create_session(&sp.session);
            }
            if !self.remove_pane(sp.pane_id)
                && self.panes.len() == 1
                && self.panes.contains_key(&sp.pane_id)
                && !created_sessions.contains(&sp.session)
            {
                self.enter_empty_session();
            }
        }
        for wt in created_worktrees.into_iter().rev() {
            let _ = wt.cleanup(true);
        }
        for (sess, mode) in saved_session_layouts {
            if self.config.history_session == sess {
                self.layout_mode = mode;
            } else if let Some(bg) = self.window_manage.background_sessions.get_mut(&sess) {
                bg.layout_mode = mode;
            }
        }
        self.restore_session_and_focus(orig_session, orig_focus);
        self.layout_mode = orig_layout_mode;
        for sess in created_sessions.into_iter().rev() {
            if sess != orig_session {
                let _ = self.delete_session(&sess);
            }
        }
    }

    fn restore_session_and_focus(&mut self, orig_session: &str, orig_focus: Option<PaneId>) {
        if self.config.history_session != orig_session {
            let _ = self.switch_or_create_session(orig_session);
        }
        if let Some(fid) = orig_focus
            && self.panes.contains_key(&fid)
            && !self.is_minimized(fid)
        {
            self.focus_and_raise(fid);
        }
    }

    /// Spawns a pane for dispatch, forwarding per-job `env` into live PTYs while reusing
    /// `split_focused_with` whenever no extra env vars are needed or panes are model-only.
    pub(crate) fn spawn_dispatch_pane(
        &mut self,
        direction: SplitDirection,
        cwd: Option<PathBuf>,
        env: &BTreeMap<String, String>,
    ) -> crate::error::Result<PaneId> {
        if env.is_empty() || self.model_only_panes() {
            return self.split_focused_with(direction, cwd, false);
        }
        let target_id = self.z_stack.top().unwrap_or(1);
        let new_id = self.next_pane_id;
        self.next_pane_id += 1;

        let (rows, cols) = self.default_size;
        let mut cfg = PtyConfig {
            rows,
            cols,
            cwd,
            ..Default::default()
        };
        cfg.env.extend(env.iter().map(|(k, v)| (k.clone(), v.clone())));
        let mut new_pane = CompositePane::spawn(new_id, cfg)?;
        Self::attach_history(&mut new_pane, &self.config.history_settings());
        new_pane.set_scroll_mode_from_config(self.config.scroll_mode);
        self.init_pane_prompt_mode(&mut new_pane);
        new_pane.font_options_mut().scale_pct = Some(100);

        if self.is_session_empty() {
            self.install_sole_pane(new_id, new_pane);
            self.drawer.invalidate_saved_sessions();
        } else {
            self.panes.insert(new_id, new_pane);
            if self.is_floated(target_id) || !self.split_tree.contains(target_id) {
                if let Some(tiled_target) = self
                    .z_stack
                    .order()
                    .iter()
                    .rev()
                    .copied()
                    .find(|&id| {
                        id != new_id
                            && !self.is_floated(id)
                            && !self.is_minimized(id)
                            && self.split_tree.contains(id)
                    })
                {
                    self.split_tree.split_leaf(tiled_target, new_id, direction);
                } else {
                    self.split_tree = SplitTree::new(new_id);
                }
            } else {
                self.split_tree.split_leaf(target_id, new_id, direction);
            }
            self.z_stack.push(new_id);
            self.window_order_insert_after(target_id, new_id);
        }
        self.zoomed_pane = None;
        self.sync_config_scale_from_active_pane();
        self.reflow_default_viewport();
        self.rebalance_scrollback(Instant::now());
        self.sync_pane_names();
        self.maybe_autosave_layout();
        Ok(new_id)
    }
}

#[cfg(test)]
#[path = "exec_tests.rs"]
mod tests;

