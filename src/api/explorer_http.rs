//! Loopback HTTP server for the 3D explorer page (3X2), started on demand.
//!
//! It is a separate listener from `--http`, with its own credential: opening the explorer mints a
//! one-time nonce (128-bit, 30 s, single use) that the page swaps once at `POST /explorer/session`
//! for a scoped token held only in page memory. The scoped token authorises `explorer.graph` and
//! `explorer.focus` on `POST /explorer/rpc` and nothing else: the method is checked here, before a
//! request reaches the control plane, and the plane never sees the API bearer token. Tokens end
//! with their window (`revoke_pane`) and with the server (`revoke_all`).
//!
//! Every response carries the CSP below and never any CORS header. Host must be loopback; POSTs
//! must come from the page's own origin. Assets are compiled in (`explorer_assets/`).

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use tokio::io::AsyncWriteExt;
use tokio::sync::mpsc;

use super::http::{
    HttpError, READ_TIMEOUT, Reply, Request, RpcRequest, check_origin, err_body, read_request, rpc_call, write_response, write_typed,
};
use super::json::JsonValue;
use crate::error::{BiltermError, Result};
use crate::pane::PaneId;

/// The only methods a scoped token may call.
pub const SCOPED_METHODS: &[&str] = &["explorer.graph", "explorer.focus"];

/// Sent with every explorer response (no inline script, no eval, no remote origin).
pub const EXPLORER_CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' data:; connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'";

pub const NONCE_TTL: Duration = Duration::from_secs(30);
const MAX_RPC_BODY: usize = 4 * 1024;
const MAX_CONNECTIONS: usize = 16;
/// `explorer.focus` calls allowed per second across all scoped tokens.
const FOCUS_PER_SECOND: u32 = 10;

const INDEX_HTML: &[u8] = include_bytes!("explorer_assets/index.html");
const EXPLORER_JS: &[u8] = include_bytes!("explorer_assets/explorer.js");
const EXPLORER_CSS: &[u8] = include_bytes!("explorer_assets/explorer.css");

struct NonceRec {
    pane: Option<PaneId>,
    expires: Instant,
}

#[derive(Default)]
struct Inner {
    nonces: HashMap<String, NonceRec>,
    /// scoped token -> the browser window it belongs to
    tokens: HashMap<String, Option<PaneId>>,
    port: Option<u16>,
    focus_window_start: Option<Instant>,
    focus_in_window: u32,
    /// Where the on-demand listener runs: the host loop's request channel and its runtime.
    runtime: Option<(mpsc::Sender<RpcRequest>, tokio::runtime::Handle)>,
}

/// Shared credential store of the explorer server. Cheap to clone.
#[derive(Clone, Default)]
pub struct ExplorerState(Arc<Mutex<Inner>>);

impl std::fmt::Debug for ExplorerState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ExplorerState")
    }
}

fn fresh_token() -> Result<String> {
    crate::secure_fs::random_token_hex().map_err(|e| BiltermError::Config(format!("explorer token generation failed: {e}")))
}

impl ExplorerState {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Port of the running listener, if any.
    pub fn port(&self) -> Option<u16> {
        self.lock().port
    }

    pub fn mark_listening(&self, port: u16) {
        self.lock().port = Some(port);
    }

    /// Called by the host loop: lets `ensure_listening` start the server on `handle`, feeding
    /// requests into `tx`. Without it the server cannot start (in-process TUI/GUI without a host loop).
    pub fn attach_runtime(&self, tx: mpsc::Sender<RpcRequest>, handle: tokio::runtime::Handle) {
        self.lock().runtime = Some((tx, handle));
    }

    /// Starts the listener on first use and returns its port. Loopback only, ephemeral port.
    pub fn ensure_listening(&self) -> Result<u16> {
        let (tx, handle) = {
            let g = self.lock();
            if let Some(p) = g.port {
                return Ok(p);
            }
            g.runtime.clone().ok_or_else(|| {
                BiltermError::Config("the explorer server is not available in this process (use `:explorer list`)".to_string())
            })?
        };
        let std_listener = bind_explorer_listener()?;
        let port = std_listener.local_addr()?.port();
        self.mark_listening(port);
        let state = self.clone();
        handle.spawn(async move {
            match tokio::net::TcpListener::from_std(std_listener) {
                Ok(l) => {
                    if let Err(e) = serve_explorer(l, tx, state.clone()).await {
                        tracing::warn!(error = %e, "explorer server stopped");
                    }
                }
                Err(e) => tracing::warn!(error = %e, "explorer listener failed"),
            }
            state.revoke_all();
        });
        Ok(port)
    }

