//! JSON-RPC handlers for `quick.*` (`QT1`): toggle, size and state of the active session's quick
//! terminal. Every mutation lowers to `Action::QuickTerminal` through `WindowManager::apply`.

use crate::action::Action;
use crate::api::json::JsonValue;
use crate::api::rpc::AutomationControlPlane;
use crate::wm::quick_terminal::{FloatRect, QuickOp, QuickPreset};

fn state_json(wm: &crate::wm::WindowManager) -> JsonValue {
    let s = wm.quick_state();
    JsonValue::obj([
        ("visible", JsonValue::Bool(s.visible)),
        ("spawned", JsonValue::Bool(s.spawned)),
        ("password_pending", JsonValue::Bool(s.password_pending)),
        ("preset", JsonValue::String(s.preset.label().to_string())),
        ("height_pct", JsonValue::Number(i64::from(s.height_pct))),
        (
            "float_rect",
            JsonValue::obj([
                ("x", JsonValue::Number(i64::from(s.float_rect.x))),
                ("y", JsonValue::Number(i64::from(s.float_rect.y))),
                ("w", JsonValue::Number(i64::from(s.float_rect.w))),
                ("h", JsonValue::Number(i64::from(s.float_rect.h))),
            ]),
        ),
        ("session", JsonValue::String(s.session)),
        ("scope", JsonValue::String(format!("{:?}", s.scope).to_ascii_lowercase())),
    ])
}

impl AutomationControlPlane {
    fn quick_apply(&mut self, op: QuickOp) -> Result<JsonValue, String> {
        self.apply_with_policy(Action::QuickTerminal(op), super::rpc::SnapshotPolicy::Confined)?;
        Ok(state_json(&self.wm))
    }

    /// `quick.toggle {op?: toggle|show|hide|focus|min|restore}`.
    pub(super) fn rpc_quick_toggle(&mut self, params: &JsonValue) -> Result<JsonValue, String> {
        let op = match params.get("op").and_then(JsonValue::as_str).unwrap_or("toggle") {
            "toggle" => QuickOp::Toggle,
            "show" | "open" => QuickOp::Show,
            "hide" | "close" => QuickOp::Hide,
            "focus" => QuickOp::Focus,
            "min" | "minimize" => QuickOp::Minimize,
            "restore" => QuickOp::Restore,
            other => return Err(format!("unknown quick.toggle op: {other} (toggle|show|hide|focus|min|restore)")),
        };
        self.quick_apply(op)
    }

    /// `quick.size {preset, edge?, height_pct?, x?, y?, w?, h?}`; `preset` also accepts the colon
    /// spelling (`"half-h bottom"`).
    pub(super) fn rpc_quick_size(&mut self, params: &JsonValue) -> Result<JsonValue, String> {
        let preset = params
            .get("preset")
            .and_then(JsonValue::as_str)
            .ok_or("missing 'preset' (drop|full|half-h|half-v|tl|tr|bl|br|float|min)")?;
        let mut words: Vec<&str> = preset.split_whitespace().collect();
        if let Some(edge) = params.get("edge").and_then(JsonValue::as_str) {
            words.push(edge);
        }
        let p = QuickPreset::parse(&words).ok_or_else(|| format!("unknown quick preset: {preset}"))?;
        let num = |k: &str| params.get(k).and_then(JsonValue::as_usize).map(|v| v.min(100) as u16);
        let op = match p {
            QuickPreset::Float if params.get("w").is_some() || params.get("x").is_some() => {
                let d = FloatRect::default();
                QuickOp::SetFloatRect(FloatRect {
                    x: num("x").unwrap_or(d.x),
                    y: num("y").unwrap_or(d.y),
                    w: num("w").unwrap_or(d.w),
                    h: num("h").unwrap_or(d.h),
                })
            }
            QuickPreset::Drop if params.get("height_pct").is_some() => {
                QuickOp::DropHeight(num("height_pct").unwrap_or(40))
            }
            other => QuickOp::Size(other),
        };
        self.quick_apply(op)
    }

    /// `quick.state`: read-only.
    pub(super) fn rpc_quick_state(&mut self, _params: &JsonValue) -> Result<JsonValue, String> {
        Ok(state_json(&self.wm))
    }

    /// `quick.cwds {session?}`: read-only ranked candidate directories for the quick terminal (`QT2`).
    pub(super) fn rpc_quick_cwds(&mut self, params: &JsonValue) -> Result<JsonValue, String> {
        let session = params.get("session").and_then(JsonValue::as_str);
        let entries = self.wm.session_cwds(session);
        let items = entries
            .into_iter()
            .map(|e| {
                JsonValue::obj([
                    ("path", JsonValue::String(e.path.to_string_lossy().into_owned())),
                    ("display", JsonValue::String(e.display)),
                    ("source", JsonValue::String(e.source.tag().to_string())),
                    (
                        "windows",
                        JsonValue::Array(
                            e.windows
                                .into_iter()
                                .map(|id| JsonValue::Number(id as i64))
                                .collect(),
                        ),
                    ),
                    (
                        "window_refs",
                        JsonValue::Array(e.window_refs.into_iter().map(JsonValue::String).collect()),
                    ),
                    ("session", JsonValue::String(e.session)),
                    ("local", JsonValue::Bool(e.local)),
                    ("is_git_root", JsonValue::Bool(e.is_git_root)),
                    ("focused", JsonValue::Bool(e.focused)),
                ])
            })
            .collect();
        Ok(JsonValue::obj([
            (
                "session",
                session
                    .map(|s| JsonValue::String(s.to_string()))
                    .unwrap_or_else(|| JsonValue::String(self.wm.config().history_session.clone())),
            ),
            ("cwds", JsonValue::Array(items)),
        ]))
    }

    /// `quick.cd {path, new?}`: change quick terminal dir (`[api] allow_quick_terminal_write` gate, `QT2`).
    pub(super) fn rpc_quick_cd(&mut self, params: &JsonValue) -> Result<JsonValue, String> {
        let path = params
            .get("path")
            .and_then(JsonValue::as_str)
            .ok_or("missing 'path' directory parameter")?
            .to_string();
        let new = params
            .get("new")
            .and_then(JsonValue::as_bool)
            .unwrap_or(false);
        self.quick_apply(QuickOp::Cd { path, new })
    }
}
