//! Parser for `:sem resolve|explain|go <phrase> [flags]` and `:go <phrase> [flags]` (semantic addressing, S2).
//! The phrase is everything after the verb (minus Haystack flags), so `:go @claude bilterm` keeps both words.

use super::ColonCommand;
use crate::action::Action;
use crate::wm::semantic::op::{SemOp, SemOptions, clean_phrase};

const USAGE: &str = "Usage: :sem resolve|explain|go [@phrase] [--tool ID] [--state ST] [--session S] [--cwd D] [--cmd C] [--hist Q] [--daemon NAME] [--no-parked] [--no-daemons] [--no-all-history] [--include-parked BOOL] [--include-daemons BOOL] [--include-all-history BOOL]  |  :go @phrase  |  :alias <name|clear>";

fn parse_bool(flag: &str, raw: &str) -> Result<bool, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" => Ok(true),
        "false" | "0" | "no" => Ok(false),
        _ => Err(format!("{flag} needs a boolean (true/false), got '{raw}'. {USAGE}")),
    }
}

/// Quote-aware tokenizer supporting `"..."` with `\"` and `\\` escapes.
fn tokenize_args(raw: &str) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_quote = false;
    let mut saw_quote = false;
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' if in_quote => {
                if let Some(next) = chars.next() {
                    cur.push(next);
                } else {
                    return Err(format!("trailing backslash in quoted value. {USAGE}"));
                }
            }
            '"' => {
                in_quote = !in_quote;
                saw_quote = true;
            }
            c if c.is_whitespace() && !in_quote => {
                if !cur.is_empty() || saw_quote {
                    out.push(std::mem::take(&mut cur));
                    saw_quote = false;
                }
            }
            c => cur.push(c),
        }
    }
    if in_quote {
        return Err(format!("unclosed quote. {USAGE}"));
    }
    if !cur.is_empty() || saw_quote {
        out.push(cur);
    }
    Ok(out)
}

fn next_value(it: &mut std::slice::Iter<'_, String>, flag: &str, inline: Option<&str>) -> Result<String, String> {
    if let Some(v) = inline {
        return Ok(v.to_string());
    }
    it.next()
        .cloned()
        .ok_or_else(|| format!("{flag} needs a value. {USAGE}"))
}

fn opt_nonempty(v: String) -> Option<String> {
    let t = v.trim();
    (!t.is_empty()).then(|| t.to_string())
}

/// `Some` for `:sem ...`, `:go ...`, and `:alias ...`; `None` for every other head.
pub(super) fn parse_semantic_colon_command(
    head: &str,
    parts: &[&str],
    rest: &str,
) -> Option<Result<ColonCommand, String>> {
    if head == "alias" {
        return Some(parse_alias(&parts[1..]));
    }
    let (mode, tail) = match head {
        "go" => ("go", rest.trim_start().strip_prefix("go")?.trim_start()),
        "sem" => {
            let after_sem = rest.trim_start().strip_prefix("sem")?.trim_start();
            let Some(m) = parts.get(1).copied().filter(|m| matches!(*m, "resolve" | "explain" | "go")) else {
                return Some(Err(USAGE.to_string()));
            };
            (m, after_sem.strip_prefix(m)?.trim_start())
        }
        _ => return None,
    };
    Some(parse_sem_body(mode, tail).map(Action::Semantic))
}

fn parse_sem_body(mode: &str, tail: &str) -> Result<SemOp, String> {
    let toks = tokenize_args(tail)?;
    let mut it = toks.iter();
    let mut words = Vec::new();
    let mut opts = SemOptions::default();
    let mut has_ext = false;
    let mut literal = false;

    while let Some(tok) = it.next() {
        if !literal && tok == "--" {
            literal = true;
            continue;
        }
        if !literal && tok.starts_with("--") {
            let (flag, inline) = match tok.split_once('=') {
                Some((f, v)) => (f, Some(v)),
                None => (tok.as_str(), None),
            };
            match flag {
                "--no-parked" => {
                    has_ext = true;
                    opts.include_parked = false;
                }
                "--no-daemons" => {
                    has_ext = true;
                    opts.include_daemons = false;
                }
                "--no-all-history" => {
                    has_ext = true;
                    opts.include_all_history = false;
                }
                "--include-parked" => {
                    has_ext = true;
                    let raw = next_value(&mut it, flag, inline)?;
                    opts.include_parked = parse_bool(flag, &raw)?;
                }
                "--include-daemons" => {
                    has_ext = true;
                    let raw = next_value(&mut it, flag, inline)?;
                    opts.include_daemons = parse_bool(flag, &raw)?;
                }
                "--include-all-history" => {
                    has_ext = true;
                    let raw = next_value(&mut it, flag, inline)?;
                    opts.include_all_history = parse_bool(flag, &raw)?;
                }
                "--tool" => {
                    has_ext = true;
                    opts.filter.tool = opt_nonempty(next_value(&mut it, flag, inline)?);
                }
                "--state" => {
                    has_ext = true;
                    opts.filter.state = opt_nonempty(next_value(&mut it, flag, inline)?);
                }
                "--session" => {
                    has_ext = true;
                    opts.filter.session = opt_nonempty(next_value(&mut it, flag, inline)?);
                }
                "--cwd" => {
                    has_ext = true;
                    opts.filter.cwd = opt_nonempty(next_value(&mut it, flag, inline)?);
                }
                "--cmd" => {
                    has_ext = true;
                    opts.filter.cmd = opt_nonempty(next_value(&mut it, flag, inline)?);
                }
                "--hist" => {
                    has_ext = true;
                    opts.filter.hist = opt_nonempty(next_value(&mut it, flag, inline)?);
                }
                "--daemon" => {
                    has_ext = true;
                    opts.filter.daemon = opt_nonempty(next_value(&mut it, flag, inline)?);
                }
                other => return Err(format!("unknown option '{other}'. {USAGE}")),
            }
            continue;
        }
        words.push(tok.as_str());
    }

    if !has_ext {
        return SemOp::new(mode, &words.join(" ")).map_err(|e| format!("{e}. {USAGE}"));
    }
    let phrase = if words.is_empty() && !opts.filter.is_empty() {
        String::new()
    } else {
        clean_phrase(&words.join(" ")).map_err(|e| format!("{e}. {USAGE}"))?
    };
    Ok(SemOp::ResolveExt {
        mode: mode.to_string(),
        phrase,
        opts: Box::new(opts),
    })
}