    /// Ties an already minted `nonce` to the browser window it was opened in.
    pub fn bind_nonce_pane(&self, nonce: &str, pane: PaneId) {
        if let Some(r) = self.lock().nonces.get_mut(nonce) {
            r.pane = Some(pane);
        }
    }

    /// A single-use nonce (128-bit) for the window `pane`, valid for [`NONCE_TTL`].
    pub fn mint_nonce(&self, pane: Option<PaneId>) -> Result<String> {
        self.mint_nonce_for(pane, NONCE_TTL)
    }

    fn mint_nonce_for(&self, pane: Option<PaneId>, ttl: Duration) -> Result<String> {
        let nonce: String = fresh_token()?.chars().take(32).collect();
        let now = Instant::now();
        let mut g = self.lock();
        g.nonces.retain(|_, r| r.expires > now);
        g.nonces.insert(nonce.clone(), NonceRec { pane, expires: now + ttl });
        Ok(nonce)
    }

    /// Spends `nonce` (it works once) and returns a new scoped token bound to the same window.
    pub fn redeem(&self, nonce: &str) -> Option<String> {
        let token = fresh_token().ok()?;
        let mut g = self.lock();
        let rec = g.nonces.remove(nonce)?;
        if rec.expires <= Instant::now() {
            return None;
        }
        g.tokens.insert(token.clone(), rec.pane);
        Some(token)
    }

    /// Constant-time check of a presented scoped token against every live one.
    pub fn token_valid(&self, presented: &str) -> bool {
        let g = self.lock();
        let mut ok = false;
        for t in g.tokens.keys() {
            ok |= crate::secure_fs::constant_time_eq(presented.as_bytes(), t.as_bytes());
        }
        ok
    }

    /// Ends every token and nonce of the closed window `pane`.
    pub fn revoke_pane(&self, pane: PaneId) {
        let mut g = self.lock();
        g.tokens.retain(|_, p| *p != Some(pane));
        g.nonces.retain(|_, r| r.pane != Some(pane));
    }

    /// Ends every token and nonce (server stop).
    pub fn revoke_all(&self) {
        let mut g = self.lock();
        g.tokens.clear();
        g.nonces.clear();
        g.port = None;
    }

    pub fn token_count(&self) -> usize {
        self.lock().tokens.len()
    }

    /// `true` when another `explorer.focus` fits in the current one-second window.
    fn allow_focus(&self) -> bool {
        let mut g = self.lock();
        let now = Instant::now();
        if g.focus_window_start.is_none_or(|s| now.duration_since(s) >= Duration::from_secs(1)) {
            g.focus_window_start = Some(now);
            g.focus_in_window = 0;
        }
        g.focus_in_window += 1;
        g.focus_in_window <= FOCUS_PER_SECOND
    }
}

/// Binds the explorer listener on an ephemeral loopback port.
pub fn bind_explorer_listener() -> Result<std::net::TcpListener> {
    let l = std::net::TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0)))?;
    l.set_nonblocking(true)?;
    Ok(l)
}

/// Serves the explorer page and its scoped RPC on `listener` until the task is dropped.
pub async fn serve_explorer(listener: tokio::net::TcpListener, rpc_tx: mpsc::Sender<RpcRequest>, state: ExplorerState) -> Result<()> {
    let local = listener.local_addr()?;
    if !local.ip().is_loopback() {
        return Err(BiltermError::Config("refusing to serve the explorer on a non-loopback listener".to_string()));
    }
    state.mark_listening(local.port());
    let permits = Arc::new(tokio::sync::Semaphore::new(MAX_CONNECTIONS));
    loop {
        let (stream, peer) = match listener.accept().await {
            Ok(x) => x,
            Err(e) => {
                tracing::warn!(error = %e, "explorer accept failed");
                continue;
            }
        };
        let Ok(permit) = permits.clone().try_acquire_owned() else {
            drop(stream);
            continue;
        };
        let (tx, state) = (rpc_tx.clone(), state.clone());
        tokio::spawn(async move {
            let _permit = permit;
            if let Err(e) = handle(stream, tx, state).await {
                tracing::debug!(%peer, error = %e, "explorer connection closed");
            }
        });
    }
}

