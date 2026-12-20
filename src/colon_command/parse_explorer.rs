//! Parser for `:explorer` colon commands (3X1).
//!
//! Syntax: `:explorer list` | `:explorer focus <session> [<window>]`

use super::ColonCommand;
use crate::action::ExplorerOp;

pub const EXPLORER_USAGE: &str = "Usage: :explorer list | open [--external] | focus <session> [<window id>]";

/// Parses `:explorer ...`; `None` when `head` is not `explorer`.
pub fn parse_explorer_command(head: &str, parts: &[&str]) -> Option<Result<ColonCommand, String>> {
    if head != "explorer" {
        return None;
    }
    let op = match parts {
        [_] | [_, "list"] => Ok(ExplorerOp::List),
        [_, "open"] => Ok(ExplorerOp::Open { external: false }),
        [_, "open", "--external"] => Ok(ExplorerOp::Open { external: true }),
        [_, "focus", session] => Ok(ExplorerOp::Focus { session: (*session).to_string(), window: None }),
        [_, "focus", session, w] => match w.parse::<usize>() {
            Ok(w) => Ok(ExplorerOp::Focus { session: (*session).to_string(), window: Some(w) }),
            Err(_) => Err(EXPLORER_USAGE.to_string()),
        },
        _ => Err(EXPLORER_USAGE.to_string()),
    };
    Some(op.map(ColonCommand::Explorer))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> Option<Result<ColonCommand, String>> {
        let parts: Vec<&str> = s.split_whitespace().collect();
        parse_explorer_command(parts[0], &parts)
    }

    #[test]
    fn parses_list_and_focus() {
        assert_eq!(p("explorer"), Some(Ok(ColonCommand::Explorer(ExplorerOp::List))));
        assert_eq!(p("explorer list"), Some(Ok(ColonCommand::Explorer(ExplorerOp::List))));
        assert_eq!(
            p("explorer focus dev 3"),
            Some(Ok(ColonCommand::Explorer(ExplorerOp::Focus { session: "dev".into(), window: Some(3) })))
        );
        assert_eq!(
            p("explorer focus dev"),
            Some(Ok(ColonCommand::Explorer(ExplorerOp::Focus { session: "dev".into(), window: None })))
        );
    }

    #[test]
    fn rejects_bad_input_and_ignores_other_heads() {
        assert_eq!(p("explorer focus"), Some(Err(EXPLORER_USAGE.to_string())));
        assert_eq!(p("explorer focus dev x"), Some(Err(EXPLORER_USAGE.to_string())));
        assert_eq!(p("explorer bogus"), Some(Err(EXPLORER_USAGE.to_string())));
        assert_eq!(p("web"), None);
    }

    #[test]
    fn colon_form_round_trips() {
        for op in [
            ExplorerOp::List,
            ExplorerOp::Open { external: false },
            ExplorerOp::Open { external: true },
            ExplorerOp::Focus { session: "dev".into(), window: None },
            ExplorerOp::Focus { session: "dev".into(), window: Some(4) },
        ] {
            let text = op.colon_form();
            let parts: Vec<&str> = text.trim_start_matches(':').split_whitespace().collect();
            assert_eq!(parse_explorer_command(parts[0], &parts), Some(Ok(ColonCommand::Explorer(op))));
        }
    }
}
