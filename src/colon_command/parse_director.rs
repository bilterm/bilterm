//! Parser for `:tool`, `:director`, and `:unblock` colon commands (Spec 1 §4.2).

use crate::action::Action;
use crate::wm::director::AdviceProposal;
use crate::wm::director::op::DirectorOp;
use crate::wm::director::types::parse_target_key;
use crate::wm::tool_registry::ToolDescriptor;
use crate::wm::tool_registry::op::ToolRegistryOp;

pub fn parse_director_colon(
    head: &str,
    parts: &[&str],
    rest: &str,
) -> Option<Result<Action, String>> {
    match head {
        "tool" => Some(parse_tool(parts, rest).map(Action::ToolRegistry)),
        "director" | "unblock" => Some(parse_director(parts).map(Action::Director)),
        _ => None,
    }
}

fn parse_tool(parts: &[&str], rest: &str) -> Result<ToolRegistryOp, String> {
    match parts.get(1).copied().unwrap_or("list") {
        "list" | "ls" => Ok(ToolRegistryOp::List),
        "status" => Ok(ToolRegistryOp::Status),
        "register" => {
            let json = rest
                .trim_start()
                .strip_prefix("tool")
                .and_then(|s| s.trim_start().strip_prefix("register"))
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or("usage: :tool register <json>")?;
            let tool: ToolDescriptor =
                serde_json::from_str(json).map_err(|e| format!("invalid tool JSON: {e}"))?;
            Ok(ToolRegistryOp::Register { tool })
        }
        "unregister" | "rm" => {
            let id = parts.get(2).ok_or("usage: :tool unregister <id>")?;
            Ok(ToolRegistryOp::Unregister {
                id: (*id).to_string(),
            })
        }
        "bind" => match (parts.get(2).copied(), parts.get(3).copied()) {
            (Some(p), Some(id)) if p.parse::<usize>().is_ok() => Ok(ToolRegistryOp::Bind {
                pane_id: Some(p.parse().unwrap()),
                tool_id: id.to_string(),
                registered_by: "colon".to_string(),
            }),
            (Some(id), None) => Ok(ToolRegistryOp::Bind {
                pane_id: None,
                tool_id: id.to_string(),
                registered_by: "colon".to_string(),
            }),
            _ => Err("usage: :tool bind [pane_id] <tool_id>".to_string()),
        },
        "unbind" => {
            let pane_id = parts
                .get(2)
                .map(|p| p.parse::<usize>().map_err(|_| "pane_id must be numeric"))
                .transpose()?;
            Ok(ToolRegistryOp::Unbind { pane_id })
        }
        other => Err(format!("unknown :tool subcommand '{other}'")),
    }
}

/// `<a> <b>` after the verb, or `default` (`None`) for the built-in placement.
fn parse_pair(parts: &[&str], usage: &str) -> Result<Option<[u16; 2]>, String> {
    let err = || format!("Usage: :director {usage} | default");
    if parts.get(2) == Some(&"default") && parts.len() == 3 {
        return Ok(None);
    }
    let (Some(a), Some(b), 4) = (parts.get(2), parts.get(3), parts.len()) else { return Err(err()) };
    Ok(Some([a.parse().map_err(|_| err())?, b.parse().map_err(|_| err())?]))
}

fn parse_director(parts: &[&str]) -> Result<DirectorOp, String> {
    if let Some(res) = super::parse_director_learning::parse_learning(parts) {
        return res;
    }
    match parts.get(1).copied() {
        None | Some("toggle") => Ok(DirectorOp::Toggle),
        Some("open" | "show") => Ok(DirectorOp::Open),
        Some("close" | "hide") => Ok(DirectorOp::Close),
        Some("float" | "pin" | "window") => Ok(DirectorOp::Float),
        Some("unfloat" | "unpin" | "modal") => Ok(DirectorOp::Unfloat),
        Some("move") => {
            Ok(DirectorOp::Move { pos: parse_pair(parts, "move <col> <row>")? })
        }
        Some("size") => Ok(DirectorOp::Size { size: parse_pair(parts, "size <cols> <rows>")? }),
        Some("status") => Ok(DirectorOp::Status),
        Some("queue" | "list") => {
            let tail = parts.get(2..).unwrap_or(&[]);
            let include_snoozed = tail.contains(&"--all");
            let filter_tokens: Vec<&str> = tail.iter().copied().filter(|s| *s != "--all").collect();
            let filter = (!filter_tokens.is_empty()).then(|| filter_tokens.join(" "));
            Ok(DirectorOp::Queue {
                filter,
                include_snoozed,
            })
        }
        Some("inspect") => {
            let key = parse_target_key(
                parts
                    .get(2)
                    .ok_or("usage: :director inspect <origin:session:pane>")?,
            )?;
            Ok(DirectorOp::Inspect { key })
        }
        Some("unblock") => {
            let key = parse_target_key(
                parts
                    .get(2)
                    .ok_or("usage: :director unblock <origin:session:pane> <choice>")?,
            )?;
            let choice = parts
                .get(3)
                .map(|s| (*s).to_string())
                .unwrap_or_else(|| "y".to_string());
            Ok(DirectorOp::Unblock {
                key,
                choice: Some(choice),
                text: None,
                force_echo_lock: false,
            })
        }
        Some("snooze") => {
            let key = parse_target_key(
                parts
                    .get(2)
                    .ok_or("usage: :director snooze <origin:session:pane> [secs]")?,
            )?;
            let secs = parts
                .get(3)
                .map(|s| s.parse::<u64>().map_err(|_| "secs must be numeric"))
                .transpose()?;
            Ok(DirectorOp::Snooze { key, secs })
        }
        Some("advice") => parse_director_advice(&parts[2..]),
        Some(other) => Err(format!("unknown :director subcommand '{other}'")),
    }
}

