//! The tray vocabulary: [`TrayOp`] lowers to `Action::Tray` and runs via `WindowManager::apply`
//! (`TR1`). Every surface (keys, mouse, `:window minimize`, `:tray ...`, RPC `tray.*`, MCP
//! `bilterm_window_manage`, `bilterm ctl`) builds one of these. Item numbers in the colon and RPC
//! forms are 1-based; `TrayOp` itself is 0-based.

use serde::{Deserialize, Serialize};

use crate::api::json::JsonValue;
use crate::pane::PaneId;
use crate::wm::WindowManager;
use crate::wm::keyboard_focus::KeyboardOwner;

/// What a tray item stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TrayTarget {
    Window(PaneId),
    QuickTerminal,
}

/// One tray operation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrayOp {
    /// Minimize `target` (the focused window when `None`). With the tray disabled this is [`Self::Shade`].
    Minimize { target: Option<TrayTarget> },
    /// Restore an item by 0-based index or by window; with neither, the cursor item.
    Restore { item: Option<usize>, target: Option<TrayTarget> },
    /// Minimize every visible window except the focused one (`TR2`: `:window minimize others`).
    MinimizeOthers,
    /// Restore the most recently minimized window.
    RestoreLast,
    /// Restore every minimized window (`TR2`: `:window restore all`).
    RestoreAll,
    /// Close the window of an item (cursor item when `None`) through the normal exit guards.
    Close { item: Option<usize> },
    /// Move an item to another strip position (0-based).
    Reorder { item: usize, to: usize },
    /// Open right-click menu on 0-based item (`TR2`).
    MenuOpen { item: usize, anchor: Option<(u16, u16)> },
    /// Execute a 0-based entry from the open tray menu (`TR2`).
    MenuPick { entry: usize },
    /// Dismiss the tray right-click menu (`TR2`).
    MenuClose,
    /// Give the tray the keyboard.
    Focus,
    /// Hand the keyboard back to the pane.
    Blur,
    /// Move the cursor.
    Next,
    Prev,
    First,
    Last,
    /// Show or hide the strip without changing the items.
    Toggle,
    /// Print the items (data: JSON).
    List,
    /// The old `[_]` collapse to a title bar (`:window shade`).
    Shade { target: Option<TrayTarget> },
}

impl TrayOp {
    /// The canonical colon form (the exact inverse of the parser).
    pub fn colon_form(&self) -> String {
        let w = |t: &Option<TrayTarget>| match t {
            Some(TrayTarget::Window(id)) => format!(" {id}"),
            Some(TrayTarget::QuickTerminal) => " quick".to_string(),
            None => String::new(),
        };
        match self {
            Self::Minimize { target } => format!(":window minimize{}", w(target)),
            Self::MinimizeOthers => ":window minimize others".to_string(),
            Self::Restore { item: Some(i), .. } => format!(":tray restore {}", i + 1),
            Self::Restore { item: None, target: Some(t) } => format!(":window restore{}", w(&Some(*t))),
            Self::Restore { item: None, target: None } => ":tray restore".to_string(),
            Self::RestoreLast => ":window restore last".to_string(),
            Self::RestoreAll => ":window restore all".to_string(),
            Self::Close { item: Some(i) } => format!(":tray close {}", i + 1),
            Self::Close { item: None } => ":tray close".to_string(),
            Self::Reorder { item, to } => format!(":tray move {} {}", item + 1, to + 1),
            Self::MenuOpen { item, .. } => format!(":tray menu {}", item + 1),
            Self::MenuPick { entry } => format!(":tray menu pick {}", entry + 1),
            Self::MenuClose => ":tray menu close".to_string(),
            Self::Focus => ":tray focus".to_string(),
            Self::Blur => ":tray blur".to_string(),
            Self::Next => ":tray next".to_string(),
            Self::Prev => ":tray prev".to_string(),
            Self::First => ":tray first".to_string(),
            Self::Last => ":tray last".to_string(),
            Self::Toggle => ":tray toggle".to_string(),
            Self::List => ":tray list".to_string(),
            Self::Shade { target } => format!(":window shade{}", w(target)),
        }
    }
}

