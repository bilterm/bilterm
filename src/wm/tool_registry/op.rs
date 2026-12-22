//! Action operations for `ToolRegistry`.

use serde::{Deserialize, Serialize};
use super::types::ToolDescriptor;
use crate::pane::PaneId;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum ToolRegistryOp {
    Register { tool: ToolDescriptor },
    Unregister { id: String },
    List,
    Bind { pane_id: Option<PaneId>, tool_id: String, registered_by: String },
    Unbind { pane_id: Option<PaneId> },
    Status,
}

impl ToolRegistryOp {
    pub fn colon_form(&self) -> String {
        match self {
            Self::Register { tool } => format!(":tool register {}", tool.id),
            Self::Unregister { id } => format!(":tool unregister {id}"),
            Self::List => ":tool list".to_string(),
            Self::Bind { pane_id, tool_id, .. } => match pane_id {
                Some(p) => format!(":tool bind {p} {tool_id}"),
                None => format!(":tool bind {tool_id}"),
            },
            Self::Unbind { pane_id } => match pane_id {
                Some(p) => format!(":tool unbind {p}"),
                None => ":tool unbind".to_string(),
            },
            Self::Status => ":tool status".to_string(),
        }
    }
}
