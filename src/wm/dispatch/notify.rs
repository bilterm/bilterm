//! Dispatch job completion tracking, atomic `0600` status files, `DispatchCompleted` events,
//! loopback-only HTTP webhooks, and `allow_dispatch_hooks`-gated shell hooks.

use std::io::{Read, Write};
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::api::playbook::AutomationEvent;
use crate::pane::PaneId;
use crate::secure_fs::{
    create_private_dir_all, private_dir_in, private_runtime_dir, validate_safe_name,
    write_private_file,
};
use crate::vt::Osc133Phase;
use crate::wm::WindowManager;
use crate::wm::agent_state::AgentState;

use super::{DispatchJob, DispatchKind, DispatchState, validate_loopback_webhook};

const WEBHOOK_TIMEOUT: Duration = Duration::from_secs(5);
const HOOK_TIMEOUT: Duration = Duration::from_secs(5);
const HOOK_POLL_INTERVAL: Duration = Duration::from_millis(10);
const MAX_WEBHOOK_RESP_BYTES: usize = 512;

fn completion_event(job: &DispatchJob) -> AutomationEvent {
    AutomationEvent::DispatchCompleted {
        job_id: job.job_id.clone(),
        batch_id: job.batch_id.clone(),
        pane_id: job.pane_id,
        pane_key: job.pane_key.clone(),
        state: job.state.as_str().to_string(),
        exit_code: job.exit_code,
    }
}

/// Validates that `job.status_path` has a safe `.json` filename and writes it atomically (`0600`)
/// under `<private_runtime_dir>/dispatch/`.
pub fn write_dispatch_status_file(job: &DispatchJob) -> Result<PathBuf, String> {
    let raw_name = job
        .status_path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| format!("dispatch job {:?} has invalid status_path", job.job_id))?;
    let stem = raw_name.strip_suffix(".json").unwrap_or(raw_name);
    validate_safe_name(stem)
        .map_err(|e| format!("invalid dispatch status file name {raw_name:?}: {e}"))?;
    let base = private_runtime_dir()
        .map_err(|e| format!("failed to resolve private runtime dir: {e}"))?;
    let dir = private_dir_in(&base, "dispatch").map_err(|e| {
        format!(
            "failed to create private dispatch dir under {}: {e}",
            base.display()
        )
    })?;
    let target = dir.join(format!("{stem}.json"));
    write_dispatch_status_file_at(job, &target)
}

/// Writes `job`'s serialized JSON record atomically with mode `0600` at `path`.
pub fn write_dispatch_status_file_at(job: &DispatchJob, path: &Path) -> Result<PathBuf, String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
        && !parent.exists()
    {
        create_private_dir_all(parent)
            .map_err(|e| format!("failed to create status parent dir {}: {e}", parent.display()))?;
    }
    let payload = job.to_json().to_json_string();
    write_private_file(path, payload.as_bytes())
        .map_err(|e| format!("failed to write dispatch status file {}: {e}", path.display()))?;
    Ok(path.to_path_buf())
}

/// Re-validates a loopback HTTP URL and parses it into `(SocketAddr, Host, path_and_query)`
/// without performing any DNS resolution.
fn parse_loopback_target(url: &str) -> Result<(SocketAddr, String, String), String> {
    validate_loopback_webhook(url)?;
    let rest = url
        .strip_prefix("http://")
        .ok_or_else(|| "webhook URL must start with http://".to_string())?;
    let no_frag = rest.split('#').next().unwrap_or(rest);
    let (authority, path_part) = match no_frag.find(['/', '?']) {
        Some(idx) => (&no_frag[..idx], &no_frag[idx..]),
        None => (no_frag, "/"),
    };
    let target = if path_part.is_empty() {
        "/".to_string()
    } else if path_part.starts_with('?') {
        format!("/{path_part}")
    } else {
        path_part.to_string()
    };
    let (ip, port_str) = if let Some(p) = authority.strip_prefix("127.0.0.1:") {
        (std::net::IpAddr::V4(Ipv4Addr::LOCALHOST), p)
    } else if let Some(p) = authority.strip_prefix("[::1]:") {
        (std::net::IpAddr::V6(Ipv6Addr::LOCALHOST), p)
    } else {
        return Err(format!("non-loopback webhook authority {authority:?}"));
    };
    let port: u16 = port_str
        .parse()
        .map_err(|_| format!("invalid webhook port {port_str:?}"))?;
    Ok((SocketAddr::new(ip, port), authority.to_string(), target))
}

