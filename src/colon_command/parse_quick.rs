//! Parser for `:quake` / `:guake` (`QT1`, `QT2`).

use super::ColonCommand;
use crate::wm::quick_terminal::{FloatRect, QuickOp, QuickPreset};

pub const QUAKE_USAGE: &str = "Usage: :quake [show|hide|focus|min|restore|state|cwds|cd [<dir> [--new]]|size <drop [<pct>]|full|half-h [bottom]|half-v [left]|tl|tr|bl|br|float [<x> <y> <w> <h>]|min>]";

fn unquote_path(raw: &str) -> String {
    let t = raw.trim();
    if let Some(inner) = t.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')) {
        return inner.replace("'\\''", "'");
    }
    if let Some(inner) = t.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
        return inner.to_string();
    }
    t.to_string()
}

fn parse_cd(raw_rest: &str) -> Result<QuickOp, String> {
    let after_head = raw_rest
        .trim_start()
        .strip_prefix("quake")
        .or_else(|| raw_rest.trim_start().strip_prefix("guake"))
        .unwrap_or(raw_rest)
        .trim_start();
    let after_cd = after_head.strip_prefix("cd").unwrap_or("").trim();
    if after_cd.is_empty() {
        return Ok(QuickOp::Picker);
    }
    let (body, new) = if let Some(b) = after_cd.strip_suffix("--new") {
        (b.trim_end(), true)
    } else if let Some(b) = after_cd.strip_prefix("--new") {
        (b.trim_start(), true)
    } else {
        (after_cd, false)
    };
    let path = unquote_path(body);
    if path.is_empty() {
        return Err(QUAKE_USAGE.to_string());
    }
    Ok(QuickOp::Cd { path, new })
}

/// Parses the arguments after `:quake` / `:guake`.
pub(super) fn parse(args: &[&str], raw_rest: &str) -> Result<ColonCommand, String> {
    let op = match args {
        [] | ["toggle"] => return Ok(ColonCommand::QuakeToggle),
        ["show" | "open"] => QuickOp::Show,
        ["hide" | "close"] => QuickOp::Hide,
        ["focus"] => QuickOp::Focus,
        ["min" | "minimize"] => QuickOp::Minimize,
        ["restore"] => QuickOp::Restore,
        ["state" | "status"] => QuickOp::State,
        ["cwds"] => QuickOp::Cwds,
        ["cd", ..] => parse_cd(raw_rest)?,
        ["size", "drop", pct] => QuickOp::DropHeight(pct.parse::<u16>().map_err(|_| QUAKE_USAGE.to_string())?),
        ["size", "float", x, y, w, h] => {
            let n = |s: &&str| s.parse::<u16>().map_err(|_| QUAKE_USAGE.to_string());
            QuickOp::SetFloatRect(FloatRect { x: n(x)?, y: n(y)?, w: n(w)?, h: n(h)? })
        }
        ["size", rest @ ..] => QuickOp::Size(QuickPreset::parse(rest).ok_or_else(|| QUAKE_USAGE.to_string())?),
        _ => return Err(QUAKE_USAGE.to_string()),
    };
    Ok(ColonCommand::QuickTerminal(op))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::colon_command::parse_colon_command;

    #[test]
    fn parses_quake_verbs() {
        assert_eq!(parse_colon_command(":quake"), Some(Ok(ColonCommand::QuakeToggle)));
        assert_eq!(
            parse_colon_command(":quake size half-v left"),
            Some(Ok(ColonCommand::QuickTerminal(QuickOp::Size(QuickPreset::HalfLeft))))
        );
        assert_eq!(
            parse_colon_command(":quake size float 10 10 50 50"),
            Some(Ok(ColonCommand::QuickTerminal(QuickOp::SetFloatRect(FloatRect { x: 10, y: 10, w: 50, h: 50 }))))
        );
        assert!(parse_colon_command(":quake size bogus").is_some_and(|r| r.is_err()));
        assert_eq!(parse_colon_command(":quake min"), Some(Ok(ColonCommand::QuickTerminal(QuickOp::Minimize))));
        assert_eq!(parse_colon_command(":quake minimize"), Some(Ok(ColonCommand::QuickTerminal(QuickOp::Minimize))));
        assert_eq!(parse_colon_command(":quake restore"), Some(Ok(ColonCommand::QuickTerminal(QuickOp::Restore))));
        assert_eq!(
            parse_colon_command(":quake size min"),
            Some(Ok(ColonCommand::QuickTerminal(QuickOp::Size(QuickPreset::Minimize))))
        );
        assert_eq!(
            parse_colon_command(":quake size minimize"),
            Some(Ok(ColonCommand::QuickTerminal(QuickOp::Size(QuickPreset::Minimize))))
        );
        for p in QuickPreset::ALL {
            let op = QuickOp::Size(p);
            assert_eq!(parse_colon_command(&op.colon_form()), Some(Ok(ColonCommand::QuickTerminal(op))));
        }
    }
}
