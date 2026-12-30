//! Scrape fallback for conversation ids (R4, `docs/plans/session-restore-resume.md` section 1):
//! the newest conversation created after a pane's agent started, for `claude`, `agy`,
//! `cursor-agent` and `codex`, and only for panes no better source (hook, pidfile, argv) could name.
//!
//! A conversation is accepted only if exactly one pane claims it; otherwise the id stays unknown
//! and the pane is parked on restore. Everything read is untrusted: directory walks and file reads
//! are capped, and ids go through [`valid_id`].

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::pane::PaneId;
use crate::wm::agent_ident::valid_id;

/// Directory entries examined per walk; a larger directory yields nothing (never a partial pick).
const MAX_DIR_ENTRIES: usize = 10_000;
/// `meta.json` files read per walk.
const MAX_META_READS: usize = 512;
/// Largest `meta.json` read.
const META_CAP: u64 = 8 * 1024;
/// Largest session header line read (codex embeds its instructions in it).
const HEADER_CAP: u64 = 256 * 1024;

/// Agents with a scrape fallback.
pub fn supports(agent: &str) -> bool {
    matches!(agent, "claude" | "agy" | "cursor-agent" | "codex")
}

/// A pane whose agent has no better id source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Claimant {
    pub pane: PaneId,
    pub agent: String,
    pub cwd: String,
    /// Unix milliseconds the agent process started.
    pub started_ms: u64,
    /// The pane's non-default configuration directory (its profile).
    pub root: Option<PathBuf>,
}

/// A conversation found on disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conversation {
    pub id: String,
    pub created_ms: u64,
    /// Working directory it belongs to, where the agent records one.
    pub cwd: Option<String>,
}

/// A claimant is given an id only when exactly one conversation of its agent was created at or
/// after its start in that claimant's directory. A file with no directory (`agy`) is assigned
/// only when there is a single claimant for that agent and exactly one fresh unscoped file.
/// Two files in the window, or the same id claimed by two panes, assign nothing. Ids in `taken`
/// already belong to a pane.
pub fn assign(claimants: &[Claimant], found: &BTreeMap<String, Vec<Conversation>>, taken: &BTreeSet<String>) -> Vec<(PaneId, String)> {
    let mut agent_claimants: BTreeMap<&str, usize> = BTreeMap::new();
    for c in claimants {
        *agent_claimants.entry(c.agent.as_str()).or_default() += 1;
    }
    let mut claims: BTreeMap<(&str, &str), Vec<PaneId>> = BTreeMap::new();
    for c in claimants {
        let pool = found.get(&c.agent).into_iter().flatten();
        let exact: Vec<&Conversation> = pool
            .clone()
            .filter(|v| v.created_ms >= c.started_ms && v.cwd.as_deref() == Some(c.cwd.as_str()))
            .collect();
        let matches = if !exact.is_empty() {
            exact
        } else if agent_claimants.get(c.agent.as_str()).copied().unwrap_or(0) == 1 {
            pool.filter(|v| v.created_ms >= c.started_ms && v.cwd.is_none()).collect()
        } else {
            continue;
        };
        if matches.len() != 1 {
            continue;
        }
        let v = matches[0];
        claims.entry((c.agent.as_str(), v.id.as_str())).or_default().push(c.pane);
    }
    claims
        .into_iter()
        .filter(|((_, id), panes)| panes.len() == 1 && !taken.contains(*id))
        .map(|((_, id), panes)| (panes[0], id.to_string()))
        .collect()
}

fn unix_ms(t: SystemTime) -> Option<u64> {
    t.duration_since(UNIX_EPOCH).ok().map(|d| d.as_millis() as u64)
}

/// Creation time; `None` where the filesystem does not record one (modification time would let
/// an old, still active conversation pass for a new one).
fn created_ms(path: &Path) -> Option<u64> {
    unix_ms(std::fs::symlink_metadata(path).ok()?.created().ok()?)
}

/// All entries of `dir`; `None` when unreadable or over the cap.
fn entries(dir: &Path) -> Option<Vec<PathBuf>> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).ok()? {
        if out.len() >= MAX_DIR_ENTRIES {
            return None;
        }
        out.push(e.ok()?.path());
    }
    Some(out)
}

