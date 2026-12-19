//! JSON-RPC handlers for `tool.*` and `director.*` (Spec 1 §4.2).

use super::json::JsonValue;
use super::rpc::{AutomationControlPlane, SnapshotPolicy};
use crate::action::Action;
use crate::wm::director::op::DirectorOp;
use crate::wm::director::{AdviceProposal, PaneTargetKey};
use crate::wm::tool_registry::ToolDescriptor;
use crate::wm::tool_registry::op::ToolRegistryOp;

pub const TOOL_DIRECTOR_METHODS: &[&str] = &[
    "tool.register",
    "tool.unregister",
    "tool.list",
    "tool.bind",
    "tool.unbind",
    "tool.status",
    "director.queue",
    "director.inspect",
    "director.unblock",
    "director.batch_unblock",
    "director.snooze",
    "director.advice.set",
];

fn parse_target_str(raw: &str) -> Result<PaneTargetKey, String> {
    // Split from the right so daemon origins containing colons (e.g. `daemon:node2:main:1`) round-trip.
    let mut it = raw.rsplitn(3, ':');
    let pane_raw = it.next().ok_or("invalid 'key' (origin:session:pane)")?;
    let session = it
        .next()
        .filter(|s| !s.is_empty())
        .ok_or("invalid 'key' (origin:session:pane)")?;
    let origin = it
        .next()
        .filter(|s| !s.is_empty())
        .ok_or("invalid 'key' (origin:session:pane)")?;
    let pane_id = pane_raw
        .parse::<usize>()
        .map_err(|_| "invalid pane id in 'key'")?;
    Ok((origin.to_string(), session.to_string(), pane_id))
}

fn parse_target(params: &JsonValue) -> Result<PaneTargetKey, String> {
    if let Some(raw) = params.as_str() {
        return parse_target_str(raw);
    }
    if let Some(raw) = params.get("key").and_then(JsonValue::as_str) {
        return parse_target_str(raw);
    }
    let origin = match params.get("origin") {
        None | Some(JsonValue::Null) => "local".to_string(),
        Some(v) => v
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or("invalid 'origin' parameter")?
            .to_string(),
    };
    let session = params
        .get("session")
        .and_then(JsonValue::as_str)
        .filter(|s| !s.is_empty())
        .ok_or("missing 'session' parameter")?
        .to_string();
    let pane_id = params
        .get("pane_id")
        .and_then(JsonValue::as_usize)
        .ok_or("missing 'pane_id' parameter")?;
    Ok((origin, session, pane_id))
}

fn opt_bool(params: &JsonValue, key: &str) -> Result<bool, String> {
    match params.get(key) {
        None | Some(JsonValue::Null) => Ok(false),
        Some(v) => v
            .as_bool()
            .ok_or_else(|| format!("'{key}' must be a boolean")),
    }
}

fn opt_usize(params: &JsonValue, key: &str) -> Result<Option<usize>, String> {
    match params.get(key) {
        None | Some(JsonValue::Null) => Ok(None),
        Some(v) => v
            .as_usize()
            .map(Some)
            .ok_or_else(|| format!("invalid '{key}' parameter")),
    }
}

fn opt_str(params: &JsonValue, key: &str) -> Result<Option<String>, String> {
    match params.get(key) {
        None | Some(JsonValue::Null) => Ok(None),
        Some(v) => v
            .as_str()
            .map(|s| Some(s.to_string()))
            .ok_or_else(|| format!("'{key}' must be a string")),
    }
}

fn parse_prompt_hash(params: &JsonValue) -> Result<u64, String> {
    match params.get("prompt_hash") {
        Some(JsonValue::Number(n)) => Ok(*n as u64),
        // Accept decimal u64 strings so FNV-1a hashes above i64::MAX round-trip losslessly.
        Some(JsonValue::String(s)) => s
            .parse::<u64>()
            .map_err(|_| "invalid 'prompt_hash' parameter".to_string()),
        Some(_) => Err("invalid 'prompt_hash' parameter".to_string()),
        None => Err("missing 'prompt_hash' parameter".to_string()),
    }
}

impl AutomationControlPlane {
    fn apply_director_action(&mut self, action: Action, method: &str) -> Result<JsonValue, String> {
        self.wm.take_command_data();
        self.apply_with_policy(action, SnapshotPolicy::Trusted)?;
        let raw = self
            .wm
            .take_command_data()
            .ok_or_else(|| format!("no {method} data"))?;
        JsonValue::parse(&raw).ok_or_else(|| "internal JSON serialization error".to_string())
    }

