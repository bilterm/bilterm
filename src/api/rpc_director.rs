//! JSON-RPC handlers for `tool.*` and `director.*` (Spec 1 §4.2).

use super::json::JsonValue;
use super::rpc::{AutomationControlPlane, SnapshotPolicy};
use crate::action::Action;
use crate::wm::director::op::DirectorOp;
use crate::wm::director::types::{parse_target_key, validate_origin};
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

fn parse_target(params: &JsonValue) -> Result<PaneTargetKey, String> {
    if let Some(raw) = params.as_str() {
        return parse_target_key(raw);
    }
    if let Some(raw) = params.get("key").and_then(JsonValue::as_str) {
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
        Some(JsonValue::Number(n)) => {
            u64::try_from(*n).map_err(|_| "invalid 'prompt_hash' parameter".to_string())
        }
        // Accept decimal u64 strings so FNV-1a hashes above i64::MAX round-trip losslessly.
        Some(JsonValue::String(s)) => s
            .parse::<u64>()
            .map_err(|_| "invalid 'prompt_hash' parameter".to_string()),
        Some(_) => Err("invalid 'prompt_hash' parameter".to_string()),
        None => Err("missing 'prompt_hash' parameter".to_string()),
    }
}

/// Converts `serde_json::Value` to `JsonValue`, stringifying integers above `i64::MAX`
/// (e.g. FNV-1a `u64` `prompt_hash` values) because `JsonValue::Number` is signed `i64`.
fn serde_to_json(v: serde_json::Value) -> JsonValue {
    match v {
        serde_json::Value::Null => JsonValue::Null,
        serde_json::Value::Bool(b) => JsonValue::Bool(b),
        serde_json::Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                JsonValue::Number(i)
            } else if let Some(u) = n.as_u64() {
                JsonValue::String(u.to_string())
            } else if let Some(f) = n.as_f64().filter(|f| f.is_finite()) {
                JsonValue::Float(f)
            } else {
                JsonValue::String(n.to_string())
            }
        }
        serde_json::Value::String(s) => JsonValue::String(s),
        serde_json::Value::Array(arr) => {
            JsonValue::Array(arr.into_iter().map(serde_to_json).collect())
        }
        serde_json::Value::Object(map) => JsonValue::Object(
            map.into_iter()
                .map(|(k, val)| (k, serde_to_json(val)))
                .collect(),
        ),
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
        let val: serde_json::Value = serde_json::from_str(&raw)
            .map_err(|_| "internal JSON serialization error".to_string())?;
        Ok(serde_to_json(val))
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
#[path = "rpc_director_tests.rs"]
mod tests;
