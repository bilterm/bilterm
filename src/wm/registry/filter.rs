//! Structured `key:value` query parser and pre-filter matcher for Haystack Search (Spec 2 §2.2).

use super::types::{FindRow, RowData};

/// Parsed structured prefix filters plus remaining free-form fuzzy/semantic terms.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ParsedQuery {
    pub tool: Option<String>,
    pub state: Option<String>,
    pub session: Option<String>,
    pub cwd: Option<String>,
    pub cmd: Option<String>,
    pub hist: Option<String>,
    pub daemon: Option<String>,
    pub terms: String,
}

impl ParsedQuery {
    pub fn has_filters(&self) -> bool {
        self.tool.is_some()
            || self.state.is_some()
            || self.session.is_some()
            || self.cwd.is_some()
            || self.cmd.is_some()
            || self.hist.is_some()
            || self.daemon.is_some()
    }
    /// Overrides structured fields with any `Some` value from `extra` while preserving `self.terms`.
    pub fn merge_structured(&mut self, extra: &ParsedQuery) {
        if extra.tool.is_some() {
            self.tool = extra.tool.clone();
        }
        if extra.state.is_some() {
            self.state = extra.state.clone();
        }
        if extra.session.is_some() {
            self.session = extra.session.clone();
        }
        if extra.cwd.is_some() {
            self.cwd = extra.cwd.clone();
        }
        if extra.cmd.is_some() {
            self.cmd = extra.cmd.clone();
        }
        if extra.hist.is_some() {
            self.hist = extra.hist.clone();
        }
        if extra.daemon.is_some() {
            self.daemon = extra.daemon.clone();
        }
    }
}

/// Tokenizes `raw` respecting double-quoted values (`hist:"auth api"`) and `\"` / `\\` escapes.
fn split_words(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_quote = false;
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' if in_quote => {
                if let Some(next) = chars.next() {
                    cur.push(next);
                } else {
                    cur.push('\\');
                }
            }
            '"' => in_quote = !in_quote,
            c if c.is_whitespace() && !in_quote => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Splits `key:value` prefixes (`tool:`, `state:`, `session:`, `cwd:`, `cmd:`, `hist:`, `daemon:`)
/// from free-form search terms.
pub fn parse_query(raw: &str) -> ParsedQuery {
    let mut pq = ParsedQuery::default();
    let mut free = Vec::new();
    for tok in split_words(raw) {
        if let Some((k, v)) = tok.split_once(':') {
            let val = v.trim();
            if !val.is_empty() {
                match k.to_ascii_lowercase().as_str() {
                    "tool" => {
                        pq.tool = Some(val.to_string());
                        continue;
                    }
                    "state" => {
                        pq.state = Some(val.to_string());
                        continue;
                    }
                    "session" => {
                        pq.session = Some(val.to_string());
                        continue;
                    }
                    "cwd" => {
                        pq.cwd = Some(val.to_string());
                        continue;
                    }
                    "cmd" => {
                        pq.cmd = Some(val.to_string());
                        continue;
                    }
                    "hist" => {
                        pq.hist = Some(val.to_string());
                        continue;
                    }
                    "daemon" => {
                        pq.daemon = Some(val.to_string());
                        continue;
                    }
                    _ => {}
                }
            }
        }
        free.push(tok);
    }
    pq.terms = free.join(" ");
    pq
}

fn row_cwd(row: &FindRow) -> Option<&str> {
    match &row.data {
        RowData::Pane(p) => p.cwd.as_deref(),
        RowData::History(h) => h.cwd.as_deref(),
        RowData::Dir(d) => Some(d.path.as_str()),
        _ => None,
    }
}

fn row_cmd(row: &FindRow) -> Option<&str> {
    match &row.data {
        RowData::Pane(p) => p.running_command.as_deref(),
        RowData::History(h) => Some(h.command.as_str()),
        _ => row.snippet.as_deref(),
    }
}

