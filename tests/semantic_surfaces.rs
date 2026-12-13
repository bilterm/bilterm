//! Semantic addressing (S2): colon, CLI, RPC and MCP return the same ranked result for one
//! fixture, ambiguity and no-match are reported, `go` focuses, and secret-looking command lines
//! are never read or echoed.

use bilterm::action::Action;
use bilterm::api::{AutomationControlPlane, JsonValue};
use bilterm::cli::{CliEnv, parse};
use bilterm::colon_command::parse_colon_command;
use bilterm::wm::SplitDirection;
use std::path::PathBuf;

/// Panes: a = "cargo build watch" in /w/bilterm, b = "claude code" agent, c = "notes",
/// d = "make build" (so `build` is ambiguous), e runs a secret-looking command.
fn plane() -> (AutomationControlPlane, [usize; 5]) {
    let mut plane = AutomationControlPlane::new_headless(24, 80);
    let a = plane.wm.active_pane_id();
    let mut ids = vec![a];
    for _ in 0..4 {
        ids.push(plane.wm.split_focused(SplitDirection::Vertical).unwrap());
    }
    let titles = [
        "cargo build watch",
        "claude code",
        "notes",
        "make build",
        "scratch",
    ];
    for (id, t) in ids.iter().zip(titles) {
        plane.wm.pane_mut(*id).unwrap().set_title(t);
    }
    plane
        .wm
        .pane_mut(ids[0])
        .unwrap()
        .set_tracked_cwd(Some(PathBuf::from("/w/bilterm")));
    plane
        .wm
        .pane_mut(ids[4])
        .unwrap()
        .prompt_mut()
        .running_command = Some("deploy --password=hunter2 zebrafish".to_string());
    (plane, [ids[0], ids[1], ids[2], ids[3], ids[4]])
}

fn colon(plane: &mut AutomationControlPlane, cmd: &str) -> JsonValue {
    let action = parse_colon_command(cmd).unwrap().unwrap();
    plane.wm.apply(action).unwrap();
    JsonValue::parse(&plane.wm.take_command_data().unwrap_or_default()).unwrap()
}

fn rpc(plane: &mut AutomationControlPlane, json: &str) -> Result<JsonValue, String> {
    plane.dispatch_method("sem.resolve", &JsonValue::parse(json).unwrap())
}

fn mcp(plane: &mut AutomationControlPlane, args: &str) -> JsonValue {
    let line = format!(
        r#"{{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{{"name":"bilterm_sem_resolve","arguments":{args}}}}}"#
    );
    let resp = JsonValue::parse(&plane.handle_mcp_line(&line).expect("response")).unwrap();
    let text = resp
        .get("result")
        .and_then(|r| r.get("content"))
        .and_then(JsonValue::as_array)
        .and_then(|c| c.first())
        .and_then(|c| c.get("text"))
        .and_then(JsonValue::as_str)
        .unwrap_or_else(|| panic!("{resp:?}"))
        .to_string();
    JsonValue::parse(&text).unwrap_or_else(|| panic!("not json: {text}"))
}

fn cli(plane: &mut AutomationControlPlane, args: &[&str]) -> JsonValue {
    let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
    let call = parse(&args, &CliEnv::default()).unwrap();
    assert_eq!(call.method, "sem.resolve");
    plane.dispatch_method(&call.method, &call.params).unwrap()
}

fn ids(v: &JsonValue) -> Vec<i64> {
    v.get("rows")
        .and_then(JsonValue::as_array)
        .unwrap()
        .iter()
        .filter_map(|r| r.get("pane").and_then(JsonValue::as_i64))
        .collect()
}

fn outcome(v: &JsonValue) -> &str {
    v.get("outcome").and_then(JsonValue::as_str).unwrap()
}

