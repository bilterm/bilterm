//! Incremental `BlockerSnapshot` scanner across active and parked sessions.

use std::collections::{BTreeMap, BTreeSet};

use super::types::{BlockerSnapshot, PaneTargetKey, PromptChoice};
use crate::pane::redact::{Exclusion, classify};
use crate::pane::CompositePane;
use crate::wm::prompt_queue::strip_ansi;
use crate::wm::tool_registry::{BlockerKind, ToolRegistry};

pub const PROMPT_TAIL_ROWS: usize = 40;
pub const PROMPT_TAIL_MAX_BYTES: usize = 8 * 1024;

#[derive(Clone, Debug, PartialEq)]
#[allow(clippy::large_enum_variant)] // Matches exact API; never stored in collections.
pub enum ScanOutcome {
    Unchanged,
    Cleared,
    Blocked(BlockerSnapshot),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PaneStamp {
    vt_gen: u64,
    echo_lock: bool,
    read_only: bool,
}

#[derive(Clone, Debug, Default)]
pub struct BlockerScanner {
    stamps: BTreeMap<PaneTargetKey, PaneStamp>,
    parked_cursor: usize,
    pub last_sweep_ms: u64,
}

impl BlockerScanner {
    pub fn forget_key(&mut self, key: &PaneTargetKey) {
        self.stamps.remove(key);
    }

    pub fn retain_origin_keys(&mut self, origin: &str, live: &BTreeSet<PaneTargetKey>) {
        self.stamps.retain(|k, _| k.0 != origin || live.contains(k));
    }

    pub fn next_parked_slice(&mut self, total: usize, batch: usize) -> std::ops::Range<usize> {
        if total == 0 || batch == 0 {
            self.parked_cursor = 0;
            return 0..0;
        }
        let start = self.parked_cursor % total;
        let end = (start + batch).min(total);
        self.parked_cursor = if end >= total { 0 } else { end };
        start..end
    }

    /// Tri-state incremental scan: callers keep cached on `Unchanged`, evict on `Cleared`, upsert on `Blocked`.
    #[allow(clippy::too_many_arguments)]
    pub fn scan_if_changed(
        &mut self,
        tools: &mut ToolRegistry,
        key: PaneTargetKey,
        pane: &CompositePane,
        pane_key: String,
        coords: String,
        now_ms: u64,
        prev: Option<&BlockerSnapshot>,
    ) -> ScanOutcome {
        let stamp = PaneStamp {
            vt_gen: pane.vt().generation(),
            echo_lock: pane.is_injection_password_locked(),
            read_only: pane.is_read_only(),
        };
        if self.stamps.get(&key) == Some(&stamp) {
            return ScanOutcome::Unchanged;
        }
        self.stamps.insert(key.clone(), stamp);
        match scan_pane(tools, &key.0, &key.1, pane, pane_key, coords, now_ms, prev) {
            Some(snap) => ScanOutcome::Blocked(snap),
            None => ScanOutcome::Cleared,
        }
    }

    pub fn stamp_changed(&self, key: &PaneTargetKey, pane: &CompositePane) -> bool {
        let stamp = PaneStamp {
            vt_gen: pane.vt().generation(),
            echo_lock: pane.is_injection_password_locked(),
            read_only: pane.is_read_only(),
        };
        self.stamps.get(key) != Some(&stamp)
    }
}

/// Extracts up to `40` non-empty ANSI-stripped, secret-redacted trailing rows (`<= 8 KiB`).
pub fn extract_prompt_tail(pane: &CompositePane) -> (Vec<String>, bool) {
    let (rows, _) = pane.vt().size();
    let mut non_empty = Vec::new();
    let mut redacted = false;
    for r in 0..rows {
        let clean = strip_ansi(&pane.vt().row_text(r));
        let trimmed = clean.trim_end();
        if trimmed.trim().is_empty() {
            continue;
        }
        if classify(trimmed) == Some(Exclusion::Secret) {
            redacted = true;
            non_empty.push("[redacted]".to_string());
        } else {
            non_empty.push(trimmed.to_string());
        }
    }
    let start = non_empty.len().saturating_sub(PROMPT_TAIL_ROWS);
    let mut tail = non_empty.split_off(start);
    let mut total: usize = tail.iter().map(|s| s.len() + 1).sum();
    while total > PROMPT_TAIL_MAX_BYTES && !tail.is_empty() {
        total -= tail[0].len() + 1;
        tail.remove(0);
    }
    (tail, redacted)
}

/// Deterministic 64-bit FNV-1a hash of normalized `prompt_tail` + `blocker_kind`.
pub fn fnv1a_prompt_hash(tail: &[String], kind: &BlockerKind) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    let feed = |h: &mut u64, bytes: &[u8]| {
        for &b in bytes {
            *h ^= u64::from(b);
            *h = h.wrapping_mul(0x100000001b3);
        }
    };
    feed(&mut h, kind.as_key().as_bytes());
    feed(&mut h, b"\n");
    for line in tail {
        feed(&mut h, line.trim().to_ascii_lowercase().as_bytes());
        feed(&mut h, b"\n");
    }
    h
}

