//! `:swarm` runtime ops (run/spawn/verify/diff/merge/clean): state and execution (Phase 69 wiring, SWARM-01..04).
//!
//! One implementation behind every surface: colon commands, RPC (`swarm.*`, reachable from
//! `bilterm ctl`) and `Action::Swarm` all lower to [`SwarmOp`] and run [`WindowManager::swarm_apply`].

use super::WindowManager;
use crate::api::json::JsonValue;
use crate::pane::PaneId;
use crate::swarm::heal::{HealDecision, HealLoop, HealPolicy, VerifyResult, run_verify};
use crate::swarm::{WaveTask, WorktreeSpec, ops};
use super::swarm_surface::SwarmOp;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::Duration;

pub const VERIFY_TIMEOUT: Duration = Duration::from_secs(300);

/// Per-window-manager swarm state.
#[derive(Default)]
pub struct SwarmState {
    repo: Option<PathBuf>,
    panes: BTreeMap<String, PaneId>,
    healers: BTreeMap<String, HealLoop>,
    pending: BTreeMap<String, Receiver<VerifyResult>>,
}

impl SwarmState {
    /// Forget panes, heal loops and pending verifies (plan loaded or cleared).
    pub fn reset(&mut self) {
        self.panes.clear();
        self.healers.clear();
        self.pending.clear();
    }

    /// Swarm node id owning `pane`, if any.
    pub fn node_for_pane(&self, pane: PaneId) -> Option<&str> {
        self.panes.iter().find(|(_, p)| **p == pane).map(|(id, _)| id.as_str())
    }

    /// Pane running swarm node `id`.
    pub fn pane_for(&self, id: &str) -> Option<PaneId> {
        self.panes.get(id).copied()
    }

    /// Self-heal retries consumed so far by node `id`.
    pub fn retries_for(&self, id: &str) -> u32 {
        self.healers.get(id).map_or(0, HealLoop::retries_used)
    }
}

impl std::fmt::Debug for SwarmState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SwarmState").field("repo", &self.repo).field("panes", &self.panes).finish()
    }
}

fn s(v: impl Into<String>) -> JsonValue {
    JsonValue::String(v.into())
}

fn strs(v: impl IntoIterator<Item = String>) -> JsonValue {
    JsonValue::Array(v.into_iter().map(JsonValue::String).collect())
}

/// What a swarm node looks like to the HUD (and its JSON).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SwarmNodeInfo {
    pub node: String,
    /// `pending|running|verifying|passed|failed`, or `adhoc` for `:swarm spawn` panes outside a plan.
    pub state: &'static str,
    pub wave: Option<usize>,
    pub retries: u32,
    pub slug: String,
}

impl WindowManager {
    /// Swarm node info for `pane`, or `None` when the pane belongs to no swarm node.
    pub fn swarm_node_info(&self, pane: PaneId) -> Option<SwarmNodeInfo> {
        let rt = &self.swarm_surface.runtime;
        let node = rt.node_for_pane(pane)?.to_string();
        let retries = rt.retries_for(&node);
        let Some(o) = self.swarm_surface.swarm.as_ref() else {
            return Some(SwarmNodeInfo { slug: node.clone(), node, state: "adhoc", wave: None, retries });
        };
        let Some(task) = o.plan().node(&node) else {
            return Some(SwarmNodeInfo { slug: node.clone(), node, state: "adhoc", wave: None, retries });
        };
        let state = o.scheduler().state(&node).map_or("unknown", |s| s.as_str());
        let wave = o.plan().waves().iter().position(|w| w.contains(&node));
        Some(SwarmNodeInfo { slug: task.worktree_slug().to_string(), node, state, wave, retries })
    }

