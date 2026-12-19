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
            } => {
                let (pane_id, was_running) = {
                    let job = self
                        .dispatch
                        .get_mut(&job_id)
                        .ok_or_else(|| format!("unknown dispatch job {job_id:?}"))?;
                    let running = job.state == DispatchState::Running;
                    if running {
                        job.state = DispatchState::Cancelled;
                        job.finished_at_ms = Some(now_ms());
                    }
                    (job.pane_id, running)
                };
                if was_running {
                    if signal_only {
                        if let Some(pane) = self.panes.get_mut(&pane_id) {
                            let _ = pane.write_input(b"\x03");
                        }
                    } else {
                        self.remove_pane(pane_id);
                    }
                    // Task 3 wires status-file persistence and on_done notifications here.
                }
                self.dispatch
                    .get(&job_id)
                    .map(DispatchJob::to_json)
                    .ok_or_else(|| format!("unknown dispatch job {job_id:?}"))
            }
        }
    }

    fn validate_dispatch_job_runtime(&self, job: &DispatchJobSpec) -> Result<(), String> {
        if let Some(ref s) = job.session {
            validate_safe_name(s).map_err(|e| format!("invalid session {s:?}: {e}"))?;
        }
        if let Some(ref agent) = job.agent {
            validate_safe_name(agent).map_err(|e| format!("invalid agent {agent:?}: {e}"))?;
        }
        if let Some(ref wt) = job.worktree
            && let Some(ref branch) = wt.branch
            && branch.starts_with('-')
        {
            return Err(format!(
                "job {:?}: invalid worktree.branch {branch:?} (must not start with '-')",
                job.job_id
            ));
        }
        if self.dispatch.has_active(&job.job_id) {
            return Err(format!(
                "dispatch job {:?} is already running",
                job.job_id
            ));
        }
        if job.remote.is_none()
            && job.worktree.is_none()
            && let Some(ref cwd) = job.cwd
            && !Path::new(cwd).is_dir()
        {
            return Err(format!(
                "job {:?}: cwd {cwd:?} is not an existing directory",
                job.job_id
            ));
        }
        Ok(())
    }

    fn execute_dispatch_batch(&mut self, batch: DispatchBatchSpec) -> Result<JsonValue, String> {
        // Task 3/4 wires `[api] allow_dispatch_hooks` config here.
        batch.validate(false)?;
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
        let mut results: Vec<JsonValue> = Vec::new();
        let mut errors: Vec<JsonValue> = Vec::new();
        let mut any_focus = false;

        for job in &batch.jobs {
            match self.execute_one_dispatch_job(
                &batch_id,
                job,
                &orig_session,
                orig_focus,
                orig_layout_mode,
            ) {
                Ok((record, spawned_pane, wt_spec)) => {
                    if job.focus {
                        any_focus = true;
                    }
                    spawned_jobs.push(record.job_id.clone());
                    spawned_panes.push(spawned_pane);
                    if let Some(wt) = wt_spec {
                        created_worktrees.push(wt);
                    }
                    results.push(record.to_json());
                }
                Err(err) => {
                    if !batch.best_effort {
                        self.rollback_dispatch_batch(
                            spawned_jobs,
                            spawned_panes,
                            created_worktrees,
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

        if !any_focus {
            self.restore_session_and_focus(&orig_session, orig_focus);
        }

        Ok(JsonValue::obj([
            ("batch_id", JsonValue::String(batch_id)),
            ("best_effort", JsonValue::Bool(batch.best_effort)),
            ("jobs", JsonValue::Array(results)),
            ("errors", JsonValue::Array(errors)),
        ]))
    }

    fn execute_one_dispatch_job(
        &mut self,
        batch_id: &str,
        job: &DispatchJobSpec,
        orig_session: &str,
        orig_focus: Option<PaneId>,
        orig_layout_mode: WorkspaceLayoutMode,
    ) -> Result<(DispatchJob, SpawnedPane, Option<WorktreeSpec>), String> {
        self.validate_dispatch_job_runtime(job)?;
        let status_path = resolve_status_path(job)?;

        if let Some(ref target_session) = job.session
            && target_session != &self.config.history_session
        {
            self.switch_or_create_session(target_session)
                .map_err(|e| e.to_string())?;
        }
        let target_session = self.config.history_session.clone();

        let created_wt = if let Some(ref wt) = job.worktree {
            let start_dir = job
                .cwd
                .as_deref()
                .map(PathBuf::from)
                .unwrap_or_else(|| self.active_pane().resolve_cwd());
            let repo = match ops::repo_root(&start_dir) {
                Ok(r) => r,
                Err(e) => {
                    self.restore_session_and_focus(orig_session, orig_focus);
                    return Err(e.to_string());
                }
            };
            let mut spec = match WorktreeSpec::new(&repo, &wt.slug) {
                Ok(s) => s,
                Err(e) => {
                    self.restore_session_and_focus(orig_session, orig_focus);
                    return Err(e.to_string());
                }
            };
            if let Some(ref branch) = wt.branch {
                if branch.starts_with('-') {
                    self.restore_session_and_focus(orig_session, orig_focus);
                    return Err(format!(
                        "job {:?}: invalid worktree.branch {branch:?} (must not start with '-')",
                        job.job_id
                    ));
                }
                spec.branch = branch.clone();
            }
            if let Err(e) = spec.create() {
                self.restore_session_and_focus(orig_session, orig_focus);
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
                if let Some(wt) = created_wt {
                    let _ = wt.cleanup(true);
                }
                self.restore_session_and_focus(orig_session, orig_focus);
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
                }
                DispatchPlacement::Float => {
                    self.float_window_quiet(pane_id)?;
                }
                DispatchPlacement::Minimized => {
                    self.tray_minimize_quiet(pane_id)?;
                }
            }
            if job.remote.is_some() {
                if !self.model_only_panes() {
                    return Err(format!(
                        "job {:?}: remote dispatch is not yet implemented",
                        job.job_id
                    ));
                }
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
            self.remove_pane(pane_id);
            if let Some(wt) = created_wt {
                let _ = wt.cleanup(true);
            }
            self.layout_mode = orig_layout_mode;
            self.restore_session_and_focus(orig_session, orig_focus);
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
        self.dispatch.insert(job_record.clone());

        if !job.focus {
            self.restore_session_and_focus(orig_session, orig_focus);
        }

        Ok((
            job_record,
            SpawnedPane {
                session: target_session,
                pane_id,
            },
            created_wt,
        ))
    }

    fn rollback_dispatch_batch(
        &mut self,
        spawned_jobs: Vec<String>,
        spawned_panes: Vec<SpawnedPane>,
        created_worktrees: Vec<WorktreeSpec>,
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
            self.remove_pane(sp.pane_id);
        }
        for wt in created_worktrees.into_iter().rev() {
            let _ = wt.cleanup(true);
        }
        self.layout_mode = orig_layout_mode;
        self.restore_session_and_focus(orig_session, orig_focus);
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
mod tests {
    use super::*;
    use crate::wm::WindowManager;

    #[test]
    fn duplicate_active_job_id_is_rejected_and_batch_rolls_back_on_error() {
        let mut wm = WindowManager::new_headless(24, 80);
        let j1 = DispatchJobSpec {
            job_id: "b1".into(),
            kind: DispatchKind::Build,
            session: None,
            placement: DispatchPlacement::SplitV,
            cwd: None,
            title: Some("build-1".into()),
            command: Some("echo hi".into()),
            agent: None,
            prompt: None,
            env: Default::default(),
            worktree: None,
            remote: None,
            status_file: None,
            on_done: None,
            focus: false,
        };
        let res = wm
            .dispatch_apply(DispatchOp::Spawn(Box::new(j1.clone())))
            .unwrap();
        assert_eq!(res.get("job_id").and_then(JsonValue::as_str), Some("b1"));
        assert!(wm.dispatch_apply(DispatchOp::Spawn(Box::new(j1))).is_err());

        let before = wm.window_count();
        let bad_batch = DispatchBatchSpec {
            version: 1,
            batch_id: Some("batch-fail".into()),
            best_effort: false,
            jobs: vec![
                DispatchJobSpec {
                    job_id: "b2".into(),
                    cwd: None,
                    ..DispatchJobSpec::default_build("b2")
                },
                DispatchJobSpec {
                    job_id: "b3".into(),
                    cwd: Some("/nonexistent/bilterm/dispatch/dir".into()),
                    ..DispatchJobSpec::default_build("b3")
                },
            ],
        };
        assert!(wm.dispatch_apply(DispatchOp::Batch(bad_batch)).is_err());
        assert_eq!(
            wm.window_count(),
            before,
            "batch failure rolled back spawned panes"
        );
        assert!(wm.dispatch_job("b2").is_none());
    }

    #[test]
    fn placement_minimized_and_float_work_per_job() {
        let mut wm = WindowManager::new_headless(24, 80);
        wm.config_mut().tray.enabled = Some(true);
        let job = DispatchJobSpec {
            placement: DispatchPlacement::Minimized,
            ..DispatchJobSpec::default_build("min-1")
        };
        wm.dispatch_apply(DispatchOp::Spawn(Box::new(job))).unwrap();
        let pane_id = wm.dispatch_job("min-1").unwrap().pane_id;
        assert!(wm.is_minimized(pane_id));

        let float_job = DispatchJobSpec {
            placement: DispatchPlacement::Float,
            title: Some("float-win".into()),
            ..DispatchJobSpec::default_build("flt-1")
        };
        wm.dispatch_apply(DispatchOp::Spawn(Box::new(float_job)))
            .unwrap();
        let float_pane_id = wm.dispatch_job("flt-1").unwrap().pane_id;
        assert!(wm.is_floated(float_pane_id));
        assert_eq!(wm.pane(float_pane_id).unwrap().title(), "float-win");
    }

    #[test]
    fn mid_batch_worktree_failure_rolls_back_earlier_spawned_pane() {
        let mut wm = WindowManager::new_headless(24, 80);
        let before = wm.window_count();
        let non_git = std::env::temp_dir().join(format!(
            "bilterm-dispatch-nogit-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&non_git).unwrap();

        let batch = DispatchBatchSpec {
            version: 1,
            batch_id: Some("mid-fail".into()),
            best_effort: false,
            jobs: vec![
                DispatchJobSpec::default_build("ok-first"),
                DispatchJobSpec {
                    cwd: Some(non_git.to_string_lossy().into_owned()),
                    worktree: Some(crate::wm::dispatch::WorktreeTarget {
                        slug: "wt-fail".into(),
                        branch: Some("feat/ok".into()),
                    }),
                    ..DispatchJobSpec::default_build("wt-second")
                },
            ],
        };
        let err = wm.dispatch_apply(DispatchOp::Batch(batch)).unwrap_err();
        let _ = std::fs::remove_dir_all(&non_git);
        assert!(!err.is_empty());
        assert_eq!(wm.window_count(), before);
        assert!(wm.dispatch_job("ok-first").is_none());
        assert!(wm.dispatch_job("wt-second").is_none());
    }

    #[test]
    fn status_list_cancel_and_agent_prompt_queue_work() {
        let mut wm = WindowManager::new_headless(24, 80);
        let orig_pane = wm.active_pane_id();
        let agent_job = DispatchJobSpec {
            job_id: "ag-1".into(),
            kind: DispatchKind::Agent,
            agent: Some("claude".into()),
            prompt: Some("fix failing tests".into()),
            focus: false,
            ..DispatchJobSpec::default_build("ag-1")
        };
        wm.dispatch_apply(DispatchOp::Spawn(Box::new(agent_job)))
            .unwrap();
        assert_eq!(wm.active_pane_id(), orig_pane);

        let pane_id = wm.dispatch_job("ag-1").unwrap().pane_id;
        assert_eq!(wm.prompt_queue().items(pane_id), vec!["fix failing tests"]);

        let status = wm
            .dispatch_apply(DispatchOp::Status {
                job_id: "ag-1".into(),
            })
            .unwrap();
        assert_eq!(
            status.get("state").and_then(JsonValue::as_str),
            Some("running")
        );

        let list = wm.dispatch_apply(DispatchOp::List).unwrap();
        assert_eq!(
            list.get("jobs")
                .and_then(JsonValue::as_array)
                .map(<[JsonValue]>::len),
            Some(1)
        );

        let cancelled = wm
            .dispatch_apply(DispatchOp::Cancel {
                job_id: "ag-1".into(),
                signal_only: true,
            })
            .unwrap();
        assert_eq!(
            cancelled.get("state").and_then(JsonValue::as_str),
            Some("cancelled")
        );
        assert_eq!(
            wm.dispatch_job("ag-1").unwrap().state,
            DispatchState::Cancelled
        );
        assert!(wm.pane(pane_id).is_some(), "signal_only keeps pane alive");
    }

    #[test]
    fn action_dispatch_executes_via_window_manager_apply() {
        let mut wm = WindowManager::new_headless(24, 80);
        let action = crate::action::Action::Dispatch(DispatchOp::Spawn(Box::new(
            DispatchJobSpec::default_build("act-1"),
        )));
        wm.apply(action).unwrap();
        assert!(wm.dispatch_job("act-1").is_some());
        let data = wm.take_command_data().expect("command_data populated");
        assert!(data.contains("\"act-1\""));
    }

    #[test]
    fn rejects_leading_dash_worktree_branch_and_unsafe_session() {
        let mut wm = WindowManager::new_headless(24, 80);
        let bad_branch = DispatchJobSpec {
            worktree: Some(crate::wm::dispatch::WorktreeTarget {
                slug: "wt-dash".into(),
                branch: Some("--upload-pack=evil".into()),
            }),
            ..DispatchJobSpec::default_build("dash-1")
        };
        assert!(
            wm.dispatch_apply(DispatchOp::Spawn(Box::new(bad_branch)))
                .is_err()
        );

        let bad_session = DispatchJobSpec {
            session: Some("../escape".into()),
            ..DispatchJobSpec::default_build("sess-1")
        };
        assert!(
            wm.dispatch_apply(DispatchOp::Spawn(Box::new(bad_session)))
                .is_err()
        );
    }
}
