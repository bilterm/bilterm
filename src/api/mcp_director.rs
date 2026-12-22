//! MCP action-to-RPC mapping helpers for `bilterm_director` advice actions (keeps `mcp.rs` lean).

use super::json::JsonValue;

/// Maps `bilterm_director` advice `action` arguments to their JSON-RPC method names.
pub(super) fn director_advice_method(args: &JsonValue) -> Option<&'static str> {
    match args.get("action").and_then(JsonValue::as_str)? {
        "advice_set" => Some("director.advice.set"),
        "advice_clear" => Some("director.advice.clear"),
        "advice_request" => Some("director.advice.request"),
        _ => None,
    }
}