/// Newest part of `history.jsonl` read (it grows with every prompt).
const HISTORY_CAP: u64 = 2 * 1024 * 1024;

/// `~/.gemini/antigravity-cli/history.jsonl`: one line per prompt with `workspace`, `timestamp`
/// and, on the second line of a prompt, `conversationId`. Gives each conversation the directory
/// its files do not record, and finds a resumed (old) conversation by its activity after
/// `since_ms`. Per id: (workspace of its newest line, first timestamp at or after `since_ms`).
fn agy_history(home: &Path, since_ms: u64) -> BTreeMap<String, (String, u64)> {
    let mut out: BTreeMap<String, (String, u64, u64)> = BTreeMap::new();
    let path = home.join(".gemini").join("antigravity-cli").join("history.jsonl");
    let Ok(mut f) = std::fs::File::open(&path) else { return BTreeMap::new() };
    let Ok(meta) = f.metadata() else { return BTreeMap::new() };
    if !meta.is_file() {
        return BTreeMap::new();
    }
    if meta.len() > HISTORY_CAP {
        use std::io::{Seek, SeekFrom};
        if f.seek(SeekFrom::Start(meta.len() - HISTORY_CAP)).is_err() {
            return BTreeMap::new();
        }
    }
    let mut buf = Vec::new();
    if f.take(HISTORY_CAP).read_to_end(&mut buf).is_err() {
        return BTreeMap::new();
    }
    let text = String::from_utf8_lossy(&buf);
    for line in text.lines() {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else { continue };
        let Some(id) = v.get("conversationId").and_then(serde_json::Value::as_str).filter(|s| valid_id(s)) else { continue };
        let Some(ts) = v.get("timestamp").and_then(serde_json::Value::as_u64) else { continue };
        let Some(ws) = v.get("workspace").and_then(serde_json::Value::as_str) else { continue };
        let e = out.entry(id.to_string()).or_insert_with(|| (ws.to_string(), 0, 0));
        if ts >= e.2 {
            e.0 = ws.to_string();
            e.2 = ts;
        }
        if ts >= since_ms && (e.1 == 0 || ts < e.1) {
            e.1 = ts;
        }
    }
    out.into_iter().filter(|(_, (_, first, _))| *first != 0).map(|(k, (ws, first, _))| (k, (ws, first))).collect()
}

/// `~/.gemini/antigravity-cli/conversations/<id>.db|.pb` (fresh files, no directory), joined
/// with `history.jsonl` for the directory and for resumed conversations.
fn agy_conversations(home: &Path, since_ms: u64) -> Vec<Conversation> {
    let dir = home.join(".gemini").join("antigravity-cli").join("conversations");
    let history = agy_history(home, since_ms);
    let mut out: Vec<Conversation> = entries(&dir)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|p| {
            if !matches!(p.extension().and_then(|e| e.to_str()), Some("db" | "pb")) {
                return None;
            }
            let id = p.file_stem()?.to_str().filter(|s| valid_id(s))?.to_string();
            let created_ms = created_ms(&p).filter(|t| *t >= since_ms)?;
            let cwd = history.get(&id).map(|(ws, _)| ws.clone());
            Some(Conversation { id, created_ms, cwd })
        })
        .collect();
    // A conversation resumed after the agent started has an old file but fresh history.
    for (id, (ws, first)) in history {
        if !out.iter().any(|c| c.id == id) {
            out.push(Conversation { id, created_ms: first, cwd: Some(ws) });
        }
    }
    out
}

