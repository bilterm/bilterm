//! 3X2: the explorer's loopback server: assets and CSP, nonce -> scoped token, and the scope wall.

use std::time::Duration;

use bilterm::api::{AutomationControlPlane, EXPLORER_CSP, ExplorerState, serve_explorer_standalone};
use bilterm::wm::WindowManager;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

static ENV_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

struct Fixture {
    addr: std::net::SocketAddr,
    state: ExplorerState,
    _dir: tempfile::TempDir,
    _guard: tokio::sync::MutexGuard<'static, ()>,
}

async fn start() -> Fixture {
    let guard = ENV_LOCK.lock().await;
    let dir = tempfile::tempdir().unwrap();
    // Serialized by ENV_LOCK: every test in this file goes through here.
    unsafe {
        std::env::set_var("XDG_CONFIG_HOME", dir.path());
        std::env::set_var("XDG_STATE_HOME", dir.path());
    }
    let sessions = dir.path().join("sessions").to_string_lossy().into_owned();
    let mut saver = WindowManager::new_headless(24, 80);
    saver.config_mut().session_dir = Some(sessions.clone());
    saver.save_session("other").unwrap();
    let mut plane = AutomationControlPlane::new_headless(24, 80);
    plane.wm.config_mut().session_dir = Some(sessions);

    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    let state = ExplorerState::default();
    tokio::spawn(serve_explorer_standalone(l, plane, state.clone()));
    Fixture { addr, state, _dir: dir, _guard: guard }
}

async fn raw(addr: std::net::SocketAddr, req: &str) -> String {
    let mut s = TcpStream::connect(addr).await.unwrap();
    s.write_all(req.as_bytes()).await.unwrap();
    let mut out = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(5), s.read_to_end(&mut out)).await;
    String::from_utf8_lossy(&out).into_owned()
}

fn status(r: &str) -> u16 {
    r.split(' ').nth(1).and_then(|c| c.parse().ok()).unwrap_or(0)
}
fn body(r: &str) -> &str {
    r.split("\r\n\r\n").nth(1).unwrap_or("")
}

fn get(addr: std::net::SocketAddr, path: &str) -> String {
    format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\n\r\n")
}

fn post(addr: std::net::SocketAddr, path: &str, auth: Option<&str>, origin: Option<&str>, ctype: &str, b: &str) -> String {
    let auth = auth.map(|t| format!("Authorization: Bearer {t}\r\n")).unwrap_or_default();
    let origin = origin.map(|o| format!("Origin: {o}\r\n")).unwrap_or_default();
    format!("POST {path} HTTP/1.1\r\nHost: {addr}\r\n{auth}{origin}Content-Type: {ctype}\r\nContent-Length: {}\r\n\r\n{b}", b.len())
}

