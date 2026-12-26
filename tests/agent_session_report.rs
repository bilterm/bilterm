//! R4: `agent.session.report` (validation, precedence, MCP and `ctl` parity) and the installed
//! hook script run against a fake socket. Everything lives under temporary directories.

use bilterm::api::{AutomationControlPlane, JsonValue, parse_ctl_args};

const ID: &str = "dc065859-42e4-47a3-836f-cf1c890a6dfb";

fn json(s: &str) -> JsonValue {
    JsonValue::parse(s).unwrap()
}

fn report(cp: &mut AutomationControlPlane, params: &str) -> Result<JsonValue, String> {
    cp.dispatch_method("agent.session.report", &json(params))
}

#[test]
fn a_report_is_validated_and_touches_only_the_named_pane() {
    let mut cp = AutomationControlPlane::new_headless(24, 80);
    cp.dispatch_method("pane.split", &json("{}")).unwrap();
    let ids: Vec<_> = cp.wm.panes().keys().copied().collect();
    let (a, b) = (ids[0], ids[1]);
    for bad in [
        format!(r#"{{"pane":999,"agent":"claude","id":"{ID}"}}"#),
        format!(r#"{{"agent":"claude","id":"{ID}"}}"#),
        format!(r#"{{"pane":{a},"agent":"vim","id":"{ID}"}}"#),
        format!(r#"{{"pane":{a},"agent":"claude","id":"x; rm -rf ~"}}"#),
        format!(r#"{{"pane":{a},"agent":"claude","id":"--help-me-now"}}"#),
        format!(r#"{{"pane":{a},"agent":"claude","id":"{ID}","state":"owned"}}"#),
    ] {
        assert!(report(&mut cp, &bad).is_err(), "{bad}");
    }
    assert!(cp.wm.panes().values().all(|p| p.saved_agent().is_none()));
    let err = report(&mut cp, &format!(r#"{{"pane":{a},"agent":"claude","id":"{ID}","state":"ready"}}"#)).unwrap_err();
    assert!(err.contains("calling process"), "{err}");
    assert!(cp.wm.panes().values().all(|p| p.saved_agent().is_none()));
    let _ = (a, b);
}

#[test]
fn mcp_and_ctl_reach_the_same_method() {
    let mut cp = AutomationControlPlane::new_headless(24, 80);
    let pane = *cp.wm.panes().keys().next().unwrap();
    let line = format!(
        r#"{{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{{"name":"bilterm_agent_control","arguments":{{"action":"session_report","pane_id":{pane},"agent":"grok","id":"{ID}"}}}}}}"#
    );
    let resp = cp.handle_mcp_line(&line).unwrap();
    assert!(resp.contains("calling process"), "{resp}");
    let argv: Vec<String> = ["agent.session", "--pane", "3", "--agent", "claude", "--id", "12345678"].iter().map(ToString::to_string).collect();
    let (_, method, params) = parse_ctl_args(&argv, "unix:/x");
    assert_eq!(method, "agent.session.report");
    assert_eq!(params, json(r#"{"pane":3,"agent":"claude","id":"12345678"}"#));
}

#[cfg(unix)]
#[test]
fn the_installed_hook_reports_inside_bilterm_and_stays_quiet_outside() {
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixListener;
    use std::process::{Command, Stdio};

    let root = tempfile::Builder::new().prefix("bth").tempdir_in("/tmp").unwrap();
    let home = root.path();
    let bin = env!("CARGO_BIN_EXE_bilterm");
    let clean = |c: &mut Command| {
        c.env("HOME", home).env_remove("CLAUDE_CONFIG_DIR").env_remove("CODEX_HOME");
        for k in ["BILTERM_SOCKET", "BILTERM_PANE_ID", "BILTERM_DAEMON", "CODEX_THREAD_ID", "GROK_SESSION_ID"] {
            c.env_remove(k);
        }
    };
    for agent in ["claude", "agy"] {
        let mut c = Command::new(bin);
        clean(&mut c);
        let out = c.args(["integration", "install", agent]).output().unwrap();
        assert!(out.status.success(), "{out:?}");
    }
    let socket = home.join("s");
    let listener = UnixListener::bind(&socket).unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut line = String::new();
            BufReader::new(stream.try_clone().unwrap()).read_line(&mut line).unwrap();
            let _ = stream.write_all(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{}}\n");
            let _ = tx.send(line);
        }
    });
    let run = |script: &str, inside: bool, input: &str| {
        let mut c = Command::new("sh");
        clean(&mut c);
        if inside {
            c.env("BILTERM_SOCKET", &socket).env("BILTERM_PANE_ID", "7");
        }
        let mut child = c.arg(home.join(script)).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success(), "a hook never fails the agent: {out:?}");
        String::from_utf8(out.stdout).unwrap()
    };
    let claude = ".claude/hooks/bilterm-agent-state.sh";
    let wait = std::time::Duration::from_millis(500);

    let body = format!(r#"{{"hook_event_name":"SessionStart","session_id":"{ID}","transcript_path":"/secret/t.jsonl"}}"#);
    assert_eq!(run(claude, false, &body), "");
    assert!(rx.recv_timeout(wait).is_err(), "outside bilterm nothing is sent");
    run(claude, true, r#"{"session_id":"$(touch pwned); x"}"#);
    assert!(rx.recv_timeout(wait).is_err(), "a hostile id is dropped");
    assert!(!home.join("pwned").exists());

    assert_eq!(run(claude, true, &body), "");
    let req = json(&rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap());
    assert_eq!(req.get("method").and_then(JsonValue::as_str), Some("agent.session.report"));
    let Some(JsonValue::Object(mut params)) = req.get("params").cloned() else { panic!("{req:?}") };
    assert!(matches!(params.remove("pid"), Some(JsonValue::Number(n)) if n > 0), "the reporter names itself");
    assert_eq!(JsonValue::Object(params), json(&format!(r#"{{"pane":7,"agent":"claude","id":"{ID}"}}"#)), "no transcript data");

    let agy = ".gemini/config/hooks/bilterm-agent-state.sh";
    assert_eq!(run(agy, false, "{}"), "{}\n");
    assert_eq!(run(agy, true, &format!(r#"{{"conversationId":"{ID}"}}"#)), "{}\n");
    assert!(rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap().contains("\"agy\""));
}

/// Real PTY, real process tree: a program named `claude` in the foreground may report, one it
/// starts through its own shell may not.
#[cfg(target_os = "linux")]
#[test]
fn only_the_foreground_agent_of_a_real_pane_may_report() {
    use bilterm::wm::WindowManager;
    use std::time::{Duration, Instant};

    let root = tempfile::Builder::new().prefix("bta").tempdir_in("/tmp").unwrap();
    let dir = root.path();
    let claude = dir.join("claude");
    std::os::unix::fs::symlink("/bin/sh", &claude).unwrap();
    // The outer agent records itself, then runs a "tool shell" which runs a headless agent.
    std::fs::write(dir.join("outer"), format!("echo $$ > outer.pid\nsh -c '{} inner; true'\n", claude.display())).unwrap();
    std::fs::write(dir.join("inner"), "echo $$ > inner.pid\nsleep 30\n").unwrap();

    let mut wm = WindowManager::new_host(24, 80).expect("pane with a shell");
    let pane = wm.active_pane_id();
    let line = format!("cd {} && ./claude outer\n", dir.display());
    wm.panes_mut().get_mut(&pane).unwrap().write_to_pty(line.as_bytes()).unwrap();
    let pid = |name: &str, wm: &mut WindowManager| {
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            wm.poll_all_ptys();
            if let Some(p) = std::fs::read_to_string(dir.join(name)).ok().and_then(|t| t.trim().parse::<u32>().ok()) {
                return p;
            }
            assert!(Instant::now() < end, "no {name}");
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    let (outer, inner) = (pid("outer.pid", &mut wm), pid("inner.pid", &mut wm));
    assert!(wm.report_agent_session(pane, "claude", ID, None, Some(inner)).is_err(), "nested agent");
    assert!(wm.report_agent_session(pane, "claude", ID, None, Some(std::process::id())).is_err(), "outside the pane");
    // The activity probe runs once a second and records the agent it sees in the foreground,
    // so the pane may have a record by now. What a refused report must not do is store its id.
    let recorded = |wm: &WindowManager| wm.panes()[&pane].saved_agent().and_then(|a| a.session_id.clone());
    assert_ne!(recorded(&wm).as_deref(), Some(ID), "a refused report stores no id");
    wm.report_agent_session(pane, "claude", ID, None, Some(outer)).expect("the pane's own agent");
    assert_eq!(recorded(&wm).as_deref(), Some(ID), "the accepted report stores it");
}
