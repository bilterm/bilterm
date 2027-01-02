use crate::colon_command::ColonCommand;
use crate::colon_command::parse_visual::parse_visual_colon_command;
use crate::pane::{ExitProtectionPolicy, PaneScrollMode, PromptMode};
use crate::wm::WorkspaceLayoutMode;

/// Parses an input string starting with `:` into a `ColonCommand`.
/// Returns `None` if `input` does not start with `:` or is not a recognized internal command.
pub fn parse_colon_command(input: &str) -> Option<Result<ColonCommand, String>> {
    let trimmed = input.trim();
    let rest = trimmed.strip_prefix(':')?;
    let parts: Vec<&str> = rest.split_whitespace().collect();
    let head = *parts.first()?;

    if let Some(res) = super::parse_config::parse_config_colon_command(head, &parts, rest) {
        return Some(res);
    }
    if let Some(res) = super::parse_agent_queue::parse_agent_ops(head, &parts, rest) {
        return Some(res);
    }
    if let Some(res) = super::parse_agent_mail::parse_agent_colon_command(head, &parts, rest) {
        return Some(res);
    }
    if let Some(res) = super::parse_pane_mail::parse_pane_mail_colon_command(head, &parts) {
        return Some(res);
    }
    if let Some(res) = super::parse_agents::parse_agents_colon_command(head, &parts) {
        return Some(res);
    }
    if let Some(res) = super::parse_find::parse_find_colon_command(head, &parts) {
        return Some(res);
    }
    if let Some(res) = super::parse_semantic::parse_semantic_colon_command(head, &parts, rest) {
        return Some(res);
    }
    if let Some(res) = super::parse_link::parse_link_colon_command(head, &parts) {
        return Some(res);
    }
    if let Some(res) = super::parse_daemon::parse_daemon_colon_command(head, &parts) {
        return Some(res);
    }
    if head == "wall" {
        return Some(super::parse_wall::parse(rest));
    }
    if head == "dispatch" {
        return Some(super::parse_dispatch::parse(&parts[1..], rest));
    }
    if let Some(res) = crate::wm::prompt_popup::PromptPopupOp::parse(head, &parts) {
        return Some(res.map(ColonCommand::PromptPopup));
    }
    if let Some(res) = crate::editor::EditorOp::parse(head, &parts) {
        return Some(res.map(ColonCommand::Editor));
    }
    if let Some(res) = super::parse_dos::parse_dos_command(head, &parts) {
        return Some(res);
    }
    if let Some(res) = super::parse_web::parse_web_command(head, &parts) {
        return Some(res);
    }
    if let Some(res) = super::parse_explorer::parse_explorer_command(head, &parts) {
        return Some(res);
    }
    if let Some(res) = crate::wm::url_open::parse_url_colon(head, &parts[1..]) {
        return Some(res);
    }
    if let Some(res) = super::parse_links::parse_links_command(head, &parts[1..], rest) {
        return Some(res);
    }
    if let Some(res) = crate::wm::send_bytes::parse_send_colon(head, rest) {
        return Some(res);
    }
    if let Some(res) = super::parse_keys::parse_keys_command(head, &parts) {
        return Some(res);
    }
    if let Some(res) = super::parse_script::parse_script_colon_command(head, &parts, rest) {
        return Some(res);
    }
    if (head == "window" || head == "win")
        && let Some(res) = super::parse_window::parse_window_manage_command(&parts[1..])
    {
        return Some(res);
    }
    if let Some(res) = super::parse_media::parse_media_colon_command(head, &parts, rest) {
        return Some(res);
    }
    if let Some(res) = super::parse_director::parse_director_colon(head, &parts, rest) {
        return Some(res);
    }
    if let Some(res) = parse_visual_colon_command(head, &parts) {
        return Some(res);
    }

    match head {
        "voice" | "stt" => super::parse_voice::parse_voice_colon_command(head, &parts),
        "say" | "speak" | "tts" => super::parse_speech::parse_speech_colon_command(&parts),
        "prompt" => match parts.get(1).copied() {
            Some("top") => Some(Ok(ColonCommand::PromptTop)),
            Some("bottom") => Some(Ok(ColonCommand::PromptBottom)),
            Some("split-top") | Some("splittop") | Some("fixed-top") => {
                Some(Ok(ColonCommand::PromptSplitTop))
            }
            Some("split-bottom") | Some("split-bot") | Some("splitbottom") | Some("fixed-bottom") => {
                Some(Ok(ColonCommand::PromptSplitBottom))
            }
            Some("split") => Some(Ok(ColonCommand::PromptSplitToggle)),
            Some("fixed" | "docked" | "fix") => {
                Some(Ok(ColonCommand::PromptModeSet(Some(PromptMode::Fixed))))
            }
            Some("floating") => Some(Ok(ColonCommand::PromptModeSet(Some(PromptMode::Floating)))),
            Some("terminal" | "regular" | "raw" | "off" | "hide") => {
                Some(Ok(ColonCommand::PromptModeSet(Some(PromptMode::RegularTerminal))))
            }
            Some("mode" | "cycle") => Some(Ok(ColonCommand::PromptModeSet(None))),
            Some("move") => match parts.get(2).copied() {
                Some("up") => Some(Ok(ColonCommand::PromptMoveVertical(-1))),
                Some("down") => Some(Ok(ColonCommand::PromptMoveVertical(1))),
                _ => Some(Err("Usage: :prompt move up|down".to_string())),
            },
            Some("resize-height") => match parts.get(2).and_then(|s| s.parse::<i16>().ok()) {
                Some(d) => Some(Ok(ColonCommand::PromptResizeHeight(d))),
                None => Some(Err("Usage: :prompt resize-height <+N|-N>".to_string())),
            },
            Some("resize-width") => match parts.get(2).and_then(|s| s.parse::<i16>().ok()) {
                Some(d) => Some(Ok(ColonCommand::PromptResizeWidth(d))),
                None => Some(Err("Usage: :prompt resize-width <+N|-N>".to_string())),
            },
            Some("float") => {
                if let Some(row) = parts.get(2).and_then(|s| s.parse::<u16>().ok()) {
                    Some(Ok(ColonCommand::PromptFloat(row)))
                } else {
                    Some(Ok(ColonCommand::PromptFloat(4)))
                }
            }
            Some("height") => match parts.get(2).and_then(|s| s.parse::<u16>().ok()) {
                Some(rows) => Some(Ok(ColonCommand::PromptHeight(rows.clamp(3, 12)))),
                None => Some(Err("Usage: :prompt height <3..12>".to_string())),
            },
            Some("width") => match parts.get(2).copied() {
                Some("full" | "auto" | "reset") => Some(Ok(ColonCommand::PromptWidth(None))),
                Some(s) => match s.parse::<u16>().ok() {
                    Some(cols) => Some(Ok(ColonCommand::PromptWidth(Some(cols.max(16))))),
                    None => Some(Err("Usage: :prompt width <16..cols | full>".to_string())),
                },
                None => Some(Err("Usage: :prompt width <16..cols | full>".to_string())),
            },
            _ => Some(Err(
                "Usage: :prompt move up|down | resize-height <+N|-N> | resize-width <+N|-N> | top | bottom | fixed | floating | terminal | split-top | split-bottom | split | float [row] | height <3..12> | width <cols|full>"
                    .to_string(),
            )),
        },
        "mode" => match parts.get(1).copied() {
            None | Some("cycle" | "toggle" | "next") => Some(Ok(ColonCommand::PromptModeSet(None))),
            Some("float" | "floating") => {
                Some(Ok(ColonCommand::PromptModeSet(Some(PromptMode::Floating))))
            }
            Some("fixed" | "fix" | "docked" | "split") => {
                Some(Ok(ColonCommand::PromptModeSet(Some(PromptMode::Fixed))))
            }
            Some("terminal" | "term" | "regular" | "raw" | "off") => Some(Ok(
                ColonCommand::PromptModeSet(Some(PromptMode::RegularTerminal)),
            )),
            // Display modes (non-Legacy looks); prompt-mode words above are unchanged.
            Some(word @ ("standard" | "std" | "minimal" | "zen")) => {
                crate::ui::design::DisplayMode::from_name(word).map(|m| Ok(ColonCommand::Mode(m)))
            }
            _ => Some(Err(
                "Usage: :mode [float | fixed | terminal | cycle] | standard | minimal | zen".to_string(),
            )),
        },
        "panel" => match (parts.get(1).copied(), parts.get(2).and_then(|v| v.trim_end_matches('%').parse::<u16>().ok())) {
            (Some("scale"), Some(n)) if (75..=200).contains(&n) => Some(Ok(ColonCommand::PanelScale(n))),
            _ => Some(Err("Usage: :panel scale <75..200> (GUI only; 100 = normal)".to_string())),
        },
        "cycles" | "lightcycles" => {
            Some(crate::ui::lightcycle::parse_cycles_arg(parts.get(1).copied()).map(ColonCommand::LightCycles))
        }
        "chrome" => {
            let usage = || Some(Err("Usage: :chrome title all|focused|none|auto | :chrome ring on|off".to_string()));
            match (parts.get(1).copied(), parts.get(2).map(|s| s.to_ascii_lowercase())) {
                (Some("title"), Some(v)) if v == "auto" => Some(Ok(ColonCommand::ChromeTitle(None))),
                (Some("title"), Some(v)) => match crate::ui::design::TitlePolicy::from_name(&v) {
                    Some(p) => Some(Ok(ColonCommand::ChromeTitle(Some(p)))),
                    None => usage(),
                },
                (Some("ring"), Some(v)) if matches!(v.as_str(), "on" | "true" | "yes") => Some(Ok(ColonCommand::ChromeRing(true))),
                (Some("ring"), Some(v)) if matches!(v.as_str(), "off" | "false" | "no") => Some(Ok(ColonCommand::ChromeRing(false))),
                _ => usage(),
            }
        }
        "drag" => match (parts.get(1).copied(), parts.get(2).map(|s| s.to_ascii_lowercase()).as_deref()) {
            (Some("zones"), Some("on" | "true" | "yes")) => Some(Ok(ColonCommand::DragZones(true))),
            (Some("zones"), Some("off" | "false" | "no")) => Some(Ok(ColonCommand::DragZones(false))),
            _ => Some(Err("Usage: :drag zones on|off".to_string())),
        },
        "dim" => Some(crate::ui::focus_dim::parse_dim_args(&parts[1..]).map(ColonCommand::Dim)),
        "help" | "h" | "?" => Some(Ok(ColonCommand::HelpToggle)),
        "history" | "hist" => match parts.get(1).copied() {
            None | Some("popup" | "list" | "show") => Some(Ok(ColonCommand::HistoryPopupToggle)),
            Some("save" | "export") => {
                let path = parts.get(2).map(|s| (*s).to_string());
                Some(Ok(ColonCommand::HistorySave(path)))
            }
            Some("on" | "enable" | "true") => Some(Ok(ColonCommand::HistoryToggle(Some(true)))),
            Some("off" | "disable" | "false") => Some(Ok(ColonCommand::HistoryToggle(Some(false)))),
            Some("toggle") => Some(Ok(ColonCommand::HistoryToggle(None))),
            Some("runs" | "segments") => Some(Ok(ColonCommand::HistoryRuns)),
            Some("max-files" | "files") => match parts.get(2).and_then(|s| s.parse::<usize>().ok()) {
                Some(n) => Some(Ok(ColonCommand::HistoryMaxFiles(n.max(1)))),
                None => Some(Err("Usage: :history max-files <count>".to_string())),
            },
            _ => Some(Err(
                "Usage: :history [popup | save [path] | on | off | runs | max-files <N>]".to_string(),
            )),
        },
        "block" => match parts.get(1).copied() {
            Some("prev") => Some(Ok(ColonCommand::BlockPrev)),
            Some("next") => Some(Ok(ColonCommand::BlockNext)),
            _ => Some(Err("Usage: :block prev | next".to_string())),
        },
        "split" | "sp" => match parts.get(1).copied() {
            Some("h") | Some("horizontal") | None => Some(Ok(ColonCommand::SplitHorizontal)),
            Some("v") | Some("vertical") => Some(Ok(ColonCommand::SplitVertical)),
            _ => Some(Err("Usage: :split h | v".to_string())),
        },
        "vsplit" | "vs" => Some(Ok(ColonCommand::SplitVertical)),
        "deck" => match parts.get(1).copied() {
            Some("prev") => Some(Ok(ColonCommand::DeckPrev)),
            Some("next") | None => Some(Ok(ColonCommand::DeckNext)),
            _ => Some(Err("Usage: :deck next | prev".to_string())),
        },
        "focus" | "raise" => match parts.get(1).copied() {
            Some("left" | "h" | "a" | "west") => {
                Some(Ok(ColonCommand::PaneFocusDirection { dx: -1, dy: 0 }))
            }
            Some("right" | "l" | "d" | "east") => {
                Some(Ok(ColonCommand::PaneFocusDirection { dx: 1, dy: 0 }))
            }
            Some("up" | "k" | "w" | "north") => {
                Some(Ok(ColonCommand::PaneFocusDirection { dx: 0, dy: -1 }))
            }
            Some("down" | "j" | "s" | "south") => {
                Some(Ok(ColonCommand::PaneFocusDirection { dx: 0, dy: 1 }))
            }
            Some("next" | "n") => Some(Ok(ColonCommand::DeckNext)),
            Some("prev" | "p") => Some(Ok(ColonCommand::DeckPrev)),
            Some(s) => Some(super::parse_focus::parse(s, &parts[2..])),
            None => Some(Err(super::parse_focus::FOCUS_USAGE.to_string())),
        },
        "zoom" => Some(Ok(ColonCommand::ZoomToggle)),
        "close" => Some(Ok(ColonCommand::ClosePane)),
        "arrange" | "auto-arrange" => {
            let pattern = parts.get(1).copied().unwrap_or("grid");
            Some(Ok(ColonCommand::LayoutProfileCommand(format!(
                "arrange {pattern}"
            ))))
        }
        "layout" => match parts.get(1).copied() {
            Some("cycle") => Some(Ok(ColonCommand::LayoutCycle)),
            Some(m @ ("stack" | "stacked" | "tile" | "tiled" | "tab" | "tabs" | "tabbed")) => {
                WorkspaceLayoutMode::parse(m).map(|mode| Ok(ColonCommand::LayoutMode(mode)))
            }
            Some("cascade") if parts.len() == 2 => {
                Some(Ok(ColonCommand::LayoutMode(WorkspaceLayoutMode::Stacked)))
            }
            Some(
                "save"
                | "save-pos"
                | "snapshot"
                | "restore-pos"
                | "apply-pos"
                | "arrange"
                | "grid"
                | "columns"
                | "cols"
                | "rows"
                | "main-side"
                | "main-top"
                | "stack-grid"
                | "float-grid"
                | "load"
                | "switch"
                | "use"
                | "select"
                | "apply"
                | "default"
                | "set-default"
                | "autosave"
                | "auto"
                | "list"
                | "ls"
                | "profiles"
                | "status"
                | "next"
                | "prev"
                | "previous"
                | "delete"
                | "rm"
                | "remove",
            ) => Some(Ok(ColonCommand::LayoutProfileCommand(parts[1..].join(" ")))),
            Some("profile") => {
                let sub = if parts.len() > 2 {
                    format!("switch {}", parts[2..].join(" "))
                } else {
                    "list".to_string()
                };
                Some(Ok(ColonCommand::LayoutProfileCommand(sub)))
            }
            Some(
                name @ ("single"
                | "dual-v"
                | "dual-h"
                | "quad"
                | "side-by-side"
                | "top-bottom"
                | "grid-4"),
            ) => Some(Ok(ColonCommand::LayoutProfileCommand(format!("switch {name}")))),
            _ => Some(Err(
                "Usage: :layout tile | stack | arrange [pattern] | grid | columns | rows | main-side | main-top | stack-grid | save [name] | save-pos [name] | restore-pos [name] | switch <profile> | default [name] | autosave [on|off] | list | next | prev"
                    .to_string(),
            )),
        },
        "profile" | "profiles" => {
            let sub = if parts.len() > 1 {
                parts[1..].join(" ")
            } else {
                "list".to_string()
            };
            Some(Ok(ColonCommand::LayoutProfileCommand(sub)))
        }
        "autosave" => {
            let sub = if parts.len() > 1 {
                format!("autosave {}", parts[1..].join(" "))
            } else {
                "autosave".to_string()
            };
            Some(Ok(ColonCommand::LayoutProfileCommand(sub)))
        }
        "restore" => Some(super::parse_restore::parse(&parts[1..])),
        "quake" | "guake" => Some(super::parse_quick::parse(&parts[1..], rest)),
        "search" | "find" => match parts.get(1).copied() {
            None | Some("off" | "clear") => Some(Ok(ColonCommand::SearchOff)),
            Some("prefill") => Some(Ok(ColonCommand::SearchPromptPrefill)),
            Some("next" | "n") => Some(Ok(ColonCommand::SearchNext)),
            Some("prev" | "p") => Some(Ok(ColonCommand::SearchPrev)),
            Some(_) => {
                let query = parts[1..].join(" ");
                Some(Ok(ColonCommand::SearchQuery(query)))
            }
        },
        "copy" | "vi" => {
            if parts.len() <= 1 {
                Some(Ok(ColonCommand::CopyModeToggle))
            } else {
                Some(Ok(ColonCommand::SelectCommand(Some(parts[1..].join(" ")))))
            }
        }
        "rect" | "rect-select" | "rectselect" | "block-select" | "blockselect" | "box-select" => {
            let sub = if parts.len() > 1 {
                Some(parts[1..].join(" "))
            } else {
                None
            };
            Some(Ok(ColonCommand::SelectCommand(sub)))
        }
        "select" | "sel" => {
            let sub = if parts.len() > 1 {
                Some(parts[1..].join(" "))
            } else {
                None
            };
            Some(Ok(ColonCommand::SelectCommand(sub)))
        }
        "links" | "url" | "urls" => Some(Ok(ColonCommand::LinksYank)),
        "inspector" | "inspect" => {
            let arg = match parts.get(1).copied() {
                Some("on" | "true" | "open") => Some(true),
                Some("off" | "false" | "close") => Some(false),
                _ => None,
            };
            Some(Ok(ColonCommand::InspectorToggle(arg)))
        }
        "lock" | "readonly" | "prot" => {
            let arg = match parts.get(1).copied() {
                Some("on" | "true") => Some(true),
                Some("off" | "false") => Some(false),
                _ => None,
            };
            Some(Ok(ColonCommand::LockToggle(arg)))
        }
        "broadcast" | "bcast" => {
            let arg = match parts.get(1).copied() {
                Some("on" | "true") => Some(true),
                Some("off" | "false") => Some(false),
                _ => None,
            };
            Some(Ok(ColonCommand::BroadcastToggle(arg)))
        }
        "save" | "session-save" => {
            let name = parts.get(1).copied().unwrap_or("").to_string();
            Some(Ok(ColonCommand::SessionSave(name)))
        }
        "rename" | "session-rename" => {
            if parts.len() == 1 && !input.ends_with(' ') {
                Some(Ok(ColonCommand::SessionManage(
                    crate::wm::window_manage::SessionManageOp::Rename {
                        old_name: None,
                        new_name: String::new(),
                    },
                )))
            } else if parts.len() < 2 {
                Some(Err("Usage: :rename [old_name] <new_name>".to_string()))
            } else {
                Some(super::parse_window::parse_session_rename(&parts[1..]))
            }
        }
        "session" | "workspace" | "sessions" => {
            if let Some(res) = super::parse_window::parse_session_manage_command(&parts[1..]) {
                return Some(res);
            }
            if matches!(parts.get(1), Some(&"transfer" | &"migrate")) {
                // `:session transfer|migrate ...` is the same operation as `:daemon transfer|migrate ...`.
                let mut as_daemon = vec!["daemon"];
                as_daemon.extend(&parts[1..]);
                return super::parse_daemon::parse_daemon_colon_command("daemon", &as_daemon);
            }
            match parts.get(1).copied() {
                Some("map") => Some(super::parse_session_map::parse_session_map(&parts[2..])),
                Some("on-empty" | "on_empty" | "empty") => Some(match parts.get(2) {
                    None => Ok(ColonCommand::SessionOnEmpty(None)),
                    Some(v) => match crate::config::SessionOnEmpty::from_name(v) {
                        Some(p) => Ok(ColonCommand::SessionOnEmpty(Some(p))),
                        None => Err("Usage: :session on-empty [end|keep-last|keep]".to_string()),
                    },
                }),
                Some("kill" | "end" | "close") => Some(Ok(ColonCommand::SessionEnd {
                    name: parts.get(2).map(|n| (*n).to_string()),
                    delete: false,
                })),
                Some("delete" | "rm" | "remove") => Some(match parts.get(2) {
                    Some(n) => Ok(ColonCommand::SessionEnd { name: Some((*n).to_string()), delete: true }),
                    None => Err("Usage: :session delete <name>".to_string()),
                }),
                Some("save" | "save-as") => {
                    let name = parts.get(2).copied().unwrap_or("").to_string();
                    Some(Ok(ColonCommand::SessionSave(name)))
                }
                Some("restore" | "load") => {
                    let name = parts.get(2).copied().unwrap_or("").to_string();
                    Some(Ok(ColonCommand::SessionRestore(name)))
                }
                Some(dir @ ("next" | "prev" | "previous")) => Some(match parts.get(2..) {
                    Some([]) => Ok(ColonCommand::SessionCycle { forward: dir == "next", all: false }),
                    Some(["all"]) => Ok(ColonCommand::SessionCycle { forward: dir == "next", all: true }),
                    _ => Err("Usage: :session next|prev [all]".to_string()),
                }),
                Some(
                    "new"
                    | "create"
                    | "blank"
                    | "clean"
                    | "switch"
                    | "open"
                    | "reorder"
                    | "order"
                    | "swap"
                    | "up"
                    | "down"
                    | "top"
                    | "bottom"
                    | "processes"
                    | "apps"
                    | "restore-processes"
                    | "save-apps"
                    | "cmd"
                    | "command"
                    | "app"
                    | "program"
                    | "shell"
                    | "cwd"
                    | "dir"
                    | "workdir"
                    | "relaunch"
                    | "restart-apps"
                    | "info"
                    | "inspect"
                    | "status"
                    | "panes"
                    | "branch"
                    | "spawn"
                    | "graft"
                    | "detach-subtree"
                    | "promote"
                    | "tree"
                    | "checkpoint"
                    | "journal",
                ) => {
                    let sub = parts[1..].join(" ");
                    Some(Ok(ColonCommand::SessionTreeCommand(sub)))
                }
                None | Some("list" | "ls") => Some(Ok(ColonCommand::SessionList)),
                _ => Some(Err(
                    "Usage: :session new [name] | blank [name] | rename [old] <new> | switch <name> | next [all] | prev [all] | move [name] <up|down|top|bottom|idx> | reorder <s1> <s2>... | save [name] | restore [name] | processes [on|off] | cmd <command|clear> | shell <prog> [args...] | cwd <path> | relaunch | info | kill [name] | on-empty [end|keep-last|keep] | delete <name> | list | tree"
                        .to_string(),
                )),
            }
        }
        "packing" => Some(super::parse_session_map::parse_session_map(&parts[1..])),
        "new-session" | "newsession" => {
            let sub = if parts.len() > 1 {
                format!("new {}", parts[1..].join(" "))
            } else {
                "new".to_string()
            };
            Some(Ok(ColonCommand::SessionTreeCommand(sub)))
        }
        "rename-session" | "renamesession" => {
            if parts.len() == 1 && !input.ends_with(' ') {
                Some(Ok(ColonCommand::SessionManage(
                    crate::wm::window_manage::SessionManageOp::Rename {
                        old_name: None,
                        new_name: String::new(),
                    },
                )))
            } else if parts.len() < 2 {
                Some(Err("Usage: :rename-session [old_name] <new_name>".to_string()))
            } else {
                Some(super::parse_window::parse_session_rename(&parts[1..]))
            }
        }
        "commands" | "cmd" => Some(super::parse_command_window::parse(&parts[1..])),
        "palette" => {
            if parts.len() > 1 {
                Some(super::parse_command_window::parse(&parts[1..]))
            } else {
                Some(Ok(ColonCommand::PaletteToggle))
            }
        }
        "notifications" | "notify" | "bell" => Some(Ok(ColonCommand::NotificationsClear)),
        "trigger" | "triggers" => match parts.get(1).copied() {
            Some("add") => {
                let pat = parts.get(2..).map(|s| s.join(" ")).unwrap_or_default();
                if pat.trim().is_empty() {
                    Some(Err("Usage: :trigger add <pattern> | clear".to_string()))
                } else {
                    Some(Ok(ColonCommand::TriggerAdd(pat)))
                }
            }
            Some("clear" | "off" | "reset") => Some(Ok(ColonCommand::TriggerClear)),
            _ => Some(Err("Usage: :trigger add <pattern> | clear".to_string())),
        },
        "record" | "rec" | "asciinema" => match parts.get(1).copied() {
            None | Some("start") => {
                let path = parts.get(2).map(|s| (*s).to_string());
                Some(Ok(ColonCommand::RecordStart(path)))
            }
            Some("workspace" | "ws" | "all") => {
                let path = parts.get(2).map(|s| (*s).to_string());
                Some(Ok(ColonCommand::RecordWorkspaceStart(path)))
            }
            Some("pane") => {
                let path = parts.get(2).map(|s| (*s).to_string());
                Some(Ok(ColonCommand::RecordPaneStart(path)))
            }
            Some("stop" | "end") => Some(Ok(ColonCommand::RecordStop)),
            _ => Some(Err(
                "Usage: :record [start|workspace|pane] [path.cast] | stop".to_string(),
            )),
        },
        "ssh" => {
            if parts.len() == 1
                || matches!(
                    parts.get(1).map(|s| s.to_ascii_lowercase()).as_deref(),
                    Some("list" | "ls" | "status")
                )
            {
                return Some(Ok(ColonCommand::RemoteList));
            }
            let (target, port) = if parts.get(1) == Some(&"-p") {
                let Some(p) = parts.get(2).and_then(|s| s.parse::<u16>().ok()) else {
                    return Some(Err("Usage: :ssh [-p <port>] <user@host|profile> [port]".to_string()));
                };
                let Some(&t) = parts.get(3) else {
                    return Some(Err("Usage: :ssh [-p <port>] <user@host|profile> [port]".to_string()));
                };
                (t, Some(p))
            } else {
                let target = parts[1];
                let port = if parts.get(2) == Some(&"-p") {
                    let Some(p) = parts.get(3).and_then(|s| s.parse::<u16>().ok()) else {
                        return Some(Err("Usage: :ssh [-p <port>] <user@host|profile> [port]".to_string()));
                    };
                    Some(p)
                } else if let Some(&p_str) = parts.get(2) {
                    let Some(p) = p_str.parse::<u16>().ok() else {
                        return Some(Err(format!("Invalid SSH port '{p_str}'. Usage: :ssh <user@host|profile> [port]")));
                    };
                    Some(p)
                } else {
                    None
                };
                (target, port)
            };
            Some(Ok(ColonCommand::SshConnect {
                target: target.to_string(),
                port,
            }))
        }
        "ssh-tmux" | "sshtmux" => {
            if parts.len() == 1
                || matches!(
                    parts.get(1).map(|s| s.to_ascii_lowercase()).as_deref(),
                    Some("list" | "ls" | "status")
                )
            {
                return Some(Ok(ColonCommand::RemoteList));
            }
            let target = parts[1];
            if target.starts_with('-') {
                return Some(Err(
                    "Usage: :ssh-tmux <user@host|profile> [session]".to_string(),
                ));
            }
            let session = parts.get(2).copied().unwrap_or("bilterm").to_string();
            Some(Ok(ColonCommand::SshTmuxConnect {
                target: target.to_string(),
                session,
            }))
        }
        "remote" | "fleet" | "herdr" => match parts.get(1).copied() {
            Some("status") => match (parts.get(2), parts.len()) {
                (None, _) => Some(Ok(ColonCommand::RemoteStatus { pane: None })),
                (Some(p), 3) => Some(p.trim_start_matches('#').parse::<usize>().map(|p| ColonCommand::RemoteStatus { pane: Some(p) }).map_err(|_| format!("invalid pane '{p}'; Usage: :remote status [pane]"))),
                _ => Some(Err("Usage: :remote status [pane]".to_string())),
            },
            None | Some("list" | "ls") => Some(Ok(ColonCommand::RemoteList)),
            Some("add" | "register") => {
                let (Some(&name), Some(&dest)) = (parts.get(2), parts.get(3)) else {
                    return Some(Err(
                        "Usage: :remote add <name> <user@host> [@tag1,@tag2]".to_string(),
                    ));
                };
                let tags = parts
                    .get(4)
                    .map(|raw| {
                        raw.split(',')
                            .map(|t| t.trim().trim_start_matches('@').to_string())
                            .filter(|t| !t.is_empty())
                            .collect()
                    })
                    .unwrap_or_default();
                Some(Ok(ColonCommand::RemoteAdd {
                    name: name.to_string(),
                    destination: dest.to_string(),
                    tags,
                }))
            }
            Some("exec" | "run") => {
                let Some(&selector) = parts.get(2) else {
                    return Some(Err(
                        "Usage: :remote exec <all|local|remote|@tag|node> <command>".to_string(),
                    ));
                };
                let cmd_str = parts.get(3..).map(|s| s.join(" ")).unwrap_or_default();
                if cmd_str.trim().is_empty() {
                    Some(Err(
                        "Usage: :remote exec <all|local|remote|@tag|node> <command>".to_string(),
                    ))
                } else {
                    Some(Ok(ColonCommand::RemoteExec {
                        selector: selector.to_string(),
                        command: cmd_str,
                    }))
                }
            }
            Some("disconnect" | "rm" | "remove") => {
                let Some(&name) = parts.get(2) else {
                    return Some(Err("Usage: :remote disconnect <name>".to_string()));
                };
                Some(Ok(ColonCommand::RemoteDisconnect(name.to_string())))
            }
            _ => Some(Err(
                "Usage: :remote list | add <name> <user@host> [@tags] | exec <selector> <cmd> | disconnect <name>"
                    .to_string(),
            )),
        },
        "yank" => {
            if parts.len() <= 1 {
                Some(Ok(ColonCommand::Yank))
            } else {
                Some(Ok(ColonCommand::SelectCommand(Some(parts[1..].join(" ")))))
            }
        }
        "context" => Some(super::parse_context::parse(&parts[1..])),
        "coords" => Some(super::parse_coords::parse(&parts[1..])),
        "tmux" => Some(super::parse_tmux::parse(&parts[1..])),
        "traffic" | "netmon" => Some(super::parse_traffic::parse(&parts[1..])),
        "tray" => Some(super::parse_tray::parse_tray(&parts[1..])),
        "min" | "minimize" => Some(super::parse_tray::parse_window_verb("minimize", &parts[1..])),
        "groupview" | "groups" => Some(super::parse_group_view::parse(&parts[1..])),
        "clipboard" | "clips" | "clip" | "cb" | "buffers" | "yank-history" | "yank-ring" => {
            Some(super::parse_clipboard::parse(&parts[1..]))
        }
        "paste" | "p" => match parts.get(1).copied() {
            None => Some(Ok(ColonCommand::PasteClipboard)),
            Some("image" | "img") => Some(super::parse_clipboard::parse(&parts[1..])),
            Some("raw-ctrl-v" | "raw") => Some(Ok(ColonCommand::SelectCommand(Some(
                "clipboard raw-ctrl-v".to_string(),
            )))),
            Some(_) => Some(super::parse_clipboard::parse(&parts[1..])),
        },
        "clear" => Some(Ok(ColonCommand::Clear)),
        "repaint" | "redraw" if parts.len() == 1 => Some(Ok(ColonCommand::Repaint)),
        "repaint" | "redraw" => Some(Err("Usage: :repaint".to_string())),
        "scrollback" | "sb" => match parts.get(1).copied() {
            None | Some("info" | "status") => Some(Ok(ColonCommand::Scrollback { clear: false })),
            Some("clear") => Some(Ok(ColonCommand::Scrollback { clear: true })),
            _ => Some(Err("Usage: :scrollback [clear]".to_string())),
        },
        "scroll" | "scrl" | "pager" => match parts.get(1).copied() {
            None | Some("cycle") => Some(Ok(ColonCommand::ScrollModeSet(None))),
            Some("toggle" | "hold") => Some(Ok(ColonCommand::ScrollModeTogglePage)),
            Some("next" | "advance" | "down" | "fwd") => Some(Ok(ColonCommand::ScrollPageAdvance)),
            Some("prev" | "back" | "up") => Some(Ok(ColonCommand::ScrollPageBack)),
            Some("mode") => match parts.get(2).copied() {
                None | Some("cycle") => Some(Ok(ColonCommand::ScrollModeSet(None))),
                Some(tok) => match PaneScrollMode::parse(tok) {
                    Some(m) => Some(Ok(ColonCommand::ScrollModeSet(Some(m)))),
                    None => Some(Err(
                        "Usage: :scroll [smooth | page | block | instant | toggle | next | prev]"
                            .to_string(),
                    )),
                },
            },
            Some(tok) => match PaneScrollMode::parse(tok) {
                Some(m) => Some(Ok(ColonCommand::ScrollModeSet(Some(m)))),
                None => Some(Err(
                    "Usage: :scroll [smooth | page | block | instant | toggle | next | prev]"
                        .to_string(),
                )),
            },
        },
        "more" => Some(Ok(ColonCommand::ScrollPageAdvance)),
        "raw" => Some(Ok(ColonCommand::RawToggle)),
        "resize" | "winresize" => {
            let amt = parts
                .get(2)
                .and_then(|s| s.parse::<i16>().ok())
                .unwrap_or(4);
            match parts.get(1).copied() {
                None | Some("right" | "l" | "+w" | "wider" | ">") => {
                    Some(Ok(ColonCommand::PaneResize { dw: amt, dh: 0 }))
                }
                Some("left" | "h" | "-w" | "narrower" | "<") => {
                    Some(Ok(ColonCommand::PaneResize { dw: -amt, dh: 0 }))
                }
                Some("down" | "j" | "+h" | "taller" | "+") => Some(Ok(ColonCommand::PaneResize {
                    dw: 0,
                    dh: amt.clamp(1, 20),
                })),
                Some("up" | "k" | "-h" | "shorter" | "-") => Some(Ok(ColonCommand::PaneResize {
                    dw: 0,
                    dh: -amt.clamp(1, 20),
                })),
                Some("reset" | "equalize" | "=") => Some(Ok(ColonCommand::WindowResetGeometry)),
                Some(raw_dw) => {
                    if let Ok(dw) = raw_dw.parse::<i16>() {
                        let dh = parts
                            .get(2)
                            .and_then(|s| s.parse::<i16>().ok())
                            .unwrap_or(0);
                        Some(Ok(ColonCommand::PaneResize { dw, dh }))
                    } else {
                        Some(Err(
                            "Usage: :resize <left|right|up|down|+w|-w|+h|-h|reset|<dw> [dh]> [amount]"
                                .to_string(),
                        ))
                    }
                }
            }
        }
        "move" | "winmove" => {
            let amt = parts
                .get(2)
                .and_then(|s| s.parse::<i16>().ok())
                .unwrap_or(4);
            match parts.get(1).copied() {
                None | Some("right" | "l") => Some(Ok(ColonCommand::PaneMove { dx: amt, dy: 0 })),
                Some("left" | "h") => Some(Ok(ColonCommand::PaneMove { dx: -amt, dy: 0 })),
                Some("down" | "j") => Some(Ok(ColonCommand::PaneMove {
                    dx: 0,
                    dy: amt.clamp(1, 20),
                })),
                Some("up" | "k") => Some(Ok(ColonCommand::PaneMove {
                    dx: 0,
                    dy: -amt.clamp(1, 20),
                })),
                Some("reset" | "cascade" | "=") => Some(Ok(ColonCommand::WindowResetGeometry)),
                Some(raw_dx) => {
                    if let Ok(dx) = raw_dx.parse::<i16>() {
                        let dy = parts
                            .get(2)
                            .and_then(|s| s.parse::<i16>().ok())
                            .unwrap_or(0);
                        Some(Ok(ColonCommand::PaneMove { dx, dy }))
                    } else {
                        Some(Err(
                            "Usage: :move <left|right|up|down|reset|<dx> [dy]> [amount]"
                                .to_string(),
                        ))
                    }
                }
            }
        }
        "cascade" | "equalize" => Some(Ok(ColonCommand::WindowResetGeometry)),
        "exit-guard" | "exitguard" | "exit-protection" => {
            let tok = parts.get(1).copied().unwrap_or("guard");
            match ExitProtectionPolicy::from_name(tok) {
                Some(pol) => Some(Ok(ColonCommand::ExitProtectionSet(pol))),
                None => Some(Err(
                    "Usage: :exit-guard [guard | respawn | detach | off]".to_string(),
                )),
            }
        }
        "mcp" | "master-control" => {
            if parts.get(1) == Some(&"scale") {
                return match parts.get(2).copied() {
                    Some("reset" | "default" | "100" | "100%") => Some(Ok(
                        ColonCommand::PanelScaleOf(crate::ui::typography::PanelTarget::Mcp, 100),
                    )),
                    Some("+" | "up" | "in") => Some(Ok(ColonCommand::PanelScaleStepOf(
                        crate::ui::typography::PanelTarget::Mcp,
                        10,
                    ))),
                    Some("-" | "down" | "out") => Some(Ok(ColonCommand::PanelScaleStepOf(
                        crate::ui::typography::PanelTarget::Mcp,
                        -10,
                    ))),
                    Some(s) => match s.trim_end_matches('%').parse::<u16>() {
                        Ok(pct) if (50..=200).contains(&pct) => Some(Ok(
                            ColonCommand::PanelScaleOf(crate::ui::typography::PanelTarget::Mcp, pct),
                        )),
                        _ => Some(Err("Usage: :mcp scale <50..=200|+|-|reset>".to_string())),
                    },
                    None => Some(Err("Usage: :mcp scale <50..=200|+|-|reset>".to_string())),
                };
            }
            let sub = if parts.len() > 1 {
                parts[1..].join(" ")
            } else {
                String::new()
            };
            Some(Ok(ColonCommand::McpCommand(sub)))
        }
        "title" => Some(super::parse_window::parse_window_rename(&parts[1..])),
        "pane" => {
            if let Some(res) = super::parse_window::parse_window_manage_command(&parts[1..]) {
                return Some(res);
            }
            super::parse_visual::parse_visual_colon_command("window", &parts)
        }
        "kill-pane" => Some(Ok(ColonCommand::ClosePane)),
        "tabnew" | "new" | "new-window" => Some(Ok(ColonCommand::SplitHorizontal)),
        "tabnext" => Some(Ok(ColonCommand::DeckNext)),
        "tabprev" => Some(Ok(ColonCommand::DeckPrev)),
        "tabclose" => Some(Ok(ColonCommand::ClosePane)),
        "tab" => match parts.get(1).copied() {
            Some("new" | "create") | None => Some(Ok(ColonCommand::SplitHorizontal)),
            Some("next" | "n") => Some(Ok(ColonCommand::DeckNext)),
            Some("prev" | "p") => Some(Ok(ColonCommand::DeckPrev)),
            Some("close" | "kill" | "x") => Some(Ok(ColonCommand::ClosePane)),
            Some("rename" | "title") => {
                Some(super::parse_window::parse_window_rename(&parts[2..]))
            }
            Some("select" | "goto") => match parts.get(2).and_then(|n| n.parse::<usize>().ok()) {
                Some(n) if n >= 1 => Some(Ok(ColonCommand::TabSelect(n))),
                _ => Some(Err("Usage: :tab select <n>".to_string())),
            },
            Some(n) if n.parse::<usize>().is_ok_and(|n| n >= 1) => {
                Some(Ok(ColonCommand::TabSelect(n.parse().unwrap_or(1))))
            }
            _ => Some(Err(
                "Usage: :tab <new | next | prev | close | rename [name] | <n> | select <n>>".to_string(),
            )),
        },
        "detach" | "d" => Some(Ok(ColonCommand::DetachClient)),
        "attach" | "a" | "resume" => {
            let name = parts.get(1).copied().unwrap_or("default").to_string();
            Some(Ok(ColonCommand::SessionRestore(name)))
        }
        "respawn-pane" | "respawn" => Some(Ok(ColonCommand::RespawnPaneInPlace)),
        "quit!" | "q!" | "exit!" => Some(Ok(ColonCommand::ForceQuit)),
        "quit" | "q" if parts.get(1) == Some(&"--end") => Some(if parts.len() == 2 { Ok(ColonCommand::QuitEnd) } else { Err("Usage: :quit [--end]".to_string()) }),
        "quit" | "q" => Some(Ok(ColonCommand::Quit)),
        _ => None,
    }
}
