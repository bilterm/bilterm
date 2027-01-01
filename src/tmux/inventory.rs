//! Remote tmux inventory: sessions and windows of one linked remote (remote tmux manager).
//!
//! Pure logic (no workspace types, no clock): builds the `list-sessions` / `list-windows -a`
//! commands, parses their reply lines into [`RemoteInventory`], and validates the names that
//! mutating commands (`new-session`, `rename-*`, ...) put on a tmux command line. Every string
//! that came from the remote is sanitised and every collection is capped.

use crate::vt::sanitize_display;

/// Sessions kept per remote.
pub const SESSIONS_CAP: usize = 64;
/// Windows kept per remote (all sessions together).
pub const WINDOWS_CAP: usize = 256;
/// Characters of a remote-controlled name kept in the inventory.
pub const NAME_CAP: usize = 64;

/// Reply: `session_id session_windows session_attached session_name`.
pub const LIST_SESSIONS_CMD: &str =
    "list-sessions -F \"#{session_id} #{session_windows} #{session_attached} #{session_name}\"";
/// Reply: `session_id window_id window_index window_active window_panes window_name`.
pub const LIST_WINDOWS_CMD: &str = "list-windows -a -F \"#{session_id} #{window_id} #{window_index} #{window_active} #{window_panes} #{window_name}\"";

/// One remote tmux session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionInfo {
    /// tmux `$N` number.
    pub id: usize,
    pub name: String,
    pub windows: usize,
    /// Clients attached to the session (bilterm's own link included).
    pub attached: usize,
}

/// One remote tmux window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowInfo {
    /// tmux `@N` number.
    pub id: usize,
    /// Owning session `$N`.
    pub session_id: usize,
    pub index: usize,
    pub name: String,
    pub panes: usize,
    pub active: bool,
}

/// Sessions and windows last reported by one remote.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RemoteInventory {
    pub sessions: Vec<SessionInfo>,
    pub windows: Vec<WindowInfo>,
    /// Link-clock millisecond stamp of the last applied reply (`None` = never).
    pub refreshed_ms: Option<u64>,
    /// Bridge saw a session/window event since the last refresh was queued.
    pub dirty: bool,
    /// Something asked for the inventory (manager window, `:tmux` op); until then a plain
    /// `:ssh-tmux` link sends no extra commands.
    pub wanted: bool,
    /// A refresh is queued or in flight (replies outstanding).
    pub pending: u8,
    /// Link-clock stamp the last refresh was queued (debounce).
    pub queued_ms: Option<u64>,
    /// Transport generation the numbers above belong to.
    pub generation: u64,
}

impl RemoteInventory {
    /// Windows of `session_id`, in index order.
    pub fn windows_of(&self, session_id: usize) -> Vec<&WindowInfo> {
        let mut w: Vec<&WindowInfo> = self.windows.iter().filter(|w| w.session_id == session_id).collect();
        w.sort_by_key(|w| w.index);
        w
    }

    /// The session called `name`.
    pub fn session_named(&self, name: &str) -> Option<&SessionInfo> {
        self.sessions.iter().find(|s| s.name == name)
    }

    /// Replaces the sessions from a `list-sessions` reply (bad lines are skipped).
    pub fn apply_sessions(&mut self, lines: &[String], now_ms: u64) {
        self.sessions = lines.iter().filter_map(|l| parse_session_line(l)).take(SESSIONS_CAP).collect();
        self.refreshed_ms = Some(now_ms);
        self.pending = self.pending.saturating_sub(1);
    }

    /// Replaces the windows from a `list-windows -a` reply (bad lines are skipped).
    pub fn apply_windows(&mut self, lines: &[String], now_ms: u64) {
        self.windows = lines.iter().filter_map(|l| parse_window_line(l)).take(WINDOWS_CAP).collect();
        self.refreshed_ms = Some(now_ms);
        self.pending = self.pending.saturating_sub(1);
    }
}

fn num(tok: Option<&str>, prefix: char) -> Option<usize> {
    tok?.strip_prefix(prefix)?.parse().ok()
}

/// Parses one `list-sessions` reply line.
pub fn parse_session_line(line: &str) -> Option<SessionInfo> {
    let mut it = line.trim_end_matches(['\r', '\n']).splitn(4, ' ');
    let id = num(it.next(), '$')?;
    let windows = it.next()?.parse().ok()?;
    let attached = it.next()?.parse().ok()?;
    let name = sanitize_display(it.next()?, NAME_CAP);
    Some(SessionInfo { id, name, windows, attached })
}