impl WindowManager {
    /// Items as JSON (`:tray list`, `tray.list`): 1-based `index`, window id, title, `last`.
    pub fn tray_json(&self) -> JsonValue {
        let last = self.window_manage.tray.last_index();
        let items = self
            .window_manage
            .tray
            .items
            .iter()
            .enumerate()
            .map(|(i, it)| match it.target {
                TrayTarget::Window(id) => {
                    let title = self.panes.get(&id).map(|p| p.title().to_string()).unwrap_or_default();
                    let badges = self.tray_item_badges(id, it.min_bytes);
                    JsonValue::obj([
                        ("index", JsonValue::Number(i as i64 + 1)),
                        ("window_id", JsonValue::Number(id as i64)),
                        ("title", JsonValue::String(title)),
                        ("badges", JsonValue::String(badges)),
                        ("last", JsonValue::Bool(last == Some(i))),
                    ])
                }
                TrayTarget::QuickTerminal => {
                    let title = self.quick_terminal.pane.title().to_string();
                    let badges = self.tray_quick_badges(it.min_bytes);
                    JsonValue::obj([
                        ("index", JsonValue::Number(i as i64 + 1)),
                        ("window_id", JsonValue::Number(0)),
                        ("kind", JsonValue::String("quick".to_string())),
                        ("quick", JsonValue::Bool(true)),
                        ("title", JsonValue::String(title)),
                        ("badges", JsonValue::String(badges)),
                        ("last", JsonValue::Bool(last == Some(i))),
                    ])
                }
            })
            .collect();
        JsonValue::obj([
            ("enabled", JsonValue::Bool(self.tray_enabled())),
            ("visible", JsonValue::Bool(self.tray_strip_visible())),
            ("focused", JsonValue::Bool(self.window_manage.tray.focused)),
            ("cursor", JsonValue::Number(self.window_manage.tray.cursor as i64 + 1)),
            ("items", JsonValue::Array(items)),
        ])
    }

    fn tray_target_of(&self, item: usize) -> Result<TrayTarget, String> {
        self.window_manage
            .tray
            .items
            .get(item)
            .map(|i| i.target)
            .ok_or_else(|| format!("No tray item {} (the tray holds {})", item + 1, self.window_manage.tray.items.len()))
    }

