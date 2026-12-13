//! Per-pane aliases (`:alias`): the strongest semantic fact. One constructor ([`SemOp::alias`])
//! is shared by colon, CLI, RPC and MCP, so validation is identical everywhere (UNI-R01).
//! The alias lives on the pane and is saved with the layout (`SavedPaneState.alias`), so it
//! survives restore, session parking and moving a window between sessions.

use super::SemOp;
use crate::api::JsonValue;
use crate::pane::PaneId;
use crate::secure_fs::validate_safe_name;
use crate::vt::sanitize_display;
use crate::wm::WindowManager;

/// Words that mean "remove the alias", so they can never be an alias themselves.
const CLEAR_WORDS: &[&str] = &["clear", "none", "off"];

/// `Ok(None)` for a clear word, `Ok(Some(name))` for a valid alias.
pub fn validate_alias(raw: &str) -> Result<Option<String>, String> {
    let t = raw.trim().trim_start_matches('@');
    if CLEAR_WORDS.iter().any(|w| t.eq_ignore_ascii_case(w)) {
        return Ok(None);
    }
    validate_safe_name(t).map_err(|e| format!("invalid alias: {e}"))?;
    Ok(Some(t.to_string()))
}

impl SemOp {
    /// Alias op for `raw` (a name, or `clear`) on `pane` (None = the active pane).
    pub fn alias(raw: &str, pane: Option<usize>) -> Result<Self, String> {
        Ok(Self::Alias {
            name: validate_alias(raw)?,
            pane,
        })
    }
}

impl WindowManager {
    /// Sets or clears one pane's alias; never quits.
    pub(super) fn alias_apply(&mut self, name: Option<String>, pane: Option<usize>) -> bool {
        let id: PaneId = pane.unwrap_or_else(|| self.active_pane_id());
        let bad = name.as_deref().and_then(|n| validate_safe_name(n).err());
        let (json, msg) = match self.pane_mut(id) {
            None => {
                let e = format!("no such pane {id}");
                (
                    JsonValue::obj([("error", JsonValue::String(e.clone()))]),
                    format!("Alias: {e}"),
                )
            }
            // an op built without `SemOp::alias` must not store (or silently clear on) a bad name
            Some(_) if bad.is_some() => {
                let e = format!("invalid alias: {}", bad.unwrap_or_default());
                (
                    JsonValue::obj([("error", JsonValue::String(e.clone()))]),
                    format!("Alias: {e}"),
                )
            }
            Some(p) => {
                p.set_alias(name.clone());
                let shown = name.as_deref().map(|n| sanitize_display(n, 64));
                let msg = match &shown {
                    Some(n) => format!("Alias: #{id} is now @{n}"),
                    None => format!("Alias: cleared on #{id}"),
                };
                let json = JsonValue::obj([
                    ("mode", JsonValue::String("alias".to_string())),
                    ("pane", JsonValue::Number(id as i64)),
                    ("alias", shown.map_or(JsonValue::Null, JsonValue::String)),
                    ("cleared", JsonValue::Bool(name.is_none())),
                ]);
                (json, msg)
            }
        };
        self.set_command_data(json.to_json_string());
        self.active_pane_mut().set_status_message(Some(msg));
        false
    }
}