/// Parses one `list-windows -a` reply line.
pub fn parse_window_line(line: &str) -> Option<WindowInfo> {
    let mut it = line.trim_end_matches(['\r', '\n']).splitn(6, ' ');
    let session_id = num(it.next(), '$')?;
    let id = num(it.next(), '@')?;
    let index = it.next()?.parse().ok()?;
    let active = it.next()? == "1";
    let panes = it.next()?.parse().ok()?;
    let name = sanitize_display(it.next().unwrap_or(""), NAME_CAP);
    Some(WindowInfo { id, session_id, index, name, panes, active })
}

/// Longest name accepted by [`validate_session_name`] / [`validate_window_name`].
pub const NAME_MAX: usize = 64;

/// Session names: `[A-Za-z0-9_-]`, 1..=64, not starting with `-` (the same set the ssh
/// command builder keeps, so an attach always targets the session that was created).
pub fn validate_session_name(name: &str) -> Result<(), String> {
    let ok = !name.is_empty()
        && name.chars().count() <= NAME_MAX
        && !name.starts_with('-')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'));
    if ok {
        Ok(())
    } else {
        Err(format!("invalid tmux session name '{}': use 1-{NAME_MAX} of A-Z a-z 0-9 - _", sanitize_display(name, 40)))
    }
}

/// Window names: letters, digits, space and `_ - . + = , /`, 1..=64, never starting with `-`.
/// No quote, `;`, `$`, backslash or control character can reach a tmux command line.
pub fn validate_window_name(name: &str) -> Result<(), String> {
    let ok = !name.trim().is_empty()
        && name.chars().count() <= NAME_MAX
        && !name.starts_with('-')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '_' | '-' | '.' | '+' | '=' | ',' | '/'));
    if ok {
        Ok(())
    } else {
        Err(format!(
            "invalid tmux window name '{}': use 1-{NAME_MAX} of letters digits space _ - . + = , /",
            sanitize_display(name, 40)
        ))
    }
}

/// `new-window` for a session (`None` = the attached one), optionally named.
pub fn new_window_cmd(session: Option<&str>, name: Option<&str>) -> String {
    let mut c = String::from("new-window");
    if let Some(n) = name {
        c.push_str(&format!(" -n \"{n}\""));
    }
    if let Some(s) = session {
        c.push_str(&format!(" -t \"={s}:\""));
    }
    c
}

/// Single-quotes `cmd` for tmux's own `cmd-parse.y` lexer (where `\` inside `'...'` is literal,
/// so inner POSIX-escaped single quotes `'\''` can be wrapped without being rejected).
fn tmux_single_quote(cmd: &str) -> Result<String, String> {
    if cmd.chars().any(|c| c.is_control() || crate::links::is_hidden_char(c)) {
        return Err("remote tmux command contains control or invisible characters".to_string());
    }
    let mut out = String::with_capacity(cmd.len() + 2);
    out.push('\'');
    for ch in cmd.chars() {
        if ch == '\'' {
            out.push_str("'\\''");
        } else {
            out.push(ch);
        }
    }
    out.push('\'');
    Ok(out)
}

/// `new-window` running a pre-validated POSIX shell command string. Wraps `shell_cmd` in a single
/// tmux single-quoted token so both tmux 2.x and 3.x pass it verbatim to the remote shell.
pub fn new_window_with_command(
    session: Option<&str>,
    name: Option<&str>,
    shell_cmd: &str,
) -> Result<String, String> {
    if shell_cmd.is_empty() {
        return Err("empty remote tmux command".to_string());
    }
    if let Some(s) = session {
        validate_session_name(s)?;
    }
    if let Some(n) = name {
        validate_window_name(n)?;
    }
    let quoted = tmux_single_quote(shell_cmd)?;
    let mut c = new_window_cmd(session, name);
    c.push(' ');
    c.push_str(&quoted);
    Ok(c)
}

/// `new-session -d -s <name>` (detached; nothing is attached to it).
pub fn new_session_cmd(name: &str) -> String {
    format!("new-session -d -s \"{name}\"")
}

