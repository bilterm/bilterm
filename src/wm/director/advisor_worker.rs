//! Bounded, debounced headless `[director] advisor_cmd` subprocess worker (Spec 3 Path B).
//!
//! Security invariants (`SEC-R01..04`):
//! - Never runs on `password_locked` (`!ECHO`) bundles.
//! - Passes `AdviceBundle` JSON on stdin only (never CLI argv).
//! - Unix: spawns with `process_group(0)` and sends `SIGKILL` to `-pgid` on timeout BEFORE reap.
//! - Caps stdout/stderr reads to `MAX_ADVISOR_OUTPUT_BYTES` (256 KiB).

use std::collections::HashMap;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;
use tokio::sync::{mpsc, Semaphore};

use crate::action::Action;
use crate::config::DirectorConfig;
use crate::wm::WindowManager;

use super::advisor::{build_advice_bundle, parse_advisor_response, AdviceBundle};
use super::op::DirectorOp;
use super::{AdviceProposal, PaneTargetKey};

pub const MAX_ADVISOR_OUTPUT_BYTES: usize = 256 * 1024;
const JOB_QUEUE_CAPACITY: usize = 64;
const OUTCOME_QUEUE_CAPACITY: usize = 64;

pub struct AdvisorJob {
    pub target: PaneTargetKey,
    pub bundle: AdviceBundle,
}

pub struct AdvisorOutcome {
    pub target: PaneTargetKey,
    pub prompt_hash: u64,
    pub result: Result<Vec<AdviceProposal>, String>,
}

pub struct AdvisorWorker {
    tx: mpsc::Sender<AdvisorJob>,
    rx: mpsc::Receiver<AdvisorOutcome>,
}

#[cfg(unix)]
fn kill_process_group(pgid: Option<u32>) {
    if let Some(pid) = pgid.and_then(|p| i32::try_from(p).ok()).filter(|&p| p > 1) {
        // SAFETY: child leads its own group via `process_group(0)`, and caller only invokes this
        // while `leader_reaped` is false (before `wait()` reaps the leader), so the kernel cannot
        // have reused `pid` for an unrelated process group.
        unsafe { libc::kill(-pid, libc::SIGKILL) };
    }
}

#[cfg(not(unix))]
fn kill_process_group(_pgid: Option<u32>) {}

struct ProcessGroupGuard {
    pgid: Option<u32>,
    leader_reaped: Arc<AtomicBool>,
}

impl Drop for ProcessGroupGuard {
    fn drop(&mut self) {
        if !self.leader_reaped.load(Ordering::Acquire) {
            kill_process_group(self.pgid);
        }
    }
}

async fn read_capped<R: AsyncRead + Unpin>(reader: Option<R>, limit: usize) -> Result<Vec<u8>, String> {
    let Some(r) = reader else {
        return Ok(Vec::new());
    };
    let mut buf = Vec::new();
    r.take((limit + 1) as u64)
        .read_to_end(&mut buf)
        .await
        .map_err(|e| format!("advisor read failed: {e}"))?;
    if buf.len() > limit {
        return Err(format!("advisor output exceeds {limit} bytes"));
    }
    Ok(buf)
}

fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// Runs one headless advisor subprocess invocation with stdin JSON, bounded output, and timeout PGID kill.
pub async fn run_advisor_cmd(
    cmd: &[String],
    bundle: &AdviceBundle,
    timeout: Duration,
    default_source: &str,
) -> Result<Vec<AdviceProposal>, String> {
    if bundle.password_locked {
        return Err("refusing to dispatch !ECHO password_locked bundle to advisor_cmd".to_string());
    }
    let (exe, args) = cmd
        .split_first()
        .filter(|(e, _)| !e.trim().is_empty())
        .ok_or_else(|| "director.advisor_cmd is empty".to_string())?;
    let payload = serde_json::to_vec(bundle)
        .map_err(|e| format!("failed to encode AdviceBundle: {e}"))?;

    let mut command = Command::new(exe);
    command
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    command.process_group(0);

    let mut child = command
        .spawn()
        .map_err(|e| format!("failed to spawn advisor_cmd '{exe}': {e}"))?;
    let pgid = child.id();
    let mut stdin = child.stdin.take();
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let leader_reaped = Arc::new(AtomicBool::new(false));
    // Declared after `child` so `Drop` kills `-pgid` before `child` drops on task abort.
    let _pg_guard = ProcessGroupGuard {
        pgid,
        leader_reaped: leader_reaped.clone(),
    };

    let run = async {
        // Drive stdin write concurrently with stdout/stderr reads to prevent pipe-buffer deadlocks.
        let write_stdin = async {
            if let Some(mut s) = stdin.take() {
                let _ = s.write_all(&payload).await;
                let _ = s.flush().await;
                // Dropping `s` sends EOF so stdin-reading advisors finish reading immediately.
            }
        };
        let wait_child = async {
            let status = child.wait().await;
            if status.is_ok() {
                leader_reaped.store(true, Ordering::Release);
            }
            status
        };
        let ((), out_res, err_res, status_res) = tokio::join!(
            write_stdin,
            read_capped(stdout, MAX_ADVISOR_OUTPUT_BYTES),
            read_capped(stderr, MAX_ADVISOR_OUTPUT_BYTES),
            wait_child,
        );
        let status = status_res.map_err(|e| format!("advisor wait failed: {e}"))?;
        let out = out_res?;
        let err = err_res?;
        if !status.success() {
            let scrubbed = crate::pane::redact::scrub_text(&String::from_utf8_lossy(&err));
            let snippet: String = scrubbed
                .chars()
                .filter(|c| !c.is_control())
                .take(160)
                .collect();
            return Err(format!("advisor exited with {status}: {snippet}"));
        }
        parse_advisor_response(&out, default_source, now_epoch_ms())
    };

    match tokio::time::timeout(timeout, run).await {
        Ok(res) => res,
        Err(_) => {
            if !leader_reaped.load(Ordering::Acquire) {
                // Signal the entire process group BEFORE reaping the leader.
                kill_process_group(pgid);
                #[cfg(not(unix))]
                let _ = child.kill().await;
                if child.wait().await.is_ok() {
                    leader_reaped.store(true, Ordering::Release);
                }
            }
            Err(format!("advisor timed out after {}s", timeout.as_secs()))
        }
    }
}

impl AdvisorWorker {
    /// Spawns the background debounced worker if `config.advisor_cmd` is non-empty.
    pub fn spawn(config: &DirectorConfig) -> Option<Self> {
        if config.advisor_cmd.is_empty() || config.validate().is_err() {
            return None;
        }
        let cmd = config.advisor_cmd.clone();
        let source = config.advisor_source_label().unwrap_or_else(|| "cmd:advisor".to_string());
        let debounce = Duration::from_millis(config.advisor_debounce_ms);
        let timeout = Duration::from_secs(config.advisor_timeout_secs);
        let permits = Arc::new(Semaphore::new(config.max_concurrent_advisor));
        let (tx, mut rx) = mpsc::channel::<AdvisorJob>(JOB_QUEUE_CAPACITY);
        let (out_tx, out_rx) = mpsc::channel::<AdvisorOutcome>(OUTCOME_QUEUE_CAPACITY);

        tokio::spawn(async move {
            let mut pending: HashMap<PaneTargetKey, tokio::task::AbortHandle> = HashMap::new();
            while let Some(job) = rx.recv().await {
                pending.retain(|_, h| !h.is_finished());
                if job.bundle.password_locked {
                    continue;
                }
                if let Some(prev) = pending.remove(&job.target) {
                    prev.abort();
                }
                let cmd = cmd.clone();
                let source = source.clone();
                let permits = permits.clone();
                let out_tx = out_tx.clone();
                let target_key = job.target.clone();
                let handle = tokio::spawn(async move {
                    if !debounce.is_zero() {
                        tokio::time::sleep(debounce).await;
                    }
                    let Ok(_permit) = permits.acquire_owned().await else {
                        return;
                    };
                    let hash = job.bundle.prompt_hash;
                    let result = run_advisor_cmd(&cmd, &job.bundle, timeout, &source).await;
                    let _ = out_tx
                        .send(AdvisorOutcome {
                            target: job.target,
                            prompt_hash: hash,
                            result,
                        })
                        .await;
                })
                .abort_handle();
                pending.insert(target_key, handle);
            }
            for (_, handle) in pending.drain() {
                handle.abort();
            }
        });

        Some(Self { tx, rx: out_rx })
    }

