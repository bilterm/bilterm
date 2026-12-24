//! JSON-RPC handlers for `director.advice.{set,clear,request}` and redacted `director.inspect` payloads.

use super::json::JsonValue;
use super::playbook::AutomationEvent;
use super::rpc::{AutomationControlPlane, SnapshotPolicy};
use super::rpc_director::parse_prompt_hash;
use crate::action::Action;
use crate::wm::director::op::DirectorOp;
use crate::wm::director::types::{parse_target_key, validate_origin};
use crate::wm::director::{AdviceProposal, PaneTargetKey};

/// Parses `{"target":"origin:session:pane_id"}`, `{"key":...}`, or `{"origin","session","pane_id"}`.
pub(super) fn parse_target(params: &JsonValue) -> Result<PaneTargetKey, String> {
    if let Some(raw) = params.as_str() {
        return parse_target_key(raw);
    }
    if let Some(raw) = params
        .get("target")
        .or_else(|| params.get("key"))
        .and_then(JsonValue::as_str)
    {
        return parse_target_key(raw);
    }
    let origin = match params.get("origin") {
        None | Some(JsonValue::Null) => "local".to_string(),
        Some(v) => v
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or("invalid 'origin' parameter")?
            .to_string(),
    };
    validate_origin(&origin)?;
    let session = params
        .get("session")
        .and_then(JsonValue::as_str)
        .filter(|s| !s.is_empty())
        .ok_or("missing 'session' or 'target' parameter")?
        .to_string();
    let pane_id = params
        .get("pane_id")
        .and_then(JsonValue::as_usize)
        .ok_or("missing 'pane_id' or 'target' parameter")?;
    Ok((origin, session, pane_id))
}

/// Builds a redacted `director.inspect` JSON payload including `advice_bundle` (`null` on `!ECHO`).
#[cfg(test)]
pub(super) fn inspect_payload(
    snapshot: &crate::wm::director::BlockerSnapshot,
    ctx: crate::wm::director::advisor::AdviceRecentContext,
) -> JsonValue {
    super::rpc_director::serde_to_json(crate::wm::director::advisor::redacted_inspect_json(
        snapshot, ctx,
    ))
}

impl AutomationControlPlane {
    /// Moves queued `DirectorBlockerDetected` events into the RPC event queue.
    pub(super) fn drain_director_blocker_events(&mut self) {
        for ev in self.wm.take_director_blocker_events() {
            self.push_event(AutomationEvent::DirectorBlockerDetected {
                origin: ev.origin,
                session: ev.session,
                pane_id: ev.pane_id,
                tool_id: ev.tool_id,
                blocker_kind: ev.blocker_kind,
            });
        }
    }

    /// `director.advice.set {target | key | origin/session/pane_id, prompt_hash, proposals | proposal}`.
    pub(super) fn rpc_director_advice_set(
        &mut self,
        params: &JsonValue,
    ) -> Result<JsonValue, String> {
        let target = parse_target(params)?;
        let prompt_hash = parse_prompt_hash(params)?;
        let parsed: Vec<AdviceProposal> = if let Some(arr) = params.get("proposals") {
            serde_json::from_str(&arr.to_json_string())
                .map_err(|e| format!("invalid 'proposals' schema: {e}"))?
        } else if let Some(pv) = params.get("proposal") {
            vec![
                serde_json::from_str(&pv.to_json_string())
                    .map_err(|e| format!("invalid 'proposal' schema: {e}"))?,
            ]
        } else {
            return Err("missing 'proposals' parameter".to_string());
        };
        let count = parsed.len();
        self.apply_with_policy(
            Action::Director(DirectorOp::SetAdvice {
                target: target.clone(),
                prompt_hash,
                proposals: parsed,
            }),
            SnapshotPolicy::Confined,
        )?;
        let stored = self
            .wm
            .director()
            .snapshots()
            .get(&target)
            .is_some_and(|s| {
                s.prompt_hash == prompt_hash && !s.password_locked && s.advice.len() == count
            });
        Ok(JsonValue::obj([
            (
                "status",
                JsonValue::String(
                    if stored {
                        "advice_attached"
                    } else {
                        "stale_advice_ignored"
                    }
                    .to_string(),
                ),
            ),
            ("attached", JsonValue::Bool(stored)),
            ("count", JsonValue::Number(if stored { count } else { 0 } as i64)),
        ]))
    }