const ALIAS_USAGE: &str = "Usage: :alias <name>  |  :alias clear   (name: letters, digits, - and _, max 64)";

/// `:alias NAME|clear [--pane ID]`: alias of the active pane (or pane `ID`).
fn parse_alias(words: &[&str]) -> Result<ColonCommand, String> {
    let (name, pane) = match words {
        [n] => (*n, None),
        [n, "--pane", id] => (
            *n,
            Some(id.trim_start_matches('#').parse::<usize>().map_err(|_| ALIAS_USAGE.to_string())?),
        ),
        _ => return Err(ALIAS_USAGE.to_string()),
    };
    SemOp::alias(name, pane).map(Action::Semantic).map_err(|e| format!("{e}. {ALIAS_USAGE}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::colon_command::parse_colon_command;
    use crate::wm::semantic::op::SemFilter;

    #[test]
    fn parses_all_verbs_and_round_trips() {
        for (txt, op) in [
            (":sem resolve @build", SemOp::Resolve("build".into())),
            (
                ":sem explain @claude bilterm",
                SemOp::Explain("claude bilterm".into()),
            ),
            (":go @tests", SemOp::Go("tests".into())),
            (":sem go tests", SemOp::Go("tests".into())),
        ] {
            let a = parse_colon_command(txt).unwrap().unwrap();
            assert_eq!(a, Action::Semantic(op));
            assert_eq!(
                parse_colon_command(&a.colon_form_or_summary())
                    .unwrap()
                    .unwrap(),
                a
            );
        }
    }

    #[test]
    fn parses_haystack_flags_and_round_trips_resolve_ext() {
        let expected = SemOp::ResolveExt {
            mode: "resolve".to_string(),
            phrase: "auth".to_string(),
            opts: Box::new(SemOptions {
                include_parked: false,
                include_daemons: false,
                include_all_history: false,
                filter: SemFilter {
                    tool: Some("grok-build".into()),
                    state: Some("blocked".into()),
                    session: Some("auth-api".into()),
                    cwd: Some("/srv/auth".into()),
                    cmd: Some("cargo test".into()),
                    hist: Some("say \"hi\" \\ now".into()),
                    daemon: Some("edge".into()),
                },
            }),
        };
        let colon = expected.colon_form();
        let parsed = parse_colon_command(&colon).unwrap().unwrap();
        assert_eq!(parsed, Action::Semantic(expected));

        let with_include = parse_colon_command(
            ":sem resolve @auth --include-parked false --include-daemons=false --include-all-history true --tool opencode",
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            with_include,
            Action::Semantic(SemOp::ResolveExt {
                mode: "resolve".into(),
                phrase: "auth".into(),
                opts: Box::new(SemOptions {
                    include_parked: false,
                    include_daemons: false,
                    include_all_history: true,
                    filter: SemFilter {
                        tool: Some("opencode".into()),
                        ..Default::default()
                    },
                }),
            })
        );

        let filter_only = parse_colon_command(":sem resolve --tool grok-build")
            .unwrap()
            .unwrap();
        assert_eq!(
            parse_colon_command(&filter_only.colon_form_or_summary())
                .unwrap()
                .unwrap(),
            filter_only
        );
    }

    #[test]
    fn alias_forms_round_trip_and_reject_bad_names() {
        for (txt, name, pane) in [
            (":alias build", Some("build"), None),
            (":alias clear", None, None),
            (":alias my_box-2 --pane 3", Some("my_box-2"), Some(3)),
        ] {
            let a = parse_colon_command(txt).unwrap().unwrap();
            let op = SemOp::Alias { name: name.map(str::to_string), pane };
            assert_eq!(a, Action::Semantic(op));
            assert_eq!(parse_colon_command(&a.colon_form_or_summary()).unwrap().unwrap(), a);
        }
        for txt in [":alias", ":alias a b", ":alias ../x", ":alias a.b", ":alias \u{1b}[31m", ":alias x --pane z", ":alias CON"] {
            assert!(parse_colon_command(txt).unwrap().is_err(), "{txt}");
        }
        let long = format!(":alias {}", "a".repeat(65));
        assert!(parse_colon_command(&long).unwrap().is_err());
    }

    #[test]
    fn rejects_missing_verb_or_phrase() {
        for txt in [
            ":sem",
            ":sem bogus @x",
            ":sem resolve",
            ":sem resolve @",
            ":go",
            ":go @ ",
            ":sem resolve @auth --include-parked maybe",
            ":sem resolve @auth --tool",
            ":sem resolve @auth --hist \"unclosed",
        ] {
            assert!(parse_colon_command(txt).unwrap().is_err(), "{txt}");
        }
    }
}
