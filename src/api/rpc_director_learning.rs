//! JSON-RPC `director.policy|auto.*|history|rules*` (Spec 4). Every method lowers to
//! `Action::Director(DirectorOp::Learning(..))`; reads and writes share one path (`UNI-R01`).
//!
//! The API-origin gate (`WindowManager::config_write_denied`) is applied explicitly: resume, rule
//! approve and rule reject are refused here (pause is always allowed).

use super::json::JsonValue;
use super::rpc::{AutomationControlPlane, SnapshotPolicy};
use crate::action::Action;
use crate::config::director_auto::RuleDecision;
use crate::wm::director::op::DirectorOp;
use crate::wm::director::LearningOp;


fn rule_id(params: &JsonValue) -> Result<String, String> {
    params
        .get("rule_id")
        .and_then(JsonValue::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .ok_or_else(|| "missing 'rule_id' parameter".to_string())
}

fn flag(params: &JsonValue, key: &str) -> Result<bool, String> {
    match params.get(key) {
        None | Some(JsonValue::Null) => Ok(false),
        Some(v) => v.as_bool().ok_or_else(|| format!("'{key}' must be a boolean")),
    }
}

impl AutomationControlPlane {
    pub(super) fn rpc_director_learning(&mut self, method: &str, params: &JsonValue) -> Result<JsonValue, String> {
        let op = match method {
            "director.policy" => LearningOp::PolicyShow,
            "director.auto.pause" => LearningOp::AutoPause,
            "director.auto.resume" => LearningOp::AutoResume,
            "director.auto.eval" => LearningOp::AutoEvaluate,
            "director.history" => {
                let limit = match params.get("limit") {
                    None | Some(JsonValue::Null) => 50,
                    Some(v) => v.as_usize().ok_or("invalid 'limit' parameter")?,
                };
                LearningOp::History { auto_only: flag(params, "auto_only")?, limit: limit.clamp(1, 1000) }
            }
            "director.rules" => {
                if flag(params, "candidates_only")? {
                    LearningOp::RulesCandidates
                } else {
                    LearningOp::RulesList
                }
            }
            "director.rules.approve" => {
                let raw = params.get("decision").and_then(JsonValue::as_str).unwrap_or("allow");
                LearningOp::RuleApprove { rule_id: rule_id(params)?, decision: RuleDecision::parse_str(raw)? }
            }
            "director.rules.reject" => LearningOp::RuleReject { rule_id: rule_id(params)? },
            _ => return Err(format!("Method not found: {method}")),
        };
        let action = Action::Director(DirectorOp::Learning(op));
        if let Some(why) = self.wm.config_write_denied(&action) {
            return Err(why);
        }
        self.wm.take_command_data();
        self.apply_with_policy(action, SnapshotPolicy::Trusted)?;
        let raw = self.wm.take_command_data().ok_or_else(|| format!("no {method} data"))?;
        for ev in self.wm.director_mut().take_auto_events() {
            self.push_event(ev);
        }
        JsonValue::parse(&raw).ok_or_else(|| "internal JSON serialization error".to_string())
    }
}
