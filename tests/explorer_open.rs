//! 3X2 host wiring: `explorer.open` / `:explorer open` start the server on demand, open the page
//! in a browser window, and the window's scoped token ends with the window.

use std::time::Duration;

use bilterm::api::{AutomationControlPlane, JsonValue};
use bilterm::colon_command::parse_colon_command;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

static ENV_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn isolate(dir: &std::path::Path) {
    // Serialized by ENV_LOCK: every test in this file goes through here.
    unsafe {
        std::env::set_var("XDG_CONFIG_HOME", dir);
        std::env::set_var("XDG_STATE_HOME", dir);
        std::env::set_var("BILTERM_NO_BROWSER", "1");
    }
}

fn none() -> JsonValue {
    JsonValue::obj([] as [(&str, JsonValue); 0])
}

/// Serves the explorer's RPC channel from a second plane (the "host loop"), for the test.
fn attach(plane: &AutomationControlPlane) {
    let (tx, mut rx) = tokio::sync::mpsc::channel::<bilterm::api::RpcRequest>(16);
    let mut host = AutomationControlPlane::new_headless(24, 80);
    tokio::spawn(async move {
        while let Some(req) = rx.recv().await {
            let _ = req.reply.send(host.handle_jsonrpc_line(&req.line));
        }
    });
    plane.wm.explorer_state().attach_runtime(tx, tokio::runtime::Handle::current());
}

async fn raw(port: u16, req: String) -> String {
    let mut s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    s.write_all(req.as_bytes()).await.unwrap();
    let mut out = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(5), s.read_to_end(&mut out)).await;
    String::from_utf8_lossy(&out).into_owned()
}
fn status(r: &str) -> u16 {
    r.split(' ').nth(1).and_then(|c| c.parse().ok()).unwrap_or(0)
}
fn post(port: u16, path: &str, auth: Option<&str>, b: &str) -> String {
    let auth = auth.map(|t| format!("Authorization: Bearer {t}\r\n")).unwrap_or_default();
    format!(
        "POST {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: http://127.0.0.1:{port}\r\n{auth}Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{b}",
        b.len()
    )
}

/// `(port, nonce)` from the URL the newest browser window was opened on.
fn page_url(plane: &AutomationControlPlane) -> (usize, u16, String) {
    let id = *plane.wm.browser_window_ids().last().expect("an explorer window");
    let url = plane.wm.pane(id).unwrap().browser_canvas().unwrap().current_url().to_string();
    let rest = url.strip_prefix("http://127.0.0.1:").unwrap_or_else(|| panic!("unexpected url {url}"));
    let (port, tail) = rest.split_once("/explorer/?n=").unwrap_or_else(|| panic!("unexpected url {url}"));
    (id, port.parse().unwrap(), tail.to_string())
}

