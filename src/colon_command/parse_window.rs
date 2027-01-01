//! Parser for `:window` and `:session` management commands (`SES-01..05`).

use crate::action::Action as ColonCommand;
use crate::pane::PaneId;
use crate::wm::window_manage::{
    BulkWindowOp, SessionManageOp, WindowManageOp, WindowSelectTarget,
};

/// Parses a `:window ...` management command. Returns:
/// - `Some(Ok(cmd))` if it was a window management subcommand (`move`, `rename`, `select`, `bulk`, `undo`),
/// - `Some(Err(msg))` if it was a window management subcommand with invalid syntax,
/// - `None` if it was not a window management subcommand (falls through to visual/style).
pub fn parse_window_manage_command(parts: &[&str]) -> Option<Result<ColonCommand, String>> {
    let sub = parts.first().copied()?;
    match sub {
        "list" | "ls" => Some(Ok(if parts.len() == 1 {
            ColonCommand::WindowManage(WindowManageOp::List)
        } else {
            return Some(Err("Usage: :window list | :pane list".to_string()));
        })),
"minimize" | "min" | "restore" | "shade" => Some(super::parse_tray::parse_window_verb(sub, &parts[1..])),
        "move" => Some(parse_window_move(&parts[1..])),
        "rename" | "renname" | "name" => Some(parse_window_rename(&parts[1..])),
        "reorder" | "order" => Some(parse_window_reorder(&parts[1..])),
        "place" => Some(parse_window_place(&parts[1..])),
        "float" => Some(parse_window_toggle(&parts[1..], "float").map(|(window_id, on)| {
            ColonCommand::WindowManage(WindowManageOp::Float { window_id, on })
        })),
        "popout" => Some(parse_window_toggle(&parts[1..], "popout").map(|(window_id, on)| {
            ColonCommand::WindowManage(WindowManageOp::PopOut { window_id, on })
        })),
        "unfloat" => Some(parse_window_unfloat(&parts[1..])),
        "select" => Some(parse_window_select(&parts[1..])),
        "bulk" => Some(parse_window_bulk(&parts[1..])),
        "undo" => {
            if parts.len() > 1 {
                Some(Err("Usage: :window undo".to_string()))
            } else {
                Some(Ok(ColonCommand::WindowManage(WindowManageOp::Undo)))
            }
        }
        "close" | "kill" => {
            if parts.len() == 1 {
                Some(Ok(ColonCommand::ClosePane))
            } else if parts.len() == 2 {
                match parts[1].parse::<PaneId>() {
                    Ok(id) => Some(Ok(ColonCommand::WindowManage(WindowManageOp::Select(
                        WindowSelectTarget::Explicit(vec![id]),
                    )))),
                    Err(_) => Some(Err("Usage: :window close [id]".to_string())),
                }
            } else {
                Some(Err("Usage: :window close [id]".to_string()))
            }
        }
        "split" => match parts.get(1).map(|s| s.to_ascii_lowercase()).as_deref() {
            Some("h" | "horizontal" | "horiz") => Some(Ok(ColonCommand::SplitHorizontal)),
            Some("v" | "vertical" | "vert") | None => Some(Ok(ColonCommand::SplitVertical)),
            _ => Some(Err("Usage: :window split [h|horizontal|v|vertical]".to_string())),
        },
        "cascade" | "reset-geometry" => {
            if parts.len() == 1 {
                Some(Ok(ColonCommand::WindowResetGeometry))
            } else {
                Some(Err("Usage: :window cascade | :window reset-geometry".to_string()))
            }
        }
        _ => None,
    }
}