    /// Executes one swarm op; the JSON result is shared by every surface.
    pub fn swarm_apply(&mut self, op: SwarmOp) -> Result<JsonValue, String> {
        self.swarm_poll();
        match op {
            SwarmOp::Load(_) | SwarmOp::Status | SwarmOp::Clear => Err("not a runtime swarm op".to_string()),
            SwarmOp::Run => self.swarm_run(),
            SwarmOp::Spawn { slug, agent, prompt } => {
                let task = WaveTask {
                    id: slug.clone(),
                    agent,
                    worktree: Some(slug.clone()),
                    prompt,
                    verify_cmd: None,
                    depends_on: vec![],
                    max_retries: None,
                };
                let repo = self.swarm_repo()?;
                let pane = self.swarm_spawn_node(&repo, &task)?;
                Ok(JsonValue::obj([("slug", s(slug)), ("pane_id", JsonValue::Number(pane as i64))]))
            }
            SwarmOp::Verify(id) => self.swarm_verify(&id),
            SwarmOp::Diff(slug) => {
                let repo = self.swarm_repo()?;
                let d = ops::diff_stat(&repo, &slug).map_err(|e| e.to_string())?;
                Ok(JsonValue::obj([
                    ("slug", s(slug)),
                    ("files_changed", JsonValue::Number(d.files_changed as i64)),
                    ("insertions", JsonValue::Number(d.insertions as i64)),
                    ("deletions", JsonValue::Number(d.deletions as i64)),
                    (
                        "files",
                        JsonValue::Array(
                            d.files
                                .iter()
                                .map(|f| {
                                    JsonValue::obj([
                                        ("path", s(f.path.clone())),
                                        ("changes", JsonValue::Number(f.changes as i64)),
                                        ("binary", JsonValue::Bool(f.binary)),
                                    ])
                                })
                                .collect(),
                        ),
                    ),
                ]))
            }
            SwarmOp::Merge { slug, squash } => {
                let repo = self.swarm_repo()?;
                ops::merge(&repo, &slug, squash).map_err(|e| e.to_string())?;
                Ok(JsonValue::obj([("slug", s(slug)), ("merged", JsonValue::Bool(true)), ("squash", JsonValue::Bool(squash))]))
            }
            SwarmOp::Clean { slug, force } => {
                let repo = self.swarm_repo()?;
                ops::clean(&repo, &slug, force).map_err(|e| e.to_string())?;
                Ok(JsonValue::obj([("slug", s(slug)), ("cleaned", JsonValue::Bool(true))]))
            }
        }
    }

    fn swarm_repo(&mut self) -> Result<PathBuf, String> {
        if let Some(r) = &self.swarm_surface.runtime.repo {
            return Ok(r.clone());
        }
        let cwd = self.active_pane().resolve_cwd();
        let root = ops::repo_root(&cwd).map_err(|e| e.to_string())?;
        self.swarm_surface.runtime.repo = Some(root.clone());
        Ok(root)
    }

    fn swarm_run(&mut self) -> Result<JsonValue, String> {
        let repo = self.swarm_repo()?;
        let tasks = self.swarm_surface.swarm.as_mut().ok_or("no plan loaded (use :swarm load <plan.toml>)")?.start_ready().map_err(|e| e.to_string())?;
        let mut started = Vec::new();
        let mut failed = Vec::new();
        for t in tasks {
            match self.swarm_spawn_node(&repo, &t) {
                Ok(pane) => {
                    self.swarm_surface.runtime.panes.insert(t.id.clone(), pane);
                    started.push(t.id);
                }
                Err(e) => {
                    if let Some(o) = self.swarm_surface.swarm.as_mut() {
                        let _ = o.fail(&t.id);
                    }
                    failed.push(format!("{}: {e}", t.id));
                }
            }
        }
        Ok(JsonValue::obj([("started", strs(started)), ("failed", strs(failed))]))
    }

    /// SWARM-01: worktree -> pane rooted in it -> agent -> queued prompt; reverse rollback on failure.
    fn swarm_spawn_node(&mut self, repo: &Path, t: &WaveTask) -> Result<PaneId, String> {
        let spec = WorktreeSpec::new(repo, t.worktree_slug()).map_err(|e| e.to_string())?;
        crate::secure_fs::validate_safe_name(&t.agent).map_err(|e| format!("agent: {e}"))?;
        spec.create().map_err(|e| e.to_string())?;
        let target = self.active_pane_id();
        let pane = match self.split_focused_in(crate::wm::SplitDirection::Vertical, Some(spec.path.clone())) {
            Ok(p) => p,
            Err(e) => {
                let _ = spec.cleanup(true);
                return Err(e.to_string());
            }
        };
        let launched = self.pane_mut(pane).ok_or("pane vanished").map(|p| p.inject_prompt(&t.agent));
        let queued = if t.prompt.is_empty() { Ok(0) } else { self.prompt_queue_mut().enqueue(pane, t.prompt.clone()).map_err(|e| format!("{e:?}")) };
        if !matches!(launched, Ok(Ok(_))) || queued.is_err() {
            self.remove_pane(pane);
            let _ = spec.cleanup(true);
            self.focus_and_raise(target);
            return Err(match (launched, queued) {
                (Ok(Err(e)), _) => e.to_string(),
                (Err(e), _) => e.to_string(),
                (_, Err(e)) => e,
                _ => "launch failed".into(),
            });
        }
        self.swarm_surface.runtime.panes.insert(t.id.clone(), pane);
        Ok(pane)
    }