    /// `director.advice.clear {target | key | origin/session/pane_id}`.
    pub(super) fn rpc_director_advice_clear(
        &mut self,
        params: &JsonValue,
    ) -> Result<JsonValue, String> {
        let target = parse_target(params)?;
        self.apply_with_policy(
            Action::Director(DirectorOp::ClearAdvice { target }),
            SnapshotPolicy::Confined,
        )?;
        Ok(JsonValue::obj([(
            "status",
            JsonValue::String("cleared".to_string()),
        )]))
    }

    /// `director.advice.request {target | key | origin/session/pane_id}`.
    pub(super) fn rpc_director_advice_request(
        &mut self,
        params: &JsonValue,
    ) -> Result<JsonValue, String> {
        let target = parse_target(params)?;
        let locked = self
            .wm
            .director()
            .snapshots()
            .get(&target)
            .ok_or_else(|| format!("director target not found: {}:{}:{}", target.0, target.1, target.2))?
            .password_locked;
        if locked {
            return Ok(JsonValue::obj([(
                "status",
                JsonValue::String("skipped_echo_lock".to_string()),
            )]));
        }
        self.apply_with_policy(
            Action::Director(DirectorOp::RequestAdvice {
                target: Some(target),
            }),
            SnapshotPolicy::Confined,
        )?;
        Ok(JsonValue::obj([(
            "status",
            JsonValue::String("queued".to_string()),
        )]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wm::director::{BlockerKind, BlockerSnapshot};

    #[test]
    fn parse_target_supports_colon_triples_and_object_fields() {
        let p = JsonValue::parse(r#"{"origin":"local","session":"main","pane_id":5}"#).unwrap();
        assert_eq!(parse_target(&p).unwrap(), ("local".into(), "main".into(), 5));

        let s = JsonValue::parse(r#"{"target":"daemon:build:work:9"}"#).unwrap();
        assert_eq!(
            parse_target(&s).unwrap(),
            ("daemon:build".into(), "work".into(), 9)
        );

        let k = JsonValue::parse(r#"{"key":"daemon:om2:ops:3"}"#).unwrap();
        assert_eq!(
            parse_target(&k).unwrap(),
            ("daemon:om2".into(), "ops".into(), 3)
        );
    }

    #[test]
    fn inspect_payload_redacts_password_locked_tail_and_omits_bundle() {
        let locked = BlockerSnapshot {
            origin: "local".into(),
            session: "main".into(),
            pane_id: 2,
            pane_key: "local:main:2".into(),
            coords: "D:(1,0,0,2)".into(),
            tool_id: None,
            binding_kind: "auto".into(),
            state: "blocked".to_string(),
            blocker_kind: BlockerKind::SudoPassword,
            password_locked: true,
            read_only: false,
            prompt_tail: vec!["[sudo] password for bill:".into()],
            prompt_hash: 1,
            parsed_choices: Vec::new(),
            blocked_since_ms: 1,
            snoozed_until_ms: None,
            advice: Vec::new(),
        };
        let out = inspect_payload(&locked, crate::wm::director::advisor::AdviceRecentContext::default());
        assert_eq!(
            out.get("prompt_tail").and_then(JsonValue::as_array).unwrap()[0].as_str(),
            Some("[redacted: !ECHO password prompt]")
        );
        assert!(matches!(out.get("advice_bundle"), Some(JsonValue::Null)));
        let roundtripped: BlockerSnapshot = serde_json::from_str(&out.to_json_string()).unwrap();
        assert_eq!(roundtripped.pane_id, 2);
    }

    #[test]
    fn rpc_director_advice_set_clear_request_and_echo_lock_skip() {
        let mut p = AutomationControlPlane::new_headless(24, 80);
        let id = p.wm.active_pane_id();
        let sess = p.wm.config().history_session.clone();
        p.wm.pane_mut(id)
            .unwrap()
            .process_pty_output(b"Do you want to proceed? [y/N]\r\n");
        p.wm.refresh_director_snapshots(true);
        let target_str = format!("local:{sess}:{id}");
        let target = ("local".to_string(), sess.clone(), id);
        let hash = p.wm.director().snapshots().get(&target).unwrap().prompt_hash;

        let set_resp = p
            .dispatch_method(
                "director.advice.set",
                &JsonValue::parse(&format!(
                    r#"{{"target":"{target_str}","prompt_hash":"{hash}","proposals":[{{"id":"a1","rank":1,"action":{{"send_choice":"y"}},"payload":"y","confidence":0.9,"risk_class":"safe_read","rationale":"safe","source":"","created_at_ms":0}}]}}"#
                ))
                .unwrap(),
            )
            .unwrap();
        assert_eq!(
            set_resp.get("status").and_then(JsonValue::as_str),
            Some("advice_attached")
        );
        assert_eq!(set_resp.get("count").and_then(JsonValue::as_usize), Some(1));
        assert_eq!(
            p.wm.director().snapshots().get(&target).unwrap().advice[0].source,
            "mcp:advisor"
        );

        let insp = p
            .dispatch_method(
                "director.inspect",
                &JsonValue::obj([("key", JsonValue::String(target_str.clone()))]),
            )
            .unwrap();
        assert!(matches!(insp.get("advice_bundle"), Some(JsonValue::Object(_))));

        let req_resp = p
            .dispatch_method(
                "director.advice.request",
                &JsonValue::obj([("target", JsonValue::String(target_str.clone()))]),
            )
            .unwrap();
        assert_eq!(
            req_resp.get("status").and_then(JsonValue::as_str),
            Some("queued")
        );
        assert_eq!(p.wm.director_mut().take_advice_requests(), vec![target.clone()]);

        let clr_resp = p
            .dispatch_method(
                "director.advice.clear",
                &JsonValue::obj([("target", JsonValue::String(target_str.clone()))]),
            )
            .unwrap();
        assert_eq!(
            clr_resp.get("status").and_then(JsonValue::as_str),
            Some("cleared")
        );
        assert!(p.wm.director().snapshots().get(&target).unwrap().advice.is_empty());

        // !ECHO locked pane skips advice request and omits advice_bundle in inspect.
        {
            let pane = p.wm.pane_mut(id).unwrap();
            pane.process_pty_output(b"[sudo] password for root: ");
            pane.prompt_mut().running_command = Some("sudo ls".into());
        }
        p.wm.refresh_director_snapshots(true);
        let skip = p
            .dispatch_method(
                "director.advice.request",
                &JsonValue::obj([("target", JsonValue::String(target_str.clone()))]),
            )
            .unwrap();
        assert_eq!(
            skip.get("status").and_then(JsonValue::as_str),
            Some("skipped_echo_lock")
        );
        let locked_insp = p
            .dispatch_method(
                "director.inspect",
                &JsonValue::obj([("key", JsonValue::String(target_str))]),
            )
            .unwrap();
        assert!(matches!(locked_insp.get("advice_bundle"), Some(JsonValue::Null)));
    }

    #[tokio::test]
    async fn mcp_and_http_advice_routes_roundtrip() {
        use crate::api::http::RpcRequest;
        use crate::api::http_web::api_route;
        use tokio::sync::mpsc;

        let mut p = AutomationControlPlane::new_headless(24, 80);
        let id = p.wm.active_pane_id();
        let sess = p.wm.config().history_session.clone();
        p.wm.pane_mut(id)
            .unwrap()
            .process_pty_output(b"Do you want to proceed? [y/N]\r\n");
        p.wm.refresh_director_snapshots(true);
        let target_str = format!("local:{sess}:{id}");
        let target = ("local".to_string(), sess, id);
        let hash = p.wm.director().snapshots().get(&target).unwrap().prompt_hash;

        // MCP advice_set, advice_request, advice_clear
        let m_set = p
            .handle_mcp_line(&format!(
                r#"{{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{{"name":"bilterm_director","arguments":{{"action":"advice_set","target":"{target_str}","prompt_hash":"{hash}","proposals":[{{"id":"m1","rank":1,"action":{{"send_choice":"y"}},"payload":"y","confidence":0.9,"risk_class":"safe_read","rationale":"ok","source":"mcp","created_at_ms":1}}]}}}}}}"#
            ))
            .unwrap();
        assert!(m_set.contains("\"isError\":false") && m_set.contains("advice_attached"), "{m_set}");
        let m_req = p
            .handle_mcp_line(&format!(
                r#"{{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{{"name":"bilterm_director","arguments":{{"action":"advice_request","target":"{target_str}"}}}}}}"#
            ))
            .unwrap();
        assert!(m_req.contains("\"isError\":false") && m_req.contains("queued"), "{m_req}");
        let m_clr = p
            .handle_mcp_line(&format!(
                r#"{{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{{"name":"bilterm_director","arguments":{{"action":"advice_clear","target":"{target_str}"}}}}}}"#
            ))
            .unwrap();
        assert!(m_clr.contains("\"isError\":false") && m_clr.contains("cleared"), "{m_clr}");

        // HTTP POST/DELETE /api/director/advice, POST /api/director/advice/request, 405
        let (tx, mut rx) = mpsc::channel::<RpcRequest>(8);
        let srv = tokio::spawn(async move {
            while let Some(req) = rx.recv().await {
                let res = p.handle_jsonrpc_line(&req.line);
                let _ = req.reply.send(res);
            }
        });
        let set_body = format!(
            r#"{{"target":"{target_str}","prompt_hash":"{hash}","proposals":[{{"id":"h1","rank":1,"action":{{"send_choice":"y"}},"payload":"y","confidence":0.8,"risk_class":"safe_read","rationale":"ok","source":"http","created_at_ms":1}}]}}"#
        );
        let (code, body) = api_route(&tx, "POST", "/api/director/advice", set_body.as_bytes()).await;
        assert_eq!(code, 200, "{body}");
        assert!(body.contains("advice_attached"), "{body}");

        let target_body = format!(r#"{{"target":"{target_str}"}}"#);
        let (code, body) = api_route(&tx, "POST", "/api/director/advice/request", target_body.as_bytes()).await;
        assert_eq!(code, 200, "{body}");
        assert!(body.contains("queued"), "{body}");

        let (code, body) = api_route(&tx, "DELETE", "/api/director/advice", target_body.as_bytes()).await;
        assert_eq!(code, 200, "{body}");
        assert!(body.contains("cleared"), "{body}");

        let (code, _) = api_route(&tx, "GET", "/api/director/advice", &[]).await;
        assert_eq!(code, 405);

        drop(tx);
        srv.await.unwrap();
    }

    #[test]
    fn events_poll_emits_director_blocker_detected_with_dedup_and_skips_echo_lock() {
        let mut p = AutomationControlPlane::new_headless(24, 80);
        let id = p.wm.active_pane_id();
        let sess = p.wm.config().history_session.clone();

        // Normal blocker emits once even across repeated refreshes with identical prompt_hash.
        p.wm.pane_mut(id)
            .unwrap()
            .process_pty_output(b"Do you want to proceed? [y/N]\r\n");
        p.wm.refresh_director_snapshots(true);
        p.wm.refresh_director_snapshots(true);
        let evs = p
            .dispatch_method("events.poll", &JsonValue::obj([("drain", JsonValue::Bool(true))]))
            .unwrap();
        let arr = evs.get("events").and_then(JsonValue::as_array).unwrap();
        assert_eq!(arr.len(), 1, "{arr:?}");
        assert_eq!(arr[0].get("type").and_then(JsonValue::as_str), Some("director_blocker_detected"));
        assert_eq!(arr[0].get("origin").and_then(JsonValue::as_str), Some("local"));
        assert_eq!(arr[0].get("session").and_then(JsonValue::as_str), Some(sess.as_str()));
        assert_eq!(arr[0].get("pane_id").and_then(JsonValue::as_usize), Some(id));

        // Steady refresh with same prompt_hash emits nothing.
        p.wm.refresh_director_snapshots(true);
        let steady = p
            .dispatch_method("events.poll", &JsonValue::obj([("drain", JsonValue::Bool(true))]))
            .unwrap();
        assert!(steady.get("events").and_then(JsonValue::as_array).unwrap().is_empty());

        // Changed prompt_hash re-emits.
        p.wm.pane_mut(id)
            .unwrap()
            .process_pty_output(b"\r\nAllow MCP tool read_file?\r\n");
        p.wm.refresh_director_snapshots(true);
        let changed = p
            .dispatch_method("events.poll", &JsonValue::obj([("drain", JsonValue::Bool(true))]))
            .unwrap();
        assert_eq!(changed.get("events").and_then(JsonValue::as_array).unwrap().len(), 1);

        // !ECHO password_locked pane must NEVER emit DirectorBlockerDetected.
        {
            let pane = p.wm.pane_mut(id).unwrap();
            pane.process_pty_output(b"[sudo] password for root: ");
            pane.prompt_mut().running_command = Some("sudo ls".into());
        }
        p.wm.refresh_director_snapshots(true);
        let locked_evs = p
            .dispatch_method("events.poll", &JsonValue::obj([("drain", JsonValue::Bool(true))]))
            .unwrap();
        assert!(
            locked_evs.get("events").and_then(JsonValue::as_array).unwrap().is_empty(),
            "{locked_evs:?}"
        );

        // Unknown target error includes origin.
        let missing = p
            .dispatch_method(
                "director.advice.request",
                &JsonValue::obj([("target", JsonValue::String("daemon:n1:work:99".into()))]),
            )
            .unwrap_err();
        assert!(missing.contains("daemon:n1:work:99"), "{missing}");
    }
}
