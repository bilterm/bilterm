//! `--on NAME|@tag` (SOS phase 3): the CLI only adds `"on"` to the params; the LOCAL bilterm
//! forwards the call, so ssh and the host links stay with it.

use std::io::Read;

use crate::api::JsonValue;
use crate::hosts::CallTarget;
use crate::speech::cli::parse_say_args;
use crate::speech::voice::MAX_TEXT_CHARS;

/// A usable `--on` value, or the reason it is not one.
pub fn check_target(value: &str) -> Result<String, String> {
    if value.starts_with('-') {
        return Err(format!("--on needs a host link name or @tag, not '{value}'"));
    }
    CallTarget::parse(value).map_err(|e| format!("invalid --on '{value}': {e}"))?;
    Ok(value.to_string())
}

/// Removes `--on X` / `--on=X` (before any `--`) from `args` (`bilterm ctl`).
pub fn take_on(args: &mut Vec<String>) -> Result<Option<String>, String> {
    let mut found = None;
    let mut i = 0;
    while i < args.len() && args[i] != "--" {
        let value = if args[i] == "--on" {
            args.remove(i);
            (i < args.len()).then(|| args.remove(i)).ok_or("--on needs a value")?
        } else if let Some(v) = args[i].strip_prefix("--on=") {
            let v = v.to_string();
            args.remove(i);
            v
        } else {
            i += 1;
            continue;
        };
        if found.replace(check_target(&value)?).is_some() {
            return Err("--on given twice".to_string());
        }
    }
    Ok(found)
}

/// Adds `"on": target` to the params object.
pub fn inject_on(params: &mut JsonValue, target: &str) -> Result<(), String> {
    let JsonValue::Object(map) = params else {
        return Err("--on needs JSON object params".to_string());
    };
    if map.insert("on".to_string(), JsonValue::String(target.to_string())).is_some() {
        return Err("--on: the params already contain 'on'".to_string());
    }
    Ok(())
}