/// Serves the explorer with a dedicated plane (tests): the plane is owned by this loop.
pub async fn serve_explorer_standalone(
    listener: tokio::net::TcpListener,
    mut plane: super::rpc::AutomationControlPlane,
    state: ExplorerState,
) -> Result<()> {
    let (tx, mut rx) = mpsc::channel::<RpcRequest>(16);
    let server = serve_explorer(listener, tx, state);
    tokio::pin!(server);
    loop {
        tokio::select! {
            r = &mut server => return r,
            Some(req) = rx.recv() => {
                let _ = req.reply.send(plane.handle_jsonrpc_line(&req.line));
            }
        }
    }
}

fn headers(extra: &str) -> String {
    format!("Content-Security-Policy: {EXPLORER_CSP}\r\nReferrer-Policy: no-referrer\r\nX-Frame-Options: DENY\r\n{extra}")
}

async fn json_reply(stream: &mut tokio::net::TcpStream, code: u16, body: &str) -> std::io::Result<()> {
    write_response(stream, code, &headers(""), body).await
}

fn same_origin_post(req: &Request) -> std::result::Result<(), HttpError> {
    let host = req.header("host").ok_or(HttpError(403, "missing Host header"))?;
    match req.header("origin") {
        Some(o) if o.strip_prefix("http://").is_some_and(|h| h.eq_ignore_ascii_case(host)) => {}
        _ => return Err(HttpError(403, "same-origin requests only")),
    }
    let ct = req.header("content-type").unwrap_or("");
    if !ct.split(';').next().unwrap_or("").trim().eq_ignore_ascii_case("application/json") {
        return Err(HttpError(415, "Content-Type must be application/json"));
    }
    Ok(())
}

async fn handle(mut stream: tokio::net::TcpStream, rpc_tx: mpsc::Sender<RpcRequest>, state: ExplorerState) -> std::io::Result<()> {
    let req = match tokio::time::timeout(READ_TIMEOUT, read_request(&mut stream)).await {
        Err(_) => return json_reply(&mut stream, 408, &err_body("request timeout")).await,
        Ok(Err(HttpError(code, msg))) => return json_reply(&mut stream, code, &err_body(msg)).await,
        Ok(Ok(r)) => r,
    };
    if let Err(HttpError(code, msg)) = check_origin(&req, None) {
        return json_reply(&mut stream, code, &err_body(msg)).await;
    }
    let path = req.path.split('?').next().unwrap_or("");
    let head_only = req.method == "HEAD";
    match (req.method.as_str(), path) {
        ("GET" | "HEAD", "/explorer" | "/explorer/" | "/explorer/index.html") => asset(&mut stream, "text/html; charset=utf-8", INDEX_HTML, head_only).await,
        ("GET" | "HEAD", "/explorer/explorer.js") => asset(&mut stream, "text/javascript; charset=utf-8", EXPLORER_JS, head_only).await,
        ("GET" | "HEAD", "/explorer/explorer.css") => asset(&mut stream, "text/css; charset=utf-8", EXPLORER_CSS, head_only).await,
        ("POST", "/explorer/session") => session(&mut stream, &req, &state).await,
        ("POST", "/explorer/rpc") => scoped_rpc(&mut stream, &req, &rpc_tx, &state).await,
        (_, "/explorer/session" | "/explorer/rpc" | "/explorer" | "/explorer/" | "/explorer/index.html" | "/explorer/explorer.js" | "/explorer/explorer.css") => {
            json_reply(&mut stream, 405, &err_body("method not allowed")).await
        }
        _ => json_reply(&mut stream, 404, &err_body("not found")).await,
    }
}

async fn asset(stream: &mut tokio::net::TcpStream, content_type: &str, body: &[u8], head_only: bool) -> std::io::Result<()> {
    let extra = headers("");
    let r = Reply { code: 200, content_type, cache_control: "no-store", extra: &extra, head_only };
    write_typed(stream, &r, body).await?;
    stream.shutdown().await
}

async fn session(stream: &mut tokio::net::TcpStream, req: &Request, state: &ExplorerState) -> std::io::Result<()> {
    if let Err(HttpError(code, msg)) = same_origin_post(req) {
        return json_reply(stream, code, &err_body(msg)).await;
    }
    let nonce = std::str::from_utf8(&req.body)
        .ok()
        .and_then(JsonValue::parse)
        .and_then(|v| v.get("nonce").and_then(JsonValue::as_str).map(str::to_string));
    match nonce.and_then(|n| state.redeem(&n)) {
        Some(token) => json_reply(stream, 200, &JsonValue::obj([("token", JsonValue::String(token))]).to_json_string()).await,
        None => json_reply(stream, 401, &err_body("nonce is invalid, used or expired; reopen with :explorer")).await,
    }
}

