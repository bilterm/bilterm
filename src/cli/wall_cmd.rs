//! `bilterm wall`: send one message to every agent and terminal of the running bilterm.
//!
//! Lowers to `wall.send`, `wall.history` or `wall.cancel`, so the server's write gate applies.

use std::io::Read;

use super::{CliEnv, RpcCall, base_params, call, str_val, usage};
use crate::api::JsonValue;

const SCOPES: [(&str, &str); 3] = [("--agents", "agents"), ("--terminals", "terminals"), ("--session", "session")];
/// Standard input is read one byte past the message limit, so an oversized one is refused.
const READ_LIMIT: u64 = crate::wm::wall::MAX_TEXT_BYTES as u64 + 1;

/// Reads the message from `stdin` when the command line has none (or `-`).
pub fn with_stdin(args: &mut Vec<String>, stdin: &mut dyn Read) -> Result<(), String> {
    if args.first().map(String::as_str) != Some("wall") {
        return Ok(());
    }
    let rest = &args[1..];
    let other = |a: &String| matches!(a.as_str(), "--history" | "--cancel" | "--resend" | "--help");
    let has_text = rest.iter().any(|a| a != "-" && (a == "--" || !a.starts_with("--")));
    if has_text || rest.iter().any(other) {
        return Ok(());
    }
    let mut text = String::new();
    stdin.take(READ_LIMIT).read_to_string(&mut text).map_err(|e| format!("cannot read the message: {e}"))?;
    args.retain(|a| a != "-");
    args.push("--".to_string());
    args.push(text);
    Ok(())
}

fn number(args: &[String], flag: &str) -> Result<JsonValue, String> {
    match args {
        [n] => n.trim_start_matches('#').parse::<i64>().map(JsonValue::Number).map_err(|_| format!("{flag} needs a message number")),
        _ => Err(format!("{flag} needs a message number")),
    }
}

pub(super) fn parse_wall(args: &[String], env: &CliEnv) -> Result<RpcCall, String> {
    let mut scope = None;
    let mut words = args;
    while let Some((first, rest)) = words.split_first() {
        match first.as_str() {
            "--history" => {
                let query = rest.join(" ");
                return Ok(call("wall.history", base_params(env, vec![("query", str_val(&query))])));
            }
            "--cancel" => return Ok(call("wall.cancel", base_params(env, vec![("id", number(rest, "--cancel")?)]))),
            "--resend" => return Ok(call("wall.send", base_params(env, vec![("resend", number(rest, "--resend")?)]))),
            "--" => {
                words = rest;
                break;
            }
            flag if flag.starts_with("--") => {
                scope = Some(SCOPES.iter().find(|(f, _)| *f == flag).ok_or_else(|| format!("unknown option {flag}\n{}", usage()))?.1);
                words = rest;
            }
            _ => break,
        }
    }
    let text = words.join(" ");
    if text.trim().is_empty() {
        return Err("bilterm wall: the message is empty".to_string());
    }
    let mut entries = vec![("text", str_val(&text))];
    if let Some(s) = scope {
        entries.push(("scope", str_val(s)));
    }
    Ok(call("wall.send", base_params(env, entries)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(s: &[&str]) -> Vec<String> {
        s.iter().map(|a| (*a).to_string()).collect()
    }

    fn parse(s: &[&str]) -> Result<RpcCall, String> {
        crate::cli::parse(&argv(s), &CliEnv::default())
    }

    #[test]
    fn lowers_to_the_rpc_methods() {
        let c = parse(&["wall", "--agents", "save", "and", "stop"]).unwrap();
        assert_eq!((c.method.as_str(), c.params.to_json_string()), ("wall.send", r#"{"scope":"agents","text":"save and stop"}"#.into()));
        assert_eq!(parse(&["wall", "--history", "deploy"]).unwrap().method, "wall.history");
        assert_eq!(parse(&["wall", "--cancel", "#3"]).unwrap().params.to_json_string(), r#"{"id":3}"#);
        assert!(parse(&["wall", "--bogus", "x"]).is_err());
        assert!(parse(&["wall"]).is_err());
    }

    #[test]
    fn the_message_comes_from_stdin_when_not_given() {
        for start in [&["wall"][..], &["wall", "-"], &["wall", "--session"]] {
            let mut args = argv(start);
            with_stdin(&mut args, &mut "line one\n--two\n".as_bytes()).unwrap();
            let c = crate::cli::parse(&args, &CliEnv::default()).unwrap();
            assert_eq!(c.params.get("text").and_then(JsonValue::as_str), Some("line one\n--two\n"), "{start:?}");
        }
        let mut args = argv(&["wall", "hi"]);
        with_stdin(&mut args, &mut "ignored".as_bytes()).unwrap();
        assert_eq!(args, argv(&["wall", "hi"]));
    }
}