fn parse_director_advice(args: &[&str]) -> Result<DirectorOp, String> {
    match args {
        ["accept"] => Ok(DirectorOp::AcceptTopAdvice),
        ["copy"] => Ok(DirectorOp::CopyTopAdviceToReply),
        ["clear", target] => Ok(DirectorOp::ClearAdvice {
            target: parse_target_key(target)?,
        }),
        ["request"] => Ok(DirectorOp::RequestAdvice { target: None }),
        ["request", target] => Ok(DirectorOp::RequestAdvice {
            target: Some(parse_target_key(target)?),
        }),
        ["set", target, hash_str, json_rest @ ..] if !json_rest.is_empty() => {
            let prompt_hash = hash_str
                .parse::<u64>()
                .map_err(|_| format!("invalid prompt_hash '{hash_str}'"))?;
            let joined = json_rest.join(" ");
            let proposals: Vec<AdviceProposal> = serde_json::from_str(&joined)
                .map_err(|e| format!("invalid proposals JSON: {e}"))?;
            Ok(DirectorOp::SetAdvice {
                target: parse_target_key(target)?,
                prompt_hash,
                proposals,
            })
        }
        _ => Err(
            "usage: :director advice set <target> <hash> <json> | clear <target> | request [target] | accept | copy"
                .to_string(),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::colon_command::parse_colon_command;

    #[test]
    fn parses_tool_director_and_unblock_commands() {
        assert!(matches!(
            parse_colon_command(":tool list"),
            Some(Ok(Action::ToolRegistry(ToolRegistryOp::List)))
        ));
        assert!(matches!(
            parse_colon_command(":tool status"),
            Some(Ok(Action::ToolRegistry(ToolRegistryOp::Status)))
        ));
        assert!(matches!(
            parse_colon_command(":tool bind 2 grok-build"),
            Some(Ok(Action::ToolRegistry(ToolRegistryOp::Bind {
                pane_id: Some(2),
                ..
            })))
        ));
        assert!(matches!(
            parse_colon_command(":tool bind grok-build"),
            Some(Ok(Action::ToolRegistry(ToolRegistryOp::Bind {
                pane_id: None,
                ..
            })))
        ));
        assert!(matches!(
            parse_colon_command(":tool unbind 2"),
            Some(Ok(Action::ToolRegistry(ToolRegistryOp::Unbind {
                pane_id: Some(2)
            })))
        ));
        assert!(matches!(
            parse_colon_command(":tool unbind"),
            Some(Ok(Action::ToolRegistry(ToolRegistryOp::Unbind {
                pane_id: None
            })))
        ));
        assert!(matches!(
            parse_colon_command(":director"),
            Some(Ok(Action::Director(DirectorOp::Toggle)))
        ));
        assert!(matches!(
            parse_colon_command(":unblock"),
            Some(Ok(Action::Director(DirectorOp::Toggle)))
        ));
        assert!(matches!(
            parse_colon_command(":director open"),
            Some(Ok(Action::Director(DirectorOp::Open)))
        ));
        assert!(matches!(
            parse_colon_command(":director close"),
            Some(Ok(Action::Director(DirectorOp::Close)))
        ));
        assert!(matches!(
            parse_colon_command(":director status"),
            Some(Ok(Action::Director(DirectorOp::Status)))
        ));
        assert!(matches!(
            parse_colon_command(":director queue"),
            Some(Ok(Action::Director(DirectorOp::Queue {
                filter: None,
                include_snoozed: false
            })))
        ));
        assert_eq!(
            parse_colon_command(":director queue --all"),
            Some(Ok(Action::Director(DirectorOp::Queue {
                filter: None,
                include_snoozed: true
            })))
        );
        assert_eq!(
            parse_colon_command(":director queue --all session:beta"),
            Some(Ok(Action::Director(DirectorOp::Queue {
                filter: Some("session:beta".to_string()),
                include_snoozed: true
            })))
        );
        assert_eq!(
            parse_colon_command(":director inspect daemon:node2:main:3"),
            Some(Ok(Action::Director(DirectorOp::Inspect {
                key: ("daemon:node2".to_string(), "main".to_string(), 3),
            })))
        );
        assert!(matches!(
            parse_colon_command(":director snooze local:main:1 120"),
            Some(Ok(Action::Director(DirectorOp::Snooze {
                secs: Some(120),
                ..
            })))
        ));
        assert!(matches!(
            parse_colon_command(":director unblock local:main:1 y"),
            Some(Ok(Action::Director(DirectorOp::Unblock {
                choice: Some(_),
                ..
            })))
        ));
        assert!(parse_colon_command(":tool register").unwrap().is_err());
        assert!(parse_colon_command(":tool unknown").unwrap().is_err());
        assert!(parse_colon_command(":director unknown").unwrap().is_err());
        assert!(parse_colon_command(":director inspect bad").unwrap().is_err());
        assert!(parse_colon_command(":director snooze local:main:1 abc").unwrap().is_err());
        assert!(matches!(
            parse_colon_command(":director advice accept"),
            Some(Ok(Action::Director(DirectorOp::AcceptTopAdvice)))
        ));
        assert!(matches!(
            parse_colon_command(":director advice copy"),
            Some(Ok(Action::Director(DirectorOp::CopyTopAdviceToReply)))
        ));
        assert!(matches!(
            parse_colon_command(":director advice clear local:main:2"),
            Some(Ok(Action::Director(DirectorOp::ClearAdvice { .. })))
        ));
        assert!(matches!(
            parse_colon_command(":director advice request"),
            Some(Ok(Action::Director(DirectorOp::RequestAdvice { target: None })))
        ));
        assert!(matches!(
            parse_colon_command(":director advice request local:main:2"),
            Some(Ok(Action::Director(DirectorOp::RequestAdvice { target: Some(_) })))
        ));
        assert!(matches!(
            parse_colon_command(":director advice set local:main:2 7 []"),
            Some(Ok(Action::Director(DirectorOp::SetAdvice { prompt_hash: 7, .. })))
        ));
    }

    #[test]
    fn parses_tool_register_json() {
        let json = r#"{"id":"custom-cli","label":"Custom","kind":"custom","match_argv":["custom-cli"],"match_titles":[],"match_env":[],"working_patterns":[],"blocked_patterns":[],"error_patterns":[],"approval_rules":[],"supports_osc133":false,"supports_resume":false}"#;
        let parsed = parse_colon_command(&format!(":tool register {json}"))
            .unwrap()
            .unwrap();
        assert!(matches!(
            parsed,
            Action::ToolRegistry(ToolRegistryOp::Register { ref tool }) if tool.id == "custom-cli"
        ));
    }

    #[test]
    fn director_op_colon_form_round_trips() {
        use crate::wm::director::{AdviceAction, RiskClass};
        let key = ("local".to_string(), "main".to_string(), 2usize);
        let remote = ("daemon:node2".to_string(), "work".to_string(), 5usize);
        let proposal = AdviceProposal {
            id: "p1".to_string(),
            rank: 1,
            action: AdviceAction::SendChoice("y".to_string()),
            payload: "y".to_string(),
            confidence: 0.9,
            risk_class: RiskClass::SafeRead,
            rationale: "safe".to_string(),
            source: "mcp:advisor".to_string(),
            created_at_ms: 42,
        };
        let ops = vec![
            DirectorOp::Open,
            DirectorOp::Close,
            DirectorOp::Toggle,
            DirectorOp::Float,
            DirectorOp::Unfloat,
            DirectorOp::Move { pos: Some([3, 4]) },
            DirectorOp::Move { pos: None },
            DirectorOp::Size { size: Some([70, 20]) },
            DirectorOp::Size { size: None },
            DirectorOp::Status,
            DirectorOp::Queue {
                filter: None,
                include_snoozed: false,
            },
            DirectorOp::Queue {
                filter: None,
                include_snoozed: true,
            },
            DirectorOp::Queue {
                filter: Some("session:beta".to_string()),
                include_snoozed: true,
            },
            DirectorOp::Inspect { key: remote.clone() },
            DirectorOp::Unblock {
                key: key.clone(),
                choice: Some("1".to_string()),
                text: None,
                force_echo_lock: false,
            },
            DirectorOp::Snooze {
                key: key.clone(),
                secs: Some(120),
            },
            DirectorOp::SetAdvice {
                target: key.clone(),
                prompt_hash: 99,
                proposals: vec![proposal],
            },
            DirectorOp::ClearAdvice {
                target: remote.clone(),
            },
            DirectorOp::RequestAdvice { target: None },
            DirectorOp::RequestAdvice {
                target: Some(remote),
            },
            DirectorOp::AcceptTopAdvice,
            DirectorOp::CopyTopAdviceToReply,
        ];
        for op in ops {
            let form = op.colon_form();
            let parsed = parse_colon_command(&form)
                .unwrap_or_else(|| panic!("not a colon command: {form}"))
                .unwrap_or_else(|e| panic!("failed to parse '{form}': {e}"));
            assert_eq!(parsed, Action::Director(op), "round-trip failed for '{form}'");
        }
    }
}