/// `[<id>] [on|off|toggle]` of `:window float` and `:window popout`.
fn parse_window_toggle(parts: &[&str], verb: &str) -> Result<(Option<PaneId>, Option<bool>), String> {
    let usage = || Err(format!("Usage: :window {verb} [<id>] [on|off]"));
    let mut window_id: Option<PaneId> = None;
    let mut on: Option<bool> = None;
    for raw in parts {
        let lower = raw.to_ascii_lowercase();
        match lower.as_str() {
            "on" | "true" | "1" if on.is_none() && window_id.is_some() || lower != "1" => {
                if on.is_some() {
                    return usage();
                }
                on = Some(true);
            }
            "off" | "false" => {
                if on.is_some() {
                    return usage();
                }
                on = Some(false);
            }
            "toggle" => {
                if on.is_some() {
                    return usage();
                }
                on = None;
            }
            _ => {
                let Ok(id) = raw.trim_start_matches('#').parse::<PaneId>() else {
                    return usage();
                };
                if window_id.is_some() {
                    return usage();
                }
                window_id = Some(id);
            }
        }
    }
    Ok((window_id, on))
}

fn parse_window_unfloat(parts: &[&str]) -> Result<ColonCommand, String> {
    let window_id = match parts {
        [] => None,
        [raw] => Some(
            raw.trim_start_matches('#')
                .parse::<PaneId>()
                .map_err(|_| "Usage: :window unfloat [<id>]".to_string())?,
        ),
        _ => return Err("Usage: :window unfloat [<id>]".to_string()),
    };
    Ok(ColonCommand::WindowManage(WindowManageOp::Unfloat { window_id }))
}

/// Parses a `:session ...` management command. Returns:
/// - `Some(Ok(cmd))` if it was `:session rename`, `:session move`, or `:session undo`,
/// - `Some(Err(msg))` if syntax error,
/// - `None` if it should fall through to other `:session` subcommands.
pub fn parse_session_manage_command(parts: &[&str]) -> Option<Result<ColonCommand, String>> {
    let sub = parts.first().copied()?;
    match sub {
        "undo" => {
            if parts.len() > 1 {
                Some(Err("Usage: :session undo".to_string()))
            } else {
                Some(Ok(ColonCommand::SessionManage(SessionManageOp::Undo)))
            }
        }
        "rename" | "name" => Some(parse_session_rename(&parts[1..])),
        "move" => Some(parse_session_move(&parts[1..])),
        "reorder" | "order" => Some(if parts.len() < 2 {
            Err("Usage: :session reorder <session1> <session2> ...".to_string())
        } else {
            Ok(ColonCommand::SessionManage(SessionManageOp::Reorder {
                names: parts[1..].iter().map(|s| s.to_string()).collect(),
            }))
        }),
        _ => None,
    }
}

pub(crate) fn parse_window_move(args: &[&str]) -> Result<ColonCommand, String> {
    let mut switch = false;
    let mut from_session: Option<String> = None;
    let mut positional = Vec::new();

    let mut i = 0;
    while i < args.len() {
        let arg = args[i];
        if arg == "--switch" || arg == "-s" {
            switch = true;
        } else if arg == "--from" || arg == "-f" {
            i += 1;
            let Some(sess) = args.get(i).filter(|s| !s.trim().is_empty()) else {
                return Err("Usage: :window move [--switch] [--from <session>] [window_id] <target_session>".to_string());
            };
            from_session = Some((*sess).to_string());
        } else if let Some(sess) = arg.strip_prefix("--from=") {
            if sess.trim().is_empty() {
                return Err("Usage: :window move [--switch] [--from <session>] [window_id] <target_session>".to_string());
            }
            from_session = Some(sess.to_string());
        } else {
            positional.push(arg);
        }
        i += 1;
    }

    match positional.len() {
        0 => Ok(ColonCommand::WindowManage(WindowManageOp::Move {
            window_id: None,
            from_session,
            target_session: String::new(),
            switch,
        })),
        1 => Ok(ColonCommand::WindowManage(WindowManageOp::Move {
            window_id: None,
            from_session,
            target_session: positional[0].to_string(),
            switch,
        })),
        2 => {
            if let Ok(id) = positional[0].parse::<PaneId>() {
                Ok(ColonCommand::WindowManage(WindowManageOp::Move {
                    window_id: Some(id),
                    from_session,
                    target_session: positional[1].to_string(),
                    switch,
                }))
            } else {
                Err(format!(
                    "Invalid window id '{}': must be a positive integer",
                    positional[0]
                ))
            }
        }
        _ => Err("Usage: :window move [--switch] [--from <session>] [window_id] <target_session>".to_string()),
    }
}

