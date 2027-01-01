//! `:link-menu ...` (aliases `:linkmenu`, `:url-menu`, `:urlmenu`), `:open-path` and `:hints`.

use crate::action::Action;
use crate::links::path::split_position;
use crate::links::{LinkTarget, OpenHow};
use crate::pane::HintsMode;
use crate::wm::link_menu::{LinkMenuOp, MENU_WORDS};

/// Parses the link verbs (`None` for any other head). `rest` is the command after the `:`.
pub(super) fn parse_links_command(head: &str, args: &[&str], rest: &str) -> Option<Result<Action, String>> {
    match head {
        "hints" | "hint" | "fields" => Some(parse_hints(args)),
        "open-path" => Some(parse_open_path(rest.trim_start().strip_prefix(head).unwrap_or_default())),
        "link-menu" | "linkmenu" | "url-menu" | "urlmenu" => Some(parse_link_menu(args, rest.trim_start().strip_prefix(head).unwrap_or_default())),
        _ => None,
    }
}

fn parse_hints(args: &[&str]) -> Result<Action, String> {
    match args {
        [] => Ok(Action::HintsToggle),
        ["open"] => Ok(Action::HintsSet(HintsMode::Open)),
        ["insert"] => Ok(Action::HintsSet(HintsMode::Insert)),
        _ => Err("Usage: :hints [open|insert]".to_string()),
    }
}

fn parse_link_menu(args: &[&str], tail: &str) -> Result<Action, String> {
    const MENU_USAGE: &str = "Usage: :link-menu [url | path[:line[:col]] | next | prev | pick [N] | close | copy [target]]";
    let op = match args {
        [] => Ok(LinkMenuOp::Open { target: None, at: None }),
        ["next"] => Ok(LinkMenuOp::Next),
        ["prev"] => Ok(LinkMenuOp::Prev),
        ["close"] => Ok(LinkMenuOp::Close),
        ["copy"] => Ok(LinkMenuOp::CopyTarget),
        ["pick"] => Ok(LinkMenuOp::Pick(None)),
        ["pick", n] => n.parse::<usize>().ok().filter(|n| *n >= 1).map(|n| LinkMenuOp::Pick(Some(n - 1))).ok_or_else(|| MENU_USAGE.to_string()),
        ["copy", ..] => {
            let text = unquote(tail.trim().strip_prefix("copy").unwrap_or_default().trim());
            Ok(LinkMenuOp::CopyFound {
                target: match crate::wm::url_open::looks_like_url(text) {
                    true => LinkTarget::Url(text.to_string()),
                    false => {
                        let found = split_position(text);
                        LinkTarget::Path { raw: found.raw, line: found.line, col: found.col }
                    }
                },
            })
        }
        [word, ..] if MENU_WORDS.contains(word) => Err(MENU_USAGE.to_string()),
        // A path keeps its spaces; surrounding quotes are taken off.
        _ => {
            let text = tail.trim();
            Ok(LinkMenuOp::Open { target: Some(unquote(text).to_string()), at: None })
        }
    };
    op.map(Action::LinkMenu)
}

fn unquote(text: &str) -> &str {
    ['"', '\''].iter().find_map(|q| text.strip_prefix(*q).and_then(|t| t.strip_suffix(*q))).unwrap_or(text)
}

/// `<path>[:L[:C]] [verb]`: a final verb word is taken off, the rest is the path, spaces and all.
fn parse_open_path(tail: &str) -> Result<Action, String> {
    const PATH_USAGE: &str = "Usage: :open-path <path>[:line[:col]] [default|editor|pager|app|with|reveal|here|copy|insert]";
    let mut text = tail.trim();
    let mut how = OpenHow::Default;
    let (before, last) = text.rsplit_once(char::is_whitespace).unwrap_or(("", text));
    if let Some(verb) = OpenHow::parse(last) {
        (text, how) = (before.trim_end(), verb);
    }
    let unquoted = ['"', '\''].iter().find_map(|q| text.strip_prefix(*q).and_then(|t| t.strip_suffix(*q)));
    let found = split_position(unquoted.unwrap_or(text));
    if found.raw.is_empty() {
        return Err(PATH_USAGE.to_string());
    }
    Ok(Action::OpenPath { path: found.raw, line: found.line, col: found.col, how })
}