async fn token(f: &Fixture, pane: Option<usize>) -> String {
    let nonce = f.state.mint_nonce(pane).unwrap();
    let origin = format!("http://{}", f.addr);
    let r = raw(f.addr, &post(f.addr, "/explorer/session", None, Some(&origin), "application/json", &format!(r#"{{"nonce":"{nonce}"}}"#))).await;
    assert_eq!(status(&r), 200, "{r}");
    let v = bilterm::api::JsonValue::parse(body(&r)).unwrap();
    v.get("token").and_then(bilterm::api::JsonValue::as_str).unwrap().to_string()
}

async fn rpc(f: &Fixture, tok: &str, b: &str) -> String {
    let origin = format!("http://{}", f.addr);
    raw(f.addr, &post(f.addr, "/explorer/rpc", Some(tok), Some(&origin), "application/json", b)).await
}

#[tokio::test]
async fn assets_carry_the_exact_csp_and_never_cors() {
    let f = start().await;
    for (path, ctype) in [("/explorer/", "text/html"), ("/explorer/explorer.js", "text/javascript"), ("/explorer/explorer.css", "text/css")] {
        let r = raw(f.addr, &get(f.addr, path)).await;
        assert_eq!(status(&r), 200, "{path}: {r}");
        assert!(r.contains(&format!("Content-Security-Policy: {EXPLORER_CSP}\r\n")), "{path}: CSP missing or different:\n{r}");
        assert!(r.contains(ctype), "{path}");
        assert!(r.contains("X-Content-Type-Options: nosniff") && r.contains("Cache-Control: no-store"), "{path}");
        assert!(!r.to_ascii_lowercase().contains("access-control-"), "{path}: CORS header present");
    }
    let page = raw(f.addr, &get(f.addr, "/explorer/")).await;
    assert!(!body(&page).contains("<script>"), "no inline script under this CSP");
}

#[tokio::test]
async fn bad_host_and_cross_origin_are_refused_and_other_routes_do_not_exist() {
    let f = start().await;
    let r = raw(f.addr, "GET /explorer/ HTTP/1.1\r\nHost: evil.example\r\n\r\n").await;
    assert_eq!(status(&r), 403, "{r}");
    let r = raw(f.addr, &format!("GET /explorer/ HTTP/1.1\r\nHost: {}\r\nOrigin: http://evil.example\r\n\r\n", f.addr)).await;
    assert_eq!(status(&r), 403, "{r}");
    for p in ["/rpc", "/health", "/events", "/api/health", "/ws", "/tokens.css", "/explorer/../rpc"] {
        assert_eq!(status(&raw(f.addr, &get(f.addr, p)).await), 404, "{p} must not exist on the explorer server");
    }
    let r = raw(f.addr, &format!("OPTIONS /explorer/rpc HTTP/1.1\r\nHost: {}\r\nOrigin: http://evil.example\r\nAccess-Control-Request-Method: POST\r\n\r\n", f.addr)).await;
    assert!(status(&r) == 403 || status(&r) == 405, "{r}");
    assert!(!r.to_ascii_lowercase().contains("access-control-allow"));
}

#[tokio::test]
async fn nonce_exchange_works_once_and_needs_the_pages_own_origin() {
    let f = start().await;
    let nonce = f.state.mint_nonce(Some(1)).unwrap();
    let b = format!(r#"{{"nonce":"{nonce}"}}"#);
    let origin = format!("http://{}", f.addr);
    // wrong origin / no origin / wrong content type: refused and the nonce stays unspent
    assert_eq!(status(&raw(f.addr, &post(f.addr, "/explorer/session", None, Some("http://evil.example"), "application/json", &b)).await), 403);
    assert_eq!(status(&raw(f.addr, &post(f.addr, "/explorer/session", None, None, "application/json", &b)).await), 403);
    assert_eq!(status(&raw(f.addr, &post(f.addr, "/explorer/session", None, Some(&origin), "text/plain", &b)).await), 415);
    let ok = raw(f.addr, &post(f.addr, "/explorer/session", None, Some(&origin), "application/json", &b)).await;
    assert_eq!(status(&ok), 200, "{ok}");
    let again = raw(f.addr, &post(f.addr, "/explorer/session", None, Some(&origin), "application/json", &b)).await;
    assert_eq!(status(&again), 401, "a nonce must work once");
    let junk = raw(f.addr, &post(f.addr, "/explorer/session", None, Some(&origin), "application/json", r#"{"nonce":"nope"}"#)).await;
    assert_eq!(status(&junk), 401);
}

#[tokio::test]
async fn scoped_token_reads_the_graph_and_focuses_across_sessions() {
    let f = start().await;
    let t = token(&f, Some(7)).await;
    let r = rpc(&f, &t, r#"{"jsonrpc":"2.0","id":1,"method":"explorer.graph","params":{}}"#).await;
    assert_eq!(status(&r), 200, "{r}");
    assert!(body(&r).contains(r#""name":"other""#) && body(&r).contains(r#""id":1"#), "{r}");
    let r = rpc(&f, &t, r#"{"jsonrpc":"2.0","id":2,"method":"explorer.focus","params":{"session":"other"}}"#).await;
    assert!(body(&r).contains(r#""status":"focused""#), "{r}");
    let g = rpc(&f, &t, r#"{"jsonrpc":"2.0","id":3,"method":"explorer.graph","params":{}}"#).await;
    assert!(body(&g).contains(r#""active_session":"other""#), "focus did not switch: {g}");
}

#[tokio::test]
async fn scoped_token_cannot_call_anything_else() {
    let f = start().await;
    let t = token(&f, Some(7)).await;
    for m in [
        r#"{"jsonrpc":"2.0","id":1,"method":"pane.send","params":{"text":"id\n"}}"#,
        r#"{"jsonrpc":"2.0","id":1,"method":"pane.exec","params":{"command":"id"}}"#,
        r#"{"jsonrpc":"2.0","id":1,"method":"pane.send_keys","params":{"keys":"a"}}"#,
        r#"{"jsonrpc":"2.0","id":1,"method":"session.map","params":{"op":"open"}}"#,
        r#"{"jsonrpc":"2.0","id":1,"method":"config.set","params":{"key":"x","value":"y"}}"#,
        r#"{"jsonrpc":"2.0","id":1,"method":"workspace.select","params":{"name":"other"}}"#,
        r#"{"jsonrpc":"2.0","id":1,"method":"workspace.status","params":{}}"#,
        r#"{"jsonrpc":"2.0","id":1,"method":"wm.command","params":{"command":":q"}}"#,
        r#"{"jsonrpc":"2.0","id":1,"method":"browser.window","params":{"url":"http://evil.example"}}"#,
        r#"{"jsonrpc":"2.0","id":1,"method":"Explorer.Graph","params":{}}"#,
        r#"{"jsonrpc":"2.0","id":1,"method":"explorer.graph ","params":{}}"#,
        r#"{"jsonrpc":"2.0","id":1,"params":{}}"#,
    ] {
        let r = rpc(&f, &t, m).await;
        assert_eq!(status(&r), 403, "{m} must be refused:\n{r}");
        assert!(!body(&r).contains("result"), "{m} produced a result: {r}");
    }
    // a batch is not one request object
    let r = rpc(&f, &t, r#"[{"jsonrpc":"2.0","id":1,"method":"explorer.graph"},{"jsonrpc":"2.0","id":2,"method":"pane.send","params":{"text":"x"}}]"#).await;
    assert_eq!(status(&r), 400, "{r}");
    // and nothing from the refused calls changed the workspace
    let g = rpc(&f, &t, r#"{"jsonrpc":"2.0","id":9,"method":"explorer.graph","params":{}}"#).await;
    assert!(body(&g).contains(r#""active_session":"default""#), "{g}");
}

#[tokio::test]
async fn scoped_token_cannot_reach_other_hosts_with_on() {
    let f = start().await;
    let t = token(&f, Some(7)).await;
    // `explorer.graph` is allowed for this token; `on` on it is not.
    let r = rpc(&f, &t, r#"{"jsonrpc":"2.0","id":1,"method":"explorer.graph","params":{"on":"box"}}"#).await;
    assert_eq!(status(&r), 403, "{r}");
    assert!(body(&r).contains("'on' is not allowed for the explorer"), "{r}");
    assert!(!body(&r).contains("result"), "{r}");
}

#[tokio::test]
async fn missing_wrong_or_revoked_tokens_get_401() {
    let f = start().await;
    let b = r#"{"jsonrpc":"2.0","id":1,"method":"explorer.graph","params":{}}"#;
    let origin = format!("http://{}", f.addr);
    assert_eq!(status(&raw(f.addr, &post(f.addr, "/explorer/rpc", None, Some(&origin), "application/json", b)).await), 401);
    assert_eq!(status(&rpc(&f, "not-a-token", b).await), 401);
    let a = token(&f, Some(1)).await;
    let c = token(&f, Some(2)).await;
    assert_eq!(status(&rpc(&f, &a, b).await), 200);
    f.state.revoke_pane(1);
    assert_eq!(status(&rpc(&f, &a, b).await), 401, "a token must die with its window");
    assert_eq!(status(&rpc(&f, &c, b).await), 200, "another window's token is unaffected");
    f.state.revoke_all();
    assert_eq!(status(&rpc(&f, &c, b).await), 401);
    // a nonce is not a token
    let n = f.state.mint_nonce(None).unwrap();
    assert_eq!(status(&rpc(&f, &n, b).await), 401);
}

#[tokio::test]
async fn focus_is_rate_limited() {
    let f = start().await;
    let t = token(&f, None).await;
    let b = r#"{"jsonrpc":"2.0","id":1,"method":"explorer.focus","params":{"session":"default"}}"#;
    let mut limited = 0;
    for _ in 0..14 {
        if status(&rpc(&f, &t, b).await) == 429 {
            limited += 1;
        }
    }
    assert!(limited >= 3, "expected the 11th..14th focus within a second to be refused, got {limited}");
}
