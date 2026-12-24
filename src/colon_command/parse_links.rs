//! `:link-menu ...` (aliases `:linkmenu`, `:url-menu`, `:urlmenu`).

use crate::action::Action;
use crate::wm::link_menu::LinkMenuOp;
use crate::wm::url_open::looks_like_url;

/// Parses the link menu verbs (`None` for any other head).
pub(super) fn parse_links_command(head: &str, args: &[&str]) -> Option<Result<Action, String>> {
    const MENU_USAGE: &str = "Usage: :link-menu [url | next | prev | pick [N] | close | copy]";
    if !matches!(head, "link-menu" | "linkmenu" | "url-menu" | "urlmenu") {
        return None;
    }
    let op = match args {
        [] => Ok(LinkMenuOp::Open { url: None, at: None }),
        ["next"] => Ok(LinkMenuOp::Next),
        ["prev"] => Ok(LinkMenuOp::Prev),
        ["close"] => Ok(LinkMenuOp::Close),
        ["copy"] => Ok(LinkMenuOp::CopyTarget),
        ["pick"] => Ok(LinkMenuOp::Pick(None)),
        ["pick", n] => n.parse::<usize>().ok().filter(|n| *n >= 1).map(|n| LinkMenuOp::Pick(Some(n - 1))).ok_or_else(|| MENU_USAGE.to_string()),
        [u] if looks_like_url(u) => Ok(LinkMenuOp::Open { url: Some((*u).to_string()), at: None }),
        _ => Err(MENU_USAGE.to_string()),
    };
    Some(op.map(Action::LinkMenu))
}
