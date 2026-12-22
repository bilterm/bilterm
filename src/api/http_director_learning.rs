//! REST adapters for the Director learning surface: `GET /api/director/{policy,history,rules}` and
//! `POST /api/director/policy/{pause,resume}`. They only map to `director.*` RPC methods.

use super::json::JsonValue;

fn query_param<'a>(full_path: &'a str, key: &str) -> Option<&'a str> {
    full_path
        .split_once('?')?
        .1
        .split('&')
        .find_map(|kv| kv.split_once('=').filter(|(k, _)| *k == key).map(|(_, v)| v))
}

fn truthy(full_path: &str, key: &str) -> bool {
    matches!(query_param(full_path, key), Some("1" | "true"))
}

/// `(rpc method, params)` for a Director learning route, or `None` when it is not one.
pub(super) fn route(method: &str, segs: &[&str], full_path: &str) -> Option<(&'static str, JsonValue)> {
    let none = || JsonValue::obj([] as [(&str, JsonValue); 0]);
    match (method, segs) {
        ("GET", ["director", "policy"]) => Some(("director.policy", none())),
        ("POST", ["director", "policy", "pause"]) => Some(("director.auto.pause", none())),
        ("POST", ["director", "policy", "resume"]) => Some(("director.auto.resume", none())),
        ("GET", ["director", "history"]) => {
            let limit = query_param(full_path, "limit").and_then(|v| v.parse::<i64>().ok()).unwrap_or(50);
            Some((
                "director.history",
                JsonValue::obj([
                    ("auto_only", JsonValue::Bool(truthy(full_path, "auto"))),
                    ("limit", JsonValue::Number(limit)),
                ]),
            ))
        }
        ("GET", ["director", "rules"]) => Some((
            "director.rules",
            JsonValue::obj([("candidates_only", JsonValue::Bool(truthy(full_path, "candidates")))]),
        )),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_rest_routes_to_rpc_methods() {
        let (m, p) = route("GET", &["director", "history"], "/api/director/history?auto=1&limit=7").unwrap();
        assert_eq!(m, "director.history");
        assert_eq!(p.get("auto_only").and_then(JsonValue::as_bool), Some(true));
        assert_eq!(p.get("limit").and_then(JsonValue::as_usize), Some(7));
        assert_eq!(route("POST", &["director", "policy", "pause"], "").unwrap().0, "director.auto.pause");
        assert_eq!(route("POST", &["director", "policy", "resume"], "").unwrap().0, "director.auto.resume");
        assert!(route("POST", &["director", "rules"], "").is_none());
        assert_eq!(route("GET", &["director", "rules"], "/x?candidates=true").unwrap().0, "director.rules");
    }
}