/// `~/.codex/sessions/YYYY/MM/DD/rollout-<time>-<uuid>.jsonl`: the id is the file name's UUID; the
/// first line is the session header (`payload.cwd`, or `cwd` in older files). Only files created at
/// or after `since_ms` are opened, at most [`MAX_META_READS`].
/// Rollouts of subagent threads (reviewers, guardians) are not the pane's conversation.
fn codex_conversations(dir: &Path, since_ms: u64) -> Vec<Conversation> {
    let mut out = Vec::new();
    let mut reads = 0;
    let root = dir.join("sessions");
    for year in entries(&root).unwrap_or_default() {
        for month in entries(&year).unwrap_or_default() {
            for day in entries(&month).unwrap_or_default() {
                for file in entries(&day).unwrap_or_default() {
                    let name = file.file_name().and_then(|n| n.to_str()).unwrap_or("");
                    if !name.starts_with("rollout-") || file.extension().and_then(|e| e.to_str()) != Some("jsonl") {
                        continue;
                    }
                    let Some(created) = created_ms(&file).filter(|t| *t >= since_ms) else { continue };
                    if reads >= MAX_META_READS {
                        return Vec::new();
                    }
                    reads += 1;
                    // The id is the UUID ending the file name; the header (when it parses) gives the directory.
                    let stem = name.trim_end_matches(".jsonl");
                    let Some(id) = stem.get(stem.len().saturating_sub(36)..).filter(|s| s.len() == 36 && valid_id(s)) else { continue };
                    let header = read_first_line(&file);
                    let head = header.as_ref().map(|v| v.get("payload").filter(|p| p.is_object()).unwrap_or(v));
                    let subagent = head.is_some_and(|h| {
                        h.get("parent_thread_id").is_some_and(serde_json::Value::is_string) || h.get("source").and_then(|s| s.get("subagent")).is_some()
                    });
                    if subagent {
                        continue;
                    }
                    let cwd = head.and_then(|h| h.get("cwd")).and_then(serde_json::Value::as_str).map(str::to_string);
                    out.push(Conversation { id: id.to_string(), created_ms: created, cwd });
                }
            }
        }
    }
    out
}

/// The first line of a regular file (at most [`HEADER_CAP`] bytes) parsed as JSON.
fn read_first_line(path: &Path) -> Option<serde_json::Value> {
    let f = std::fs::File::open(path).ok()?;
    if !f.metadata().ok()?.is_file() {
        return None;
    }
    let mut buf = Vec::new();
    f.take(HEADER_CAP).read_to_end(&mut buf).ok()?;
    let line = buf.split(|b| *b == b'\n').next()?;
    serde_json::from_slice(line).ok()
}

/// `~/.cursor/chats/<hash>/<id>/meta.json` (`cwd`, `createdAtMs`, `hasConversation`).
fn cursor_conversations(home: &Path, since_ms: u64) -> Vec<Conversation> {
    let mut out = Vec::new();
    let mut reads = 0;
    for project in entries(&home.join(".cursor").join("chats")).unwrap_or_default() {
        for chat in entries(&project).unwrap_or_default() {
            let meta = chat.join("meta.json");
            let Some(id) = chat.file_name().and_then(|n| n.to_str()).filter(|s| valid_id(s)) else { continue };
            // A file last written before the agent started cannot describe a newer chat.
            let fresh = std::fs::metadata(&meta).ok().and_then(|m| m.modified().ok()).and_then(unix_ms).is_some_and(|t| t >= since_ms);
            if !fresh {
                continue;
            }
            if reads >= MAX_META_READS {
                return Vec::new();
            }
            reads += 1;
            let Some(v) = read_meta(&meta) else { continue };
            let created_ms = v.get("createdAtMs").and_then(serde_json::Value::as_u64).filter(|t| *t >= since_ms);
            let cwd = v.get("cwd").and_then(serde_json::Value::as_str);
            if let (Some(created_ms), Some(cwd)) = (created_ms, cwd)
                && v.get("hasConversation").and_then(serde_json::Value::as_bool) != Some(false)
            {
                out.push(Conversation { id: id.to_string(), created_ms, cwd: Some(cwd.to_string()) });
            }
        }
    }
    out
}

fn read_meta(path: &Path) -> Option<serde_json::Value> {
    let f = std::fs::File::open(path).ok()?;
    if !f.metadata().ok()?.is_file() {
        return None;
    }
    let mut buf = String::new();
    f.take(META_CAP).read_to_string(&mut buf).ok()?;
    serde_json::from_str(&buf).ok()
}

