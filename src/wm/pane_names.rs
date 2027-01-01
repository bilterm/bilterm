//! Default pane names for agent coordination.
//!
//! Every window gets a mailbox name the moment it exists, so agents can address each other
//! (`:agent send claude-2 ...`, `@claude-2` selectors, `:focus claude-2`) without any setup.
//!
//! Scheme: `<kind>-<serial>`.
//! - `serial` is a workspace-wide counter handed out once per pane and never reused while the
//!   process runs (restored names push the counter past their own serial), so names are unique.
//! - `kind` is what the pane runs: a known agent (`claude`, `codex`, `gemini`, ... or the name of
//!   a configured `[agents.<name>]` profile), `ssh-<host>`, `tmux-<host>`, `remote-<host>`,
//!   `editor`, else `shell`.
//!
//! Stability rule: a name is fixed for the pane's life, with one exception. While a pane still has
//! its automatic `shell-<n>` name and a more specific program is detected in it (an agent CLI
//! started from that shell, an ssh session), the name is upgraded once to `<kind>-<n>` (same
//! serial, inbox moved along). After that it never changes, even when the program exits. A name
//! set with `:agent name` is never touched by any of this.
//!
//! The registry (`AgentMailRegistry`) is the lookup index for the active workspace; the pane
//! carries its own copy ([`PaneMailName`]) so the name travels with it through session parking,
//! window moves, live transfer, layout save/restore and the host journal.

use std::time::{Duration, Instant};

use crate::pane::{CompositePane, PaneId, PaneMailName};
use crate::wm::WindowManager;
use crate::wm::pane_origin::OriginKind;

/// Generic kind of a pane with nothing more specific detected.
pub const SHELL_KIND: &str = "shell";

/// How often the foreground program of `shell-<n>` panes is probed for an upgrade.
const PROBE_INTERVAL: Duration = Duration::from_millis(1000);

/// Longest `kind` part (the whole name stays well under the 64-char mailbox limit).
const KIND_CAP: usize = 32;

/// Lower-case `[a-z0-9-]` form of `raw` with runs of other characters folded to one `-`.
pub(crate) fn slug(raw: &str, cap: usize) -> String {
    let mut out = String::new();
    for c in raw.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
        if out.len() >= cap {
            break;
        }
    }
    out.trim_matches('-').to_string()
}

/// Host part used in `ssh-<host>`: first DNS label of a name, the whole address for an IP.
pub fn host_label(host: &str) -> String {
    let h = host.rsplit('@').next().unwrap_or(host);
    let h = h.split(':').next().unwrap_or(h).trim_matches(['[', ']']);
    let first = h.split('.').next().unwrap_or(h);
    let pick = if first.chars().all(|c| c.is_ascii_digit()) { h } else { first };
    slug(pick, 24)
}

/// Basename of the first word of `s`.
pub(crate) fn head_word(s: &str) -> &str {
    let w = s.split_whitespace().next().unwrap_or("");
    w.rsplit(['/', '\\']).next().unwrap_or(w)
}

/// The agent id named by `word` (a program name), if it is a known agent or a profile name.
/// Exact program names only: a short name like `pi` must never match as a substring.
fn agent_kind(word: &str, profiles: &[String]) -> Option<String> {
    if let Some(spec) = crate::wm::agent_registry::by_program(word) {
        return Some(spec.id.to_string());
    }
    let w = word.to_ascii_lowercase();
    let w = w.strip_suffix(".exe").unwrap_or(&w);
    (!w.is_empty()).then(|| profiles.iter().find(|p| p.as_str() == w).cloned()).flatten()
}

/// The agent id whose name appears as a whole word in `title` (window titles set by agent CLIs).
/// Registry entries that opt out of title matching (`pi`, `amp`, `crush`) never match here.
fn agent_in_title(title: &str, profiles: &[String]) -> Option<String> {
    let words: Vec<String> = title
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
        .filter(|w| !w.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();
    crate::wm::agent_registry::by_title_words(&words)
        .map(|s| s.id.to_string())
        .or_else(|| profiles.iter().find(|a| words.iter().any(|w| w == *a)).cloned())
}

/// Inputs of [`detect_kind`], gathered from a pane (pure so tests need no PTY).
#[derive(Clone, Debug, Default)]
pub struct KindSignals<'a> {
    pub editor: bool,
    pub origin: Option<(OriginKind, Option<String>)>,
    /// Foreground program names (comm, argv0, argv1 of an interpreter), most specific first.
    pub foreground: &'a [String],
    pub running_command: Option<&'a str>,
    pub title: &'a str,
    /// Foreground program label (the shell's name when the shell is in the foreground), if probed.
    pub process: &'a str,
}

