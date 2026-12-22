//! Shared data model for `ToolRegistry` and `DirectorState` (Specs 1–4).

use std::collections::BTreeMap;
use serde::{Deserialize, Serialize};

pub const MAX_APPROVAL_RULES: usize = 16;
pub const MAX_PATTERN_CHARS: usize = 128;
pub const MAX_CHOICES_PER_RULE: usize = 9;
pub const MAX_WILDCARDS: usize = 4;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolKind {
    #[default]
    Agent,
    Build,
    Server,
    Custom,
}

impl ToolKind {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "agent" => Some(Self::Agent),
            "build" => Some(Self::Build),
            "server" => Some(Self::Server),
            "custom" => Some(Self::Custom),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Agent => "agent",
            Self::Build => "build",
            Self::Server => "server",
            Self::Custom => "custom",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum BlockerKind {
    SudoPassword,
    McpPermission,
    FileWrite,
    ToolApproval,
    YesNo,
    Custom(String),
    Stall,
}

impl BlockerKind {
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "sudo" | "sudo_password" => Self::SudoPassword,
            "mcp" | "mcp_permission" => Self::McpPermission,
            "file_write" | "filewrite" => Self::FileWrite,
            "tool" | "tool_approval" => Self::ToolApproval,
            "yes_no" | "yesno" | "yn" => Self::YesNo,
            "stall" => Self::Stall,
            other => Self::Custom(other.to_string()),
        }
    }

    pub fn badge(&self) -> String {
        match self {
            Self::SudoPassword => "[!ECHO]".to_string(),
            Self::McpPermission => "[MCP]".to_string(),
            Self::FileWrite => "[WRITE]".to_string(),
            Self::ToolApproval => "[PERM]".to_string(),
            Self::YesNo => "[y/N]".to_string(),
            Self::Stall => "[STALL]".to_string(),
            Self::Custom(s) => format!("[{}]", s.to_ascii_uppercase()),
        }
    }

    pub fn as_key(&self) -> String {
        match self {
            Self::SudoPassword => "sudo_password".to_string(),
            Self::McpPermission => "mcp_permission".to_string(),
            Self::FileWrite => "file_write".to_string(),
            Self::ToolApproval => "tool_approval".to_string(),
            Self::YesNo => "yes_no".to_string(),
            Self::Stall => "stall".to_string(),
            Self::Custom(s) => format!("custom:{s}"),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RiskClass {
    #[default]
    SafeRead,
    WorkspaceWrite,
    ShellExec,
    Destructive,
    SecretInput,
    Unknown,
}

impl RiskClass {
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "safe_read" | "saferead" | "read" => Self::SafeRead,
            "workspace_write" | "workspacewrite" | "write" => Self::WorkspaceWrite,
            "shell_exec" | "shellexec" | "exec" => Self::ShellExec,
            "destructive" | "danger" => Self::Destructive,
            "secret_input" | "secretinput" | "secret" => Self::SecretInput,
            _ => Self::Unknown,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::SafeRead => "safe_read",
            Self::WorkspaceWrite => "workspace_write",
            Self::ShellExec => "shell_exec",
            Self::Destructive => "destructive",
            Self::SecretInput => "secret_input",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PromptChoiceTemplate {
    pub key: String,
    pub label: String,
    pub risk: RiskClass,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalRule {
    pub id: String,
    pub blocker_kind: BlockerKind,
    pub line_pattern: String,
    pub choices: Vec<PromptChoiceTemplate>,
    pub allow_free_text: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolDescriptor {
    pub id: String,
    pub label: String,
    pub kind: ToolKind,
    pub match_argv: Vec<String>,
    pub match_titles: Vec<String>,
    pub match_env: Vec<String>,
    pub working_patterns: Vec<String>,
    pub blocked_patterns: Vec<String>,
    pub error_patterns: Vec<String>,
    pub approval_rules: Vec<ApprovalRule>,
    pub supports_osc133: bool,
    pub supports_resume: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "binding", rename_all = "snake_case")]
pub enum PaneToolBinding {
    Auto {
        tool_id: String,
    },
    Pinned {
        tool_id: String,
        registered_by: String,
        #[serde(default)]
        meta: BTreeMap<String, String>,
    },
}

impl PaneToolBinding {
    pub fn tool_id(&self) -> &str {
        match self {
            Self::Auto { tool_id } | Self::Pinned { tool_id, .. } => tool_id,
        }
    }

    pub fn kind_str(&self) -> &'static str {
        match self {
            Self::Auto { .. } => "auto",
            Self::Pinned { .. } => "pinned",
        }
    }
}
