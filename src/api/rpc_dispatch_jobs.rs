//! JSON-RPC 2.0 and MCP handlers for `pane.spawn` and `dispatch.*` (`UNI-R01`).
//!
//! Every operation lowers to `Action::Dispatch(DispatchOp)` and executes through
//! `WindowManager::apply` via `AutomationControlPlane::apply_with_data`.

use crate::action::Action;
use crate::api::json::JsonValue;
use crate::api::rpc::AutomationControlPlane;
use crate::wm::dispatch::{DispatchBatchSpec, DispatchJobSpec, DispatchOp};

impl AutomationControlPlane {
    /// `pane.spawn` -> spawns one dispatched build/agent pane from a `DispatchJobSpec`.
    pub(super) fn rpc_pane_spawn(&mut self, params: &JsonValue) -> Result<JsonValue, String> {
        if let Some(err) = self.no_pty_error("pane.spawn") {
            return Err(err);
        }
        let spec: DispatchJobSpec = serde_json::from_str(&params.to_json_string())
            .map_err(|e| format!("invalid dispatch job spec: {e}"))?;
        spec.validate(self.wm.config().api.allow_dispatch_hooks)?;
        self.apply_with_data(Action::Dispatch(DispatchOp::Spawn(Box::new(spec))))
    }

    /// `dispatch.batch` -> runs a `v1` dispatch batch from inline JSON fields or raw `spec`/`toml`.
    pub(super) fn rpc_dispatch_batch(&mut self, params: &JsonValue) -> Result<JsonValue, String> {
        if let Some(err) = self.no_pty_error("dispatch.batch") {
            return Err(err);
        }
        let batch = if let Some(raw) = params
            .get("spec")
            .or_else(|| params.get("toml"))
            .and_then(JsonValue::as_str)
        {
            DispatchBatchSpec::parse_str(raw)?
        } else {
            serde_json::from_str(&params.to_json_string())
                .map_err(|e| format!("invalid dispatch batch spec: {e}"))?
        };
        batch.validate(self.wm.config().api.allow_dispatch_hooks)?;
        self.apply_with_data(Action::Dispatch(DispatchOp::Batch(batch)))
    }

    /// `dispatch.status` `{job_id}` -> job status JSON.
    pub(super) fn rpc_dispatch_status(&mut self, params: &JsonValue) -> Result<JsonValue, String> {
        let job_id = params
            .get("job_id")
            .and_then(JsonValue::as_str)
            .ok_or_else(|| "missing 'job_id' parameter".to_string())?;
        self.apply_with_data(Action::Dispatch(DispatchOp::Status {
            job_id: job_id.to_string(),
        }))
    }

    /// `dispatch.list` -> `{jobs: [...]}`.
    pub(super) fn rpc_dispatch_list(&mut self, _params: &JsonValue) -> Result<JsonValue, String> {
        self.apply_with_data(Action::Dispatch(DispatchOp::List))
    }

    /// `dispatch.cancel` `{job_id, signal_only?}` -> updated job status JSON.
    pub(super) fn rpc_dispatch_cancel(&mut self, params: &JsonValue) -> Result<JsonValue, String> {
        let job_id = params
            .get("job_id")
            .and_then(JsonValue::as_str)
            .ok_or_else(|| "missing 'job_id' parameter".to_string())?;
        let signal_only = params
            .get("signal_only")
            .or_else(|| params.get("signal"))
            .and_then(JsonValue::as_bool)
            .unwrap_or(false);
        self.apply_with_data(Action::Dispatch(DispatchOp::Cancel {
            job_id: job_id.to_string(),
            signal_only,
        }))
    }
}

/// Maps `bilterm_dispatch` MCP `action` argument to its backing RPC method.
pub(super) fn mcp_dispatch_method(args: &JsonValue) -> Option<&'static str> {
    match args.get("action").and_then(JsonValue::as_str)? {
        "spawn" => Some("pane.spawn"),
        "batch" => Some("dispatch.batch"),
        "list" => Some("dispatch.list"),
        "status" => Some("dispatch.status"),
        "cancel" => Some("dispatch.cancel"),
        _ => None,
    }
}

