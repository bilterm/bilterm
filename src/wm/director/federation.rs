//! Multi-daemon federation over local Unix JSON-RPC sockets (Spec 1 §3.2).

use std::path::{Path, PathBuf};
use std::time::Duration;

use super::types::BlockerSnapshot;
use crate::api::JsonValue;
use crate::secure_fs::{read_private_secret, validate_safe_name};

pub const FEDERATION_TIMEOUT_MS: u64 = 500;
pub const BACKOFF_BASE_MS: u64 = 500;
pub const BACKOFF_MAX_MS: u64 = 30_000;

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
    let mut out = Vec::new();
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
            if validate_safe_name(stem).is_err() {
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
        let path = PathBuf::from(raw.trim());
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if validate_safe_name(stem).is_err() {
            continue;
        }
        if out.iter().any(|p| p.socket_path == path) {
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
    serde_json::from_str(&items_val.to_json_string())
        .map_err(|e| format!("daemon '{}' invalid items payload: {e}", peer.name))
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
    let mut fields = vec![
        ("jsonrpc".to_string(), JsonValue::String("2.0".into())),
        ("id".to_string(), JsonValue::Number(1)),
        ("method".to_string(), JsonValue::String(method.into())),
        ("params".to_string(), params),
    ];
    if let Some(tok) = token {
        let tok_str = tok.expose().trim().to_string();
        fields.push(("token".to_string(), JsonValue::String(tok_str)));
    }
    let line = format!("{}\n", JsonValue::obj(fields).to_json_string());
    let timeout = Duration::from_millis(FEDERATION_TIMEOUT_MS);

    tokio::time::timeout(timeout, async {
        let stream = UnixStream::connect(&peer.socket_path)
            .await
            .map_err(|e| format!("connect {}: {e}", peer.socket_path.display()))?;
        let (r, mut w) = stream.into_split();
        w.write_all(line.as_bytes())
            .await
            .map_err(|e| format!("write {}: {e}", peer.socket_path.display()))?;
        w.flush()
            .await
            .map_err(|e| format!("flush {}: {e}", peer.socket_path.display()))?;
        let mut resp_line = String::new();
        BufReader::new(r.take(4 * 1024 * 1024))
            .read_line(&mut resp_line)
            .await
            .map_err(|e| format!("read {}: {e}", peer.socket_path.display()))?;
        let val = JsonValue::parse(&resp_line)
            .ok_or_else(|| format!("daemon '{}' returned invalid JSON", peer.name))?;
        if let Some(err) = val.get("error") {
            let msg = err
                .get("message")
                .and_then(JsonValue::as_str)
                .unwrap_or("remote RPC error");
            return Err(format!("daemon '{}': {msg}", peer.name));
        }
        val.get("result")
            .cloned()
            .ok_or_else(|| format!("daemon '{}' response missing 'result'", peer.name))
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
}