fn encode_claude_project_dir(cwd: &str) -> String {
    cwd.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

/// `~/.claude/sessions/*.json` (`sessionId`, `cwd`, `startedAt`), falling back per claimant cwd
/// to `~/.claude/projects/<encoded-cwd>/*.jsonl` (birthtime only) when no session json matched.
fn claude_conversations(dir: &Path, claimants: &[Claimant], since_ms: u64) -> Vec<Conversation> {
    let mut out = Vec::new();
    let mut seen: BTreeSet<(String, String)> = BTreeSet::new();
    let mut reads = 0usize;
    for p in entries(&dir.join("sessions")).unwrap_or_default() {
        if p.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        if reads >= MAX_META_READS {
            return Vec::new();
        }
        reads += 1;
        let Some(v) = read_meta(&p) else { continue };
        let Some(id) = v.get("sessionId").and_then(serde_json::Value::as_str).filter(|s| valid_id(s)) else { continue };
        let Some(created_ms) = v.get("startedAt").and_then(serde_json::Value::as_u64).filter(|t| *t >= since_ms) else { continue };
        let Some(cwd) = v.get("cwd").and_then(serde_json::Value::as_str) else { continue };
        if seen.insert((id.to_string(), cwd.to_string())) {
            out.push(Conversation { id: id.to_string(), created_ms, cwd: Some(cwd.to_string()) });
        }
    }
    let projects = dir.join("projects");
    let mut checked_cwds = BTreeSet::new();
    for c in claimants.iter().filter(|c| c.agent == "claude") {
        if !checked_cwds.insert(c.cwd.as_str()) {
            continue;
        }
        let has_session = out.iter().any(|v| v.cwd.as_deref() == Some(c.cwd.as_str()) && v.created_ms >= c.started_ms);
        if has_session {
            continue;
        }
        let slash = c.cwd.replace('/', "-");
        let slug = encode_claude_project_dir(&c.cwd);
        let candidates: Vec<&str> = if slash == slug { vec![slash.as_str()] } else { vec![slash.as_str(), slug.as_str()] };
        for encoded in candidates {
            if reads >= MAX_META_READS {
                return Vec::new();
            }
            for p in entries(&projects.join(encoded)).unwrap_or_default() {
                if p.extension().and_then(|e| e.to_str()) != Some("jsonl") {
                    continue;
                }
                let Some(id) = p.file_stem().and_then(|s| s.to_str()).filter(|s| valid_id(s)) else { continue };
                let Some(t) = created_ms(&p).filter(|t| *t >= c.started_ms) else { continue };
                reads += 1;
                if reads > MAX_META_READS {
                    return Vec::new();
                }
                if seen.insert((id.to_string(), c.cwd.clone())) {
                    out.push(Conversation { id: id.to_string(), created_ms: t, cwd: Some(c.cwd.clone()) });
                }
            }
        }
    }
    out
}

/// Reads the agents' conversation stores and assigns ids to `claimants`. Claimants are served
/// per agent and configuration directory, so one profile's files never name another's pane.
pub fn scrape(home: &Path, claimants: &[Claimant], taken: &BTreeSet<String>) -> Vec<(PaneId, String)> {
    let mut groups: BTreeMap<(&str, Option<&PathBuf>), Vec<Claimant>> = BTreeMap::new();
    for c in claimants {
        groups.entry((c.agent.as_str(), c.root.as_ref())).or_default().push(c.clone());
    }
    let mut out = Vec::new();
    for ((agent, root), group) in groups {
        let Some(since) = group.iter().map(|c| c.started_ms).min() else { continue };
        let dir = |default: &str| root.cloned().unwrap_or_else(|| home.join(default));
        let found = match agent {
            "claude" => claude_conversations(&dir(".claude"), &group, since),
            "agy" => agy_conversations(home, since),
            "codex" => codex_conversations(&dir(".codex"), since),
            "cursor-agent" => cursor_conversations(home, since),
            _ => continue,
        };
        out.extend(assign(&group, &BTreeMap::from([(agent.to_string(), found)]), taken));
    }
    // Two directories that are one on disk must not name two panes.
    let mut uses: BTreeMap<String, usize> = BTreeMap::new();
    for (_, id) in &out {
        *uses.entry(id.clone()).or_default() += 1;
    }
    out.retain(|(_, id)| uses.get(id) == Some(&1));
    out
}

#[cfg(test)]
#[path = "agent_scrape_tests.rs"]
mod tests;