/// Sends an HTTP/1.1 `POST` of JSON `body` to a validated loopback webhook URL with 5s timeouts.
pub fn post_loopback_webhook(url: &str, body: &[u8]) -> Result<(), String> {
    let (addr, host, target) = parse_loopback_target(url)?;
    let mut stream = TcpStream::connect_timeout(&addr, WEBHOOK_TIMEOUT)
        .map_err(|e| format!("webhook connect {addr} failed: {e}"))?;
    stream
        .set_read_timeout(Some(WEBHOOK_TIMEOUT))
        .map_err(|e| format!("webhook set_read_timeout failed: {e}"))?;
    stream
        .set_write_timeout(Some(WEBHOOK_TIMEOUT))
        .map_err(|e| format!("webhook set_write_timeout failed: {e}"))?;

    let header = format!(
        "POST {target} HTTP/1.1\r\nHost: {host}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let mut request = Vec::with_capacity(header.len() + body.len());
    request.extend_from_slice(header.as_bytes());
    request.extend_from_slice(body);
    stream
        .write_all(&request)
        .and_then(|()| stream.flush())
        .map_err(|e| format!("webhook write failed: {e}"))?;

    let mut buf = [0u8; MAX_WEBHOOK_RESP_BYTES];
    let mut len = 0usize;
    while len < MAX_WEBHOOK_RESP_BYTES {
        match stream.read(&mut buf[len..]) {
            Ok(0) => break,
            Ok(n) => {
                len += n;
                if buf[..len].contains(&b'\n') {
                    break;
                }
            }
            Err(ref e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(format!("webhook read failed: {e}")),
        }
    }
    if len == 0 {
        return Err("webhook closed connection without HTTP response".to_string());
    }
    let head = String::from_utf8_lossy(&buf[..len]);
    let status_line = head.lines().next().unwrap_or("");
    let code = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .ok_or_else(|| format!("malformed webhook HTTP status line: {status_line:?}"))?;
    if !(200..=299).contains(&code) {
        return Err(format!("webhook returned HTTP {code}"));
    }
    Ok(())
}

/// Runs a completion shell hook command strictly when `allow_hooks` is `true`, passing job
/// metadata exclusively via `BILTERM_*` environment variables with a 5s wall-clock cap.
pub fn run_dispatch_hook(cmd: &str, job: &DispatchJob, allow_hooks: bool) -> Result<(), String> {
    run_dispatch_hook_with_timeout(cmd, job, allow_hooks, HOOK_TIMEOUT)
}

fn run_dispatch_hook_with_timeout(
    cmd: &str,
    job: &DispatchJob,
    allow_hooks: bool,
    timeout: Duration,
) -> Result<(), String> {
    if !allow_hooks {
        return Err(
            "dispatch hook refused: [api] allow_dispatch_hooks is false".to_string(),
        );
    }
    if cmd.trim().is_empty() || cmd.contains('\0') {
        return Err("invalid dispatch hook command".to_string());
    }
    #[cfg(unix)]
    let mut command = {
        use std::os::unix::process::CommandExt;
        let mut c = Command::new("sh");
        c.arg("-c").arg(cmd).process_group(0);
        c
    };
    #[cfg(windows)]
    let mut command = {
        let mut c = Command::new("cmd");
        c.arg("/C").arg(cmd);
        c
    };
    let exit_str = job
        .exit_code
        .map_or_else(String::new, |code| code.to_string());
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .env("BILTERM_JOB_ID", &job.job_id)
        .env("BILTERM_BATCH_ID", &job.batch_id)
        .env("BILTERM_PANE_KEY", &job.pane_key)
        .env("BILTERM_STATE", job.state.as_str())
        .env("BILTERM_EXIT_CODE", exit_str)
        .env("BILTERM_STATUS_FILE", &job.status_path)
        .spawn()
        .map_err(|e| format!("failed to spawn dispatch hook: {e}"))?;

    let deadline = Instant::now() + timeout;
    loop {
        match child
            .try_wait()
            .map_err(|e| format!("failed waiting on dispatch hook: {e}"))?
        {
            Some(status) if status.success() => return Ok(()),
            Some(status) => {
                return Err(format!("dispatch hook exited with {status}"));
            }
            None if Instant::now() >= deadline => {
                #[cfg(unix)]
                {
                    let pgid = child.id() as libc::pid_t;
                    if pgid > 1 {
                        // SAFETY: child leads its own process group (`process_group(0)`) and has
                        // not been reaped yet, so `pgid` cannot have been reused.
                        unsafe { libc::kill(-pgid, libc::SIGKILL) };
                    }
                }
                #[cfg(not(unix))]
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("dispatch hook timed out after {}s", timeout.as_secs()));
            }
            None => std::thread::sleep(HOOK_POLL_INTERVAL),
        }
    }
}

/// Spawns a detached worker thread to deliver configured completion callbacks (`webhook` and
/// `allow_hooks`-gated `hook`) without blocking the UI or RPC event loop.
pub fn fire_dispatch_callbacks(job: &DispatchJob, allow_hooks: bool) {
    let Some(ref on_done) = job.on_done else {
        return;
    };
    let webhook = on_done.webhook.clone();
    let hook = on_done.hook.clone().filter(|_| allow_hooks);
    if webhook.is_none() && hook.is_none() {
        return;
    }
    let job_owned = job.clone();
    let _ = std::thread::Builder::new()
        .name("bilterm-dispatch-cb".to_string())
        .spawn(move || {
            if let Some(url) = webhook {
                let payload = job_owned.to_json().to_json_string();
                if let Err(err) = post_loopback_webhook(&url, payload.as_bytes()) {
                    tracing::warn!(
                        job_id = %job_owned.job_id,
                        error = %err,
                        "dispatch webhook delivery failed"
                    );
                }
            }
            if let Some(cmd) = hook
                && let Err(err) = run_dispatch_hook(&cmd, &job_owned, allow_hooks)
            {
                tracing::warn!(
                    job_id = %job_owned.job_id,
                    error = %err,
                    "dispatch hook execution failed"
                );
            }
        });
}

fn emit_completion_side_effects(job: &DispatchJob, allow_hooks: bool) {
    if let Err(err) = write_dispatch_status_file(job) {
        tracing::warn!(
            job_id = %job.job_id,
            error = %err,
            "dispatch status file write failed"
        );
    }
    fire_dispatch_callbacks(job, allow_hooks);
}

#[cfg(test)]
impl DispatchJob {
    pub(super) fn sample_finished(
        job_id: &str,
        batch_id: &str,
        pane_id: PaneId,
        state: DispatchState,
        exit_code: Option<i32>,
        status_path: PathBuf,
    ) -> Self {
        Self {
            job_id: job_id.to_string(),
            batch_id: batch_id.to_string(),
            pane_id,
            pane_key: format!("pk-{pane_id}"),
            coords: "0".to_string(),
            session: "default".to_string(),
            kind: DispatchKind::Build,
            placement: super::DispatchPlacement::SplitV,
            state,
            exit_code,
            status_path,
            worktree_slug: None,
            worktree_repo: None,
            on_done: None,
            started_at_ms: 100,
            finished_at_ms: Some(200),
        }
    }
}

impl WindowManager {
    /// Finalizes a still-running job with `(state, exit_code)`, writes its `0600` status file,
    /// fires callbacks, and queues `AutomationEvent::DispatchCompleted`.
    pub(crate) fn finalize_dispatch_job(
        &mut self,
        job_id: &str,
        state: DispatchState,
        exit_code: Option<i32>,
    ) {
        let Some(job) = self.dispatch.finalize_job(job_id, state, exit_code) else {
            return;
        };
        let ev = completion_event(&job);
        self.dispatch.push_event(ev);
        emit_completion_side_effects(&job, self.config.api.allow_dispatch_hooks);
    }

    /// Emits status-file, callback, and event completion for a job already marked finalized
    /// (used after `remove_pane` succeeds during explicit `Cancel`).
    pub(crate) fn emit_finalized_dispatch_job(&mut self, job_id: &str) {
        let Some(job) = self.dispatch.take_finalized_handles(job_id) else {
            return;
        };
        let ev = completion_event(&job);
        self.dispatch.push_event(ev);
        emit_completion_side_effects(&job, self.config.api.allow_dispatch_hooks);
    }

    /// Classifies a removed pane's exit state and finalizes any running job bound to
    /// `(self.config.history_session, pane_id)`.
    pub(crate) fn finalize_dispatch_for_removed_pane(
        &mut self,
        pane_id: PaneId,
        removed_pane: Option<&crate::pane::CompositePane>,
    ) {
        let (exit_state, exit_code) = match removed_pane {
            Some(pane) if pane.has_exited() => {
                let code = pane.exit_code();
                let state = match code {
                    Some(0) => DispatchState::Succeeded,
                    _ => DispatchState::Failed,
                };
                (state, code)
            }
            _ => (DispatchState::Cancelled, None),
        };
        self.finalize_dispatch_pane_removed(pane_id, exit_state, exit_code);
    }

    /// Finalizes any running job bound to `(self.config.history_session, pane_id)` when that pane
    /// is removed from the active session.
    pub(crate) fn finalize_dispatch_pane_removed(
        &mut self,
        pane_id: PaneId,
        state: DispatchState,
        exit_code: Option<i32>,
    ) {
        let session = self.config.history_session.clone();
        let Some(job) = self
            .dispatch
            .finalize_for_pane(&session, pane_id, state, exit_code)
        else {
            return;
        };
        let ev = completion_event(&job);
        self.dispatch.push_event(ev);
        emit_completion_side_effects(&job, self.config.api.allow_dispatch_hooks);
    }

    /// Evaluates active dispatch jobs against pane exit, `OSC 133;D` completion, and agent state
    /// transitions, finalizing finished jobs and queuing `DispatchCompleted` events.
    pub(crate) fn tick_dispatch_completions(&mut self) {
        let running: Vec<(String, String, PaneId, DispatchKind)> = self
            .dispatch
            .iter()
            .filter(|j| j.state == DispatchState::Running)
            .map(|j| (j.job_id.clone(), j.session.clone(), j.pane_id, j.kind))
            .collect();

        let active_session = self.config.history_session.clone();
        let mut finished: Vec<(String, DispatchState, Option<i32>)> = Vec::new();

        for (job_id, job_session, pane_id, kind) in running {
            let is_active_session = job_session == active_session;
            let pane_opt = if is_active_session {
                self.panes.get(&pane_id)
            } else {
                self.window_manage
                    .background_sessions
                    .get(&job_session)
                    .and_then(|bg| bg.panes.get(&pane_id))
            };
            let Some(pane) = pane_opt else {
                finished.push((job_id, DispatchState::Cancelled, None));
                continue;
            };
            if pane.has_exited() {
                let code = pane.exit_code();
                let state = match code {
                    Some(0) => DispatchState::Succeeded,
                    _ => DispatchState::Failed,
                };
                finished.push((job_id, state, code));
                continue;
            }
            match kind {
                DispatchKind::Build => {
                    let blocks = pane.vt().command_blocks();
                    let block_count = blocks.len();
                    let last_exit = blocks.last().and_then(|b| b.exit_code);
                    let phase = pane.vt().osc133_phase();
                    let watch = self.dispatch.watch_mut(&job_id);
                    if phase == Some(Osc133Phase::CommandExecuted) {
                        watch.saw_osc133_exec = true;
                    }
                    let block_done = (block_count > watch.initial_blocks && last_exit.is_some())
                        || (last_exit != watch.initial_last_exit && last_exit.is_some());
                    if block_done {
                        let state = if last_exit.is_some_and(|c| c != 0) {
                            DispatchState::Failed
                        } else {
                            DispatchState::Succeeded
                        };
                        finished.push((job_id, state, last_exit));
                    } else if watch.saw_osc133_exec
                        && let Some(Osc133Phase::CommandFinished(code)) = phase
                    {
                        let state = if code.is_some_and(|c| c != 0) {
                            DispatchState::Failed
                        } else {
                            DispatchState::Succeeded
                        };
                        finished.push((job_id, state, code));
                    }
                }
                DispatchKind::Agent => {
                    if !is_active_session {
                        continue;
                    }
                    let Some(agent_state) = self.agent_state(pane_id) else {
                        continue;
                    };
                    let watch = self.dispatch.watch_mut(&job_id);
                    match agent_state {
                        AgentState::Working => {
                            watch.saw_agent_working = true;
                        }
                        AgentState::Done => {
                            finished.push((job_id, DispatchState::Succeeded, None));
                        }
                        AgentState::Errored => {
                            finished.push((job_id, DispatchState::Failed, pane.exit_code()));
                        }
                        AgentState::Idle if watch.saw_agent_working => {
                            finished.push((job_id, DispatchState::Succeeded, None));
                        }
                        AgentState::Idle | AgentState::Blocked => {}
                    }
                }
            }
        }

        for (job_id, state, exit_code) in finished {
            self.finalize_dispatch_job(&job_id, state, exit_code);
        }
    }

    /// Evaluates active dispatch jobs and drains all pending `DispatchCompleted` events.
    pub fn poll_dispatch_completions(&mut self) -> Vec<AutomationEvent> {
        self.tick_dispatch_completions();
        self.dispatch.take_events()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::time::Instant;

    use crate::api::playbook::AutomationEvent;
    use crate::wm::WindowManager;
    use crate::wm::agent_state::AgentState;
    use crate::wm::dispatch::{DispatchJobSpec, DispatchKind, DispatchOp, DispatchState, OnDoneSpec};

    #[test]
    fn status_file_is_written_0600_under_private_dispatch_dir() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("job-1.json");
        let job = DispatchJob::sample_finished(
            "job-1",
            "b-1",
            4,
            DispatchState::Succeeded,
            Some(0),
            path.clone(),
        );
        write_dispatch_status_file_at(&job, &path).unwrap();
        let raw = std::fs::read_to_string(&path).unwrap();
        let v: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(v["job_id"], "job-1");
        assert_eq!(v["state"], "succeeded");
        assert_eq!(v["exit_code"], 0);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
    }

    fn read_http_request(mut sock: std::net::TcpStream) -> String {
        let mut raw = Vec::new();
        let mut chunk = [0u8; 2048];
        let mut expected_len: Option<usize> = None;
        loop {
            let n = sock.read(&mut chunk).unwrap();
            if n == 0 {
                break;
            }
            raw.extend_from_slice(&chunk[..n]);
            if expected_len.is_none()
                && let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n")
            {
                let head = String::from_utf8_lossy(&raw[..pos]);
                let cl = head
                    .lines()
                    .find_map(|l| {
                        let (k, v) = l.split_once(':')?;
                        k.eq_ignore_ascii_case("content-length")
                            .then(|| v.trim().parse::<usize>().ok())?
                    })
                    .unwrap_or(0);
                expected_len = Some(pos + 4 + cl);
            }
            if expected_len.is_some_and(|need| raw.len() >= need) {
                break;
            }
        }
        let _ = sock.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok");
        String::from_utf8_lossy(&raw).into_owned()
    }

    #[test]
    fn loopback_webhook_reassembles_fragmented_status_line() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = std::thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            let mut raw = Vec::new();
            let mut chunk = [0u8; 2048];
            loop {
                let n = sock.read(&mut chunk).unwrap();
                if n == 0 {
                    break;
                }
                raw.extend_from_slice(&chunk[..n]);
                if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                    let head = String::from_utf8_lossy(&raw[..pos]);
                    let cl = head
                        .lines()
                        .find_map(|l| {
                            let (k, v) = l.split_once(':')?;
                            k.eq_ignore_ascii_case("content-length")
                                .then(|| v.trim().parse::<usize>().ok())?
                        })
                        .unwrap_or(0);
                    if raw.len() >= pos + 4 + cl {
                        break;
                    }
                }
            }
            sock.write_all(b"HTTP/1.1 ").unwrap();
            sock.flush().unwrap();
            std::thread::sleep(Duration::from_millis(15));
            sock.write_all(b"200 OK\r\nContent-Length: 2\r\n\r\nok")
                .unwrap();
            sock.flush().unwrap();
        });
        let url = format!("http://{addr}/iwq/frag");
        post_loopback_webhook(&url, br#"{"job_id":"frag"}"#).unwrap();
        handle.join().unwrap();
    }

    #[test]
    fn loopback_webhook_receives_completion_post() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = std::thread::spawn(move || {
            let (sock, _) = listener.accept().unwrap();
            read_http_request(sock)
        });
        let url = format!("http://{addr}/iwq/done");
        let payload = br#"{"job_id":"job-1","state":"succeeded"}"#;
        post_loopback_webhook(&url, payload).unwrap();
        let req = handle.join().unwrap();
        assert!(req.starts_with("POST /iwq/done HTTP/1.1"));
        assert!(req.contains("\"job_id\":\"job-1\""));
    }

    #[test]
    fn dispatch_hook_is_gated_and_passes_metadata_env() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("hook-out.txt");
        let status_path = dir.path().join("hook-job.json");
        let job = DispatchJob::sample_finished(
            "hook-job",
            "batch-h",
            7,
            DispatchState::Failed,
            Some(42),
            status_path.clone(),
        );
        let cmd = format!(
            "printf '%s|%s|%s|%s|%s|%s' \"$BILTERM_JOB_ID\" \"$BILTERM_BATCH_ID\" \"$BILTERM_PANE_KEY\" \"$BILTERM_STATE\" \"$BILTERM_EXIT_CODE\" \"$BILTERM_STATUS_FILE\" > '{}'",
            marker.display()
        );
        assert!(run_dispatch_hook(&cmd, &job, false).is_err());
        assert!(!marker.exists());
        run_dispatch_hook(&cmd, &job, true).unwrap();
        let out = std::fs::read_to_string(&marker).unwrap();
        assert_eq!(
            out,
            format!(
                "hook-job|batch-h|{}|failed|42|{}",
                job.pane_key,
                status_path.display()
            )
        );
    }

    #[test]
    fn build_job_completes_on_osc133_d_and_writes_status_and_event() {
        let mut wm = WindowManager::new_headless(24, 80);
        let job_id = format!("notify-build-{}", std::process::id());
        let spec = DispatchJobSpec {
            command: Some("cargo test -q".into()),
            ..DispatchJobSpec::default_build(&job_id)
        };
        wm.dispatch_apply(DispatchOp::Spawn(Box::new(spec))).unwrap();
        let pane_id = wm.dispatch_job(&job_id).unwrap().pane_id;
        let status_path = wm.dispatch_job(&job_id).unwrap().status_path.clone();

        wm.pane_mut(pane_id)
            .unwrap()
            .process_pty_output(b"\x1b]133;C\x07");
        assert!(wm.poll_dispatch_completions().is_empty());
        assert_eq!(wm.dispatch_job(&job_id).unwrap().state, DispatchState::Running);

        wm.pane_mut(pane_id)
            .unwrap()
            .process_pty_output(b"\x1b]133;D;3\x07");
        let events = wm.poll_dispatch_completions();
        assert_eq!(events.len(), 1);
        match &events[0] {
            AutomationEvent::DispatchCompleted {
                job_id: ev_id,
                pane_id: ev_pane,
                state,
                exit_code,
                ..
            } => {
                assert_eq!(ev_id, &job_id);
                assert_eq!(*ev_pane, pane_id);
                assert_eq!(state, "failed");
                assert_eq!(*exit_code, Some(3));
            }
            other => panic!("expected DispatchCompleted, got {other:?}"),
        }
        assert_eq!(wm.dispatch_job(&job_id).unwrap().state, DispatchState::Failed);
        assert!(status_path.is_file());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(&status_path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        let _ = std::fs::remove_file(&status_path);
    }

    #[test]
    fn agent_job_completes_on_working_to_idle_transition() {
        let mut wm = WindowManager::new_headless(24, 80);
        let job_id = format!("notify-agent-{}", std::process::id());
        let spec = DispatchJobSpec {
            job_id: job_id.clone(),
            kind: DispatchKind::Agent,
            agent: Some("claude".into()),
            ..DispatchJobSpec::default_build(&job_id)
        };
        wm.dispatch_apply(DispatchOp::Spawn(Box::new(spec))).unwrap();
        let pane_id = wm.dispatch_job(&job_id).unwrap().pane_id;
        let status_path = wm.dispatch_job(&job_id).unwrap().status_path.clone();

        let now = Instant::now();
        wm.report_agent_state(pane_id, Some(AgentState::Working));
        wm.update_agent_states(now);
        assert!(wm.poll_dispatch_completions().is_empty());
        assert_eq!(wm.dispatch_job(&job_id).unwrap().state, DispatchState::Running);

        wm.report_agent_state(pane_id, Some(AgentState::Idle));
        wm.update_agent_states(now);
        let events = wm.poll_dispatch_completions();
        assert_eq!(events.len(), 1);
        assert_eq!(wm.dispatch_job(&job_id).unwrap().state, DispatchState::Succeeded);
        match &events[0] {
            AutomationEvent::DispatchCompleted { job_id: ev_id, state, exit_code, .. } => {
                assert_eq!(ev_id, &job_id);
                assert_eq!(state, "succeeded");
                assert_eq!(*exit_code, None);
            }
            other => panic!("expected DispatchCompleted, got {other:?}"),
        }
        assert!(status_path.is_file());
        let _ = std::fs::remove_file(&status_path);
    }

    #[test]
    fn cancel_finalizes_status_file_and_emits_dispatch_completed_event() {
        let mut wm = WindowManager::new_headless(24, 80);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = std::thread::spawn(move || {
            let (sock, _) = listener.accept().unwrap();
            read_http_request(sock)
        });
        let job_id = format!("notify-cancel-{}", std::process::id());
        let spec = DispatchJobSpec {
            on_done: Some(OnDoneSpec {
                webhook: Some(format!("http://{addr}/done")),
                hook: None,
            }),
            ..DispatchJobSpec::default_build(&job_id)
        };
        wm.dispatch_apply(DispatchOp::Spawn(Box::new(spec))).unwrap();
        let status_path = wm.dispatch_job(&job_id).unwrap().status_path.clone();

        wm.dispatch_apply(DispatchOp::Cancel {
            job_id: job_id.clone(),
            signal_only: true,
        })
        .unwrap();
        let events = wm.poll_dispatch_completions();
        assert_eq!(events.len(), 1);
        match &events[0] {
            AutomationEvent::DispatchCompleted { job_id: ev_id, state, exit_code, .. } => {
                assert_eq!(ev_id, &job_id);
                assert_eq!(state, "cancelled");
                assert_eq!(*exit_code, None);
            }
            other => panic!("expected DispatchCompleted, got {other:?}"),
        }
        assert!(status_path.is_file());
        let req = handle.join().unwrap();
        assert!(req.contains("\"state\":\"cancelled\""));
        let _ = std::fs::remove_file(&status_path);
    }

    #[test]
    fn closing_pane_in_one_session_does_not_cancel_same_pane_id_in_another_session() {
        let mut wm = WindowManager::new_headless(24, 80);
        let sess_a = wm.config.history_session.clone();
        let job_id = format!("notify-sess-b-{}", std::process::id());
        let spec = DispatchJobSpec {
            session: Some("sess-b".into()),
            focus: false,
            ..DispatchJobSpec::default_build(&job_id)
        };
        wm.dispatch_apply(DispatchOp::Spawn(Box::new(spec))).unwrap();
        let sess_b_pane_id = wm.dispatch_job(&job_id).unwrap().pane_id;
        let status_path = wm.dispatch_job(&job_id).unwrap().status_path.clone();

        assert_eq!(wm.config.history_session, sess_a);
        let extra = wm
            .split_focused_with(crate::wm::split_tree::SplitDirection::Vertical, None, false)
            .unwrap();
        assert!(wm.panes.contains_key(&sess_b_pane_id) || extra == sess_b_pane_id);
        let _ = wm.remove_pane(sess_b_pane_id);

        assert_eq!(wm.dispatch_job(&job_id).unwrap().state, DispatchState::Running);
        assert!(wm.poll_dispatch_completions().is_empty());
        let _ = std::fs::remove_file(&status_path);
    }

    #[test]
    fn exited_pane_with_unknown_exit_code_maps_to_failed() {
        let mut wm = WindowManager::new_headless(24, 80);
        let j1 = format!("notify-exit-none-tick-{}", std::process::id());
        wm.dispatch_apply(DispatchOp::Spawn(Box::new(DispatchJobSpec::default_build(
            &j1,
        ))))
        .unwrap();
        let p1 = wm.dispatch_job(&j1).unwrap().pane_id;
        let s1 = wm.dispatch_job(&j1).unwrap().status_path.clone();
        wm.pane_mut(p1)
            .unwrap()
            .ingest_pty_events(vec![crate::pty::PtyEvent::Exited(None)]);
        let evs = wm.poll_dispatch_completions();
        assert_eq!(evs.len(), 1);
        assert_eq!(wm.dispatch_job(&j1).unwrap().state, DispatchState::Failed);
        let _ = std::fs::remove_file(&s1);

        let j2 = format!("notify-exit-none-rm-{}", std::process::id());
        wm.dispatch_apply(DispatchOp::Spawn(Box::new(DispatchJobSpec::default_build(
            &j2,
        ))))
        .unwrap();
        let p2 = wm.dispatch_job(&j2).unwrap().pane_id;
        let s2 = wm.dispatch_job(&j2).unwrap().status_path.clone();
        let mut exited_pane = wm.panes.remove(&p2).unwrap();
        exited_pane.ingest_pty_events(vec![crate::pty::PtyEvent::Exited(None)]);
        wm.finalize_dispatch_for_removed_pane(p2, Some(&exited_pane));
        assert_eq!(wm.dispatch_job(&j2).unwrap().state, DispatchState::Failed);
        let _ = std::fs::remove_file(&s2);
    }

    #[cfg(unix)]
    #[test]
    fn dispatch_hook_timeout_kills_process_group() {
        let dir = tempfile::tempdir().unwrap();
        let pidfile = dir.path().join("child.pid");
        let status_path = dir.path().join("hook-timeout.json");
        let job = DispatchJob::sample_finished(
            "hook-to",
            "batch-to",
            9,
            DispatchState::Failed,
            Some(1),
            status_path,
        );
        let cmd = format!("sleep 60 & echo $! > '{}'; wait", pidfile.display());
        let err = run_dispatch_hook_with_timeout(&cmd, &job, true, Duration::from_millis(200))
            .unwrap_err();
        assert!(err.contains("timed out"), "{err}");

        let pid_str = std::fs::read_to_string(&pidfile).unwrap_or_default();
        let child_pid: libc::pid_t = pid_str.trim().parse().expect("grandchild pid written");
        let deadline = Instant::now() + Duration::from_secs(2);
        let dead = loop {
            // SAFETY: signal 0 only probes existence.
            let alive = unsafe { libc::kill(child_pid, 0) } == 0;
            let zombie = std::fs::read_to_string(format!("/proc/{child_pid}/stat"))
                .is_ok_and(|s| s.split(") ").nth(1).is_some_and(|r| r.starts_with('Z')));
            if !alive || zombie {
                break true;
            }
            if Instant::now() >= deadline {
                // Best-effort cleanup if the assertion is about to fail.
                unsafe { libc::kill(child_pid, libc::SIGKILL) };
                break false;
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        assert!(dead, "hook grandchild pid {child_pid} survived timeout");
    }
}