    /// Non-blocking enqueue; returns `false` if the bounded queue is full or the worker stopped.
    pub fn enqueue(&self, job: AdvisorJob) -> bool {
        if job.bundle.password_locked {
            return false;
        }
        self.tx.try_send(job).is_ok()
    }

    /// Non-blocking poll for completed advisor outcomes.
    pub fn try_recv(&mut self) -> Option<AdvisorOutcome> {
        self.rx.try_recv().ok()
    }
}

/// Drains queued `DirectorState` advice requests and submits redacted bundles to `worker`.
pub fn pump_advisor_requests(wm: &mut WindowManager, worker: &AdvisorWorker) {
    let targets = wm.director_mut().take_advice_requests();
    for target in targets {
        let Some(snap) = wm.director().snapshots().get(&target) else {
            continue;
        };
        let ctx = wm.director_recent_context(&target);
        let precedents = wm.director().advice_precedents_for(snap, ctx.cwd.as_deref());
        if let Some(bundle) = build_advice_bundle(snap, ctx, precedents) {
            let _ = worker.enqueue(AdvisorJob { target, bundle });
        }
    }
}

/// Applies completed advisor outcomes through `WindowManager::apply(Action::Director(..))`.
pub fn drain_advisor_outcomes(wm: &mut WindowManager, worker: &mut AdvisorWorker) {
    while let Some(outcome) = worker.try_recv() {
        match outcome.result {
            Ok(proposals) => {
                let _ = wm.apply(Action::Director(DirectorOp::SetAdvice {
                    target: outcome.target,
                    prompt_hash: outcome.prompt_hash,
                    proposals,
                }));
            }
            Err(err) => {
                tracing::debug!(error = %err, "director advisor_cmd failed");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wm::director::advisor::{AdviceRecentContext, AdviceTarget};
    use crate::wm::director::{AdviceAction, RiskClass};

    fn test_bundle(password_locked: bool) -> AdviceBundle {
        AdviceBundle {
            bundle_version: 1,
            target: AdviceTarget {
                origin: "local".to_string(),
                session: "s1".to_string(),
                pane_id: 4,
                coords: "D:(1,0,0,4)".to_string(),
            },
            tool_id: Some("claude".to_string()),
            blocker_kind: "ToolApproval".to_string(),
            password_locked,
            read_only: false,
            prompt_hash: 777,
            prompt_tail: vec!["Allow edit?".to_string()],
            parsed_choices: Vec::new(),
            recent_context: AdviceRecentContext::default(),
            precedents: Vec::new(),
        }
    }

    #[tokio::test]
    async fn skips_password_locked_and_parses_mock_advisor_stdin_stdout() {
        let locked = test_bundle(true);
        let cmd = vec!["sh".to_string(), "-c".to_string(), "exit 99".to_string()];
        let err = run_advisor_cmd(&cmd, &locked, Duration::from_secs(2), "cmd:sh")
            .await
            .unwrap_err();
        assert!(err.contains("!ECHO"));

        #[cfg(unix)]
        {
            let dir = tempfile::tempdir().unwrap();
            let marker = dir.path().join("stdin.json");
            let script = format!(
                "cat > '{}' && printf '%s' '{{\"proposals\":[{{\"id\":\"p1\",\"rank\":1,\"action\":{{\"send_choice\":\"1\"}},\"payload\":\"1\",\"confidence\":0.9,\"risk_class\":\"safe_read\",\"rationale\":\"ok\",\"source\":\"\",\"created_at_ms\":100}}]}}'",
                marker.display()
            );
            let cmd = vec!["sh".to_string(), "-c".to_string(), script];
            let proposals = run_advisor_cmd(&cmd, &test_bundle(false), Duration::from_secs(5), "cmd:mock")
                .await
                .unwrap();
            assert_eq!(proposals.len(), 1);
            assert_eq!(proposals[0].action, AdviceAction::SendChoice("1".to_string()));
            assert_eq!(proposals[0].risk_class, RiskClass::SafeRead);
            assert_eq!(proposals[0].source, "cmd:mock");
            let sent: serde_json::Value =
                serde_json::from_slice(&std::fs::read(&marker).unwrap()).unwrap();
            assert_eq!(sent["bundle_version"], 1);
            assert_eq!(sent["prompt_hash"], 777);
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn kills_process_group_on_timeout() {
        let dir = tempfile::tempdir().unwrap();
        let pid_file = dir.path().join("child.pid");
        let script = format!("sleep 30 & echo $! > '{}' && wait", pid_file.display());
        let cmd = vec!["sh".to_string(), "-c".to_string(), script];
        let err = run_advisor_cmd(&cmd, &test_bundle(false), Duration::from_millis(250), "cmd:slow")
            .await
            .unwrap_err();
        assert!(err.contains("timed out"), "unexpected error: {err}");
        if let Ok(raw_pid) = std::fs::read_to_string(&pid_file)
            && let Ok(pid) = raw_pid.trim().parse::<i32>()
        {
            tokio::time::sleep(Duration::from_millis(100)).await;
            // SAFETY: signal 0 only probes existence.
            let alive = unsafe { libc::kill(pid, 0) } == 0;
            assert!(!alive, "descendant pid {pid} survived PGID SIGKILL");
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn kills_process_group_on_task_abort_and_scrubs_stderr() {
        let dir = tempfile::tempdir().unwrap();
        let pid_file = dir.path().join("abort_child.pid");
        let script = format!("sleep 30 & echo $! > '{}' && wait", pid_file.display());
        let cmd = vec!["sh".to_string(), "-c".to_string(), script];
        let bundle = test_bundle(false);
        let task = tokio::spawn(async move {
            run_advisor_cmd(&cmd, &bundle, Duration::from_secs(30), "cmd:abort").await
        });

        let wait_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        let pid = loop {
            if let Ok(raw) = std::fs::read_to_string(&pid_file)
                && let Ok(p) = raw.trim().parse::<i32>()
            {
                break p;
            }
            assert!(
                tokio::time::Instant::now() < wait_deadline,
                "timed out waiting for spawned grandchild pid file"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        };
        // SAFETY: signal 0 only probes existence.
        assert_eq!(unsafe { libc::kill(pid, 0) }, 0, "expected grandchild to be running");

        task.abort();
        let join_err = task.await.unwrap_err();
        assert!(join_err.is_cancelled());

        let reap_deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        loop {
            // SAFETY: signal 0 only probes existence.
            if unsafe { libc::kill(pid, 0) } != 0 {
                break;
            }
            assert!(
                tokio::time::Instant::now() < reap_deadline,
                "descendant pid {pid} survived task abort"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }

        let err_cmd = vec![
            "sh".to_string(),
            "-c".to_string(),
            "echo API_KEY=hunter2secret123 >&2; exit 2".to_string(),
        ];
        let err = run_advisor_cmd(&err_cmd, &test_bundle(false), Duration::from_secs(5), "cmd:err")
            .await
            .unwrap_err();
        assert!(!err.contains("hunter2secret123"), "secret leaked in stderr error: {err}");
        assert!(err.contains("[redacted]"), "expected redaction in stderr error: {err}");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn caps_oversized_stdout() {
        let cmd = vec![
            "sh".to_string(),
            "-c".to_string(),
            format!("head -c {} /dev/zero", MAX_ADVISOR_OUTPUT_BYTES + 1024),
        ];
        let err = run_advisor_cmd(&cmd, &test_bundle(false), Duration::from_secs(5), "cmd:big")
            .await
            .unwrap_err();
        assert!(err.contains("exceeds"), "unexpected error: {err}");
    }

    #[tokio::test]
    async fn worker_spawn_rejects_empty_and_skips_password_locked_enqueue() {
        assert!(AdvisorWorker::spawn(&DirectorConfig::default()).is_none());

        #[cfg(unix)]
        {
            let cfg = DirectorConfig {
                advisor_cmd: vec![
                    "sh".to_string(),
                    "-c".to_string(),
                    "cat >/dev/null && printf '{\"proposals\":[]}'".to_string(),
                ],
                advisor_debounce_ms: 0,
                ..Default::default()
            };
            let mut worker = AdvisorWorker::spawn(&cfg).expect("worker");
            let target: PaneTargetKey = ("local".to_string(), "s1".to_string(), 4);
            assert!(!worker.enqueue(AdvisorJob {
                target: target.clone(),
                bundle: test_bundle(true),
            }));
            assert!(worker.enqueue(AdvisorJob {
                target: target.clone(),
                bundle: test_bundle(false),
            }));

            let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
            let outcome = loop {
                if let Some(o) = worker.try_recv() {
                    break o;
                }
                assert!(
                    tokio::time::Instant::now() < deadline,
                    "timed out waiting for AdvisorOutcome"
                );
                tokio::time::sleep(Duration::from_millis(10)).await;
            };
            assert_eq!(outcome.target, target);
            assert_eq!(outcome.prompt_hash, 777);
            assert!(outcome.result.unwrap().is_empty());
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn pump_sends_learned_precedents_in_the_bundle() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("stdin.json");
        let cfg = DirectorConfig {
            advisor_cmd: vec![
                "sh".to_string(),
                "-c".to_string(),
                format!("cat > '{}' && printf '{{\"proposals\":[]}}'", marker.display()),
            ],
            advisor_debounce_ms: 0,
            ..Default::default()
        };
        let mut worker = AdvisorWorker::spawn(&cfg).expect("worker");

        let mut wm = WindowManager::new_headless(24, 80);
        let id = wm.active_pane_id();
        let key: PaneTargetKey = ("local".to_string(), wm.config().history_session.clone(), id);
        wm.pane_mut(id)
            .unwrap()
            .process_pty_output(b"Do you want to proceed? [y/N]\r\n");
        wm.refresh_director_snapshots(true);
        let mut snap = wm.director().snapshots().get(&key).unwrap().clone();
        snap.tool_id = Some("claude".to_string());
        for t in 1..=3 {
            wm.director_mut().record_decision(&snap, None, "choice:y", Some(true), "human:console", t);
        }
        assert!(wm.director_mut().request_advice(&key).unwrap());

        pump_advisor_requests(&mut wm, &worker);

        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while worker.try_recv().is_none() {
            assert!(tokio::time::Instant::now() < deadline, "timed out waiting for AdvisorOutcome");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let sent: serde_json::Value = serde_json::from_slice(&std::fs::read(&marker).unwrap()).unwrap();
        let precedents = sent["precedents"].as_array().expect("precedents array");
        assert_eq!(precedents.len(), 1, "{sent}");
        assert_eq!(precedents[0]["action"], serde_json::json!({ "send_choice": "y" }));
        assert_eq!(precedents[0]["tool_id"], "claude");
        assert!(precedents[0]["rationale"].as_str().unwrap().contains("3/3"), "{sent}");
    }
}