    pub(super) fn rpc_tool_or_director(
        &mut self,
        method: &str,
        params: &JsonValue,
    ) -> Result<JsonValue, String> {
        let action = match method {
            "tool.register" => {
                let tv = params.get("tool").unwrap_or(params);
                let tool: ToolDescriptor = serde_json::from_str(&tv.to_json_string())
                    .map_err(|e| format!("invalid tool descriptor: {e}"))?;
                Action::ToolRegistry(ToolRegistryOp::Register { tool })
            }
            "tool.unregister" => {
                let id = params
                    .get("id")
                    .and_then(JsonValue::as_str)
                    .ok_or("missing 'id' parameter")?
                    .to_string();
                Action::ToolRegistry(ToolRegistryOp::Unregister { id })
            }
            "tool.list" => Action::ToolRegistry(ToolRegistryOp::List),
            "tool.bind" => {
                let tool_id = params
                    .get("tool_id")
                    .and_then(JsonValue::as_str)
                    .ok_or("missing 'tool_id' parameter")?
                    .to_string();
                let pane_id = opt_usize(params, "pane_id")?;
                let by = opt_str(params, "registered_by")?
                    .unwrap_or_else(|| "rpc".to_string());
                Action::ToolRegistry(ToolRegistryOp::Bind {
                    pane_id,
                    tool_id,
                    registered_by: by,
                })
            }
            "tool.unbind" => {
                let pane_id = opt_usize(params, "pane_id")?;
                Action::ToolRegistry(ToolRegistryOp::Unbind { pane_id })
            }
            "tool.status" => Action::ToolRegistry(ToolRegistryOp::Status),
            "director.queue" => {
                let filter = opt_str(params, "filter")?;
                let include_snoozed = opt_bool(params, "include_snoozed")?;
                Action::Director(DirectorOp::Queue {
                    filter,
                    include_snoozed,
                })
            }
            "director.inspect" => Action::Director(DirectorOp::Inspect {
                key: parse_target(params)?,
            }),
            "director.unblock" => {
                let key = parse_target(params)?;
                let choice = opt_str(params, "choice")?;
                let text = opt_str(params, "text")?;
                let force_echo_lock = opt_bool(params, "force_echo_lock")?;
                Action::Director(DirectorOp::Unblock {
                    key,
                    choice,
                    text,
                    force_echo_lock,
                })
            }
            "director.batch_unblock" => {
                if opt_bool(params, "force_echo_lock")? {
                    return Err(
                        "refused: force_echo_lock is not allowed on director.batch_unblock"
                            .to_string(),
                    );
                }
                let arr = params
                    .get("keys")
                    .and_then(JsonValue::as_array)
                    .ok_or("missing 'keys' array")?;
                let mut keys = Vec::with_capacity(arr.len());
                for item in arr {
                    keys.push(parse_target(item)?);
                }
                let choice = opt_str(params, "choice")?.unwrap_or_else(|| "y".to_string());
                Action::Director(DirectorOp::BatchUnblock { keys, choice })
            }
            "director.snooze" => {
                let key = parse_target(params)?;
                let secs = match params.get("secs") {
                    None | Some(JsonValue::Null) => None,
                    Some(v) => Some(
                        v.as_i64()
                            .filter(|&n| n >= 0)
                            .map(|n| n as u64)
                            .ok_or("invalid 'secs' parameter")?,
                    ),
                };
                Action::Director(DirectorOp::Snooze { key, secs })
            }
            "director.advice.set" => {
                let target = parse_target(params)?;
                let prompt_hash = parse_prompt_hash(params)?;
                let proposals: Vec<AdviceProposal> = if let Some(arr) = params.get("proposals") {
                    serde_json::from_str(&arr.to_json_string())
                        .map_err(|e| format!("invalid advice proposals: {e}"))?
                } else if let Some(pv) = params.get("proposal") {
                    vec![
                        serde_json::from_str(&pv.to_json_string())
                            .map_err(|e| format!("invalid advice proposal: {e}"))?,
                    ]
                } else {
                    return Err("missing 'proposals' parameter".to_string());
                };
                Action::Director(DirectorOp::SetAdvice {
                    target,
                    prompt_hash,
                    proposals,
                })
            }
            _ => return Err(format!("Method not found: {method}")),
        };
        self.apply_director_action(action, method)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::http::RpcRequest;
    use crate::api::http_web::api_route;
    use tokio::sync::mpsc;

    fn sample_tool_json(id: &str) -> JsonValue {
        JsonValue::parse(&format!(
            r#"{{"id":"{id}","label":"Custom","kind":"custom","match_argv":["{id}"],"match_titles":[],"match_env":[],"working_patterns":[],"blocked_patterns":[],"error_patterns":[],"approval_rules":[],"supports_osc133":false,"supports_resume":false}}"#
        ))
        .unwrap()
    }

    fn blocker_plane() -> (AutomationControlPlane, String, u64) {
        let mut p = AutomationControlPlane::new_headless(24, 80);
        let id = p.wm.active_pane_id();
        let session = p.wm.config().history_session.clone();
        p.wm.pane_mut(id)
            .unwrap()
            .process_pty_output(b"Do you want to proceed? [y/N]\r\n");
        let q = p
            .dispatch_method("director.queue", &JsonValue::obj([] as [(&str, JsonValue); 0]))
            .unwrap();
        let item = &q.get("items").and_then(JsonValue::as_array).unwrap()[0];
        let hash = item
            .get("prompt_hash")
            .and_then(JsonValue::as_i64)
            .unwrap() as u64;
        (p, format!("local:{session}:{id}"), hash)
    }

    #[test]
    fn parse_target_str_supports_daemon_origins_with_colons() {
        assert_eq!(
            parse_target_str("local:main:2").unwrap(),
            ("local".into(), "main".into(), 2)
        );
        assert_eq!(
            parse_target_str("daemon:node2:main:3").unwrap(),
            ("daemon:node2".into(), "main".into(), 3)
        );
        for bad in ["", ":main:2", "local::2", "a:b", "local:main:xyz"] {
            assert!(parse_target_str(bad).is_err(), "expected err for {bad:?}");
        }
    }

    #[test]
    fn rpc_tool_and_director_roundtrip_and_security_guards() {
        let (mut p, key, hash) = blocker_plane();
        let pane_id = p.wm.active_pane_id();

        let reg = p
            .dispatch_method(
                "tool.register",
                &JsonValue::obj([("tool", sample_tool_json("rpc-tool"))]),
            )
            .unwrap();
        assert_eq!(reg.get("status").and_then(JsonValue::as_str), Some("registered"));
        assert!(p.dispatch_method("tool.list", &JsonValue::Null).unwrap().to_json_string().contains("rpc-tool"));
        assert_eq!(
            p.dispatch_method("tool.status", &JsonValue::Null)
                .unwrap()
                .get("runtime")
                .and_then(JsonValue::as_i64),
            Some(1)
        );
        p.dispatch_method(
            "tool.bind",
            &JsonValue::obj([
                ("tool_id", JsonValue::String("rpc-tool".into())),
                ("pane_id", JsonValue::Number(pane_id as i64)),
            ]),
        )
        .unwrap();
        p.dispatch_method(
            "tool.unbind",
            &JsonValue::obj([("pane_id", JsonValue::Number(pane_id as i64))]),
        )
        .unwrap();
        p.dispatch_method(
            "tool.unregister",
            &JsonValue::obj([("id", JsonValue::String("rpc-tool".into()))]),
        )
        .unwrap();

        let inspected = p
            .dispatch_method("director.inspect", &JsonValue::obj([("key", JsonValue::String(key.clone()))]))
            .unwrap();
        assert_eq!(inspected.get("pane_id").and_then(JsonValue::as_usize), Some(pane_id));

        let proposal = JsonValue::parse(
            r#"{"id":"a1","rank":1,"action":{"send_choice":"y"},"payload":"y","confidence":0.9,"risk_class":"safe_read","rationale":"ok","source":"adv","created_at_ms":1}"#,
        )
        .unwrap();
        p.dispatch_method(
            "director.advice.set",
            &JsonValue::obj([
                ("key", JsonValue::String(key.clone())),
                ("prompt_hash", JsonValue::String(hash.to_string())),
                ("proposal", proposal),
            ]),
        )
        .unwrap();

        p.dispatch_method(
            "director.snooze",
            &JsonValue::obj([
                ("key", JsonValue::String(key.clone())),
                ("secs", JsonValue::Number(60)),
            ]),
        )
        .unwrap();
        let q_hidden = p.dispatch_method("director.queue", &JsonValue::Null).unwrap();
        assert!(q_hidden.get("items").and_then(JsonValue::as_array).unwrap().is_empty());
        let q_all = p
            .dispatch_method(
                "director.queue",
                &JsonValue::obj([("include_snoozed", JsonValue::Bool(true))]),
            )
            .unwrap();
        assert_eq!(q_all.get("items").and_then(JsonValue::as_array).unwrap().len(), 1);

        // batch_unblock must refuse force_echo_lock: true.
        let batch_err = p
            .dispatch_method(
                "director.batch_unblock",
                &JsonValue::obj([
                    ("keys", JsonValue::Array(vec![JsonValue::String(key.clone())])),
                    ("choice", JsonValue::String("y".into())),
                    ("force_echo_lock", JsonValue::Bool(true)),
                ]),
            )
            .unwrap_err();
        assert!(batch_err.contains("force_echo_lock"), "{batch_err}");

        // PROT (read_only) panes must refuse both unblock and batch_unblock.
        p.wm.pane_mut(pane_id).unwrap().set_read_only(true);
        let prot_err = p
            .dispatch_method(
                "director.unblock",
                &JsonValue::obj([
                    ("key", JsonValue::String(key.clone())),
                    ("choice", JsonValue::String("y".into())),
                    ("force_echo_lock", JsonValue::Bool(true)),
                ]),
            )
            .unwrap_err();
        assert!(prot_err.contains("PROT"), "{prot_err}");
        let prot_batch = p
            .dispatch_method(
                "director.batch_unblock",
                &JsonValue::obj([
                    ("keys", JsonValue::Array(vec![JsonValue::String(key.clone())])),
                    ("choice", JsonValue::String("y".into())),
                ]),
            )
            .unwrap_err();
        assert!(prot_batch.contains("PROT"), "{prot_batch}");
    }

    #[test]
    fn no_host_ptys_daemon_refuses_director_unblock_and_batch_unblock() {
        let mut p = AutomationControlPlane::new_headless(24, 80).with_no_pty_daemon("stub");
        assert!(p.dispatch_method("tool.list", &JsonValue::Null).is_ok());
        assert!(p.dispatch_method("director.queue", &JsonValue::Null).is_ok());
        for m in ["director.unblock", "director.batch_unblock"] {
            let err = p.dispatch_method(m, &JsonValue::Null).unwrap_err();
            assert!(err.starts_with("no_host_ptys:"), "{m}: {err}");
        }
    }

    #[test]
    fn mcp_exposes_tool_registry_and_director_tools() {
        let mut p = AutomationControlPlane::new_headless(24, 80);
        let list = p
            .handle_mcp_line(r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#)
            .unwrap();
        assert!(list.contains("bilterm_tool_registry") && list.contains("bilterm_director"));

        let ok = p
            .handle_mcp_line(
                r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"bilterm_tool_registry","arguments":{"action":"status"}}}"#,
            )
            .unwrap();
        assert!(ok.contains("\"isError\":false") && ok.contains("total"), "{ok}");

        let bad = p
            .handle_mcp_line(
                r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"bilterm_director","arguments":{"action":"bogus"}}}"#,
            )
            .unwrap();
        assert!(bad.contains("invalid 'action' parameter"), "{bad}");
    }

    #[tokio::test]
    async fn http_api_routes_cover_tools_and_director() {
        let (tx, mut rx) = mpsc::channel::<RpcRequest>(8);
        let mut plane = AutomationControlPlane::new_headless(24, 80);
        let srv = tokio::spawn(async move {
            while let Some(req) = rx.recv().await {
                let res = plane.handle_jsonrpc_line(&req.line);
                let _ = req.reply.send(res);
            }
        });

        let (code, body) = api_route(&tx, "GET", "/api/tools", &[]).await;
        assert_eq!(code, 200, "{body}");
        assert!(body.contains("claude"), "{body}");

        let (code, body) = api_route(&tx, "GET", "/api/tools/status", &[]).await;
        assert_eq!(code, 200, "{body}");
        assert!(body.contains("runtime"), "{body}");

        let (code, body) = api_route(&tx, "GET", "/api/director/queue?filter=alpha&include_snoozed=true", &[]).await;
        assert_eq!(code, 200, "{body}");
        assert!(body.contains("items"), "{body}");

        let (code, _) = api_route(&tx, "POST", "/api/tools/register", b"[]").await;
        assert_eq!(code, 400);

        let (code, _) = api_route(&tx, "POST", "/api/tools", &[]).await;
        assert_eq!(code, 405);

        let (code, _) = api_route(&tx, "GET", "/api/director/unblock", &[]).await;
        assert_eq!(code, 405);

        let (code, _) = api_route(&tx, "POST", "/api/director/advice/set", b"{}").await;
        assert_eq!(code, 400);

        drop(tx);
        srv.await.unwrap();
    }
}
