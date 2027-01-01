//! Parser for `:wall` (`docs/plans/wall.md`). A verb counts only when the whole line has its shape;
//! anything else is the message, with its spacing and newlines kept.

use super::ColonCommand;
use crate::action::Action;
use crate::wm::wall::{WallOp, WallScope, WallSend, WindowOp};

pub const WALL_USAGE: &str =
    "Usage: :wall [--agents|--terminals|--session] <text> | history | search <text> | cancel|retry|resend|delete <n> | clear | close|toggle|pin|unpin|dock|float|dismiss";

/// Splits off the first word; the rest keeps its newlines.
fn word(s: &str) -> (&str, &str) {
    let s = s.trim_start();
    match s.find(char::is_whitespace) {
        Some(i) => (&s[..i], &s[i + 1..]),
        None => (s, ""),
    }
}

fn send(mut text: &str) -> Result<ColonCommand, String> {
    let mut scope = WallScope::Everyone;
    loop {
        let (flag, rest) = word(text);
        match WallScope::ALL.into_iter().find(|s| !s.flag().is_empty() && s.flag() == flag) {
            Some(s) => (scope, text) = (s, rest),
            None => {
                if flag == "--" {
                    text = rest;
                }
                break;
            }
        }
    }
    if text.trim().is_empty() {
        return Err(WALL_USAGE.to_string());
    }
    Ok(Action::Wall(WallOp::Send(WallSend::new(scope, text))))
}

/// `line` is the command after `:`, starting with `wall`.
pub(super) fn parse(line: &str) -> Result<ColonCommand, String> {
    let (_, tail) = word(line);
    let (verb, rest) = word(tail);
    let arg = rest.trim();
    let number = || arg.trim_start_matches('#').parse::<u64>().ok();
    let window = match verb {
        "" => Some(WindowOp::Open),
        _ if !arg.is_empty() => None,
        "open" => Some(WindowOp::Open),
        "close" => Some(WindowOp::Close),
        "toggle" => Some(WindowOp::Toggle),
        "dismiss" => Some(WindowOp::DismissNotice),
        "pin" => Some(WindowOp::Pin(Some(true))),
        "unpin" => Some(WindowOp::Pin(Some(false))),
        "dock" => Some(WindowOp::Dock(Some(true))),
        "float" => Some(WindowOp::Dock(Some(false))),
        _ => None,
    };
    if let Some(w) = window {
        return Ok(Action::Wall(WallOp::Window(w)));
    }
    let op = match verb {
        "history" if arg.is_empty() => WallOp::History,
        "clear" if arg.is_empty() => WallOp::Clear,
        "search" => WallOp::Search(arg.to_string()),
        "cancel" | "retry" | "resend" | "delete" if number().is_some() => {
            let id = number().unwrap_or_default();
            match verb {
                "cancel" => WallOp::Cancel(id),
                "retry" => WallOp::Retry(id),
                "resend" => WallOp::Resend(id),
                _ => WallOp::Delete(id),
            }
        }
        "send" => return send(rest),
        _ => return send(tail),
    };
    Ok(Action::Wall(op))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::colon_command::parse_colon_command;

    fn p(s: &str) -> Result<Action, String> {
        parse_colon_command(s).expect("recognized")
    }

    fn sent(scope: WallScope, text: &str) -> Result<Action, String> {
        Ok(Action::Wall(WallOp::Send(WallSend::new(scope, text))))
    }

    #[test]
    fn verbs_and_messages() {
        assert_eq!(p(":wall"), Ok(Action::Wall(WallOp::Window(WindowOp::Open))));
        assert_eq!(p(":wall close"), Ok(Action::Wall(WallOp::Window(WindowOp::Close))));
        assert_eq!(p(":wall close the ticket"), sent(WallScope::Everyone, "close the ticket"));
        assert_eq!(p(":wall cancel #3"), Ok(Action::Wall(WallOp::Cancel(3))));
        assert_eq!(p(":wall search two words"), Ok(Action::Wall(WallOp::Search("two words".into()))));
        assert_eq!(p(":wall stop  and\ncommit"), sent(WallScope::Everyone, "stop  and\ncommit"));
        assert_eq!(p(":wall --agents go"), sent(WallScope::Agents, "go"));
        assert_eq!(p(":wall --session clear your desks"), sent(WallScope::Session, "clear your desks"));
        assert_eq!(p(":wall clear your desks"), sent(WallScope::Everyone, "clear your desks"));
        assert_eq!(p(":wall cancel the deploy"), sent(WallScope::Everyone, "cancel the deploy"));
        assert_eq!(p(":wall send history"), sent(WallScope::Everyone, "history"));
        assert_eq!(p(":wall -- --agents"), sent(WallScope::Everyone, "--agents"));
        assert!(p(":wall --agents").is_err());
    }

    #[test]
    fn colon_form_round_trips() {
        for op in [
            WallOp::History,
            WallOp::Window(WindowOp::Open),
            WallOp::Window(WindowOp::Toggle),
            WallOp::Window(WindowOp::Dock(Some(false))),
            WallOp::Clear,
            WallOp::Search("a b".into()),
            WallOp::Cancel(1),
            WallOp::Retry(2),
            WallOp::Resend(3),
            WallOp::Delete(4),
            WallOp::Send(WallSend::new(WallScope::Terminals, "history")),
            WallOp::Send(WallSend::new(WallScope::Everyone, "--agents now")),
        ] {
            assert_eq!(p(&op.colon_form()), Ok(Action::Wall(op.clone())));
        }
    }
}
