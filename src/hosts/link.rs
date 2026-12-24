//! One host link: a background task that keeps `ssh DEST bilterm rpc-proxy` (or a test template)
//! open, heartbeats it, serves requests one at a time and reconnects with exponential backoff.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc as std_mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::sync::mpsc;

use crate::api::json::JsonValue;
use crate::thin::relay::spawn_relay;
use crate::thin::transport::{expand_template, proxy_argv, validate_bilterm_path, validate_dest, RemoteOpts};

/// Largest reply line accepted from a remote host.
const MAX_REPLY: u64 = 16 * 1024 * 1024;
/// Request id used on the wire (one request is in flight per link).
const WIRE_ID: i64 = 1;

#[derive(Clone, Debug)]
pub struct LinkConfig {
    pub backoff_base: Duration,
    pub backoff_max: Duration,
    /// Idle time between heartbeats (`workspace.status`).
    pub heartbeat: Duration,
    /// Limit for the first reply after (re)connecting; covers a cold remote start.
    pub handshake: Duration,
    /// Limit for one request/reply exchange.
    pub exchange: Duration,
}

impl Default for LinkConfig {
    fn default() -> Self {
        Self { backoff_base: Duration::from_secs(1), backoff_max: Duration::from_secs(30), heartbeat: Duration::from_secs(10), handshake: Duration::from_secs(30), exchange: super::MAX_CALL_WAIT }
    }
}

/// What a link looks like from outside.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snapshot {
    pub name: String,
    pub destination: String,
    /// `connecting`, `up` or `down`.
    pub state: &'static str,
    /// Failed connects since the last success.
    pub attempts: u32,
    pub last_error: Option<String>,
    /// Remote `workspace.status` result from the last heartbeat, as JSON text.
    pub status_json: Option<String>,
    /// Seconds the link has been up (0 when not up).
    pub up_secs: u64,
    /// Successful connects since the link was created (a value above 1 means it reconnected).
    pub connects: u64,
}

enum Cmd {
    /// `claimed` is taken first by whoever acts: the link (sending) or the caller (giving up).
    Call { line: String, reply: std_mpsc::Sender<Result<String, String>>, deadline: Instant, claimed: Arc<AtomicBool> },
    Reconnect,
}

pub struct HostLink {
    snap: Arc<Mutex<Snapshot>>,
    up_since: Arc<Mutex<Option<Instant>>>,
    tx: mpsc::UnboundedSender<Cmd>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for HostLink {
    fn drop(&mut self) {
        // The task owns the ssh child (kill_on_drop): aborting it ends the relay, nothing remote.
        self.task.abort();
    }
}

enum End {
    Closed,
    Reconnect,
    Failed(String),
}

fn set(snap: &Mutex<Snapshot>, f: impl FnOnce(&mut Snapshot)) {
    f(&mut snap.lock().unwrap_or_else(|e| e.into_inner()));
}

/// Backoff before attempt number `attempt` (1-based): base, 2x, 4x ... capped.
pub fn backoff(cfg: &LinkConfig, attempt: u32) -> Duration {
    let shift = attempt.saturating_sub(1).min(16);
    cfg.backoff_base.saturating_mul(1u32 << shift).min(cfg.backoff_max)
}

impl HostLink {
    pub fn start(name: &str, dest: &str, opts: RemoteOpts, template: Option<String>, cfg: LinkConfig) -> Result<Self, String> {
        validate_dest(dest)?;
        if let Some(p) = opts.bilterm_path.as_deref() {
            validate_bilterm_path(p)?;
        }
        let handle = tokio::runtime::Handle::try_current().map_err(|_| "no async runtime for host links".to_string())?;
        let snap = Arc::new(Mutex::new(Snapshot {
            name: name.to_string(),
            destination: dest.to_string(),
            state: "connecting",
            attempts: 0,
            last_error: None,
            status_json: None,
            up_secs: 0,
            connects: 0,
        }));
        let up_since = Arc::new(Mutex::new(None));
        let (tx, rx) = mpsc::unbounded_channel();
        let task = handle.spawn(run(dest.to_string(), opts, template.filter(|t| !t.trim().is_empty()), cfg, snap.clone(), up_since.clone(), rx));
        Ok(Self { snap, up_since, tx, task })
    }