    /// Runs one [`TrayOp`]; the returned text is the status line.
    pub fn tray_apply(&mut self, op: TrayOp) -> Result<String, String> {
        match op {
            TrayOp::Minimize { target } => {
                if !self.tray_enabled() {
                    return self.tray_apply(TrayOp::Shade { target });
                }
                match target {
                    Some(TrayTarget::QuickTerminal) => {
                        self.quick_minimize();
                        Ok("Quick terminal minimized to the tray".to_string())
                    }
                    None if self.quick_terminal.visible => {
                        self.quick_minimize();
                        Ok("Quick terminal minimized to the tray".to_string())
                    }
                    Some(TrayTarget::Window(id)) => {
                        self.tray_minimize_window(id)?;
                        Ok(format!("Window #{id} minimized to the tray"))
                    }
                    None if self.z_stack.order().is_empty() => Err("No visible window to minimize".to_string()),
                    None => {
                        let id = self.active_pane_id();
                        self.tray_minimize_window(id)?;
                        Ok(format!("Window #{id} minimized to the tray"))
                    }
                }
            }
            TrayOp::MinimizeOthers => {
                if !self.tray_enabled() {
                    return Err("Minimize others requires the tray to be enabled".to_string());
                }
                let active = self.active_pane_id();
                let targets: Vec<PaneId> = self
                    .ordered_pane_ids()
                    .into_iter()
                    .filter(|&id| id != active && !self.is_minimized(id))
                    .collect();
                let mut count = 0usize;
                for id in targets {
                    if self.tray_minimize_quiet(id).is_ok() {
                        count += 1;
                    }
                }
                if count == 0 {
                    return Err("No other visible windows to minimize".to_string());
                }
                self.after_tray_change();
                Ok(format!("Minimized {count} other window(s)"))
            }
            TrayOp::Restore { item, target } => {
                let target = match (item, target) {
                    (_, Some(t)) => t,
                    (Some(i), None) => self.tray_target_of(i)?,
                    (None, None) => self.tray_target_of(self.window_manage.tray.cursor)?,
                };
                match target {
                    TrayTarget::QuickTerminal => {
                        if !self.window_manage.tray.contains_quick()
                            && self.quick_terminal.preset != crate::wm::quick_terminal::QuickPreset::Minimize
                        {
                            return Err("Quick terminal is not minimized".to_string());
                        }
                        self.quick_restore();
                        Ok("Quick terminal restored".to_string())
                    }
                    TrayTarget::Window(id) => {
                        self.tray_restore_window(id)?;
                        Ok(format!("Window #{id} restored"))
                    }
                }
            }
            TrayOp::RestoreLast => {
                let i = self.window_manage.tray.last_index().ok_or("The tray is empty")?;
                match self.tray_target_of(i)? {
                    TrayTarget::QuickTerminal => {
                        self.quick_restore();
                        Ok("Quick terminal restored".to_string())
                    }
                    TrayTarget::Window(id) => {
                        self.tray_restore_window(id)?;
                        Ok(format!("Window #{id} restored"))
                    }
                }
            }
            TrayOp::RestoreAll => {
                if self.window_manage.tray.is_empty() {
                    return Err("The tray is empty".to_string());
                }
                let mut has_quick = false;
                let mut items: Vec<(PaneId, u64)> = Vec::new();
                for it in &self.window_manage.tray.items {
                    match it.target {
                        TrayTarget::Window(id) => items.push((id, it.seq)),
                        TrayTarget::QuickTerminal => has_quick = true,
                    }
                }
                // Restore oldest-minimized first or newest-first; descending seq matches full_view.
                items.sort_by_key(|&(_, seq)| std::cmp::Reverse(seq));
                let mut restored = 0usize;
                let mut last_id = None;
                for (id, _) in items {
                    if self.tray_restore_quiet(id).is_ok() {
                        restored += 1;
                        last_id = Some(id);
                    }
                }
                if let Some(id) = last_id {
                    self.quick_terminal.visible = false;
                    self.blur_floating_windows();
                    self.window_manage.tray.focused = false;
                    self.z_stack.raise(id);
                    self.sync_config_scale_from_active_pane();
                }
                if has_quick {
                    self.quick_restore();
                    restored += 1;
                } else {
                    self.after_tray_change();
                }
                Ok(format!("Restored {restored} window(s)"))
            }
            TrayOp::Close { item } => {
                let target = self.tray_target_of(item.unwrap_or(self.window_manage.tray.cursor))?;
                let TrayTarget::Window(id) = target else {
                    return Err("Quick terminal cannot be closed from the tray; use :quake hide".to_string());
                };
                if !self.editor_allow_close(id) {
                    return Err(format!("Window #{id} has unsaved changes"));
                }
                if !self.remove_pane(id) {
                    return Err(format!("Window #{id} is the last window of the session; restore it and use :close"));
                }
                Ok(format!("Window #{id} closed"))
            }
            TrayOp::Reorder { item, to } => {
                let len = self.window_manage.tray.items.len();
                if item >= len || to >= len {
                    return Err(format!("Tray positions are 1..{len}"));
                }
                let it = self.window_manage.tray.items.remove(item);
                self.window_manage.tray.items.insert(to, it);
                self.window_manage.tray.cursor = to;
                Ok(format!("Tray item moved to {}", to + 1))
            }
            TrayOp::MenuOpen { item, anchor } => {
                let len = self.window_manage.tray.items.len();
                if item >= len {
                    return Err(format!("No tray item {} (the tray holds {len})", item + 1));
                }
                self.window_manage.tray.cursor = item;
                self.window_manage.tray.menu = Some(crate::wm::tray::TrayMenu { item, anchor });
                Ok(format!("Tray menu opened for item {}", item + 1))
            }
            TrayOp::MenuClose => {
                self.window_manage.tray.menu = None;
                Ok("Tray menu closed".to_string())
            }
            TrayOp::MenuPick { entry } => {
                use crate::wm::tray::TrayMenuEntry;
                let item = self
                    .window_manage
                    .tray
                    .menu
                    .take()
                    .map(|m| m.item)
                    .unwrap_or(self.window_manage.tray.cursor);
                let picked = *TrayMenuEntry::ALL
                    .get(entry)
                    .ok_or_else(|| format!("No tray menu entry {}", entry + 1))?;
                let len = self.window_manage.tray.items.len();
                let next = match picked {
                    TrayMenuEntry::Restore => TrayOp::Restore { item: Some(item), target: None },
                    TrayMenuEntry::Close => TrayOp::Close { item: Some(item) },
                    TrayMenuEntry::MoveLeft => TrayOp::Reorder { item, to: item.saturating_sub(1) },
                    TrayMenuEntry::MoveRight => TrayOp::Reorder { item, to: (item + 1).min(len.saturating_sub(1)) },
                    TrayMenuEntry::MinimizeOthers => TrayOp::MinimizeOthers,
                    TrayMenuEntry::RestoreAll => TrayOp::RestoreAll,
                };
                self.tray_apply(next)
            }
            TrayOp::Focus => {
                if self.window_manage.tray.is_empty() || !self.tray_strip_visible() {
                    return Err("The tray is empty".to_string());
                }
                self.take_keyboard(KeyboardOwner::Tray);
                Ok("Keyboard: tray".to_string())
            }
            TrayOp::Blur => {
                self.window_manage.tray.focused = false;
                self.note_tray_keyboard_released();
                Ok("Keyboard: pane".to_string())
            }
            TrayOp::Next | TrayOp::Prev | TrayOp::First | TrayOp::Last => {
                let len = self.window_manage.tray.items.len();
                if len == 0 {
                    return Err("The tray is empty".to_string());
                }
                let t = &mut self.window_manage.tray;
                t.cursor = match op {
                    TrayOp::Next => (t.cursor + 1) % len,
                    TrayOp::Prev => (t.cursor + len - 1) % len,
                    TrayOp::First => 0,
                    _ => len - 1,
                };
                Ok(format!("Tray item {} of {len}", t.cursor + 1))
            }
            TrayOp::Toggle => {
                self.window_manage.tray.hidden = !self.window_manage.tray.hidden;
                if self.window_manage.tray.hidden {
                    self.window_manage.tray.focused = false;
                }
                self.reflow_default_viewport();
                Ok(if self.window_manage.tray.hidden { "Tray hidden" } else { "Tray shown" }.to_string())
            }
            TrayOp::List => {
                let json = self.tray_json();
                self.set_command_data(json.to_json_string());
                let n = self.window_manage.tray.items.len();
                Ok(format!("Tray: {n} minimized window(s)"))
            }
            TrayOp::Shade { target } => {
                if target == Some(TrayTarget::QuickTerminal)
                    || (target.is_none() && self.quick_terminal.visible)
                {
                    return Err("Quick terminal does not support shade; use :quake min".to_string());
                }
                let id = match target {
                    Some(TrayTarget::Window(id)) => id,
                    Some(TrayTarget::QuickTerminal) => unreachable!(),
                    None => self.active_pane_id(),
                };
                if !self.panes.contains_key(&id) {
                    return Err(format!("No window #{id}"));
                }
                if self.is_minimized(id) {
                    return Err(format!("Window #{id} is in the tray; restore it first"));
                }
                self.toggle_minimize_pane(id);
                let now = self.z_stack.is_minimized(id);
                Ok(format!("Window #{id} {}", if now { "MINIMIZED [_]" } else { "RESTORED" }))
            }
        }
    }

    /// `Blur` leaves the keyboard with the pane unless every window is minimized.
    fn note_tray_keyboard_released(&mut self) {
        if !self.all_windows_minimized() {
            self.release_keyboard();
        }
    }
}

/// Executes a tray action for the colon / key / mouse path: status line on the active pane.
pub fn execute_tray(wm: &mut WindowManager, op: TrayOp) -> bool {
    match wm.tray_apply(op) {
        Ok(msg) => wm.active_pane_mut().set_status_message(Some(msg)),
        Err(e) => {
            wm.record_automation_error(e.clone());
            wm.active_pane_mut().set_status_message(Some(e));
        }
    }
    false
}