#[tokio::test(flavor = "multi_thread")]
async fn without_a_host_loop_it_says_so_and_opens_nothing() {
    let _g = ENV_LOCK.lock().await;
    let dir = tempfile::tempdir().unwrap();
    isolate(dir.path());
    let mut cp = AutomationControlPlane::new_headless(24, 80);
    let err = cp.dispatch_method("explorer.open", &none()).unwrap_err();
    assert!(err.contains("not available"), "{err}");
    assert!(cp.wm.browser_window_ids().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn open_serves_the_page_and_the_token_dies_with_the_window() {
    let _g = ENV_LOCK.lock().await;
    let dir = tempfile::tempdir().unwrap();
    isolate(dir.path());
    let mut cp = AutomationControlPlane::new_headless(24, 80);
    attach(&cp);

    let r = cp.dispatch_method("explorer.open", &none()).unwrap();
    assert_eq!(r.get("status").and_then(JsonValue::as_str), Some("opened"));
    let (pane, port, nonce) = page_url(&cp);
    assert_eq!(r.get("port").and_then(JsonValue::as_usize), Some(port as usize));

    let page = raw(port, format!("GET /explorer/ HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n")).await;
    assert_eq!(status(&page), 200, "{page}");

    let ex = raw(port, post(port, "/explorer/session", None, &format!(r#"{{"nonce":"{nonce}"}}"#))).await;
    assert_eq!(status(&ex), 200, "{ex}");
    let token = JsonValue::parse(ex.split("\r\n\r\n").nth(1).unwrap()).unwrap().get("token").and_then(JsonValue::as_str).unwrap().to_string();
    let call = r#"{"jsonrpc":"2.0","id":1,"method":"explorer.graph","params":{}}"#;
    assert_eq!(status(&raw(port, post(port, "/explorer/rpc", Some(&token), call)).await), 200);
    // the nonce in the window's URL is already spent
    let replay = raw(port, post(port, "/explorer/session", None, &format!(r#"{{"nonce":"{nonce}"}}"#))).await;
    assert_eq!(status(&replay), 401);

    // closing the window ends its token
    assert!(cp.wm.remove_pane(pane));
    assert_eq!(status(&raw(port, post(port, "/explorer/rpc", Some(&token), call)).await), 401);

    // opening again reuses the server and works with a fresh nonce
    cp.dispatch_method("explorer.open", &none()).unwrap();
    let (_, port2, nonce2) = page_url(&cp);
    assert_eq!(port2, port, "the listener is started once");
    assert_ne!(nonce2, nonce);
    assert_eq!(status(&raw(port, post(port, "/explorer/session", None, &format!(r#"{{"nonce":"{nonce2}"}}"#))).await), 200);
}

#[tokio::test(flavor = "multi_thread")]
async fn colon_open_and_external_use_the_same_path() {
    let _g = ENV_LOCK.lock().await;
    let dir = tempfile::tempdir().unwrap();
    isolate(dir.path());
    let mut cp = AutomationControlPlane::new_headless(24, 80);
    attach(&cp);

    let a = parse_colon_command(":explorer open").expect("colon").expect("parses");
    cp.wm.apply(a).unwrap();
    assert_eq!(cp.wm.browser_window_ids().len(), 1, "{:?}", cp.wm.active_pane().status_message());

    // --external opens no window; headless it reports what it would open
    let b = parse_colon_command(":explorer open --external").expect("colon").expect("parses");
    cp.wm.apply(b).unwrap();
    assert_eq!(cp.wm.browser_window_ids().len(), 1);
    assert!(cp.wm.active_pane().status_message().unwrap_or("").contains("would open http://127.0.0.1:"), "{:?}", cp.wm.active_pane().status_message());

    let r = cp.dispatch_method("explorer.open", &JsonValue::obj([("external", JsonValue::String("yes".into()))]));
    assert!(r.is_err(), "external must be a boolean");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_explorer_window_refuses_to_navigate_away_and_other_windows_do_not() {
    let _g = ENV_LOCK.lock().await;
    let dir = tempfile::tempdir().unwrap();
    isolate(dir.path());
    let mut cp = AutomationControlPlane::new_headless(24, 80);
    attach(&cp);
    cp.dispatch_method("explorer.open", &none()).unwrap();
    let (pane, port, _) = page_url(&cp);
    let before = cp.wm.pane(pane).unwrap().browser_canvas().unwrap().current_url().to_string();
    assert!(cp.wm.pane(pane).unwrap().browser_canvas().unwrap().is_locked());

    // RPC, colon and the nav bar's own path all go through BrowserCanvasState::navigate
    for url in ["https://example.com/", "http://127.0.0.1:1/", &format!("http://127.0.0.1:{port}@evil.example/"), "http://localhost:80/"] {
        let params = JsonValue::obj([("action", JsonValue::String("open".into())), ("pane_id", JsonValue::Number(pane as i64)), ("url", JsonValue::String(url.into()))]);
        let _ = cp.dispatch_method("browser.control", &params);
        let now = cp.wm.pane(pane).unwrap().browser_canvas().unwrap().current_url().to_string();
        assert_eq!(now, before, "{url} moved the explorer window");
        let direct = cp.wm.pane_mut(pane).unwrap().browser_canvas_mut().unwrap().navigate(url);
        assert!(direct.is_err(), "{url} was accepted");
    }
    // staying on the origin is allowed
    let same = format!("http://127.0.0.1:{port}/explorer/");
    cp.wm.pane_mut(pane).unwrap().browser_canvas_mut().unwrap().navigate(&same).unwrap();

    // an ordinary browser window is not locked
    cp.wm.focus_and_raise(1);
    let r = cp.dispatch_method("browser.window", &JsonValue::obj([("url", JsonValue::String("https://example.com/".into()))])).unwrap();
    let other = r.get("pane_id").and_then(JsonValue::as_usize).unwrap();
    assert!(!cp.wm.pane(other).unwrap().browser_canvas().unwrap().is_locked());
    cp.wm.pane_mut(other).unwrap().browser_canvas_mut().unwrap().navigate("https://example.org/").unwrap();
}
