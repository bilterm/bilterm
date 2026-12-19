//! Parser for `:tray <verb>` and the tray verbs of `:window` (`minimize`, `restore`, `shade`), `:min` (`TR1`).
//! Item numbers are 1-based; `colon_form()` of every [`TrayOp`] parses back to the same op.

use super::ColonCommand;
use crate::pane::PaneId;
use crate::wm::tray::{TrayOp as Op, TrayTarget};

pub const TRAY_USAGE: &str = "Usage: :tray [list|focus|blur|next|prev|first|last|toggle|restore [n|all]|close [n]|move <n> <to>|minimize [id|others]|menu [<n>|close|pick <n>]] | :window minimize [id|others]|restore [id|last|all]|shade [id]";

fn usage<T>() -> Result<T, String> {
    Err(TRAY_USAGE.to_string())
}

fn item(s: &str) -> Result<usize, String> {
    match s.parse::<usize>() {
        Ok(n) if n >= 1 => Ok(n - 1),
        _ => usage(),
    }
}

fn window(s: &str) -> Result<TrayTarget, String> {
    if s.eq_ignore_ascii_case("quick") {
        return Ok(TrayTarget::QuickTerminal);
    }
    s.trim_start_matches('#').parse::<PaneId>().map(TrayTarget::Window).or_else(|_| usage())
}

fn cmd(op: Op) -> Result<ColonCommand, String> {
    Ok(ColonCommand::Tray(op))
}

/// `:window minimize|restore|shade [...]` and `:min [...]`.
pub(super) fn parse_window_verb(verb: &str, args: &[&str]) -> Result<ColonCommand, String> {
    match (verb, args) {
        ("minimize" | "min", []) => cmd(Op::Minimize { target: None }),
        ("minimize" | "min", ["others"]) => cmd(Op::MinimizeOthers),
        ("minimize" | "min", [id]) => cmd(Op::Minimize { target: Some(window(id)?) }),
        ("restore", [] | ["last"]) => cmd(Op::RestoreLast),
        ("restore", ["all"]) => cmd(Op::RestoreAll),
        ("restore", [id]) => cmd(Op::Restore { item: None, target: Some(window(id)?) }),
        ("shade", []) => cmd(Op::Shade { target: None }),
        ("shade", [id]) => cmd(Op::Shade { target: Some(window(id)?) }),
        _ => usage(),
    }
}

/// The arguments after `:tray`.
pub(super) fn parse_tray(args: &[&str]) -> Result<ColonCommand, String> {
    match args {
        [] | ["list" | "ls"] => cmd(Op::List),
        ["focus"] => cmd(Op::Focus),
        ["blur"] => cmd(Op::Blur),
        ["next"] => cmd(Op::Next),
        ["prev" | "previous"] => cmd(Op::Prev),
        ["first"] => cmd(Op::First),
        ["last"] => cmd(Op::Last),
        ["toggle"] => cmd(Op::Toggle),
        ["restore"] => cmd(Op::Restore { item: None, target: None }),
        ["restore", "last"] => cmd(Op::RestoreLast),
        ["restore", "all"] => cmd(Op::RestoreAll),
        ["restore", n] => cmd(Op::Restore { item: Some(item(n)?), target: None }),
        ["close"] => cmd(Op::Close { item: None }),
        ["close", n] => cmd(Op::Close { item: Some(item(n)?) }),
        ["move", n, to] => cmd(Op::Reorder { item: item(n)?, to: item(to)? }),
        ["minimize", rest @ ..] => parse_window_verb("minimize", rest),
        ["menu", "close"] => cmd(Op::MenuClose),
        ["menu", "pick", n] => cmd(Op::MenuPick { entry: item(n)? }),
        ["menu", n] => cmd(Op::MenuOpen { item: item(n)?, anchor: None }),
        _ => usage(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::colon_command::parse_colon_command;

    fn all_ops() -> Vec<Op> {
        let w = Some(TrayTarget::Window(7));
        let q = Some(TrayTarget::QuickTerminal);
        vec![
            Op::Minimize { target: None },
            Op::Minimize { target: w },
            Op::Minimize { target: q },
            Op::MinimizeOthers,
            Op::Restore { item: Some(2), target: None },
            Op::Restore { item: None, target: w },
            Op::Restore { item: None, target: q },
            Op::Restore { item: None, target: None },
            Op::RestoreLast,
            Op::RestoreAll,
            Op::Close { item: Some(0) },
            Op::Close { item: None },
            Op::Reorder { item: 0, to: 2 },
            Op::MenuOpen { item: 0, anchor: None },
            Op::MenuPick { entry: 0 },
            Op::MenuClose,
            Op::Focus,
            Op::Blur,
            Op::Next,
            Op::Prev,
            Op::First,
            Op::Last,
            Op::Toggle,
            Op::List,
            Op::Shade { target: None },
            Op::Shade { target: w },
            Op::Shade { target: q },
        ]
    }

    #[test]
    fn colon_form_is_the_inverse_of_the_parser() {
        for op in all_ops() {
            let form = op.colon_form();
            assert_eq!(parse_colon_command(&form), Some(Ok(ColonCommand::Tray(op.clone()))), "{form}");
        }
    }

    #[test]
    fn aliases_and_errors() {
        assert_eq!(parse_colon_command(":min"), Some(Ok(ColonCommand::Tray(Op::Minimize { target: None }))));
        assert_eq!(
            parse_colon_command(":window minimize QUICK"),
            Some(Ok(ColonCommand::Tray(Op::Minimize { target: Some(TrayTarget::QuickTerminal) })))
        );
        assert_eq!(
            parse_colon_command(":tray minimize quick"),
            Some(Ok(ColonCommand::Tray(Op::Minimize { target: Some(TrayTarget::QuickTerminal) })))
        );
        assert_eq!(
            parse_colon_command(":window restore quick"),
            Some(Ok(ColonCommand::Tray(Op::Restore { item: None, target: Some(TrayTarget::QuickTerminal) })))
        );
        assert_eq!(parse_colon_command(":window restore"), Some(Ok(ColonCommand::Tray(Op::RestoreLast))));
        assert!(matches!(parse_colon_command(":tray restore 0"), Some(Err(_))));
        assert!(matches!(parse_colon_command(":tray bogus"), Some(Err(_))));
        assert!(matches!(parse_colon_command(":window minimize x"), Some(Err(_))));
    }
}