/// The agent running in the pane, if any: foreground names first, then the running command's
/// program, then a title word. Pure; shared by automatic names and the activity badge.
pub fn detect_agent(s: &KindSignals<'_>, profiles: &[String]) -> Option<String> {
    // The program, past `VAR=value` words and wrappers (`CLAUDE_CONFIG_DIR=... claude`).
    let cmd_head = s.running_command.map(crate::wm::restore_sched::program_of).unwrap_or_default();
    s.foreground
        .iter()
        .find_map(|w| agent_kind(w, profiles))
        .or_else(|| agent_kind(&cmd_head, profiles))
        .or_else(|| agent_in_title(s.title, profiles))
}

/// The `kind` part of an automatic name. `profiles` are the slugged `[agents.<name>]` names.
pub fn detect_kind(s: &KindSignals<'_>, profiles: &[String]) -> String {
    if s.editor {
        return "editor".to_string();
    }
    if let Some((kind, host)) = &s.origin {
        let host = host.as_deref().map(host_label).filter(|h| !h.is_empty());
        let prefix = match kind {
            OriginKind::Ssh => Some("ssh"),
            OriginKind::TmuxLink => Some("tmux"),
            OriginKind::RemoteDaemon | OriginKind::Other => Some("remote"),
            OriginKind::Local | OriginKind::AttachClient => None,
        };
        if let Some(p) = prefix {
            return host.map_or_else(|| p.to_string(), |h| slug(&format!("{p}-{h}"), KIND_CAP));
        }
    }
    let cmd_head = s.running_command.map(head_word).unwrap_or("");
    if let Some(k) = detect_agent(s, profiles) {
        return slug(&k, KIND_CAP);
    }
    let ssh_cmd = s.foreground.iter().any(|w| w == "ssh" || w == "mosh") || matches!(cmd_head, "ssh" | "mosh");
    if ssh_cmd {
        let host = s
            .running_command
            .and_then(|c| c.split_whitespace().skip(1).filter(|a| !a.starts_with('-')).last())
            .map(host_label)
            .filter(|h| !h.is_empty());
        return host.map_or_else(|| "ssh".to_string(), |h| slug(&format!("ssh-{h}"), KIND_CAP));
    }
    SHELL_KIND.to_string()
}

impl WindowManager {
    pub(crate) fn agent_profile_kinds(&self) -> Vec<String> {
        self.config.agents.keys().map(|k| slug(k, KIND_CAP)).filter(|k| !k.is_empty()).collect()
    }

    pub(crate) fn pane_kind(&self, id: PaneId, pane: &CompositePane, foreground: &[String], profiles: &[String]) -> String {
        if pane.is_browser_window() {
            return "web".to_string();
        }
        let origin = self.pane_origin(id);
        let running = pane.resolve_running_command();
        detect_kind(
            &KindSignals {
                editor: pane.editor().is_some(),
                origin: Some((origin.kind, origin.host.clone())),
                foreground,
                running_command: running.as_deref(),
                title: pane.title(),
                process: "",
            },
            profiles,
        )
    }

    /// First free `<kind>-<serial>` (a fresh serial when an explicit name already took one).
    fn fresh_auto_name(&mut self, kind: &str) -> String {
        loop {
            let name = format!("{kind}-{}", self.agent_mail.take_serial());
            if self.agent_mail.pane_for_name(&name).is_none() {
                return name;
            }
        }
    }