#[test]
fn colon_cli_rpc_and_mcp_return_the_same_ranked_result() {
    let (mut p, _) = plane();
    for phrase in ["build", "claud", "bilterm", "zzzzqx"] {
        let c = colon(&mut p, &format!(":sem resolve @{phrase}"));
        let r = rpc(&mut p, &format!(r#"{{"phrase":"@{phrase}"}}"#)).unwrap();
        let m = mcp(&mut p, &format!(r#"{{"phrase":"@{phrase}"}}"#));
        let l = cli(&mut p, &["sem", "resolve", &format!("@{phrase}"), "--json"]);
        assert_eq!(c, r, "colon vs rpc for {phrase}");
        assert_eq!(c, m, "colon vs mcp for {phrase}");
        assert_eq!(c, l, "colon vs cli for {phrase}");
    }
    let c = colon(&mut p, ":sem explain @claud");
    assert_eq!(c, cli(&mut p, &["sem", "explain", "claud"]));
    assert_eq!(c, mcp(&mut p, r#"{"phrase":"claud","mode":"explain"}"#));
    assert!(c.get("tokens").is_some());
    assert!(
        c.get("rows").and_then(JsonValue::as_array).unwrap()[0]
            .get("facts")
            .is_some()
    );
}

#[test]
fn unique_ambiguous_and_none() {
    let (mut p, [a, b, _c, d, _e]) = plane();
    let v = colon(&mut p, ":sem resolve @claude");
    assert_eq!(outcome(&v), "unique");
    assert_eq!(ids(&v)[0], b as i64);
    let v = colon(&mut p, ":sem resolve @build");
    assert_eq!(outcome(&v), "ambiguous");
    let got = ids(&v);
    assert!(
        got.contains(&(a as i64)) && got.contains(&(d as i64)),
        "{got:?}"
    );
    let v = colon(&mut p, ":sem resolve @zzzzqx");
    assert_eq!(outcome(&v), "none");
    assert!(ids(&v).is_empty());
    assert!(rpc(&mut p, r#"{"phrase":"  @ "}"#).is_err());
    assert!(rpc(&mut p, "{}").is_err());
}

#[test]
fn cwd_segments_and_misspelling_resolve() {
    let (mut p, [a, ..]) = plane();
    assert_eq!(ids(&colon(&mut p, ":sem resolve @bilterm"))[0], a as i64);
    assert_eq!(
        ids(&colon(&mut p, ":sem resolve @biltrem"))[0],
        a as i64,
        "edit distance tolerates a transposition"
    );
}

#[test]
fn go_focuses_unique_and_top_hit_of_ambiguous_and_errors_on_none() {
    let (mut p, [a, b, ..]) = plane();
    let v = colon(&mut p, ":go @claude");
    assert_eq!(v.get("focused").and_then(JsonValue::as_i64), Some(b as i64));
    assert_eq!(p.wm.active_pane_id(), b);
    let v = rpc(&mut p, r#"{"phrase":"build","mode":"go"}"#).unwrap();
    assert_eq!(outcome(&v), "ambiguous");
    let top = ids(&v)[0] as usize;
    assert_eq!(p.wm.active_pane_id(), top);
    assert!(top == a || top != b);
    let status =
        p.wm.active_pane()
            .status_message()
            .unwrap_or_default()
            .to_string();
    assert!(
        status.contains("ambiguous") && status.contains(&format!("#{top}")),
        "{status}"
    );
    let before = p.wm.active_pane_id();
    assert!(rpc(&mut p, r#"{"phrase":"zzzzqx","mode":"go"}"#).is_err());
    assert_eq!(p.wm.active_pane_id(), before);
}

#[test]
fn secret_looking_command_lines_are_never_read_or_echoed() {
    let (mut p, [.., e]) = plane();
    for q in ["hunter2", "zebrafish", "deploy"] {
        let v = colon(&mut p, &format!(":sem explain @{q}"));
        assert!(
            !ids(&v).contains(&(e as i64)),
            "{q}: secret command line matched"
        );
        if q != "hunter2" {
            assert!(
                !v.to_json_string().contains("hunter2"),
                "{q}: secret echoed"
            );
        }
    }
}

#[test]
fn colon_forms_round_trip_and_cli_errors() {
    for cmd in [
        ":sem resolve @build",
        ":sem explain @claude bilterm",
        ":go @tests",
    ] {
        let a = parse_colon_command(cmd).unwrap().unwrap();
        assert!(matches!(a, Action::Semantic(_)));
        assert_eq!(
            parse_colon_command(&a.colon_form_or_summary())
                .unwrap()
                .unwrap(),
            a
        );
    }
    for bad in [
        &["sem"][..],
        &["sem", "bogus", "x"],
        &["sem", "resolve"],
        &["sem", "resolve", "@"],
    ] {
        let args: Vec<String> = bad.iter().map(|s| s.to_string()).collect();
        assert!(parse(&args, &CliEnv::default()).is_err(), "{bad:?}");
    }
}

#[test]
fn explain_facts_limit_argv_and_cwd_and_status_lists_candidates() {
    let (mut p, [a, ..]) = plane();
    let v = colon(&mut p, ":sem explain @bilterm");
    let row = &v.get("rows").and_then(JsonValue::as_array).unwrap()[0];
    let facts = row.get("facts").unwrap();
    assert!(facts.get("argv").is_none());
    assert!(facts.get("argv0").is_some());
    assert!(
        facts
            .get("cwd")
            .and_then(JsonValue::as_array)
            .unwrap()
            .len()
            <= 2
    );
    let _ = colon(&mut p, ":sem resolve @build");
    let status =
        p.wm.pane(p.wm.active_pane_id())
            .unwrap()
            .status_message()
            .unwrap_or_default()
            .to_string();
    assert!(status.contains("#") && status.contains("build"), "{status}");
    let _ = a;
}

#[test]
fn json_flag_is_sem_only_and_double_dash_protects_phrases() {
    let env = CliEnv::default();
    let v = |a: &[&str]| parse(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>(), &env);
    assert!(v(&["sem", "resolve", "build", "--json"]).is_ok());
    assert!(v(&["pane", "send", "--json"]).is_err());
    assert!(v(&["sem", "resolve", "@a", "--b"]).is_err());
    assert!(v(&["sem", "resolve", "--", "@a", "--b"]).is_ok());
}