/// `kill-session -t =<name>` (exact match).
pub fn kill_session_cmd(name: &str) -> String {
    format!("kill-session -t \"={name}\"")
}

/// `kill-window -t @<id>`.
pub fn kill_window_cmd(window: usize) -> String {
    format!("kill-window -t @{window}")
}

/// `rename-session -t =<old> <new>`.
pub fn rename_session_cmd(old: &str, new: &str) -> String {
    format!("rename-session -t \"={old}\" \"{new}\"")
}

/// `rename-window -t @<id> <new>`.
pub fn rename_window_cmd(window: usize, new: &str) -> String {
    format!("rename-window -t @{window} \"{new}\"")
}

/// `select-window -t @<id>`.
pub fn select_window_cmd(window: usize) -> String {
    format!("select-window -t @{window}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_sessions_and_windows() {
        let s = parse_session_line("$3 2 1 my work").unwrap();
        assert_eq!((s.id, s.windows, s.attached, s.name.as_str()), (3, 2, 1, "my work"));
        let w = parse_window_line("$3 @7 1 1 2 vim edit").unwrap();
        assert_eq!((w.session_id, w.id, w.index, w.active, w.panes, w.name.as_str()), (3, 7, 1, true, 2, "vim edit"));
        assert!(parse_session_line("garbage").is_none());
        assert!(parse_window_line("$1 7 0 0 1 x").is_none());
    }

    #[test]
    fn remote_text_is_sanitised_and_capped() {
        let s = parse_session_line("$1 1 0 \x1b[31mred\x07").unwrap();
        assert!(!s.name.contains('\x1b') && !s.name.contains('\x07'));
        let long = "a".repeat(500);
        assert!(parse_session_line(&format!("$1 1 0 {long}")).unwrap().name.chars().count() <= NAME_CAP);
        let lines: Vec<String> = (0..500).map(|i| format!("$1 @{i} {i} 0 1 w")).collect();
        let mut inv = RemoteInventory::default();
        inv.apply_windows(&lines, 5);
        assert_eq!(inv.windows.len(), WINDOWS_CAP);
        assert_eq!(inv.refreshed_ms, Some(5));
    }

    #[test]
    fn windows_group_by_session_in_index_order() {
        let mut inv = RemoteInventory::default();
        inv.apply_windows(
            &["$1 @5 2 0 1 b".into(), "$1 @4 0 1 1 a".into(), "$2 @9 0 1 1 z".into()],
            0,
        );
        let names: Vec<&str> = inv.windows_of(1).iter().map(|w| w.name.as_str()).collect();
        assert_eq!(names, ["a", "b"]);
    }

    #[test]
    fn name_validation_blocks_command_injection() {
        assert!(validate_session_name("work-1_a").is_ok());
        for bad in ["", "-x", "a b", "a;b", "a\"b", "a:b", "a.b", "a\nb", &"x".repeat(65)] {
            assert!(validate_session_name(bad).is_err(), "{bad:?}");
        }
        assert!(validate_window_name("vim edit.rs").is_ok());
        for bad in ["", "  ", "-x", "a;b", "a\"b", "a$b", "a\\b", "a\nb", "a'b"] {
            assert!(validate_window_name(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn commands_are_exact() {
        assert_eq!(new_window_cmd(None, None), "new-window");
        assert_eq!(new_window_cmd(Some("s1"), Some("logs")), "new-window -n \"logs\" -t \"=s1:\"");
        assert_eq!(
            new_window_with_command(Some("s1"), Some("edit"), "'vim' '+3' '/etc/hosts'").unwrap(),
            "new-window -n \"edit\" -t \"=s1:\" ''\\''vim'\\'' '\\''+3'\\'' '\\''/etc/hosts'\\'''"
        );
        assert!(new_window_with_command(None, None, "").is_err());
        assert!(new_window_with_command(None, None, "'vim' '/tmp/a\nb'").is_err());
        assert!(new_window_with_command(Some("bad;sess"), None, "'vim' '/etc/hosts'").is_err());
        assert_eq!(new_session_cmd("s2"), "new-session -d -s \"s2\"");
        assert_eq!(kill_window_cmd(4), "kill-window -t @4");
        assert_eq!(rename_session_cmd("a", "b"), "rename-session -t \"=a\" \"b\"");
    }
}