    /// Gives every window a mailbox name and keeps the registry index and the panes' own copies
    /// in step: an indexed name wins; an unindexed pane brings its carried name back if free, else
    /// gets a new default; index entries of panes that are gone are dropped. Cheap; runs after
    /// every action, on the poll tick and before mailbox commands.
    pub fn sync_pane_names(&mut self) {
        for id in self.agent_mail.indexed_panes() {
            if self.panes.get(&id).is_none_or(|p| p.empty_placeholder) {
                self.agent_mail.forget_pane(id);
            }
        }
        let ids: Vec<PaneId> = self.window_panes().map(|(&id, _)| id).collect();
        let mut profiles: Option<Vec<String>> = None;
        for id in ids {
            if let Some(name) = self.agent_mail.name_for_pane(id) {
                let want = PaneMailName { name: name.to_string(), auto: self.agent_mail.is_auto(id) };
                if let Some(p) = self.panes.get_mut(&id)
                    && p.mail_name() != Some(&want)
                {
                    p.set_mail_name(Some(want));
                }
                continue;
            }
            let carried = self.panes.get(&id).and_then(|p| p.mail_name().cloned());
            if let Some(c) = carried.filter(|c| self.agent_mail.pane_for_name(&c.name).is_none()) {
                let ok = if c.auto {
                    self.agent_mail.register_auto(id, &c.name)
                } else {
                    self.agent_mail.register_name(id, &c.name)
                };
                if ok.is_ok() {
                    continue;
                }
            }
            let profiles = profiles.get_or_insert_with(|| self.agent_profile_kinds()).clone();
            let Some(pane) = self.panes.get(&id) else { continue };
            let kind = self.pane_kind(id, pane, &[], &profiles);
            let name = self.fresh_auto_name(&kind);
            if self.agent_mail.register_auto(id, &name).is_ok()
                && let Some(p) = self.panes.get_mut(&id)
            {
                p.set_mail_name(Some(PaneMailName { name, auto: true }));
            }
        }
    }

    /// Throttled probe tick: refreshes every pane's activity (agent + foreground program), then
    /// upgrades automatic `shell-<n>` names once a more specific program shows up in the pane
    /// (same serial, inbox moved). Probes the foreground process on Linux and macOS.
    pub fn upgrade_auto_pane_names(&mut self, now: Instant) {
        if self.agent_mail.last_probe.is_some_and(|t| now.saturating_duration_since(t) < PROBE_INTERVAL) {
            return;
        }
        self.agent_mail.last_probe = Some(now);
        let profiles = self.agent_profile_kinds();
        let fgs = self.refresh_pane_activity(&profiles);
        let prefix = format!("{SHELL_KIND}-");
        let candidates: Vec<(PaneId, String)> = self
            .window_panes()
            .filter(|(id, _)| self.agent_mail.is_auto(**id))
            .filter_map(|(&id, _)| {
                let n = self.agent_mail.name_for_pane(id)?;
                n.strip_prefix(&prefix).map(|serial| (id, serial.to_string()))
            })
            .collect();
        for (id, serial) in candidates {
            let Some(pane) = self.panes.get(&id) else { continue };
            let names = fgs.get(&id).map(|f| f.names.as_slice()).unwrap_or(&[]);
            let kind = self.pane_kind(id, pane, names, &profiles);
            if kind == SHELL_KIND {
                continue;
            }
            let new_name = format!("{kind}-{serial}");
            if self.agent_mail.pane_for_name(&new_name).is_some() {
                continue;
            }
            let old = format!("{prefix}{serial}");
            if self.agent_mail.register_auto(id, &new_name).is_ok() {
                self.agent_mail.move_inbox(&old, &new_name);
                if let Some(p) = self.panes.get_mut(&id) {
                    p.set_mail_name(Some(PaneMailName { name: new_name, auto: true }));
                }
            }
        }
    }

    /// Resolves a pane reference: a pane id (`3`, `#3`) or a mailbox name (`claude-2`).
    pub fn resolve_pane_ref(&self, raw: &str) -> Option<PaneId> {
        let t = raw.trim();
        let t = t.strip_prefix('@').unwrap_or(t);
        if let Ok(id) = t.strip_prefix('#').unwrap_or(t).parse::<PaneId>() {
            return self.panes.contains_key(&id).then_some(id);
        }
        self.agent_mail.pane_for_name(t).filter(|id| self.panes.contains_key(id))
    }
}

#[cfg(test)]
#[path = "pane_names_tests.rs"]
mod tests;