/// Schema definition for the `bilterm_dispatch` MCP tool (kept outside `mcp.rs` for `ARCH-R04`).
pub(super) fn mcp_dispatch_tool() -> JsonValue {
    AutomationControlPlane::mcp_tool_schema(
        "bilterm_dispatch",
        "Dispatch build or agent jobs into Bilterm panes, run v1 JSON/TOML batches, inspect status, list active/completed jobs, or cancel running jobs.",
        &[
            ("action", "string", "Operation: spawn | batch | list | status | cancel (required)"),
            ("job_id", "string", "Unique job ID (required for spawn, status, cancel)"),
            ("kind", "string", "Job kind for spawn: build | agent"),
            ("session", "string", "Optional target session name"),
            ("placement", "string", "Placement: split_h | split_v | tab | float | minimized"),
            ("cwd", "string", "Working directory for the spawned pane"),
            ("title", "string", "Initial window title"),
            ("command", "string", "Shell command to submit for build jobs"),
            ("agent", "string", "Agent profile name for agent jobs"),
            ("prompt", "string", "Initial prompt for agent jobs"),
            ("env", "object", "Extra environment variables (reserved BILTERM_* keys rejected)"),
            ("worktree", "object", "Local git worktree target: {slug, branch?}"),
            ("remote", "string", "SSH destination or named remote profile"),
            ("status_file", "string", "Status JSON filename under <runtime>/dispatch/"),
            ("on_done", "object", "Completion actions: {webhook? (loopback HTTP), hook? (gated)}"),
            ("focus", "boolean", "Focus the dispatched pane after spawning"),
            ("signal_only", "boolean", "For cancel: send Ctrl-C instead of closing the pane"),
            ("spec", "string", "For batch: raw v1 JSON or TOML batch specification"),
            ("version", "integer", "For inline batch: spec version (must be 1)"),
            ("batch_id", "string", "Optional batch correlation ID"),
            ("best_effort", "boolean", "For batch: continue remaining jobs if one fails"),
            ("jobs", "array", "For inline batch: array of DispatchJobSpec objects"),
        ],
    )
}

#[cfg(test)]
mod tests {
    use crate::api::{AutomationControlPlane, JsonValue};

    #[test]
    fn rpc_and_mcp_enforce_no_host_ptys_and_hooks_gate() {
        let mut no_pty = AutomationControlPlane::new_headless(24, 80).with_no_pty_daemon("model");
        let spawn_params = JsonValue::parse(r#"{"job_id":"b1","kind":"build","command":"echo hi"}"#).unwrap();
        let err = no_pty.dispatch_method("pane.spawn", &spawn_params).unwrap_err();
        assert!(err.starts_with("no_host_ptys:"), "unexpected error: {err}");

        let batch_params = JsonValue::parse(
            r#"{"version":1,"jobs":[{"job_id":"b1","kind":"build","command":"echo hi"}]}"#,
        )
        .unwrap();
        let err = no_pty.dispatch_method("dispatch.batch", &batch_params).unwrap_err();
        assert!(err.starts_with("no_host_ptys:"), "unexpected error: {err}");

        let colon_err = no_pty
            .dispatch_method(
                "wm.command",
                &JsonValue::obj([(
                    "command",
                    JsonValue::String(r#":dispatch spawn {"job_id":"b1","kind":"build"}"#.into()),
                )]),
            )
            .unwrap_err();
        assert!(colon_err.starts_with("no_host_ptys:"), "unexpected error: {colon_err}");

        // Read-only dispatch.list still works on a PTY-less daemon.
        let list = no_pty
            .dispatch_method("dispatch.list", &JsonValue::obj([] as [(&str, JsonValue); 0]))
            .unwrap();
        assert_eq!(list.get("jobs").and_then(JsonValue::as_array).map(<[JsonValue]>::len), Some(0));

        // Hooks refused unless allow_dispatch_hooks is enabled.
        let mut plane = AutomationControlPlane::new_headless(24, 80);
        let hook_params = JsonValue::parse(
            r#"{"job_id":"h1","kind":"build","on_done":{"hook":"echo done"}}"#,
        )
        .unwrap();
        let err = plane.dispatch_method("pane.spawn", &hook_params).unwrap_err();
        assert!(err.contains("allow_dispatch_hooks"), "unexpected error: {err}");

        // Spawn -> list -> status -> cancel roundtrip through RPC and MCP.
        let spawned = plane.dispatch_method("pane.spawn", &spawn_params).unwrap();
        assert_eq!(spawned.get("job_id").and_then(JsonValue::as_str), Some("b1"));
        assert_eq!(spawned.get("state").and_then(JsonValue::as_str), Some("running"));

        let listed = plane
            .dispatch_method("dispatch.list", &JsonValue::obj([] as [(&str, JsonValue); 0]))
            .unwrap();
        assert_eq!(listed.get("jobs").and_then(JsonValue::as_array).map(<[JsonValue]>::len), Some(1));

        let status = plane
            .dispatch_method(
                "dispatch.status",
                &JsonValue::obj([("job_id", JsonValue::String("b1".into()))]),
            )
            .unwrap();
        assert_eq!(status.get("job_id").and_then(JsonValue::as_str), Some("b1"));

        let cancelled = plane
            .dispatch_method(
                "dispatch.cancel",
                &JsonValue::obj([("job_id", JsonValue::String("b1".into()))]),
            )
            .unwrap();
        assert_eq!(cancelled.get("state").and_then(JsonValue::as_str), Some("cancelled"));

        let mcp_resp = plane
            .handle_mcp_line(
                r#"{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"bilterm_dispatch","arguments":{"action":"list"}}}"#,
            )
            .expect("mcp reply");
        assert!(mcp_resp.contains(r#""isError":false"#), "{mcp_resp}");
        assert!(mcp_resp.contains("b1"), "{mcp_resp}");

        let tools = AutomationControlPlane::mcp_tools_list();
        assert!(tools.to_json_string().contains("bilterm_dispatch"));
    }
}