/// Builds a `BlockerSnapshot` if the pane matches a blocker rule, `!ECHO` lock, or error pattern.
#[allow(clippy::too_many_arguments)]
pub fn scan_pane(
    tools: &mut ToolRegistry,
    origin: &str,
    session: &str,
    pane: &CompositePane,
    pane_key: String,
    coords: String,
    now_ms: u64,
    prev: Option<&BlockerSnapshot>,
) -> Option<BlockerSnapshot> {
    let argv = pane.prompt().running_command.as_deref();
    let title = pane.title();
    let tool_id = tools.detect_and_update_auto_in(session, pane.id(), argv, title, None);
    let binding_kind = tools
        .binding_in(session, pane.id())
        .map(|b| b.kind_str().to_string())
        .unwrap_or_else(|| "auto".to_string());

    let (prompt_tail, _redacted) = extract_prompt_tail(pane);
    let lower_lines: Vec<String> = prompt_tail.iter().map(|l| l.to_lowercase()).collect();
    let password_locked = pane.is_injection_password_locked();
    let read_only = pane.is_read_only();

    let rules = tool_id
        .as_deref()
        .map(|id| tools.compiled_rules(id))
        .unwrap_or_else(|| tools.default_rules());

    let mut matched: Option<(BlockerKind, Vec<PromptChoice>, &'static str)> = None;
    if password_locked {
        matched = Some((BlockerKind::SudoPassword, vec![], "blocked"));
    } else {
        'outer: for (rule, matcher) in rules {
            for line in lower_lines.iter().rev().take(12) {
                if matcher.is_match(line) {
                    let choices = rule
                        .choices
                        .iter()
                        .map(|c| PromptChoice {
                            key: c.key.clone(),
                            label: c.label.clone(),
                            payload: format!("{}\r", c.key),
                            risk_hint: c.risk.as_str().to_string(),
                        })
                        .collect();
                    matched = Some((rule.blocker_kind.clone(), choices, "blocked"));
                    break 'outer;
                }
            }
        }
    }

    if matched.is_none()
        && let Some(desc) = tool_id.as_deref().and_then(|id| tools.get(id))
    {
        let tail_joined = lower_lines.iter().rev().take(6).cloned().collect::<Vec<_>>().join("\n");
        if desc.error_patterns.iter().any(|p| !p.is_empty() && tail_joined.contains(&p.to_lowercase())) {
            matched = Some((BlockerKind::Stall, vec![], "errored"));
        }
    }

    let (blocker_kind, parsed_choices, state) = matched?;
    let prompt_hash = fnv1a_prompt_hash(&prompt_tail, &blocker_kind);
    let (blocked_since_ms, snoozed_until_ms, advice) = match prev {
        Some(p) if p.prompt_hash == prompt_hash => {
            (p.blocked_since_ms, p.snoozed_until_ms, p.advice.clone())
        }
        Some(p) => (p.blocked_since_ms, None, Vec::new()),
        None => (now_ms, None, Vec::new()),
    };

    Some(BlockerSnapshot {
        origin: origin.to_string(),
        session: session.to_string(),
        pane_id: pane.id(),
        pane_key,
        coords,
        tool_id,
        binding_kind,
        state: state.to_string(),
        blocker_kind,
        password_locked,
        read_only,
        prompt_tail,
        prompt_hash,
        parsed_choices,
        blocked_since_ms,
        snoozed_until_ms,
        advice,
    })
}
