//! Append-only `0600` decision journal and in-memory precedent/rule index (`Spec 4 §2`).

use std::collections::{BTreeMap, VecDeque};
use std::fs;
use std::io::{self, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};

#[cfg(unix)]
use std::os::unix::fs::MetadataExt;

use super::BlockerSnapshot;
use super::learning_types::{
    DecisionEvent, LearnedRule, Precedent, blocker_kind_label, compute_prompt_signature,
    cwd_matches_prefix, fnv1a_64, redact_text,
};
use crate::config::director_auto::{PinnedRule, RuleDecision};
use crate::secure_fs::{current_euid, private_dir_in, private_open_options, write_private_file};

pub const JOURNAL_FILE_NAME: &str = "decisions.jsonl";
/// Rotate `decisions.jsonl` once it reaches 10 MiB.
pub const JOURNAL_MAX_BYTES: u64 = 10 * 1024 * 1024;
/// Retain at most 2 rotated backups (`decisions.jsonl.1`, `decisions.jsonl.2`).
pub const JOURNAL_MAX_BACKUPS: usize = 2;
/// Maximum number of precedents injected into Spec 3's `AdviceBundle`.
pub const MAX_PRECEDENTS: usize = 5;
/// Bound in-memory event retention so 30–80 session daemons stay constant-memory.
pub const MAX_MEMORY_EVENTS: usize = 4096;

/// Append-only `0600` JSONL log stored under `<state_dir>/director/decisions.jsonl`.
#[derive(Clone, Debug)]
pub struct DecisionJournal {
    dir: PathBuf,
    path: PathBuf,
    max_bytes: u64,
}

impl DecisionJournal {
    /// Opens or creates `<state_dir>/director` (`0700`) and targets `decisions.jsonl` (`0600`).
    pub fn open(state_dir: &Path) -> io::Result<Self> {
        Self::with_max_bytes(state_dir, JOURNAL_MAX_BYTES)
    }

    /// Same as [`Self::open`] with an explicit rotation threshold (used by unit tests).
    pub fn with_max_bytes(state_dir: &Path, max_bytes: u64) -> io::Result<Self> {
        let dir = private_dir_in(state_dir, "director")?;
        let path = dir.join(JOURNAL_FILE_NAME);
        Ok(Self { dir, path, max_bytes: max_bytes.max(1) })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Sanitizes, rotates if needed, and appends one [`DecisionEvent`] with mode `0600` and `O_NOFOLLOW`.
    pub fn append(&mut self, event: &DecisionEvent, password_locked: bool) -> io::Result<DecisionEvent> {
        let safe = sanitize_event(event, password_locked);
        let mut line = serde_json::to_string(&safe)
            .map_err(|e| io::Error::new(ErrorKind::InvalidData, e))?;
        line.push('\n');

        let cur_len = match fs::symlink_metadata(&self.path) {
            Ok(md) => {
                if md.file_type().is_symlink() || !md.is_file() {
                    return Err(io::Error::new(
                        ErrorKind::PermissionDenied,
                        "decision journal target is not a regular file",
                    ));
                }
                #[cfg(unix)]
                if md.uid() != current_euid() || md.mode() & 0o077 != 0 {
                    return Err(io::Error::new(
                        ErrorKind::PermissionDenied,
                        "decision journal permissions must be 0600 owned by current user",
                    ));
                }
                md.len()
            }
            Err(e) if e.kind() == ErrorKind::NotFound => 0,
            Err(e) => return Err(e),
        };

        if cur_len > 0 && cur_len.saturating_add(line.len() as u64) > self.max_bytes {
            self.rotate()?;
        }

        if !self.path.exists() {
            write_private_file(&self.path, line.as_bytes())?;
        } else {
            let mut file = private_open_options()
                .append(true)
                .open(&self.path)?;
            file.write_all(line.as_bytes())?;
            file.sync_all()?;
        }
        Ok(safe)
    }

    fn rotate(&self) -> io::Result<()> {
        let oldest = self.dir.join(format!("{JOURNAL_FILE_NAME}.{JOURNAL_MAX_BACKUPS}"));
        if oldest.exists() {
            fs::remove_file(&oldest)?;
        }
        for idx in (1..JOURNAL_MAX_BACKUPS).rev() {
            let src = self.dir.join(format!("{JOURNAL_FILE_NAME}.{idx}"));
            let dst = self.dir.join(format!("{JOURNAL_FILE_NAME}.{}", idx + 1));
            if src.exists() {
                fs::rename(&src, &dst)?;
            }
        }
        if self.path.exists() {
            fs::rename(&self.path, self.dir.join(format!("{JOURNAL_FILE_NAME}.1")))?;
        }
        Ok(())
    }

    /// Reads up to `limit` most recent journal entries (chronological order, optionally auto-only).
    pub fn load_recent(&self, auto_only: bool, limit: usize) -> io::Result<Vec<DecisionEvent>> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let mut files = Vec::new();
        for idx in (1..=JOURNAL_MAX_BACKUPS).rev() {
            let p = self.dir.join(format!("{JOURNAL_FILE_NAME}.{idx}"));
            if p.exists() {
                files.push(p);
            }
        }
        if self.path.exists() {
            files.push(self.path.clone());
        }

        let mut ring: VecDeque<DecisionEvent> = VecDeque::with_capacity(limit.min(MAX_MEMORY_EVENTS));
        for p in files {
            let mut file = private_open_options().read(true).open(&p)?;
            let mut buf = String::new();
            file.read_to_string(&mut buf)?;
            for raw in buf.lines() {
                if raw.trim().is_empty() {
                    continue;
                }
                let Ok(ev) = serde_json::from_str::<DecisionEvent>(raw) else {
                    continue;
                };
                if auto_only && ev.source != "director:auto" {
                    continue;
                }
                if ring.len() == limit {
                    ring.pop_front();
                }
                ring.push_back(ev);
            }
        }
        Ok(ring.into_iter().collect())
    }
}