    /// Cheap liveness check (no clone of the cached remote status), for per-tick status lines.
    pub fn is_up(&self) -> bool {
        self.snap.lock().unwrap_or_else(|e| e.into_inner()).state == "up"
    }

    pub fn snapshot(&self) -> Snapshot {
        let mut s = self.snap.lock().unwrap_or_else(|e| e.into_inner()).clone();
        s.up_secs = self.up_since.lock().unwrap_or_else(|e| e.into_inner()).filter(|_| s.state == "up").map_or(0, |t| t.elapsed().as_secs());
        s
    }

    /// Restart the transport now and reset the backoff.
    pub fn reconnect(&self) {
        let _ = self.tx.send(Cmd::Reconnect);
    }

    /// A handle that can make calls from another thread. It does not keep the link alive.
    pub(super) fn caller(&self) -> Caller {
        Caller { snap: self.snap.clone(), tx: self.tx.clone() }
    }

    /// See [`Caller::call`].
    pub fn call(&self, method: &str, params_json: &str, wait: Duration) -> Result<JsonValue, String> {
        self.caller().call(method, params_json, wait)
    }
}

/// The calling half of a [`HostLink`]; the link still serves one request at a time.
pub(super) struct Caller {
    snap: Arc<Mutex<Snapshot>>,
    tx: mpsc::UnboundedSender<Cmd>,
}

impl Caller {
    /// One JSON-RPC call on the remote host. Blocks the caller for at most `wait`; fails at once
    /// while the link is not up. A remote JSON-RPC `error` becomes `Err(message)`.
    pub fn call(&self, method: &str, params_json: &str, wait: Duration) -> Result<JsonValue, String> {
        super::validate_method(method)?;
        let params = JsonValue::parse(params_json.trim()).ok_or_else(|| "params are not valid JSON".to_string())?;
        let s = self.snap.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if s.state != "up" {
            return Err(format!("host link '{}' is {}{}", s.name, s.state, s.last_error.map(|e| format!(" ({e})")).unwrap_or_default()));
        }
        let line = format!("{{\"jsonrpc\":\"2.0\",\"id\":{WIRE_ID},\"method\":\"{method}\",\"params\":{}}}", params.to_json_string());
        let (reply, rx) = std_mpsc::channel();
        let wait = wait.min(super::MAX_CALL_WAIT);
        let claimed = Arc::new(AtomicBool::new(false));
        self.tx.send(Cmd::Call { line, reply, deadline: Instant::now() + wait, claimed: claimed.clone() }).map_err(|_| "host link is closed".to_string())?;
        let raw = rx.recv_timeout(wait).map_err(|e| {
            if e == std_mpsc::RecvTimeoutError::Disconnected {
                return format!("host link '{}' was closed; the outcome is unknown", s.name);
            }
            let outcome = if claimed.swap(true, Ordering::SeqCst) { "the request was sent, so its outcome is unknown; check the remote before retrying" } else { "the request was not sent" };
            format!("no reply from '{}' within {}s ({outcome})", s.name, wait.as_secs())
        })??;
        parse_reply(&raw)
    }
}

fn parse_reply(raw: &str) -> Result<JsonValue, String> {
    let v = JsonValue::parse(raw.trim()).ok_or_else(|| "unparseable reply from remote host".to_string())?;
    if let Some(err) = v.get("error") {
        return Err(err.get("message").and_then(JsonValue::as_str).unwrap_or("remote error").to_string());
    }
    v.get("result").cloned().ok_or_else(|| "reply without result".to_string())
}

async fn exchange<R, W>(rd: &mut BufReader<R>, wr: &mut W, line: &str, limit: Duration) -> Result<String, String>
where
    R: tokio::io::AsyncRead + Unpin,
    W: tokio::io::AsyncWrite + Unpin,
{
    let io = async {
        wr.write_all(line.as_bytes()).await.map_err(|e| format!("write: {e}"))?;
        wr.write_all(b"\n").await.map_err(|e| format!("write: {e}"))?;
        wr.flush().await.map_err(|e| format!("write: {e}"))?;
        let mut reply = String::new();
        let n = (&mut *rd).take(MAX_REPLY).read_line(&mut reply).await.map_err(|e| format!("read: {e}"))?;
        if n == 0 {
            return Err("connection closed".to_string());
        }
        if !reply.ends_with('\n') {
            return Err("reply too large or truncated".to_string());
        }
        Ok(reply)
    };
    tokio::time::timeout(limit, io).await.map_err(|_| format!("no reply within {}s", limit.as_secs()))?
}

fn status_line() -> String {
    format!("{{\"jsonrpc\":\"2.0\",\"id\":{WIRE_ID},\"method\":\"workspace.status\",\"params\":{{}}}}")
}

async fn run(
    dest: String,
    opts: RemoteOpts,
    template: Option<String>,
    cfg: LinkConfig,
    snap: Arc<Mutex<Snapshot>>,
    up_since: Arc<Mutex<Option<Instant>>>,
    mut rx: mpsc::UnboundedReceiver<Cmd>,
) {
    let mut attempt: u32 = 0;
    let mut ever_up = false;
    loop {
        set(&snap, |s| {
            s.state = "connecting";
            s.attempts = attempt;
        });
        // Only the very first connect may start the remote host; after `:quit --end` nothing may.
        let argv = match &template {
            Some(t) => expand_template(t, &dest),
            None => Ok(proxy_argv("rpc-proxy", &dest, true, ever_up || attempt > 0, &opts)),
        };
        let end = match argv {
            Err(e) => End::Failed(e),
            Ok(argv) => session(&argv, &cfg, &snap, &up_since, &mut rx, &mut ever_up, &mut attempt).await,
        };
        *up_since.lock().unwrap_or_else(|e| e.into_inner()) = None;
        match end {
            End::Closed => return,
            End::Reconnect => {
                attempt = 0;
                set(&snap, |s| s.state = "connecting");
                continue;
            }
            End::Failed(why) => {
                attempt = attempt.saturating_add(1);
                set(&snap, |s| {
                    s.state = "down";
                    s.attempts = attempt;
                    s.last_error = Some(why);
                });
                // Sleep out the backoff, answering calls (down) and honouring a reconnect.
                let wake = tokio::time::sleep(backoff(&cfg, attempt));
                tokio::pin!(wake);
                loop {
                    tokio::select! {
                        () = &mut wake => break,
                        cmd = rx.recv() => match cmd {
                            None => return,
                            Some(Cmd::Reconnect) => { attempt = 0; break; }
                            Some(Cmd::Call { reply, .. }) => { let _ = reply.send(Err("host link is down".into())); }
                        },
                    }
                }
            }
        }
    }
}

/// Prefer what ssh itself said (`Permission denied`, `Could not resolve hostname`, ...).
async fn failed_with_stderr(tail: &crate::thin::relay::StderrTail, e: String) -> End {
    tokio::time::sleep(Duration::from_millis(150)).await;
    End::Failed(tail.text().map_or_else(|| e.clone(), |t| format!("{e}: {t}")))
}

async fn session(
    argv: &[String],
    cfg: &LinkConfig,
    snap: &Arc<Mutex<Snapshot>>,
    up_since: &Arc<Mutex<Option<Instant>>>,
    rx: &mut mpsc::UnboundedReceiver<Cmd>,
    ever_up: &mut bool,
    attempt: &mut u32,
) -> End {
    let (stream, tail) = match spawn_relay(argv) {
        Ok(x) => x,
        Err(e) => return End::Failed(e.to_string()),
    };
    let (r, mut w) = tokio::io::split(stream);
    let mut rd = BufReader::new(r);
    let why = |e: String| failed_with_stderr(&tail, e);
    match exchange(&mut rd, &mut w, &status_line(), cfg.handshake).await {
        Ok(first) => match parse_reply(&first) {
            Ok(v) => set(snap, |s| s.status_json = Some(v.to_json_string())),
            Err(e) => return why(format!("handshake: {e}")).await,
        },
        Err(e) => return why(format!("handshake: {e}")).await,
    }
    *ever_up = true;
    *attempt = 0;
    *up_since.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
    set(snap, |s| {
        s.state = "up";
        s.attempts = 0;
        s.last_error = None;
        s.connects += 1;
    });
    loop {
        tokio::select! {
            cmd = rx.recv() => match cmd {
                None => return End::Closed,
                Some(Cmd::Reconnect) => return End::Reconnect,
                Some(Cmd::Call { line, reply, deadline, claimed }) => {
                    // Never run a call its caller has already given up on.
                    if Instant::now() >= deadline || claimed.swap(true, Ordering::SeqCst) {
                        let _ = reply.send(Err("call expired in the queue (the request was not sent)".into()));
                        continue;
                    }
                    match exchange(&mut rd, &mut w, &line, cfg.exchange).await {
                        Ok(raw) => { let _ = reply.send(Ok(raw)); }
                        Err(e) => { let _ = reply.send(Err(e.clone())); return why(e).await; }
                    }
                }
            },
            () = tokio::time::sleep(cfg.heartbeat) => match exchange(&mut rd, &mut w, &status_line(), cfg.exchange).await {
                Ok(raw) => if let Ok(v) = parse_reply(&raw) { set(snap, |s| s.status_json = Some(v.to_json_string())); },
                Err(e) => return why(format!("heartbeat: {e}")).await,
            },
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn fast() -> LinkConfig {
        LinkConfig {
            backoff_base: Duration::from_millis(20),
            backoff_max: Duration::from_millis(80),
            heartbeat: Duration::from_millis(40),
            handshake: Duration::from_secs(5),
            exchange: Duration::from_secs(5),
        }
    }

    /// A fake remote: answers every request line with a fixed result, exits after `limit` lines
    /// (0 = never), so reconnects can be observed.
    fn fake_remote(dir: &std::path::Path, limit: u32) -> String {
        let path = dir.join("fake.sh");
        let body = format!(
            "#!/bin/sh\nn=0\nwhile read l; do\n n=$((n+1))\n case \"$l\" in *boom*) echo '{{\"jsonrpc\":\"2.0\",\"id\":1,\"error\":{{\"code\":-1,\"message\":\"bad boom\"}}}}';; *) echo '{{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{{\"panes\":3}}}}';; esac\n [ {limit} -gt 0 ] && [ $n -ge {limit} ] && exit 0\ndone\n"
        );
        std::fs::write(&path, body).unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        format!("{} {{dest}}", path.display())
    }

    fn tmp(tag: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("bt-hosts-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    async fn wait_for(link: &HostLink, f: impl Fn(&Snapshot) -> bool) -> Snapshot {
        for _ in 0..200 {
            let s = link.snapshot();
            if f(&s) {
                return s;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("condition not reached: {:?}", link.snapshot());
    }

    #[test]
    fn backoff_doubles_and_caps() {
        let c = LinkConfig::default();
        let ms: Vec<u128> = (1..=7).map(|a| backoff(&c, a).as_millis()).collect();
        assert_eq!(ms, [1000, 2000, 4000, 8000, 16000, 30000, 30000]);
        assert_eq!(backoff(&c, u32::MAX).as_secs(), 30);
    }

    #[tokio::test]
    async fn link_comes_up_caches_status_and_answers_calls() {
        let dir = tmp("up");
        let link = HostLink::start("m", "box", RemoteOpts::default(), Some(fake_remote(&dir, 0)), fast()).unwrap();
        let s = wait_for(&link, |s| s.state == "up").await;
        assert_eq!(s.status_json.as_deref(), Some("{\"panes\":3}"));
        let l2 = std::sync::Arc::new(link);
        let l3 = l2.clone();
        let r = tokio::task::spawn_blocking(move || l3.call("workspace.status", "{}", Duration::from_secs(5))).await.unwrap().unwrap();
        assert_eq!(r.get("panes").and_then(JsonValue::as_i64), Some(3));
        let l4 = l2.clone();
        let e = tokio::task::spawn_blocking(move || l4.call("x.boom", "{}", Duration::from_secs(5))).await.unwrap().unwrap_err();
        assert_eq!(e, "bad boom", "a remote JSON-RPC error is not a link failure");
        assert_eq!(l2.snapshot().state, "up");
        assert!(l2.call("bad method!", "{}", Duration::from_secs(1)).is_err() && l2.call("a.b", "{nope", Duration::from_secs(1)).is_err());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[tokio::test]
    async fn a_call_the_caller_gave_up_on_is_never_sent() {
        assert!(LinkConfig::default().exchange <= super::super::MAX_CALL_WAIT);
        let dir = tmp("late");
        let (path, log) = (dir.join("slow.sh"), dir.join("seen.log"));
        std::fs::write(&path, format!("#!/bin/sh\nwhile read -r l; do\n echo \"$l\" >> {}\n case \"$l\" in *x.slow*) sleep 1;; esac\n echo '{{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{{}}}}'\ndone\n", log.display())).unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        let link = Arc::new(HostLink::start("m", "box", RemoteOpts::default(), Some(format!("{} {{dest}}", path.display())), fast()).unwrap());
        wait_for(&link, |s| s.state == "up").await;
        let l = link.clone();
        tokio::task::spawn_blocking(move || {
            let slow = l.call("x.slow", "{}", Duration::from_millis(300)).unwrap_err();
            assert!(slow.contains("outcome is unknown"), "{slow}");
            let queued = l.call("x.late", "{}", Duration::from_millis(50)).unwrap_err();
            assert!(queued.contains("not sent"), "{queued}");
            l.call("x.after", "{}", Duration::from_secs(5)).unwrap();
        })
        .await
        .unwrap();
        let seen = std::fs::read_to_string(&log).unwrap();
        assert!(seen.contains("x.after") && !seen.contains("x.late"), "{seen}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[tokio::test]
    async fn link_reconnects_by_itself_after_the_remote_ends() {
        let dir = tmp("re");
        // Exits after 3 request lines: the handshake plus two heartbeats, then a reconnect.
        let link = HostLink::start("m", "box", RemoteOpts::default(), Some(fake_remote(&dir, 3)), fast()).unwrap();
        let s = wait_for(&link, |s| s.connects >= 2).await;
        assert!(s.connects >= 2, "{s:?}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[tokio::test]
    async fn unreachable_host_is_down_with_a_reason_and_calls_fail_fast() {
        let link = HostLink::start("m", "box", RemoteOpts::default(), Some("/nonexistent/bt-no-such-cmd {dest}".into()), fast()).unwrap();
        let s = wait_for(&link, |s| s.state == "down" && s.attempts >= 2).await;
        assert!(s.last_error.unwrap().contains("cannot run"), "reason names the failure");
        assert!(link.call("workspace.status", "{}", Duration::from_secs(1)).unwrap_err().contains("down"));
    }

    #[tokio::test]
    async fn invalid_destination_is_refused_before_anything_runs() {
        assert!(HostLink::start("m", "-oProxyCommand=x", RemoteOpts::default(), None, fast()).is_err());
        let o = RemoteOpts { bilterm_path: Some("a;b".into()), ..Default::default() };
        assert!(HostLink::start("m", "box", o, None, fast()).is_err());
    }
}