pub(crate) fn parse_window_rename(args: &[&str]) -> Result<ColonCommand, String> {
    match args.len() {
        0 => Ok(ColonCommand::WindowManage(WindowManageOp::Rename {
            window_id: None,
            new_name: String::new(),
        })),
        1 => Ok(ColonCommand::WindowManage(WindowManageOp::Rename {
            window_id: None,
            new_name: args[0].to_string(),
        })),
        2 => {
            if let Ok(id) = args[0].parse::<PaneId>() {
                Ok(ColonCommand::WindowManage(WindowManageOp::Rename {
                    window_id: Some(id),
                    new_name: args[1].to_string(),
                }))
            } else {
                // If not numeric ID, assume whole remainder is the new name with spaces
                Ok(ColonCommand::WindowManage(WindowManageOp::Rename {
                    window_id: None,
                    new_name: args.join(" "),
                }))
            }
        }
        n if n > 2 => {
            if let Ok(id) = args[0].parse::<PaneId>() {
                Ok(ColonCommand::WindowManage(WindowManageOp::Rename {
                    window_id: Some(id),
                    new_name: args[1..].join(" "),
                }))
            } else {
                Ok(ColonCommand::WindowManage(WindowManageOp::Rename {
                    window_id: None,
                    new_name: args.join(" "),
                }))
            }
        }
        _ => Err("Usage: :window rename [window_id] <new_name>".to_string()),
    }
}

pub(crate) fn parse_window_select(args: &[&str]) -> Result<ColonCommand, String> {
    let sub = args.first().copied().unwrap_or("");
    match sub {
        "toggle" => {
            let Some(id_str) = args.get(1) else {
                return Err("Usage: :window select toggle <window_id>".to_string());
            };
            let id = id_str.parse::<PaneId>().map_err(|_| {
                format!("Invalid window id '{id_str}': must be a positive integer")
            })?;
            Ok(ColonCommand::WindowManage(WindowManageOp::Select(
                WindowSelectTarget::Toggle(id),
            )))
        }
        "all" => Ok(ColonCommand::WindowManage(WindowManageOp::Select(
            WindowSelectTarget::All,
        ))),
        "none" | "clear" => Ok(ColonCommand::WindowManage(WindowManageOp::Select(
            WindowSelectTarget::None,
        ))),
        "invert" => Ok(ColonCommand::WindowManage(WindowManageOp::Select(
            WindowSelectTarget::Invert,
        ))),
        "range" => {
            if args.len() < 3 {
                return Err("Usage: :window select range <from_id> <to_id>".to_string());
            }
            let from = args[1].parse::<PaneId>().map_err(|_| {
                format!("Invalid from_id '{}': must be an integer", args[1])
            })?;
            let to = args[2].parse::<PaneId>().map_err(|_| {
                format!("Invalid to_id '{}': must be an integer", args[2])
            })?;
            Ok(ColonCommand::WindowManage(WindowManageOp::Select(
                WindowSelectTarget::Range { from, to },
            )))
        }
        "explicit" => {
            let mut ids = Vec::new();
            for arg in &args[1..] {
                let id = arg.parse::<PaneId>().map_err(|_| {
                    format!("Invalid window id '{arg}': must be an integer")
                })?;
                ids.push(id);
            }
            Ok(ColonCommand::WindowManage(WindowManageOp::Select(
                WindowSelectTarget::Explicit(ids),
            )))
        }
        _ => Err("Usage: :window select <toggle <id> | all | none | clear | invert | range <from> <to> | explicit <ids...>>".to_string()),
    }
}