/// Scrubs credentials via `redact.rs` and strips `!ECHO` password text before persistence.
fn sanitize_event(ev: &DecisionEvent, password_locked: bool) -> DecisionEvent {
    let mut out = ev.clone();
    out.prompt_signature = redact_text(&ev.prompt_signature);
    out.proposed_action = ev.proposed_action.as_deref().map(redact_text);
    if password_locked {
        out.final_action = "[REDACTED:!ECHO]".to_string();
        out.prompt_signature = format!(
            "{}:[REDACTED:!ECHO]",
            ev.prompt_signature.split(':').next().unwrap_or("0000000000000000")
        );
    } else {
        out.final_action = redact_text(&ev.final_action);
    }
    out
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct RuleKey {
    tool_id: String,
    blocker_kind: String,
    prompt_signature: String,
    cwd_prefix: Option<String>,
}

#[derive(Clone, Debug, Default)]
struct RuleStats {
    action_counts: BTreeMap<String, usize>,
    approvals: usize,
    denials: usize,
    edited: bool,
    decision: Option<RuleDecision>,
    approved: bool,
    rejected: bool,
}

impl RuleStats {
    fn dominant_action(&self) -> Option<String> {
        self.action_counts
            .iter()
            .filter(|(act, _)| !is_denial_action(act))
            .max_by_key(|(_, count)| *count)
            .map(|(act, _)| act.clone())
    }

    fn total(&self) -> usize {
        self.approvals + self.denials
    }
}

fn is_denial_action(action: &str) -> bool {
    let low = action.trim().to_ascii_lowercase();
    low == "deny" || low == "interrupt" || low == "snooze" || low.starts_with("deny:")
}

fn make_rule_id(key: &RuleKey) -> String {
    let raw = format!(
        "{}|{}|{}|{}",
        key.tool_id,
        key.blocker_kind,
        key.prompt_signature,
        key.cwd_prefix.as_deref().unwrap_or("")
    );
    format!("rule-{:016x}", fnv1a_64(raw.as_bytes()))
}

/// Fast in-memory index mapping `(tool_id, blocker_kind, prompt_signature, cwd_prefix)` to precedents & rules.
#[derive(Clone, Debug)]
pub struct RuleMemory {
    promote_min_hits: usize,
    entries: BTreeMap<RuleKey, RuleStats>,
}

impl RuleMemory {
    pub fn new(rule_promote_min_hits: usize) -> Self {
        Self {
            promote_min_hits: rule_promote_min_hits.max(1),
            entries: BTreeMap::new(),
        }
    }

    /// Rebuilds the in-memory index from replayed journal events and configured `[director.rules]`.
    pub fn from_events(
        events: &[DecisionEvent],
        rule_promote_min_hits: usize,
        pinned: &[PinnedRule],
    ) -> Self {
        let mut mem = Self::new(rule_promote_min_hits);
        for ev in events {
            mem.ingest(ev);
        }
        for p in pinned {
            let key = RuleKey {
                tool_id: p.tool_id.clone(),
                blocker_kind: p.blocker_kind.clone(),
                prompt_signature: p.prompt_signature.clone(),
                cwd_prefix: p.cwd_prefix.clone(),
            };
            let st = mem.entries.entry(key).or_default();
            *st.action_counts.entry(p.action.clone()).or_insert(0) += 1;
            st.decision = Some(p.decision);
            st.approved = true;
            st.rejected = false;
        }
        mem
    }

    /// Records one sanitized decision into the precedent and candidate-rule index.
    pub fn ingest(&mut self, event: &DecisionEvent) {
        if event.final_action == "[REDACTED:!ECHO]" {
            return;
        }
        let tool_id = event.tool_id.clone().unwrap_or_default();
        if tool_id.is_empty() {
            return;
        }
        let key = RuleKey {
            tool_id,
            blocker_kind: event.blocker_kind.clone(),
            prompt_signature: event.prompt_signature.clone(),
            cwd_prefix: event.cwd.clone(),
        };
        let st = self.entries.entry(key).or_default();
        *st.action_counts.entry(event.final_action.clone()).or_insert(0) += 1;
        if is_denial_action(&event.final_action) {
            st.denials = st.denials.saturating_add(1);
        } else {
            st.approvals = st.approvals.saturating_add(1);
        }
        if event.accepted_advice == Some(false) {
            st.edited = true;
        }
    }

    /// Retrieves up to [`MAX_PRECEDENTS`] matching past decisions (exact `prompt_signature` first,
    /// then `(tool_id, blocker_kind, cwd_prefix)`).
    pub fn precedents_for(&self, snapshot: &BlockerSnapshot, cwd: Option<&str>) -> Vec<Precedent> {
        let target_tool = snapshot.tool_id.as_deref().unwrap_or("");
        let target_kind = blocker_kind_label(&snapshot.blocker_kind);
        let target_sig = compute_prompt_signature(&snapshot.prompt_tail);

        let mut scored: Vec<(u8, usize, Precedent)> = Vec::new();
        for (key, st) in &self.entries {
            if st.total() == 0 {
                continue;
            }
            let exact_sig = key.prompt_signature == target_sig;
            let same_tool_kind = key.tool_id == target_tool && key.blocker_kind == target_kind;
            let cwd_ok = cwd_matches_prefix(cwd, key.cwd_prefix.as_deref());
            let tier = if exact_sig {
                0
            } else if same_tool_kind && cwd_ok {
                1
            } else {
                continue;
            };
            let action = st
                .dominant_action()
                .unwrap_or_else(|| "deny".to_string());
            let summary = if st.edited && action.starts_with("text:") {
                format!("User edited ({}/{}) -> {action}", st.approvals, st.total())
            } else {
                format!("Approved {}/{} times -> {action}", st.approvals, st.total())
            };
            scored.push((
                tier,
                st.total(),
                Precedent {
                    prompt_signature: key.prompt_signature.clone(),
                    tool_id: (!key.tool_id.is_empty()).then(|| key.tool_id.clone()),
                    blocker_kind: key.blocker_kind.clone(),
                    action,
                    approvals: st.approvals,
                    total: st.total(),
                    user_edited: st.edited,
                    summary,
                },
            ));
        }
        scored.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| b.1.cmp(&a.1)));
        scored.into_iter().take(MAX_PRECEDENTS).map(|(_, _, p)| p).collect()
    }

    /// Formats top-5 precedents as strings for Spec 3's `AdviceBundle.precedents`.
    pub fn precedent_strings_for(&self, snapshot: &BlockerSnapshot, cwd: Option<&str>) -> Vec<String> {
        self.precedents_for(snapshot, cwd)
            .into_iter()
            .map(|p| format!("[{}] {}", p.blocker_kind, p.summary))
            .collect()
    }

    fn build_rule(key: &RuleKey, st: &RuleStats) -> LearnedRule {
        let summary = key
            .prompt_signature
            .split_once(':')
            .map(|(_, s)| s.to_string())
            .unwrap_or_else(|| key.prompt_signature.clone());
        LearnedRule {
            id: make_rule_id(key),
            tool_id: key.tool_id.clone(),
            blocker_kind: key.blocker_kind.clone(),
            prompt_signature: key.prompt_signature.clone(),
            summary,
            cwd_prefix: key.cwd_prefix.clone(),
            action: st.dominant_action().unwrap_or_else(|| "ask".to_string()),
            hits: st.approvals,
            denials: st.denials,
            decision: st.decision,
            approved: st.approved,
            rejected: st.rejected,
        }
    }

    /// Unreviewed patterns meeting `rule_promote_min_hits` with `0` denials.
    pub fn candidates(&self) -> Vec<LearnedRule> {
        self.entries
            .iter()
            .filter(|(_, st)| {
                !st.approved && !st.rejected && st.denials == 0 && st.approvals >= self.promote_min_hits
            })
            .map(|(k, st)| Self::build_rule(k, st))
            .collect()
    }

    /// Operator-approved rules eligible for policy matching.
    pub fn approved_rules(&self) -> Vec<LearnedRule> {
        self.entries
            .iter()
            .filter(|(_, st)| st.approved && !st.rejected)
            .map(|(k, st)| Self::build_rule(k, st))
            .collect()
    }

    /// Every tracked candidate and approved rule (excluding rejected rules).
    pub fn all_rules(&self) -> Vec<LearnedRule> {
        self.entries
            .iter()
            .filter(|(_, st)| !st.rejected && (st.approved || (st.denials == 0 && st.approvals >= self.promote_min_hits)))
            .map(|(k, st)| Self::build_rule(k, st))
            .collect()
    }

    /// Approves/pins a candidate rule with the given [`RuleDecision`].
    pub fn approve_rule(&mut self, rule_id: &str, decision: RuleDecision) -> Result<LearnedRule, String> {
        let Some((key, st)) = self.entries.iter_mut().find(|(k, _)| make_rule_id(k) == rule_id) else {
            return Err(format!("unknown rule '{rule_id}'"));
        };
        st.approved = true;
        st.rejected = false;
        st.decision = Some(decision);
        Ok(Self::build_rule(key, st))
    }

    /// Rejects a candidate or approved rule so it no longer surfaces or matches.
    pub fn reject_rule(&mut self, rule_id: &str) -> Result<LearnedRule, String> {
        let Some((key, st)) = self.entries.iter_mut().find(|(k, _)| make_rule_id(k) == rule_id) else {
            return Err(format!("unknown rule '{rule_id}'"));
        };
        st.approved = false;
        st.rejected = true;
        st.decision = None;
        Ok(Self::build_rule(key, st))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wm::director::{BlockerKind, BlockerSnapshot};
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;

    fn make_snap(tool: &str, kind: BlockerKind, line: &str) -> BlockerSnapshot {
        let prompt_tail = vec![line.to_string()];
        let prompt_hash = crate::wm::director::learning_types::fnv1a_64(line.as_bytes());
        BlockerSnapshot {
            origin: "local".to_string(),
            session: "dev".to_string(),
            pane_id: 1,
            pane_key: "local:dev:1".to_string(),
            coords: "D:(1,1,1,1)".to_string(),
            tool_id: Some(tool.to_string()),
            binding_kind: "pinned".to_string(),
            state: "blocked".to_string(),
            blocker_kind: kind,
            password_locked: false,
            read_only: false,
            prompt_tail,
            prompt_hash,
            parsed_choices: Vec::new(),
            blocked_since_ms: 1000,
            snoozed_until_ms: None,
            advice: Vec::new(),
        }
    }

    fn sample_event(sig: &str, final_action: &str, source: &str) -> DecisionEvent {
        DecisionEvent {
            ts_ms: 1_700_000_000_000,
            origin: "local".to_string(),
            session: "dev".to_string(),
            tool_id: Some("grok-build".to_string()),
            blocker_kind: "YesNo".to_string(),
            prompt_signature: sig.to_string(),
            cwd: Some("/srv/app".to_string()),
            proposed_action: Some("choice:1".to_string()),
            final_action: final_action.to_string(),
            accepted_advice: Some(final_action == "choice:1"),
            source: source.to_string(),
        }
    }

    #[test]
    #[cfg(unix)]
    fn journal_creates_0700_dir_0600_file_and_rotates_with_2_backups() {
        let tmp = tempfile::tempdir().unwrap();
        let mut journal = DecisionJournal::with_max_bytes(tmp.path(), 350).unwrap();
        let dir_md = std::fs::symlink_metadata(tmp.path().join("director")).unwrap();
        assert_eq!(dir_md.permissions().mode() & 0o777, 0o700);

        for i in 0..8 {
            let ev = sample_event(&format!("sig{i}:Run cargo test"), "choice:1", "human:console");
            journal.append(&ev, false).unwrap();
        }
        let f_md = std::fs::symlink_metadata(journal.path()).unwrap();
        assert_eq!(f_md.permissions().mode() & 0o777, 0o600);
        assert!(tmp.path().join("director/decisions.jsonl.1").exists());
        assert!(tmp.path().join("director/decisions.jsonl.2").exists());
        assert!(!tmp.path().join("director/decisions.jsonl.3").exists());
    }

    #[test]
    fn journal_excludes_echo_password_and_redacts_secrets() {
        let tmp = tempfile::tempdir().unwrap();
        let mut journal = DecisionJournal::open(tmp.path()).unwrap();

        let pw_ev = sample_event("deadbeef:Password:", "text:s3cr3t-pass", "human:console");
        let saved_pw = journal.append(&pw_ev, true).unwrap();
        assert_eq!(saved_pw.final_action, "[REDACTED:!ECHO]");
        assert!(!saved_pw.prompt_signature.contains("s3cr3t"));

        let secret_ev = sample_event(
            "aaaa:export API_TOKEN=hunter2-secret-999",
            "text:export API_TOKEN=hunter2-secret-999",
            "human:rpc",
        );
        let saved_sec = journal.append(&secret_ev, false).unwrap();
        assert!(!saved_sec.final_action.contains("hunter2"));
        assert!(!saved_sec.prompt_signature.contains("hunter2"));

        let raw = std::fs::read_to_string(journal.path()).unwrap();
        assert!(!raw.contains("s3cr3t-pass"));
        assert!(!raw.contains("hunter2"));
    }

    #[test]
    fn journal_load_recent_filters_auto_only() {
        let tmp = tempfile::tempdir().unwrap();
        let mut journal = DecisionJournal::open(tmp.path()).unwrap();
        journal.append(&sample_event("s1:ok", "choice:1", "human:console"), false).unwrap();
        journal.append(&sample_event("s2:ok", "choice:1", "director:auto"), false).unwrap();
        journal.append(&sample_event("s3:ok", "choice:1", "human:rpc"), false).unwrap();

        let auto = journal.load_recent(true, 10).unwrap();
        assert_eq!(auto.len(), 1);
        assert_eq!(auto[0].source, "director:auto");
        let all = journal.load_recent(false, 2).unwrap();
        assert_eq!(all.len(), 2);
        assert_eq!(all[1].source, "human:rpc");
    }

    #[test]
    fn rule_memory_retrieves_top_5_precedents_exact_signature_first() {
        let mut mem = RuleMemory::new(3);
        for _ in 0..4 {
            mem.ingest(&sample_event("exact1:Allow cargo test", "choice:1", "human:console"));
        }
        for i in 0..6 {
            mem.ingest(&sample_event(&format!("other{i}:Run check"), "choice:2", "human:console"));
        }
        let snap = make_snap("grok-build", BlockerKind::YesNo, "exact1:Allow cargo test");
        let precedents = mem.precedents_for(&snap, Some("/srv/app"));
        assert_eq!(precedents.len(), MAX_PRECEDENTS);
        assert_eq!(precedents[0].prompt_signature, "exact1:Allow cargo test");
        assert!(precedents[0].summary.contains("4/4"), "{}", precedents[0].summary);
    }

    #[test]
    fn rule_memory_promotes_only_with_min_hits_and_zero_denials() {
        let mut mem = RuleMemory::new(3);
        for _ in 0..2 {
            mem.ingest(&sample_event("sigA:Allow read", "choice:1", "human:console"));
        }
        assert!(mem.candidates().is_empty());

        mem.ingest(&sample_event("sigA:Allow read", "choice:1", "human:console"));
        let cands = mem.candidates();
        assert_eq!(cands.len(), 1);
        let id = cands[0].id.clone();

        mem.approve_rule(&id, RuleDecision::Allow).unwrap();
        assert_eq!(mem.approved_rules().len(), 1);
        assert!(mem.candidates().is_empty());

        // Any denial blocks promotion for a separate pattern.
        for _ in 0..3 {
            mem.ingest(&sample_event("sigB:Allow write", "choice:1", "human:console"));
        }
        mem.ingest(&sample_event("sigB:Allow write", "deny", "human:console"));
        assert!(mem.candidates().iter().all(|r| r.prompt_signature != "sigB:Allow write"));
    }
}