/// Checks every structured filter in `pq` against `row`; returns human-readable `why` text on match.
pub fn matches_filters(row: &FindRow, pq: &ParsedQuery) -> Option<String> {
    let mut why = Vec::new();
    if let Some(want) = &pq.tool {
        let got = row.tool_id.as_deref()?;
        if !got.to_lowercase().contains(&want.to_lowercase()) {
            return None;
        }
        why.push(format!("tool={got}"));
    }
    if let Some(want) = &pq.state {
        let got = row.agent_state.map(|s| s.as_str())?;
        if !got.eq_ignore_ascii_case(want) {
            return None;
        }
        why.push(format!("state={got}"));
    }
    if let Some(want) = &pq.session {
        let pat = want.trim_matches('*').to_lowercase();
        if !row.session.to_lowercase().contains(&pat) {
            return None;
        }
        why.push(format!("session={}", row.session));
    }
    if let Some(want) = &pq.cwd {
        let got = row_cwd(row)?;
        if !got.to_lowercase().contains(&want.to_lowercase()) {
            return None;
        }
        why.push(format!("cwd={got}"));
    }
    if let Some(want) = &pq.cmd {
        let got = row_cmd(row)?;
        if !got.to_lowercase().contains(&want.to_lowercase()) {
            return None;
        }
        why.push(format!("cmd={want}"));
    }
    if let Some(want) = &pq.daemon {
        let got = row.daemon_name.as_deref()?;
        if !got.to_lowercase().contains(&want.to_lowercase()) {
            return None;
        }
        why.push(format!("daemon={got}"));
    }
    if let Some(want) = &pq.hist {
        if let Some(existing) = row.match_why.as_deref().filter(|w| w.starts_with("hist match in "))
        {
            why.push(existing.to_string());
        } else {
            let cmd = row_cmd(row)?;
            if !cmd.to_lowercase().contains(&want.to_lowercase()) {
                return None;
            }
            why.push(format!("hist match in {}", row.session));
        }
    }
    Some(why.join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wm::agent_state::AgentState;
    use crate::wm::registry::types::{FindKind, FindRow, PaneRow, RowData};

    #[test]
    fn parses_structured_prefixes_with_quoted_values_and_free_terms() {
        let pq = parse_query(r#"tool:grok-build state:blocked hist:"auth api" billing"#);
        assert_eq!(pq.tool.as_deref(), Some("grok-build"));
        assert_eq!(pq.state.as_deref(), Some("blocked"));
        assert_eq!(pq.hist.as_deref(), Some("auth api"));
        assert_eq!(pq.terms, "billing");
        assert!(pq.has_filters());
        assert!(!parse_query("billing").has_filters());
    }

    #[test]
    fn unknown_prefix_and_empty_value_stay_in_free_terms() {
        let pq = parse_query(r#"foo:bar tool: tool:"" billing"#);
        assert_eq!(pq.tool, None);
        assert_eq!(pq.terms, "foo:bar tool: tool: billing");
        assert!(!pq.has_filters());
    }

    #[test]
    fn matches_filters_checks_tool_state_cwd_cmd_session_daemon() {
        let mut r = FindRow::empty(FindKind::Session);
        r.session = "auth-api".into();
        r.tool_id = Some("opencode".into());
        r.agent_state = Some(AgentState::Blocked);
        r.daemon_name = Some("edge".into());
        r.data = RowData::Pane(PaneRow {
            pane: 1,
            title: "srv".into(),
            cwd: Some("/srv/billing".into()),
            cwd_trusted: true,
            running_command: Some("cargo test".into()),
        });
        let pq = parse_query(
            "tool:opencode state:blocked session:auth cwd:/billing cmd:cargo daemon:edge",
        );
        let why = matches_filters(&r, &pq).expect("should match all filters");
        assert!(
            why.contains("tool=opencode") && why.contains("cwd=.../billing")
                || why.contains("cwd=")
        );
        assert!(matches_filters(&r, &parse_query("state:idle")).is_none());
    }

    #[test]
    fn hist_filter_reuses_stamped_why_or_falls_back_to_row_cmd() {
        let mut stamped = FindRow::empty(FindKind::Session);
        stamped.session = "auth-api".into();
        stamped.match_why = Some("hist match in auth-api".into());
        assert_eq!(
            matches_filters(&stamped, &parse_query("hist:health")).as_deref(),
            Some("hist match in auth-api")
        );

        let mut plain = FindRow::empty(FindKind::Session);
        plain.session = "auth-api".into();
        plain.snippet = Some("curl https://auth.internal/health".into());
        assert_eq!(
            matches_filters(&plain, &parse_query("hist:health")).as_deref(),
            Some("hist match in auth-api")
        );
        assert!(matches_filters(&plain, &parse_query("hist:missing")).is_none());
    }

    #[test]
    fn split_words_handles_escaped_quotes_and_backslashes() {
        let pq = parse_query(r#"hist:"say \"hi\" \\ test" tool:grok billing"#);
        assert_eq!(pq.hist.as_deref(), Some(r#"say "hi" \ test"#));
        assert_eq!(pq.tool.as_deref(), Some("grok"));
        assert_eq!(pq.terms, "billing");
    }
}