    fn swarm_verify(&mut self, id: &str) -> Result<JsonValue, String> {
        let repo = self.swarm_repo()?;
        let orch = self.swarm_surface.swarm.as_mut().ok_or("no plan loaded")?;
        let task = orch.plan().node(id).cloned().ok_or_else(|| format!("unknown node '{id}'"))?;
        let retries = orch.plan().retries_for(id);
        let Some(cmd) = task.verify_cmd.clone() else {
            orch.pass(id).map_err(|e| e.to_string())?;
            return Ok(JsonValue::obj([("node", s(id)), ("state", s("passed"))]));
        };
        orch.begin_verify(id).map_err(|e| e.to_string())?;
        let spec = WorktreeSpec::new(&repo, task.worktree_slug()).map_err(|e| e.to_string())?;
        let (tx, rx) = channel();
        let c = cmd.clone();
        std::thread::spawn(move || {
            let r = run_verify(&c, &spec.path, VERIFY_TIMEOUT)
                .unwrap_or_else(|e| VerifyResult { exit_code: -1, output: e, timed_out: false });
            let _ = tx.send(r);
        });
        self.swarm_surface.runtime.pending.insert(id.to_string(), rx);
        self.swarm_surface.runtime.healers.entry(id.to_string()).or_insert_with(|| HealLoop::new(HealPolicy::new(retries)));
        Ok(JsonValue::obj([("node", s(id)), ("state", s("verifying")), ("cmd", s(cmd))]))
    }

    /// Applies finished background verifications (pass, self-heal retry, or fail). Cheap; no polling thread.
    pub fn swarm_poll(&mut self) {
        let ids: Vec<String> = self.swarm_surface.runtime.pending.keys().cloned().collect();
        for id in ids {
            let res = match self.swarm_surface.runtime.pending[&id].try_recv() {
                Ok(r) => r,
                Err(TryRecvError::Empty) => continue,
                Err(TryRecvError::Disconnected) => VerifyResult { exit_code: -1, output: "verify thread died".into(), timed_out: false },
            };
            self.swarm_surface.runtime.pending.remove(&id);
            let Some(orch) = self.swarm_surface.swarm.as_mut() else { continue };
            if res.exit_code == 0 && !res.timed_out {
                let _ = orch.pass(&id);
                continue;
            }
            let cmd = orch.plan().node(&id).and_then(|n| n.verify_cmd.clone()).unwrap_or_default();
            let decision = self.swarm_surface.runtime.healers.get_mut(&id).map(|h| h.on_failure(&cmd, res.exit_code, &res.output));
            match decision {
                Some(HealDecision::Retry { prompt, .. }) => {
                    // A background retry has no live request or echo waiver. Check the
                    // destination now, even if the verify started on an unlocked pane.
                    let delivered = self.swarm_surface.runtime.pane_for(&id)
                        .and_then(|p| self.panes.get_mut(&p))
                        .is_some_and(|pane| {
                            pane.injection_check(false).is_ok() && pane.inject_prompt(&prompt).is_ok()
                        });
                    if delivered {
                        let _ = orch.retry(&id);
                    } else {
                        let _ = orch.fail(&id);
                    }
                }
                _ => {
                    let _ = orch.fail(&id);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::swarm::{SwarmOrchestrator, SwarmPlan};

    #[test]
    fn retry_checks_the_pane_when_verification_finishes() {
        for protection in ["password", "read-only", "none"] {
            let mut wm = WindowManager::new_headless(24, 80);
            let pane = wm.active_pane_id();
            let plan = SwarmPlan::parse("[[node]]\nid = 'job'\nprompt = 'work'\nverify_cmd = 'check'").unwrap();
            let mut orch = SwarmOrchestrator::new(plan);
            orch.start_ready().unwrap();
            orch.begin_verify("job").unwrap();
            wm.swarm_surface.swarm = Some(orch);
            let rt = &mut wm.swarm_surface.runtime;
            rt.panes.insert("job".into(), pane);
            rt.healers.insert("job".into(), HealLoop::new(HealPolicy::new(1)));
            let (tx, rx) = channel();
            rt.pending.insert("job".into(), rx);

            match protection {
                "password" => {
                    let pane = wm.active_pane_mut();
                    pane.process_pty_output(b"\r\n[sudo] password for someone:");
                    pane.line_discipline_mut().echo_enabled = false;
                    assert!(pane.is_injection_password_locked());
                }
                "read-only" => wm.active_pane_mut().set_read_only(true),
                _ => {}
            }
            tx.send(VerifyResult { exit_code: 1, output: "failed".into(), timed_out: false }).unwrap();
            wm.swarm_poll();

            let delivered = protection == "none";
            assert_eq!(!wm.active_pane().last_pty_write().is_empty(), delivered, "{protection}");
            assert_eq!(wm.swarm_node_info(pane).unwrap().state, if delivered { "running" } else { "failed" });
        }
    }
}
