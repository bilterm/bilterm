//! `:director policy|auto|history|rules ...` grammar (Spec 4), lowered to `DirectorOp::Learning`.

use crate::config::director_auto::RuleDecision;
use crate::wm::director::op::DirectorOp;
use crate::wm::director::LearningOp;

const HISTORY_USAGE: &str = "usage: :director history [--auto] [--limit <N>]";

/// `parts` is the whole colon line split on whitespace (`parts[0] == "director"`).
/// Returns `None` when the subcommand is not a learning one.
pub(crate) fn parse_learning(parts: &[&str]) -> Option<Result<DirectorOp, String>> {
    if parts.first() != Some(&"director") {
        return None;
    }
    let op = match parts.get(1..)? {
        ["policy"] | ["policy", "show"] => LearningOp::PolicyShow,
        ["policy", "pause"] | ["auto", "pause"] => LearningOp::AutoPause,
        ["policy", "resume"] | ["auto", "resume"] => LearningOp::AutoResume,
        ["auto", "eval"] => LearningOp::AutoEvaluate,
        ["rules"] | ["rules", "list"] => LearningOp::RulesList,
        ["rules", "candidates"] => LearningOp::RulesCandidates,
        ["rules", "approve", id] => LearningOp::RuleApprove { rule_id: (*id).to_string(), decision: RuleDecision::Allow },
        ["rules", "approve", id, dec] => match RuleDecision::parse_str(dec) {
            Ok(decision) => LearningOp::RuleApprove { rule_id: (*id).to_string(), decision },
            Err(e) => return Some(Err(e)),
        },
        ["rules", "reject", id] => LearningOp::RuleReject { rule_id: (*id).to_string() },
        ["history", rest @ ..] => match parse_history(rest) {
            Ok(op) => op,
            Err(e) => return Some(Err(e)),
        },
        ["policy" | "auto" | "rules", ..] => {
            return Some(Err("usage: :director policy [show|pause|resume] | auto pause|resume|eval | rules [list|candidates|approve <id> [allow|deny|ask]|reject <id>]".to_string()));
        }
        _ => return None,
    };
    Some(Ok(DirectorOp::Learning(op)))
}

fn parse_history(rest: &[&str]) -> Result<LearningOp, String> {
    let (mut auto_only, mut limit, mut i) = (false, 50usize, 0);
    while i < rest.len() {
        match rest[i] {
            "--auto" => i += 1,
            "--limit" => {
                let raw = rest.get(i + 1).ok_or(HISTORY_USAGE)?;
                limit = raw.parse::<usize>().map_err(|_| format!("invalid --limit '{raw}'"))?.clamp(1, 1000);
                i += 2;
                continue;
            }
            other => return Err(format!("unknown history flag '{other}'; {HISTORY_USAGE}")),
        }
        auto_only = true;
    }
    Ok(LearningOp::History { auto_only, limit })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::action::Action;
    use crate::colon_command::parse_colon_command;

    fn op(line: &str) -> Action {
        parse_colon_command(line).unwrap().unwrap()
    }
    fn learn(o: LearningOp) -> Action {
        Action::Director(DirectorOp::Learning(o))
    }

    #[test]
    fn parses_director_policy_history_and_rules_commands() {
        assert_eq!(op(":director policy"), learn(LearningOp::PolicyShow));
        assert_eq!(op(":director policy pause"), learn(LearningOp::AutoPause));
        assert_eq!(op(":director auto pause"), learn(LearningOp::AutoPause));
        assert_eq!(op(":director auto resume"), learn(LearningOp::AutoResume));
        assert_eq!(op(":director auto eval"), learn(LearningOp::AutoEvaluate));
        assert_eq!(
            op(":director history --auto --limit 25"),
            learn(LearningOp::History { auto_only: true, limit: 25 })
        );
        assert_eq!(op(":director history"), learn(LearningOp::History { auto_only: false, limit: 50 }));
        assert_eq!(op(":director rules"), learn(LearningOp::RulesList));
        assert_eq!(op(":director rules candidates"), learn(LearningOp::RulesCandidates));
        assert_eq!(
            op(":director rules approve rule-abc allow"),
            learn(LearningOp::RuleApprove { rule_id: "rule-abc".into(), decision: RuleDecision::Allow })
        );
        assert_eq!(
            op(":director rules approve rule-abc deny"),
            learn(LearningOp::RuleApprove { rule_id: "rule-abc".into(), decision: RuleDecision::Deny })
        );
        assert_eq!(
            op(":director rules reject rule-abc"),
            learn(LearningOp::RuleReject { rule_id: "rule-abc".into() })
        );
        assert!(matches!(parse_colon_command(":director history --limit nope"), Some(Err(_))));
        assert!(matches!(parse_colon_command(":director rules approve x maybe"), Some(Err(_))));
        assert!(matches!(parse_colon_command(":director rules bogus"), Some(Err(_))));
    }

    #[test]
    fn spec1_director_subcommands_are_untouched() {
        assert_eq!(op(":director status"), Action::Director(DirectorOp::Status));
        assert!(matches!(parse_colon_command(":unblock"), Some(Ok(Action::Director(DirectorOp::Toggle)))));
    }
}
