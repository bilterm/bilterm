//! JSON-RPC handlers for `session.restore.status|now|pause|resume` (R1).
//!
//! Each method builds the same `Action::Restore*` as the `:restore ...` colon form and runs it
//! through `WindowManager::apply`. `now` launches a saved command, so it needs
//! `[api] allow_config_write` like other API-triggered process launches.

use super::json::JsonValue;
use super::rpc::{AutomationControlPlane, SnapshotPolicy};
use crate::action::Action;

/// Builds the action for `session.restore.<verb>`; `None` for an unknown verb.
pub(super) fn restore_action(verb: &str, p: &JsonValue) -> Result<Option<Action>, String> {
    Ok(Some(match verb {
        "status" => Action::RestoreStatus,
        "pause" => Action::RestorePause,
        "resume" => Action::RestoreResume,
        "now" => {
            if p.get("all").and_then(JsonValue::as_bool).unwrap_or(false) {
                Action::RestoreAll
            } else {
                let pane = match p.get("pane").or_else(|| p.get("pane_id")) {
                    None | Some(JsonValue::Null) => None,
                    Some(JsonValue::Number(n)) if *n >= 0 => Some(*n as usize),
                    Some(_) => return Err("'pane' must be a pane id".to_string()),
                };
                Action::RestoreNow(pane)
            }
        }
        _ => return Ok(None),
    }))
}

impl AutomationControlPlane {
    pub(super) fn rpc_restore(&mut self, method: &str, params: &JsonValue) -> Result<JsonValue, String> {
        let verb = method.strip_prefix("session.restore.").unwrap_or(method);
        let action = restore_action(verb, params)?.ok_or_else(|| format!("unknown method {method}"))?;
        if let Some(err) = self.wm.config_write_denied(&action) {
            return Err(err);
        }
        self.wm.take_command_data();
        self.apply_with_policy(action, SnapshotPolicy::Trusted)?;
        let msg = self.wm.active_pane().status_message().unwrap_or("").to_string();
        if verb == "status" {
            let data = self.wm.take_command_data().ok_or("no restore status data")?;
            return JsonValue::parse(&data).ok_or_else(|| "invalid restore status data".to_string());
        }
        Ok(JsonValue::obj([("status", JsonValue::String("ok".into())), ("message", JsonValue::String(msg))]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn params_lower_to_the_same_actions_as_the_colon_forms() {
        let p = |s: &str| JsonValue::parse(s).unwrap();
        let a = restore_action("now", &p(r#"{"pane":3}"#)).unwrap().unwrap();
        assert_eq!(a.colon_form_or_summary(), ":restore now 3");
        let a = restore_action("now", &p(r#"{"all":true}"#)).unwrap().unwrap();
        assert_eq!(a.colon_form_or_summary(), ":restore all");
        assert_eq!(restore_action("status", &p("{}")).unwrap().unwrap(), Action::RestoreStatus);
        assert!(restore_action("now", &p(r#"{"pane":"x"}"#)).is_err());
        assert!(restore_action("bogus", &p("{}")).unwrap().is_none());
    }
}
