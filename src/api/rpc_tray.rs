//! JSON-RPC handlers for the minimize tray (`TR1`, `UNI-R01`): `tray.minimize`, `tray.restore`,
//! `tray.close`, `tray.move`, `tray.list` and `window.shade`. Each lowers to `Action::Tray` and
//! runs through `WindowManager::apply_automation`, like every other surface. Item numbers are 1-based.

use super::json::JsonValue;
use super::rpc::{AutomationControlPlane, SnapshotPolicy};
use crate::action::Action;
use crate::wm::tray::{TrayOp, TrayTarget};

fn window_target(params: &JsonValue) -> Option<TrayTarget> {
    if params.get("quick").and_then(JsonValue::as_bool) == Some(true)
        || params
            .get("target")
            .and_then(JsonValue::as_str)
            .is_some_and(|s| s.eq_ignore_ascii_case("quick"))
    {
        return Some(TrayTarget::QuickTerminal);
    }
    params.get("window_id").and_then(JsonValue::as_usize).map(TrayTarget::Window)
}

fn item_param(params: &JsonValue, key: &str) -> Result<Option<usize>, String> {
    match params.get(key) {
        None => Ok(None),
        Some(v) => match v.as_usize().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok())) {
            Some(n) if n >= 1 => Ok(Some(n - 1)),
            _ => Err(format!("'{key}' must be a tray position >= 1")),
        },
    }
}

impl AutomationControlPlane {
    fn tray_run(&mut self, op: TrayOp) -> Result<JsonValue, String> {
        self.apply_with_policy(Action::Tray(op), SnapshotPolicy::Trusted)?;
        let mut out = self.wm.tray_json();
        if let JsonValue::Object(m) = &mut out {
            m.insert("status".to_string(), JsonValue::String("ok".to_string()));
        }
        Ok(out)
    }

    /// `tray.minimize {window_id?, quick?, target?, others?}`.
    pub(super) fn rpc_tray_minimize(&mut self, params: &JsonValue) -> Result<JsonValue, String> {
        let op = if params.get("others").and_then(JsonValue::as_bool) == Some(true) {
            TrayOp::MinimizeOthers
        } else {
            TrayOp::Minimize { target: window_target(params) }
        };
        self.tray_run(op)
    }

    /// `tray.restore {item? | window_id? | quick? | target? | last? | all?}`; no argument restores the last window.
    pub(super) fn rpc_tray_restore(&mut self, params: &JsonValue) -> Result<JsonValue, String> {
        let op = if params.get("all").and_then(JsonValue::as_bool) == Some(true) {
            TrayOp::RestoreAll
        } else if let Some(t) = window_target(params) {
            TrayOp::Restore { item: None, target: Some(t) }
        } else if let Some(i) = item_param(params, "item")? {
            TrayOp::Restore { item: Some(i), target: None }
        } else {
            TrayOp::RestoreLast
        };
        self.tray_run(op)
    }

    /// `tray.close {item}`.
    pub(super) fn rpc_tray_close(&mut self, params: &JsonValue) -> Result<JsonValue, String> {
        let item = item_param(params, "item")?.ok_or("missing 'item' parameter (1-based tray position)")?;
        self.tray_run(TrayOp::Close { item: Some(item) })
    }

    /// `tray.move {item, to}`.
    pub(super) fn rpc_tray_move(&mut self, params: &JsonValue) -> Result<JsonValue, String> {
        let item = item_param(params, "item")?.ok_or("missing 'item' parameter")?;
        let to = item_param(params, "to")?.ok_or("missing 'to' parameter")?;
        self.tray_run(TrayOp::Reorder { item, to })
    }

    /// `tray.list` (read only; the same JSON `:tray list` stores).
    pub(super) fn rpc_tray_list(&mut self, _params: &JsonValue) -> Result<JsonValue, String> {
        Ok(self.wm.tray_json())
    }

    /// `window.shade {window_id?}`: the old `[_]` collapse.
    pub(super) fn rpc_window_shade(&mut self, params: &JsonValue) -> Result<JsonValue, String> {
        self.tray_run(TrayOp::Shade { target: window_target(params) })
    }
}
