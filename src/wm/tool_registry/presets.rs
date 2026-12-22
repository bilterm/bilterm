//! Built-in `ToolDescriptor` presets: preserves all 15 `AGENTS` plus `grok-build`.

use super::types::{ApprovalRule, BlockerKind, PromptChoiceTemplate, RiskClass, ToolDescriptor, ToolKind};
use crate::wm::agent_registry::AGENTS;

fn choice(key: &str, label: &str, risk: RiskClass) -> PromptChoiceTemplate {
    PromptChoiceTemplate { key: key.into(), label: label.into(), risk }
}

/// Shared default approval grammars matched across any tool when no tool-specific rule hits.
pub fn default_approval_rules() -> Vec<ApprovalRule> {
    vec![
        ApprovalRule {
            id: "sudo-password".into(),
            blocker_kind: BlockerKind::SudoPassword,
            line_pattern: "wild:*password*:*".into(),
            choices: vec![],
            allow_free_text: false,
        },
        ApprovalRule {
            id: "sudo-bracket".into(),
            blocker_kind: BlockerKind::SudoPassword,
            line_pattern: "contains:[sudo] password for".into(),
            choices: vec![],
            allow_free_text: false,
        },
        ApprovalRule {
            id: "mcp-permission".into(),
            blocker_kind: BlockerKind::McpPermission,
            line_pattern: "wild:*mcp*allow*".into(),
            choices: vec![
                choice("1", "Allow once", RiskClass::SafeRead),
                choice("2", "Allow session", RiskClass::WorkspaceWrite),
                choice("n", "Deny", RiskClass::SafeRead),
            ],
            allow_free_text: false,
        },
        ApprovalRule {
            id: "mcp-permission-allow-first".into(),
            blocker_kind: BlockerKind::McpPermission,
            line_pattern: "wild:*allow*mcp*".into(),
            choices: vec![
                choice("1", "Allow once", RiskClass::SafeRead),
                choice("2", "Allow session", RiskClass::WorkspaceWrite),
                choice("n", "Deny", RiskClass::SafeRead),
            ],
            allow_free_text: false,
        },
        ApprovalRule {
            id: "file-write".into(),
            blocker_kind: BlockerKind::FileWrite,
            line_pattern: "contains:do you want to make this edit".into(),
            choices: vec![
                choice("1", "Allow edit", RiskClass::WorkspaceWrite),
                choice("2", "Allow session", RiskClass::WorkspaceWrite),
                choice("n", "Deny", RiskClass::SafeRead),
            ],
            allow_free_text: false,
        },
        ApprovalRule {
            id: "tool-approval".into(),
            blocker_kind: BlockerKind::ToolApproval,
            line_pattern: "contains:do you want to proceed".into(),
            choices: vec![
                choice("1", "Yes", RiskClass::WorkspaceWrite),
                choice("2", "Yes, always", RiskClass::ShellExec),
                choice("n", "No", RiskClass::SafeRead),
            ],
            allow_free_text: false,
        },
        ApprovalRule {
            id: "yes-no-bracket".into(),
            blocker_kind: BlockerKind::YesNo,
            line_pattern: "contains:[y/n]".into(),
            choices: vec![
                choice("y", "Yes", RiskClass::WorkspaceWrite),
                choice("n", "No", RiskClass::SafeRead),
            ],
            allow_free_text: false,
        },
        ApprovalRule {
            id: "yes-no-paren".into(),
            blocker_kind: BlockerKind::YesNo,
            line_pattern: "contains:(y/n)".into(),
            choices: vec![
                choice("y", "Yes", RiskClass::WorkspaceWrite),
                choice("n", "No", RiskClass::SafeRead),
            ],
            allow_free_text: false,
        },
        ApprovalRule {
            id: "numbered-menu-1".into(),
            blocker_kind: BlockerKind::ToolApproval,
            line_pattern: "choice:1.".into(),
            choices: vec![
                choice("1", "Option 1", RiskClass::WorkspaceWrite),
                choice("2", "Option 2", RiskClass::WorkspaceWrite),
                choice("3", "Option 3", RiskClass::SafeRead),
            ],
            allow_free_text: true,
        },
    ]
}

/// Returns all 16 built-in tool descriptors (`grok-build` placed before `grok` for exact match priority).
pub fn builtin_tools() -> Vec<ToolDescriptor> {
    let mut out = Vec::with_capacity(AGENTS.len() + 1);
    out.push(ToolDescriptor {
        id: "grok-build".into(),
        label: "grok-build".into(),
        kind: ToolKind::Build,
        match_argv: vec!["grok-build".into()],
        match_titles: vec!["grok-build".into()],
        match_env: vec!["BILTERM_TOOL=grok-build".into()],
        working_patterns: vec!["building".into(), "compiling".into(), "thinking".into()],
        blocked_patterns: vec!["do you want to proceed".into(), "[y/n]".into(), "allow tool".into()],
        error_patterns: vec!["error:".into(), "failed".into()],
        approval_rules: default_approval_rules(),
        supports_osc133: true,
        supports_resume: true,
    });
    for spec in AGENTS {
        let argv: Vec<String> = spec
            .names
            .iter()
            .filter(|&&n| n != "grok-build")
            .map(|&n| n.to_string())
            .collect();
        let titles = if spec.title_words { argv.clone() } else { Vec::new() };
        out.push(ToolDescriptor {
            id: spec.id.to_string(),
            label: spec.label.to_string(),
            kind: ToolKind::Agent,
            match_argv: argv,
            match_titles: titles,
            match_env: vec![format!("BILTERM_TOOL={}", spec.id)],
            working_patterns: vec!["thinking".into(), "working".into(), "running".into()],
            blocked_patterns: vec![
                "do you want to proceed".into(),
                "allow tool".into(),
                "approve this".into(),
                "[y/n]".into(),
                "(y/n)".into(),
            ],
            error_patterns: vec!["error:".into(), "failed".into()],
            approval_rules: default_approval_rules(),
            supports_osc133: true,
            supports_resume: matches!(spec.id, "claude" | "codex" | "gemini" | "agy" | "cursor-agent" | "grok"),
        });
    }
    out
}