pub(crate) fn parse_window_bulk(args: &[&str]) -> Result<ColonCommand, String> {
    let sub = args.first().copied().unwrap_or("");
    match sub {
        "move" => {
            let target_session = args.get(1).copied().unwrap_or("").to_string();
            Ok(ColonCommand::WindowManage(WindowManageOp::Bulk(
                BulkWindowOp::Move { target_session },
            )))
        }
        "close" => {
            let force = args.iter().any(|&a| a == "--force" || a == "-f");
            let op = if force {
                BulkWindowOp::ForceClose
            } else {
                BulkWindowOp::Close
            };
            Ok(ColonCommand::WindowManage(WindowManageOp::Bulk(op)))
        }
        "rename-prefix" | "prefix" => {
            let prefix = args.get(1).copied().unwrap_or("").to_string();
            Ok(ColonCommand::WindowManage(WindowManageOp::Bulk(
                BulkWindowOp::RenamePrefix { prefix },
            )))
        }
        "tile" => Ok(ColonCommand::WindowManage(WindowManageOp::Bulk(
            BulkWindowOp::Tile,
        ))),
        "pin" => {
            let flag = match args.get(1).copied() {
                Some("on" | "true" | "1") => Some(true),
                Some("off" | "false" | "0") => Some(false),
                _ => None,
            };
            Ok(ColonCommand::WindowManage(WindowManageOp::Bulk(
                BulkWindowOp::Pin(flag),
            )))
        }
        _ => Err("Usage: :window bulk <move <session> | close [--force] | rename-prefix <prefix> | tile | pin [on|off]>".to_string()),
    }
}

pub(crate) fn parse_session_rename(args: &[&str]) -> Result<ColonCommand, String> {
    match args.len() {
        0 => Ok(ColonCommand::SessionManage(SessionManageOp::Rename {
            old_name: None,
            new_name: String::new(),
        })),
        1 => Ok(ColonCommand::SessionManage(SessionManageOp::Rename {
            old_name: None,
            new_name: args[0].to_string(),
        })),
        2 => Ok(ColonCommand::SessionManage(SessionManageOp::Rename {
            old_name: Some(args[0].to_string()),
            new_name: args[1].to_string(),
        })),
        _ => Err("Usage: :session rename [old_name] <new_name>".to_string()),
    }
}

pub(crate) fn parse_session_move(args: &[&str]) -> Result<ColonCommand, String> {
    match args.len() {
        1 => Ok(ColonCommand::SessionManage(SessionManageOp::MoveOrder {
            name: None,
            target_pos: args[0].to_string(),
        })),
        2 => Ok(ColonCommand::SessionManage(SessionManageOp::MoveOrder {
            name: Some(args[0].to_string()),
            target_pos: args[1].to_string(),
        })),
        _ => Err("Usage: :session move [name] <up|down|top|bottom|1..N>".to_string()),
    }
}

pub(crate) fn parse_window_reorder(args: &[&str]) -> Result<ColonCommand, String> {
    const USAGE: &str = "Usage: :window reorder [id] <up|down|top|bottom|1..N>";
    match args {
        [to] => Ok(ColonCommand::WindowManage(WindowManageOp::Reorder { window_id: None, to: to.to_string() })),
        [id, to] => id
            .parse::<PaneId>()
            .map(|id| ColonCommand::WindowManage(WindowManageOp::Reorder { window_id: Some(id), to: to.to_string() }))
            .map_err(|_| format!("Invalid window id '{id}': must be a positive integer")),
        _ => Err(USAGE.to_string()),
    }
}

pub(crate) fn parse_window_place(args: &[&str]) -> Result<ColonCommand, String> {
    use crate::wm::window_drag_place::PlaceHow;
    const USAGE: &str = "Usage: :window place [id] swap|left|right|up|down <target> | :window place [id] float";
    let (id, rest) = match args.first().map(|a| a.parse::<PaneId>()) {
        Some(Ok(id)) if args.get(1).is_some_and(|h| PlaceHow::from_name(h).is_some()) => (Some(id), &args[1..]),
        _ => (None, args),
    };
    let how = rest.first().and_then(|h| PlaceHow::from_name(h)).ok_or_else(|| USAGE.to_string())?;
    let target = match (how, rest.get(1)) {
        (PlaceHow::Float, None) => None,
        (PlaceHow::Float, Some(_)) => return Err(USAGE.to_string()),
        (_, Some(t)) => Some(t.parse::<PaneId>().map_err(|_| format!("Invalid target window '{t}'"))?),
        (_, None) => return Err(USAGE.to_string()),
    };
    if rest.len() > 2 {
        return Err(USAGE.to_string());
    }
    Ok(ColonCommand::WindowManage(WindowManageOp::Place { window_id: id, target, how }))
}