/// `bilterm say --on X ...` speaks on another host, so it becomes `ctl speech.say JSON`.
/// `None` when there is no `--on` (the offline synthesizer handles it). `--on` is an option like
/// the others: it must come before the text.
pub fn say_as_ctl(args: &[String], stdin: &mut dyn Read) -> Result<Option<Vec<String>>, String> {
    let mut rest = args.to_vec();
    let mut i = 0;
    let mut on = None;
    while i < rest.len() && rest[i].starts_with('-') && rest[i] != "--" && rest[i].len() > 1 && rest[i].parse::<f64>().is_err() {
        if rest[i] == "--on" || rest[i].starts_with("--on=") {
            let mut one: Vec<String> = rest.drain(i..(i + if rest[i] == "--on" { 2 } else { 1 }).min(rest.len())).collect();
            if on.replace(take_on(&mut one)?.ok_or("--on needs a value")?).is_some() {
                return Err("--on given twice".to_string());
            }
            continue;
        }
        // Skip the value of the other options (`--voice V`).
        i += if matches!(rest[i].as_str(), "--voice" | "-v" | "--speed" | "-s" | "--pitch" | "-p" | "--wav" | "-w") { 2 } else { 1 };
    }
    let Some(on) = on else { return Ok(None) };
    let refs: Vec<&str> = rest.iter().map(String::as_str).collect();
    let say = parse_say_args(&refs)?;
    let mut text = say.text;
    if text == "-" {
        let mut buf = Vec::new();
        stdin.take((MAX_TEXT_CHARS * 4 + 1) as u64).read_to_end(&mut buf).map_err(|_| "cannot read stdin")?;
        text = String::from_utf8_lossy(&buf).into_owned();
    }
    if text.trim().is_empty() {
        return Err("no text given".to_string());
    }
    let mut params = vec![("text", JsonValue::String(text)), ("on", JsonValue::String(on))];
    if let Some(v) = say.voice {
        params.push(("voice", JsonValue::String(v)));
    }
    if let Some(v) = say.speed {
        params.push(("speed", JsonValue::Float(v)));
    }
    if let Some(v) = say.pitch {
        params.push(("pitch", JsonValue::Float(v)));
    }
    if let Some(v) = say.wav {
        params.push(("wav", JsonValue::String(v)));
    }
    Ok(Some(vec!["ctl".to_string(), "speech.say".to_string(), JsonValue::obj(params).to_json_string()]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::{parse, CliEnv};

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| (*s).to_string()).collect()
    }

    fn on_of(p: &JsonValue) -> Option<&str> {
        p.get("on").and_then(JsonValue::as_str)
    }

    #[test]
    fn ctl_takes_on_from_anywhere_before_dashes() {
        for args in [&["--on", "box", "pane.list"][..], &["pane.list", "--on=box"], &["127.0.0.1:1", "pane.list", "{}", "--on", "box"]] {
            let mut rest = v(args);
            let on = take_on(&mut rest).unwrap().unwrap();
            let (_, method, mut params) = crate::api::parse_ctl_args(&rest, "d:1");
            inject_on(&mut params, &on).unwrap();
            assert_eq!((method.as_str(), on_of(&params)), ("pane.list", Some("box")), "{args:?}");
        }
        let mut literal = v(&["m", "--", "--on", "x"]);
        assert_eq!(take_on(&mut literal).unwrap(), None);
        for bad in [&["--on"][..], &["--on", "a b"], &["--on="], &["--on", "--other"], &["--on", "@"], &["--on", "a", "--on", "b"]] {
            assert!(take_on(&mut v(bad)).is_err(), "{bad:?}");
        }
        assert!(inject_on(&mut JsonValue::Array(vec![]), "a").is_err());
        assert!(inject_on(&mut JsonValue::obj([("on", JsonValue::Bool(true))]), "a").is_err());
    }

    #[test]
    fn agent_and_pane_inject_on_and_others_refuse_it() {
        let env = CliEnv::default();
        for args in [&["agent", "list", "--on", "@gpu"][..], &["agent", "prompt", "p1", "hi", "--on=@gpu"], &["pane", "list", "--on", "@gpu"], &["pane", "send", "--on", "@gpu", "p1", "x"]] {
            assert_eq!(on_of(&parse(&v(args), &env).unwrap().params), Some("@gpu"), "{args:?}");
        }
        assert_eq!(on_of(&parse(&v(&["pane", "send", "p1", "--", "--on", "x"]), &env).unwrap().params), None);
        assert_eq!(on_of(&parse(&v(&["agent", "wait", "p1", "--on", "box"]), &env).unwrap().params), Some("box"));
        for bad in [
            &["pane", "list", "--on"][..],
            &["agent", "list", "--on", "a b"],
            &["pane", "list", "--on", "--enter"],
            &["agent", "wait", "p1", "--on", "@gpu"],
            &["workspace", "list", "--on", "box"],
            &["find", "--on", "box"],
        ] {
            assert!(parse(&v(bad), &env).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn say_with_on_becomes_a_speech_call() {
        let say = |a: &[&str]| say_as_ctl(&v(a), &mut "piped".as_bytes());
        assert_eq!(say(&["hello", "--on", "box"]).unwrap(), None, "after the text it is text");
        assert_eq!(say(&["--voice", "tron", "hi"]).unwrap(), None);
        let out = say(&["--voice", "tron", "--on", "@gpu", "-s", "1.5", "hi", "there"]).unwrap().unwrap();
        assert_eq!(&out[..2], ["ctl", "speech.say"]);
        let p = JsonValue::parse(&out[2]).unwrap();
        assert_eq!(on_of(&p), Some("@gpu"));
        assert_eq!(p.get("text").and_then(JsonValue::as_str), Some("hi there"));
        assert_eq!(p.get("voice").and_then(JsonValue::as_str), Some("tron"));
        assert_eq!(p.get("speed").and_then(JsonValue::as_f64), Some(1.5));
        assert!(say(&["--on=box", "-"]).unwrap().unwrap()[2].contains("piped"));
        for bad in [&["--on"][..], &["--on", "a b", "hi"], &["--on", "box"]] {
            assert!(say(bad).is_err(), "{bad:?}");
        }
    }
}
