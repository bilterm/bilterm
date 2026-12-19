//! Multi-daemon federation over local Unix JSON-RPC sockets (Spec 1 §3.2).

use std::path::{Path, PathBuf};
#[cfg(unix)]
use std::time::Duration;

use super::types::BlockerSnapshot;
use crate::api::JsonValue;
#[cfg(unix)]
use crate::secure_fs::read_private_secret;
use crate::secure_fs::validate_safe_name;

pub const FEDERATION_TIMEOUT_MS: u64 = 500;
pub const BACKOFF_BASE_MS: u64 = 500;
pub const BACKOFF_MAX_MS: u64 = 30_000;
#[cfg(unix)]
const MAX_RPC_RESPONSE_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DaemonPeer {
    pub name: String,
    pub socket_path: PathBuf,
    pub token_path: Option<PathBuf>,
}

pub fn next_backoff_ms(prev_ms: u64) -> u64 {
    if prev_ms == 0 {
        BACKOFF_BASE_MS
    } else {
        prev_ms.saturating_mul(2).min(BACKOFF_MAX_MS)
    }
}

/// Discovers sibling sockets under `<runtime_dir>/daemons/*.sock` plus explicit configured paths.
pub fn discover_daemon_peers(runtime_dir: &Path, configured: &[String]) -> Vec<DaemonPeer> {
    let mut out: Vec<DaemonPeer> = Vec::new();
    let daemons_dir = runtime_dir.join("daemons");
    if let Ok(rd) = std::fs::read_dir(&daemons_dir) {
        for entry in rd.flatten() {
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()) != Some("sock") {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            if validate_safe_name(stem).is_err() || out.iter().any(|p| p.name == stem) {
                continue;
            }
            let token_path = daemons_dir.join(format!("{stem}.token"));
            out.push(DaemonPeer {
                name: stem.to_string(),
                socket_path: path,
                token_path: token_path.exists().then_some(token_path),
            });
        }
    }
    for raw in configured {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let path = PathBuf::from(trimmed);
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if validate_safe_name(stem).is_err() {
            continue;
        }
        if out.iter().any(|p| p.socket_path == path || p.name == stem) {
            continue;
        }
        let token = path.with_extension("token");
        out.push(DaemonPeer {
            name: stem.to_string(),
            socket_path: path,
            token_path: token.exists().then_some(token),
        });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// Queries a remote daemon's `director.queue` RPC within `FEDERATION_TIMEOUT_MS`.
pub async fn poll_peer_queue(peer: &DaemonPeer) -> Result<Vec<BlockerSnapshot>, String> {
    let result = forward_peer_rpc(
        peer,
        "director.queue",
        JsonValue::obj([("include_snoozed", JsonValue::Bool(true))]),
    )
    .await?;
    let items_val = result
        .get("items")
        .ok_or_else(|| format!("daemon '{}' director.queue missing 'items'", peer.name))?;
    let items: Vec<BlockerSnapshot> = serde_json::from_str(&items_val.to_json_string())
        .map_err(|e| format!("daemon '{}' invalid items payload: {e}", peer.name))?;
    for item in &items {
        if let Some(tool_id) = item.tool_id.as_deref() {
            validate_safe_name(tool_id)
                .map_err(|e| format!("daemon '{}' invalid tool_id '{tool_id}': {e}", peer.name))?;
        }
    }
    Ok(items)
}

#[cfg(unix)]
fn build_rpc_line(id: i64, method: &str, params: JsonValue) -> String {
    let payload = JsonValue::obj([
        ("jsonrpc", JsonValue::String("2.0".into())),
        ("id", JsonValue::Number(id)),
        ("method", JsonValue::String(method.into())),
        ("params", params),
    ]);
    format!("{}\n", payload.to_json_string())
}

#[cfg(unix)]
fn parse_rpc_result(peer_name: &str, line: &str) -> Result<JsonValue, String> {
    let val = JsonValue::parse(line.trim())
        .ok_or_else(|| format!("daemon '{peer_name}' returned invalid JSON"))?;
    if let Some(err) = val.get("error") {
        let msg = err
            .get("message")
            .and_then(JsonValue::as_str)
            .unwrap_or("remote RPC error");
        return Err(format!("daemon '{peer_name}': {msg}"));
    }
    val.get("result")
        .cloned()
        .ok_or_else(|| format!("daemon '{peer_name}' response missing 'result'"))
}

/// Sends a single length-bounded JSON-RPC 2.0 request over `peer.socket_path` (500ms timeout).
#[cfg(unix)]
pub async fn forward_peer_rpc(
    peer: &DaemonPeer,
    method: &str,
    params: JsonValue,
) -> Result<JsonValue, String> {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
    use tokio::net::UnixStream;

    let token = match peer.token_path.as_deref() {
        Some(p) => Some(read_private_secret(p).map_err(|e| format!("token read failed: {e}"))?),
        None => None,
    };
    let req_line = build_rpc_line(1, method, params);
    let timeout = Duration::from_millis(FEDERATION_TIMEOUT_MS);

    tokio::time::timeout(timeout, async {
        let stream = UnixStream::connect(&peer.socket_path)
            .await
            .map_err(|e| format!("connect {}: {e}", peer.socket_path.display()))?;
        let (r, mut w) = stream.into_split();
        let mut reader = BufReader::new(r.take(MAX_RPC_RESPONSE_BYTES));

        if let Some(tok) = token {
            let auth_params = JsonValue::obj([("token", JsonValue::String(tok.expose().trim().to_string()))]);
            let auth_line = build_rpc_line(0, "auth.login", auth_params);
            w.write_all(auth_line.as_bytes())
                .await
                .map_err(|e| format!("write {}: {e}", peer.socket_path.display()))?;
            w.flush()
                .await
                .map_err(|e| format!("flush {}: {e}", peer.socket_path.display()))?;
            let mut auth_reply = String::new();
            reader
                .read_line(&mut auth_reply)
                .await
                .map_err(|e| format!("read {}: {e}", peer.socket_path.display()))?;
            parse_rpc_result(&peer.name, &auth_reply)?;
        }

        w.write_all(req_line.as_bytes())
            .await
            .map_err(|e| format!("write {}: {e}", peer.socket_path.display()))?;
        w.flush()
            .await
            .map_err(|e| format!("flush {}: {e}", peer.socket_path.display()))?;
        let mut resp_line = String::new();
        reader
            .read_line(&mut resp_line)
            .await
            .map_err(|e| format!("read {}: {e}", peer.socket_path.display()))?;
        parse_rpc_result(&peer.name, &resp_line)
    })
    .await
    .map_err(|_| format!("daemon '{}' timed out after {FEDERATION_TIMEOUT_MS}ms", peer.name))?
}

#[cfg(not(unix))]
pub async fn forward_peer_rpc(
    peer: &DaemonPeer,
    _method: &str,
    _params: JsonValue,
) -> Result<JsonValue, String> {
    Err(format!("unix socket federation unsupported for '{}'", peer.name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_doubles_and_caps_at_30s() {
        assert_eq!(next_backoff_ms(0), 500);
        assert_eq!(next_backoff_ms(500), 1000);
        assert_eq!(next_backoff_ms(16_000), 30_000);
        assert_eq!(next_backoff_ms(30_000), 30_000);
    }

    #[test]
    fn discovers_daemons_dir_sockets_and_configured_peers() {
        let dir = crate::secure_fs::short_tempdir();
        let daemons = dir.path().join("daemons");
        std::fs::create_dir_all(&daemons).unwrap();
        let sock_a = daemons.join("alpha.sock");
        std::fs::write(&sock_a, b"").unwrap();
        let sock_b = dir.path().join("beta.sock");
        std::fs::write(&sock_b, b"").unwrap();

        let peers = discover_daemon_peers(
            dir.path(),
            &[sock_b.display().to_string(), "/tmp/CON.sock".to_string()],
        );
        let names: Vec<&str> = peers.iter().map(|p| p.name.as_str()).collect();
        assert!(names.contains(&"alpha"), "{names:?}");
        assert!(names.contains(&"beta"), "{names:?}");
        assert!(!names.contains(&"CON"), "{names:?}");
    }

    #[test]
    fn discover_daemon_peers_skips_empty_and_deduplicates_by_name_and_path() {
        let dir = crate::secure_fs::short_tempdir();
        let daemons = dir.path().join("daemons");
        std::fs::create_dir_all(&daemons).unwrap();
        std::fs::write(daemons.join("alpha.sock"), b"").unwrap();

        let custom_dir = dir.path().join("custom");
        std::fs::create_dir_all(&custom_dir).unwrap();
        let dup_alpha = custom_dir.join("alpha.sock");
        let beta_first = custom_dir.join("beta.sock");
        let beta_second = dir.path().join("beta.sock");

        let peers = discover_daemon_peers(
            dir.path(),
            &[
                String::new(),
                "   ".into(),
                dup_alpha.display().to_string(),
                beta_first.display().to_string(),
                beta_second.display().to_string(),
            ],
        );
        let names: Vec<&str> = peers.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, vec!["alpha", "beta"]);
        assert_eq!(peers[0].socket_path, daemons.join("alpha.sock"));
        assert_eq!(peers[1].socket_path, beta_first);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn polls_mock_unix_socket_and_reports_unreachable_without_panicking() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        use tokio::net::UnixListener;

        let dir = crate::secure_fs::short_tempdir();
        let sock = dir.path().join("mockd.sock");
        let listener = UnixListener::bind(&sock).unwrap();
        let srv = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let (r, mut w) = stream.into_split();
            let mut lines = BufReader::new(r).lines();
            let req = lines.next_line().await.unwrap().unwrap();
            assert!(req.contains("director.queue"));
            let resp = r#"{"jsonrpc":"2.0","id":1,"result":{"items":[{"origin":"local","session":"s1","pane_id":2,"pane_key":"k","coords":"D0:(W0,s1,Y2,P2)","tool_id":"pi","binding_kind":"auto","state":"blocked","blocker_kind":{"kind":"yes_no"},"password_locked":false,"read_only":false,"prompt_tail":["Proceed? [y/N]"],"prompt_hash":42,"parsed_choices":[],"blocked_since_ms":100,"snoozed_until_ms":null,"advice":[]}]}}"#;
            w.write_all(format!("{resp}\n").as_bytes()).await.unwrap();
        });

        let peer = DaemonPeer { name: "mockd".into(), socket_path: sock, token_path: None };
        let items = poll_peer_queue(&peer).await.unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].tool_id.as_deref(), Some("pi"));
        srv.await.unwrap();

        let dead = DaemonPeer {
            name: "dead".into(),
            socket_path: dir.path().join("missing.sock"),
            token_path: None,
        };
        assert!(poll_peer_queue(&dead).await.is_err());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn forward_peer_rpc_performs_auth_login_handshake_when_token_configured() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        use tokio::net::UnixListener;

        let dir = crate::secure_fs::short_tempdir();
        let sock = dir.path().join("authed.sock");
        let tok_path = dir.path().join("authed.token");
        crate::secure_fs::write_private_file(&tok_path, b"secret-token-value\n").unwrap();

        let listener = UnixListener::bind(&sock).unwrap();
        let srv = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let (r, mut w) = stream.into_split();
            let mut lines = BufReader::new(r).lines();

            let auth_line = lines.next_line().await.unwrap().unwrap();
            let auth_json = JsonValue::parse(&auth_line).unwrap();
            assert_eq!(auth_json.get("method").and_then(JsonValue::as_str), Some("auth.login"));
            assert_eq!(
                auth_json.get("params").and_then(|p| p.get("token")).and_then(JsonValue::as_str),
                Some("secret-token-value")
            );
            assert!(auth_json.get("token").is_none(), "token must not be top-level: {auth_line}");
            w.write_all(b"{\"jsonrpc\":\"2.0\",\"id\":0,\"result\":{\"authenticated\":true}}\n")
                .await
                .unwrap();

            let req_line = lines.next_line().await.unwrap().unwrap();
            let req_json = JsonValue::parse(&req_line).unwrap();
            assert_eq!(req_json.get("method").and_then(JsonValue::as_str), Some("director.queue"));
            assert!(req_json.get("token").is_none());
            w.write_all(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"ok\":true}}\n")
                .await
                .unwrap();
        });

        let peer = DaemonPeer {
            name: "authed".into(),
            socket_path: sock,
            token_path: Some(tok_path),
        };
        let res = forward_peer_rpc(
            &peer,
            "director.queue",
            JsonValue::obj([("include_snoozed", JsonValue::Bool(true))]),
        )
        .await
        .unwrap();
        assert_eq!(res.get("ok").and_then(JsonValue::as_bool), Some(true));
        srv.await.unwrap();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn poll_peer_queue_rejects_unsafe_remote_tool_id() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        use tokio::net::UnixListener;

        let dir = crate::secure_fs::short_tempdir();
        let sock = dir.path().join("unsafe.sock");
        let listener = UnixListener::bind(&sock).unwrap();
        let srv = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let (r, mut w) = stream.into_split();
            let mut lines = BufReader::new(r).lines();
            let _ = lines.next_line().await.unwrap().unwrap();
            let resp = r#"{"jsonrpc":"2.0","id":1,"result":{"items":[{"origin":"local","session":"s1","pane_id":2,"pane_key":"k","coords":"D0:(W0,s1,Y2,P2)","tool_id":"../bad","binding_kind":"auto","state":"blocked","blocker_kind":{"kind":"yes_no"},"password_locked":false,"read_only":false,"prompt_tail":["Proceed? [y/N]"],"prompt_hash":42,"parsed_choices":[],"blocked_since_ms":100,"snoozed_until_ms":null,"advice":[]}]}}"#;
            w.write_all(format!("{resp}\n").as_bytes()).await.unwrap();
        });

        let peer = DaemonPeer { name: "unsafe".into(), socket_path: sock, token_path: None };
        let err = poll_peer_queue(&peer).await.unwrap_err();
        assert!(err.contains("invalid tool_id"), "{err}");
        srv.await.unwrap();
    }
}