async fn scoped_rpc(
    stream: &mut tokio::net::TcpStream,
    req: &Request,
    rpc_tx: &mpsc::Sender<RpcRequest>,
    state: &ExplorerState,
) -> std::io::Result<()> {
    if let Err(HttpError(code, msg)) = same_origin_post(req) {
        return json_reply(stream, code, &err_body(msg)).await;
    }
    let presented = req
        .header("authorization")
        .and_then(|v| v.split_once(' '))
        .filter(|(s, _)| s.eq_ignore_ascii_case("bearer"))
        .map(|(_, t)| t.trim())
        .unwrap_or("");
    if !state.token_valid(presented) {
        return json_reply(stream, 401, &err_body("missing or invalid explorer token")).await;
    }
    if req.body.len() > MAX_RPC_BODY {
        return json_reply(stream, 413, &err_body("body too large")).await;
    }
    let Some(JsonValue::Object(obj)) = std::str::from_utf8(&req.body).ok().and_then(JsonValue::parse) else {
        return json_reply(stream, 400, &err_body("body must be one JSON-RPC request object")).await;
    };
    let method = obj.get("method").and_then(JsonValue::as_str).unwrap_or("");
    if !SCOPED_METHODS.contains(&method) {
        return json_reply(stream, 403, &err_body("method not allowed for the explorer")).await;
    }
    if method == "explorer.focus" && !state.allow_focus() {
        return json_reply(stream, 429, &err_body("too many focus requests")).await;
    }
    // The scoped token must not reach other hosts through `on`.
    if obj.get("params").is_some_and(|p| p.get("on").is_some()) {
        return json_reply(stream, 403, &err_body("'on' is not allowed for the explorer")).await;
    }
    let id = match obj.get("id") {
        Some(v @ (JsonValue::Number(_) | JsonValue::String(_))) => v.clone(),
        _ => JsonValue::Null,
    };
    let params = match obj.get("params") {
        Some(p @ JsonValue::Object(_)) => p.clone(),
        None | Some(JsonValue::Null) => JsonValue::obj([] as [(&str, JsonValue); 0]),
        Some(_) => return json_reply(stream, 400, &err_body("params must be an object")).await,
    };
    // Rebuilt from the checked parts: nothing else from the body reaches the control plane.
    let line = JsonValue::obj([
        ("jsonrpc", JsonValue::String("2.0".to_string())),
        ("id", id),
        ("method", JsonValue::String(method.to_string())),
        ("params", params),
    ])
    .to_json_string();
    match rpc_call(rpc_tx, line).await {
        Some(resp) => json_reply(stream, 200, resp.trim_end()).await,
        None => json_reply(stream, 503, &err_body("control plane unavailable")).await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nonce_is_single_use() {
        let s = ExplorerState::default();
        let n = s.mint_nonce(Some(3)).unwrap();
        assert_eq!(n.len(), 32);
        assert!(s.redeem(&n).is_some());
        assert!(s.redeem(&n).is_none(), "a nonce must work once");
    }

    #[test]
    fn expired_nonce_is_refused() {
        let s = ExplorerState::default();
        let n = s.mint_nonce_for(None, Duration::from_millis(0)).unwrap();
        assert!(s.redeem(&n).is_none());
    }

    #[test]
    fn token_dies_with_its_window_only() {
        let s = ExplorerState::default();
        let a = s.redeem(&s.mint_nonce(Some(1)).unwrap()).unwrap();
        let b = s.redeem(&s.mint_nonce(Some(2)).unwrap()).unwrap();
        s.revoke_pane(1);
        assert!(!s.token_valid(&a));
        assert!(s.token_valid(&b));
        s.revoke_all();
        assert!(!s.token_valid(&b));
        assert!(!s.token_valid(""));
    }

    #[test]
    fn focus_is_rate_limited() {
        let s = ExplorerState::default();
        let allowed = (0..30).filter(|_| s.allow_focus()).count();
        assert_eq!(allowed as u32, FOCUS_PER_SECOND);
    }
}
