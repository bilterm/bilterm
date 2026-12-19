//! Integration, lifecycle, callback, watch, and `UNI-R01` surface-parity tests for `iwq-dispatch`.

mod common;

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::{OnceLock, mpsc};
use std::time::{Duration, Instant};

use bilterm::action::Action;
use bilterm::api::http_web::api_route;
use bilterm::api::{
    AutomationControlPlane, AutomationEvent, JsonValue, RpcRequest,
};
use bilterm::cli::{CliEnv, parse};
use bilterm::colon_command::parse_colon_command;
use bilterm::wm::agent_state::AgentState;
use bilterm::wm::dispatch::{
    DispatchBatchSpec, DispatchJobSpec, DispatchKind, DispatchOp, DispatchPlacement, DispatchState,
    OnDoneSpec,
};
use bilterm::wm::{WindowManager, WorkspaceLayoutMode};

/// Points process runtime/config/state dirs at one throwaway private directory (never leaks into
/// the host `$XDG_RUNTIME_DIR/bilterm`).
fn isolate() -> PathBuf {
    static ROOT: OnceLock<PathBuf> = OnceLock::new();
    ROOT.get_or_init(|| {
        let root = common::short_root().join(format!(
            "btds-{}-{}",
            std::process::id(),
            bilterm::secure_fs::unique_suffix()
        ));
        for sub in ["home", "rt", "state", "config", "data"] {
            bilterm::secure_fs::create_private_dir_all(&root.join(sub)).unwrap();
        }
        // SAFETY: runs once via OnceLock before any plane/pane in this test binary touches env.
        unsafe {
            std::env::set_var("XDG_RUNTIME_DIR", root.join("rt"));
            std::env::set_var("BILTERM_RUNTIME_DIR", root.join("rt"));
            std::env::set_var("XDG_STATE_HOME", root.join("state"));
            std::env::set_var("XDG_CONFIG_HOME", root.join("config"));
            std::env::set_var("XDG_DATA_HOME", root.join("data"));
            std::env::set_var("HOME", root.join("home"));
            std::env::set_var("USERPROFILE", root.join("home"));
        }
        root
    })
    .clone()
}

fn plane() -> AutomationControlPlane {
    isolate();
    let mut cp = AutomationControlPlane::new_headless(24, 80);
    cp.wm.config_mut().tray.enabled = Some(true);
    cp
}

fn spawn_loopback_mock(response_body: &'static [u8]) -> (String, mpsc::Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback mock");
    let addr = listener.local_addr().expect("mock local_addr");
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let Ok((mut sock, _)) = listener.accept() else {
            return;
        };
        let _ = sock.set_read_timeout(Some(Duration::from_secs(5)));
        let _ = sock.set_write_timeout(Some(Duration::from_secs(5)));
        let mut raw = Vec::new();
        let mut buf = [0u8; 2048];
        let mut expected_len: Option<usize> = None;
        loop {
            match sock.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    raw.extend_from_slice(&buf[..n]);
                    if expected_len.is_none()
                        && let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n")
                    {
                        let head = String::from_utf8_lossy(&raw[..pos]);
                        let cl = head
                            .lines()
                            .find_map(|l| {
                                let (k, v) = l.split_once(':')?;
                                k.eq_ignore_ascii_case("content-length")
                                    .then(|| v.trim().parse::<usize>().ok())?
                            })
                            .unwrap_or(0);
                        expected_len = Some(pos + 4 + cl);
                    }
                    if expected_len.is_some_and(|need| raw.len() >= need) {
                        break;
                    }
                }
                Err(ref e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            response_body.len()
        );
        let _ = sock.write_all(resp.as_bytes());
        let _ = sock.write_all(response_body);
        let _ = sock.flush();
        let _ = tx.send(String::from_utf8_lossy(&raw).into_owned());
    });
    (format!("http://{addr}"), rx)
}

#[cfg(unix)]
fn assert_mode_0600(path: &std::path::Path) {
    use std::os::unix::fs::PermissionsExt;
    let mode = std::fs::metadata(path).expect("stat status file").permissions().mode() & 0o777;
    assert_eq!(mode, 0o600, "expected 0600 on {}", path.display());
}

#[cfg(not(unix))]
fn assert_mode_0600(_path: &std::path::Path) {}

#[test]
fn spawn_and_batch_cover_all_placements_and_named_session() {
    let root = isolate();
    let mut cp = plane();
    let orig_session = cp.wm.config().history_session.clone();

    let h = cp
        .dispatch_method(
            "pane.spawn",
            &JsonValue::parse(r#"{"job_id":"int-h","kind":"build","placement":"split_h","title":"Split H","command":"echo h"}"#)
                .unwrap(),
        )
        .unwrap();
    assert_eq!(h.get("placement").and_then(JsonValue::as_str), Some("split_h"));
    assert_eq!(h.get("state").and_then(JsonValue::as_str), Some("running"));
    let h_status = PathBuf::from(h.get("status_path").and_then(JsonValue::as_str).unwrap());
    assert!(h_status.starts_with(&root), "status path escaped isolated root: {}", h_status.display());

    let v = cp
        .dispatch_method(
            "pane.spawn",
            &JsonValue::parse(r#"{"job_id":"int-v","kind":"build","placement":"split_v","command":"echo v"}"#)
                .unwrap(),
        )
        .unwrap();
    assert_eq!(v.get("placement").and_then(JsonValue::as_str), Some("split_v"));

    let batch = cp
        .dispatch_method(
            "dispatch.batch",
            &JsonValue::parse(
                r#"{
                    "version": 1,
                    "batch_id": "int-placements",
                    "jobs": [
                        {"job_id":"int-tab","kind":"build","placement":"tab","command":"echo tab"},
                        {"job_id":"int-flt","kind":"build","placement":"float","title":"Float Win"},
                        {"job_id":"int-min","kind":"build","placement":"minimized"},
                        {"job_id":"int-sess","kind":"build","session":"ci-work","placement":"split_v","focus":false,"command":"echo s"}
                    ]
                }"#,
            )
            .unwrap(),
        )
        .unwrap();
    assert_eq!(batch.get("batch_id").and_then(JsonValue::as_str), Some("int-placements"));
    assert_eq!(batch.get("jobs").and_then(JsonValue::as_array).map(<[JsonValue]>::len), Some(4));
    assert_eq!(batch.get("errors").and_then(JsonValue::as_array).map(<[JsonValue]>::len), Some(0));

    assert_eq!(cp.wm.config().history_session, orig_session, "focus:false restores original session");
    assert_eq!(cp.wm.layout_mode(), WorkspaceLayoutMode::Tabbed);
    let flt_id = cp.wm.dispatch_job("int-flt").unwrap().pane_id;
    let min_id = cp.wm.dispatch_job("int-min").unwrap().pane_id;
    let sess_id = cp.wm.dispatch_job("int-sess").unwrap().pane_id;
    assert!(cp.wm.is_floated(flt_id));
    assert_eq!(cp.wm.pane(flt_id).unwrap().title(), "Float Win");
    assert!(cp.wm.is_minimized(min_id));

    cp.wm.switch_or_create_session("ci-work").unwrap();
    assert!(cp.wm.pane(sess_id).is_some(), "named session ci-work must contain its dispatched pane");
    cp.wm.switch_or_create_session(&orig_session).unwrap();

    // Also accept raw TOML batch spec.
    let toml_batch = cp
        .dispatch_method(
            "dispatch.batch",
            &JsonValue::obj([(
                "spec",
                JsonValue::String(
                    "version = 1\n[[jobs]]\njob_id = \"int-toml\"\nkind = \"build\"\nplacement = \"split_h\"\n"
                        .to_string(),
                ),
            )]),
        )
        .unwrap();
    assert_eq!(toml_batch.get("jobs").and_then(JsonValue::as_array).map(<[JsonValue]>::len), Some(1));
}

#[test]
fn no_host_ptys_daemon_refuses_spawn_batch_colon_and_signal_cancel() {
    isolate();
    let mut cp = AutomationControlPlane::new_headless(24, 80).with_no_pty_daemon("model");

    let spawn_err = cp
        .dispatch_method(
            "pane.spawn",
            &JsonValue::parse(r#"{"job_id":"np-1","kind":"build","command":"echo hi"}"#).unwrap(),
        )
        .unwrap_err();
    assert!(spawn_err.starts_with("no_host_ptys:"), "{spawn_err}");

    let batch_err = cp
        .dispatch_method(
            "dispatch.batch",
            &JsonValue::parse(r#"{"version":1,"jobs":[{"job_id":"np-2","kind":"build"}]}"#).unwrap(),
        )
        .unwrap_err();
    assert!(batch_err.starts_with("no_host_ptys:"), "{batch_err}");

    let colon_err = cp
        .dispatch_method(
            "wm.command",
            &JsonValue::obj([(
                "command",
                JsonValue::String(r#":dispatch spawn {"job_id":"np-3","kind":"build"}"#.into()),
            )]),
        )
        .unwrap_err();
    assert!(colon_err.starts_with("no_host_ptys:"), "{colon_err}");

    let sig_err = cp
        .dispatch_method(
            "dispatch.cancel",
            &JsonValue::obj([
                ("job_id", JsonValue::String("np-1".into())),
                ("signal_only", JsonValue::Bool(true)),
            ]),
        )
        .unwrap_err();
    assert!(sig_err.starts_with("no_host_ptys:"), "{sig_err}");

    let list = cp
        .dispatch_method("dispatch.list", &JsonValue::obj([] as [(&str, JsonValue); 0]))
        .unwrap();
    assert_eq!(list.get("jobs").and_then(JsonValue::as_array).map(<[JsonValue]>::len), Some(0));

    let cancel_err = cp
        .dispatch_method(
            "dispatch.cancel",
            &JsonValue::obj([("job_id", JsonValue::String("missing".into()))]),
        )
        .unwrap_err();
    assert!(cancel_err.contains("unknown dispatch job"), "{cancel_err}");
}

#[test]
fn osc133_completion_writes_0600_status_emits_event_posts_webhook_and_gates_hook() {
    let root = isolate();
    let (base_url, rx) = spawn_loopback_mock(b"ok");
    let webhook_url = format!("{base_url}/iwq/done");
    let mut cp = plane();

    let hook_marker = root.join("hook-ran.txt");
    let hook_cmd = format!(
        "printf '%s|%s|%s|%s' \"$BILTERM_JOB_ID\" \"$BILTERM_STATE\" \"$BILTERM_EXIT_CODE\" \"$BILTERM_STATUS_FILE\" > '{}'",
        hook_marker.display()
    );

    // Default allow_dispatch_hooks == false refuses on_done.hook.
    let refused = cp.wm.dispatch_apply(DispatchOp::Spawn(Box::new(DispatchJobSpec {
        job_id: "int-hook-off".into(),
        on_done: Some(OnDoneSpec {
            webhook: None,
            hook: Some(hook_cmd.clone()),
        }),
        ..DispatchJobSpec::default_build("int-hook-off")
    })));
    assert!(refused.unwrap_err().contains("allow_dispatch_hooks"));
    assert!(!hook_marker.exists());

    // Build job with loopback webhook completes on OSC 133;D.
    cp.wm
        .dispatch_apply(DispatchOp::Spawn(Box::new(DispatchJobSpec {
            job_id: "int-osc".into(),
            status_file: Some("osc-build.json".into()),
            command: Some("false".into()),
            on_done: Some(OnDoneSpec {
                webhook: Some(webhook_url),
                hook: None,
            }),
            ..DispatchJobSpec::default_build("int-osc")
        })))
        .unwrap();
    let osc_pane = cp.wm.dispatch_job("int-osc").unwrap().pane_id;
    let osc_status = cp.wm.dispatch_job("int-osc").unwrap().status_path.clone();

    cp.wm.pane_mut(osc_pane).unwrap().process_pty_output(b"\x1b]133;C\x07");
    assert!(cp.wm.poll_dispatch_completions().is_empty());

    cp.wm.pane_mut(osc_pane).unwrap().process_pty_output(b"\x1b]133;D;7\x07");
    let polled = cp
        .dispatch_method(
            "events.poll",
            &JsonValue::obj([("drain", JsonValue::Bool(true))]),
        )
        .unwrap();
    let evs = polled.get("events").and_then(JsonValue::as_array).expect("events array");
    assert!(
        evs.iter().any(|ev| {
            ev.get("type").and_then(JsonValue::as_str) == Some("dispatch_completed")
                && ev.get("job_id").and_then(JsonValue::as_str) == Some("int-osc")
                && ev.get("state").and_then(JsonValue::as_str) == Some("failed")
                && ev.get("exit_code").and_then(JsonValue::as_i64) == Some(7)
        }),
        "missing dispatch_completed event: {}",
        polled.to_json_string()
    );

    assert_eq!(cp.wm.dispatch_job("int-osc").unwrap().state, DispatchState::Failed);
    assert!(osc_status.starts_with(&root) && osc_status.is_file());
    assert_mode_0600(&osc_status);
    let status_json = JsonValue::parse(&std::fs::read_to_string(&osc_status).unwrap()).unwrap();
    assert_eq!(status_json.get("state").and_then(JsonValue::as_str), Some("failed"));
    assert_eq!(status_json.get("exit_code").and_then(JsonValue::as_i64), Some(7));

    let req = rx
        .recv_timeout(common::PROCESS_DEADLINE)
        .expect("webhook POST received");
    assert!(req.starts_with("POST /iwq/done HTTP/1.1"), "{req}");
    assert!(req.contains(r#""job_id":"int-osc""#), "{req}");
    assert!(req.contains(r#""state":"failed""#), "{req}");

    // Enabling allow_dispatch_hooks executes on_done.hook with BILTERM_* metadata env.
    cp.wm.config_mut().api.allow_dispatch_hooks = true;
    cp.wm
        .dispatch_apply(DispatchOp::Spawn(Box::new(DispatchJobSpec {
            job_id: "int-hook-on".into(),
            status_file: Some("hook-on.json".into()),
            command: Some("true".into()),
            on_done: Some(OnDoneSpec {
                webhook: None,
                hook: Some(hook_cmd),
            }),
            ..DispatchJobSpec::default_build("int-hook-on")
        })))
        .unwrap();
    let hook_pane = cp.wm.dispatch_job("int-hook-on").unwrap().pane_id;
    let hook_status = cp.wm.dispatch_job("int-hook-on").unwrap().status_path.clone();
    cp.wm.pane_mut(hook_pane).unwrap().process_pty_output(b"\x1b]133;C\x07");
    assert!(cp.wm.poll_dispatch_completions().is_empty());
    cp.wm.pane_mut(hook_pane).unwrap().process_pty_output(b"\x1b]133;D;0\x07");
    let events = cp.wm.poll_dispatch_completions();
    assert!(matches!(
        events.as_slice(),
        [AutomationEvent::DispatchCompleted { job_id, state, exit_code: Some(0), .. }]
        if job_id == "int-hook-on" && state == "succeeded"
    ));
    assert!(
        common::wait_until(common::PROCESS_DEADLINE, || {
            hook_marker.is_file()
                && std::fs::metadata(&hook_marker).is_ok_and(|m| m.len() > 0)
        }),
        "dispatch hook did not write marker file"
    );
    let hook_out = std::fs::read_to_string(&hook_marker).unwrap();
    assert_eq!(hook_out, format!("int-hook-on|succeeded|0|{}", hook_status.display()));
}

#[test]
fn agent_job_completes_on_working_to_idle_transition() {
    isolate();
    let mut wm = WindowManager::new_headless(24, 80);
    let orig_pane = wm.active_pane_id();
    let job = DispatchJobSpec {
        job_id: "int-agent".into(),
        kind: DispatchKind::Agent,
        agent: Some("claude".into()),
        prompt: Some("fix tests".into()),
        placement: DispatchPlacement::SplitH,
        focus: false,
        ..DispatchJobSpec::default_build("int-agent")
    };
    wm.dispatch_apply(DispatchOp::Spawn(Box::new(job))).unwrap();
    assert_eq!(wm.active_pane_id(), orig_pane);

    let pane_id = wm.dispatch_job("int-agent").unwrap().pane_id;
    let status_path = wm.dispatch_job("int-agent").unwrap().status_path.clone();
    assert_eq!(wm.prompt_queue().items(pane_id), vec!["fix tests"]);

    let now = Instant::now();
    wm.report_agent_state(pane_id, Some(AgentState::Working));
    wm.update_agent_states(now);
    assert!(wm.poll_dispatch_completions().is_empty());
    assert_eq!(wm.dispatch_job("int-agent").unwrap().state, DispatchState::Running);

    wm.report_agent_state(pane_id, Some(AgentState::Idle));
    wm.update_agent_states(now);
    let events = wm.poll_dispatch_completions();
    assert!(matches!(
        events.as_slice(),
        [AutomationEvent::DispatchCompleted { job_id, state, exit_code: None, .. }]
        if job_id == "int-agent" && state == "succeeded"
    ));
    assert_eq!(wm.dispatch_job("int-agent").unwrap().state, DispatchState::Succeeded);
    assert!(status_path.is_file());
    assert_mode_0600(&status_path);
}

#[tokio::test]
async fn uni_r01_parity_across_colon_cli_rpc_http_and_mcp() {
    isolate();
    // Colon parsing & WindowManager::apply lowering.
    let mut cp = plane();
    let colon_spawn = parse_colon_command(
        r#":dispatch spawn {"job_id":"par-col","kind":"build","placement":"split_h","command":"echo col"}"#,
    )
    .unwrap()
    .unwrap();
    assert!(matches!(colon_spawn, Action::Dispatch(DispatchOp::Spawn(_))));
    cp.wm.apply(colon_spawn).unwrap();
    assert_eq!(cp.wm.dispatch_job("par-col").unwrap().placement, DispatchPlacement::SplitH);
    assert_eq!(
        parse_colon_command(":dispatch list"),
        Some(Ok(Action::Dispatch(DispatchOp::List)))
    );
    assert_eq!(
        parse_colon_command(":dispatch status par-col"),
        Some(Ok(Action::Dispatch(DispatchOp::Status { job_id: "par-col".into() })))
    );
    assert_eq!(
        parse_colon_command(":dispatch cancel par-col --signal"),
        Some(Ok(Action::Dispatch(DispatchOp::Cancel {
            job_id: "par-col".into(),
            signal_only: true,
        })))
    );
    assert!(matches!(
        parse_colon_command(r#":dispatch batch {"version":1,"jobs":[{"job_id":"pb","kind":"build"}]}"#),
        Some(Ok(Action::Dispatch(DispatchOp::Batch(_))))
    ));

    // CLI lowering to identical RPC methods.
    let env = CliEnv::default();
    let v = |xs: &[&str]| xs.iter().map(|s| (*s).to_string()).collect::<Vec<_>>();
    assert_eq!(
        parse(&v(&["dispatch", "spawn", "--job-id", "par-cli", "--kind", "build", "--cmd", "echo cli"]), &env)
            .unwrap()
            .method,
        "pane.spawn"
    );
    assert_eq!(
        parse(&v(&["pane", "spawn", "--job-id", "par-pane", "--kind", "agent", "--agent", "claude"]), &env)
            .unwrap()
            .method,
        "pane.spawn"
    );
    let tmp_spec = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(tmp_spec.path(), r#"{"version":1,"jobs":[{"job_id":"par-run","kind":"build"}]}"#).unwrap();
    assert_eq!(
        parse(&v(&["dispatch", "run", tmp_spec.path().to_str().unwrap()]), &env).unwrap().method,
        "dispatch.batch"
    );
    assert_eq!(parse(&v(&["dispatch", "list"]), &env).unwrap().method, "dispatch.list");
    assert_eq!(parse(&v(&["dispatch", "status", "par-col"]), &env).unwrap().method, "dispatch.status");
    let cli_cancel = parse(&v(&["dispatch", "cancel", "par-col", "--signal"]), &env).unwrap();
    assert_eq!(cli_cancel.method, "dispatch.cancel");
    assert_eq!(cli_cancel.params.get("signal_only").and_then(JsonValue::as_bool), Some(true));

    // Direct RPC.
    let rpc_spawn = cp
        .dispatch_method(
            "pane.spawn",
            &JsonValue::parse(r#"{"job_id":"par-rpc","kind":"build"}"#).unwrap(),
        )
        .unwrap();
    assert_eq!(rpc_spawn.get("job_id").and_then(JsonValue::as_str), Some("par-rpc"));

    // MCP tool `bilterm_dispatch`.
    let tools = AutomationControlPlane::mcp_tools_list().to_json_string();
    assert!(tools.contains(r#""bilterm_dispatch""#));
    let mcp_spawn = cp
        .handle_mcp_line(
            r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"bilterm_dispatch","arguments":{"action":"spawn","job_id":"par-mcp","kind":"build"}}}"#,
        )
        .expect("mcp reply");
    assert!(mcp_spawn.contains(r#""isError":false"#) && mcp_spawn.contains("par-mcp"), "{mcp_spawn}");
    let mcp_list = cp
        .handle_mcp_line(
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"bilterm_dispatch","arguments":{"action":"list"}}}"#,
        )
        .expect("mcp list");
    assert!(mcp_list.contains("par-col") && mcp_list.contains("par-rpc") && mcp_list.contains("par-mcp"));

    // HTTP `/api/dispatch/*` backed by the same AutomationControlPlane.
    let (tx, mut rx) = tokio::sync::mpsc::channel::<RpcRequest>(16);
    let server = tokio::spawn(async move {
        while let Some(req) = rx.recv().await {
            let resp = cp.handle_jsonrpc_line(&req.line);
            let _ = req.reply.send(resp);
        }
    });
    let (code, body) = api_route(
        &tx,
        "POST",
        "/api/dispatch/spawn",
        br#"{"job_id":"par-http","kind":"build"}"#,
    )
    .await;
    assert_eq!(code, 200, "{body}");
    let (code, body) = api_route(
        &tx,
        "POST",
        "/api/dispatch/batch",
        b"version = 1\n[[jobs]]\njob_id = \"par-http-b\"\nkind = \"build\"\n",
    )
    .await;
    assert_eq!(code, 200, "{body}");
    let (code, body) = api_route(&tx, "GET", "/api/dispatch", &[]).await;
    assert_eq!(code, 200, "{body}");
    for id in ["par-col", "par-rpc", "par-mcp", "par-http", "par-http-b"] {
        assert!(body.contains(id), "GET /api/dispatch missing {id}: {body}");
    }
    let (code, body) = api_route(&tx, "GET", "/api/dispatch/par-http", &[]).await;
    assert_eq!(code, 200, "{body}");
    let (code, body) = api_route(&tx, "DELETE", "/api/dispatch/par-http?signal=true", &[]).await;
    assert_eq!(code, 200, "{body}");
    assert!(body.contains(r#""state":"cancelled""#), "{body}");
    assert_eq!(api_route(&tx, "GET", "/api/dispatch/no-such-job", &[]).await.0, 404);
    assert_eq!(api_route(&tx, "PATCH", "/api/dispatch/par-http", &[]).await.0, 405);
    drop(tx);
    let _ = server.await;
}

#[test]
fn templates_parse_and_shell_wrapper_posts_file_and_stdin_with_token() {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    for rel in [
        "scripts/dispatch/templates/build-and-agent.json",
        "scripts/dispatch/templates/build-and-agent.toml",
    ] {
        let raw = std::fs::read_to_string(manifest.join(rel)).unwrap();
        let batch = DispatchBatchSpec::parse_str(&raw).unwrap_or_else(|e| panic!("{rel}: {e}"));
        batch.validate(false).unwrap_or_else(|e| panic!("{rel}: {e}"));
        assert_eq!(batch.jobs.len(), 2);
    }

    #[cfg(unix)]
    {
        if !common::has_program("curl") {
            common::skip("curl not installed");
            return;
        }
        let env = common::IsolatedEnv::new();
        let token = "dispatch-wrapper-test-token";
        let token_file = env.token_file(token);
        let script = manifest.join("scripts/dispatch/bilterm-dispatch.sh");
        let spec_file = manifest.join("scripts/dispatch/templates/build-and-agent.json");

        // File mode via --http and --token-file.
        let (url, rx) = spawn_loopback_mock(br#"{"jsonrpc":"2.0","id":1,"result":{"jobs":[]}}"#);
        let mut cmd = std::process::Command::new("/bin/sh");
        env.apply(&mut cmd)
            .env_remove("http_proxy")
            .env_remove("HTTP_PROXY")
            .env_remove("https_proxy")
            .env_remove("HTTPS_PROXY")
            .env("NO_PROXY", "127.0.0.1,localhost,::1")
            .args([
                script.to_str().unwrap(),
                "--http",
                &url,
                "--token-file",
                token_file.to_str().unwrap(),
                "--file",
                spec_file.to_str().unwrap(),
            ]);
        let out = common::run_with_deadline(cmd, common::PROCESS_DEADLINE);
        assert!(out.status.success(), "stderr: {}", common::stderr_of(&out));
        let req = rx
            .recv_timeout(common::PROCESS_DEADLINE)
            .expect("mock received file POST");
        assert!(req.starts_with("POST /rpc HTTP/1.1"), "{req}");
        assert!(
            req.to_ascii_lowercase().contains(&format!("authorization: bearer {token}")),
            "missing bearer auth header: {req}"
        );
        assert!(req.contains("dispatch.batch") && req.contains("build-check"), "{req}");

        // Stdin mode via `-`.
        let (url2, rx2) = spawn_loopback_mock(br#"{"jsonrpc":"2.0","id":1,"result":{"jobs":[]}}"#);
        let mut child = std::process::Command::new("/bin/sh");
        env.apply(&mut child)
            .env_remove("http_proxy")
            .env_remove("HTTP_PROXY")
            .env_remove("https_proxy")
            .env_remove("HTTPS_PROXY")
            .env("NO_PROXY", "127.0.0.1,localhost,::1")
            .args([script.to_str().unwrap(), "--http", &url2, "-"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        let mut guard = common::KillOnDrop(child.spawn().unwrap());
        let mut out_pipe = guard.0.stdout.take().unwrap();
        let mut err_pipe = guard.0.stderr.take().unwrap();
        let out_t = std::thread::spawn(move || {
            let mut b = Vec::new();
            let _ = out_pipe.read_to_end(&mut b);
            b
        });
        let err_t = std::thread::spawn(move || {
            let mut b = Vec::new();
            let _ = err_pipe.read_to_end(&mut b);
            b
        });
        {
            let mut stdin = guard.0.stdin.take().unwrap();
            stdin
                .write_all(br#"{"version":1,"jobs":[{"job_id":"stdin-1","kind":"build"}]}"#)
                .unwrap();
        }
        let mut status = None;
        let finished = common::wait_until(common::PROCESS_DEADLINE, || {
            status = guard.0.try_wait().expect("poll stdin dispatch wrapper");
            status.is_some()
        });
        if !finished {
            let _ = guard.0.kill();
        }
        let status = status.unwrap_or_else(|| guard.0.wait().expect("reap stdin dispatch wrapper"));
        let stdout = out_t.join().unwrap_or_default();
        let stderr = err_t.join().unwrap_or_default();
        let out2 = std::process::Output {
            status,
            stdout,
            stderr,
        };
        assert!(finished, "stdin dispatch wrapper outlived deadline");
        assert!(out2.status.success(), "stderr: {}", common::stderr_of(&out2));
        let req2 = rx2
            .recv_timeout(common::PROCESS_DEADLINE)
            .expect("mock received stdin POST");
        assert!(req2.contains("dispatch.batch") && req2.contains("stdin-1"), "{req2}");
    }
}

#[cfg(unix)]
#[tokio::test]
async fn dispatch_watch_dir_once_dispatches_valid_specs_and_quarantines_invalid() {
    let env = common::IsolatedEnv::new();
    let sock = env.dir("runtime").join("dispatch-watch.sock");
    common::assert_sock_path_fits(&sock);
    let listener = tokio::net::UnixListener::bind(&sock).expect("bind unix rpc socket");
    let server = tokio::spawn(bilterm::api::serve_jsonrpc_unix(listener, plane(), None));

    // Mixed inbox: valid JSON + valid TOML + invalid schema -> exit 1, 2 done, 1 failed.
    let watch_dir = env.dir("watch-mixed");
    let inbox = watch_dir.join("inbox");
    std::fs::create_dir_all(&inbox).unwrap();
    std::fs::write(
        inbox.join("01-good.json"),
        r#"{"version":1,"jobs":[{"job_id":"w-json","kind":"build","command":"echo j"}]}"#,
    )
    .unwrap();
    std::fs::write(
        inbox.join("02-good.toml"),
        "version = 1\n[[jobs]]\njob_id = \"w-toml\"\nkind = \"build\"\n",
    )
    .unwrap();
    std::fs::write(inbox.join("03-bad.json"), r#"{"version":99,"jobs":[]}"#).unwrap();

    let mut watch_cmd = env.bilterm(&[
        "dispatch",
        "watch",
        "--dir",
        watch_dir.to_str().unwrap(),
        "--once",
    ]);
    watch_cmd.env("BILTERM_SOCKET", &sock);
    let watch_out = tokio::task::spawn_blocking(move || {
        common::run_with_deadline(watch_cmd, common::PROCESS_DEADLINE)
    })
    .await
    .unwrap();
    assert_eq!(
        watch_out.status.code(),
        Some(1),
        "stdout={} stderr={}",
        common::stdout_of(&watch_out),
        common::stderr_of(&watch_out)
    );
    assert!(watch_dir.join("done/01-good.json").is_file());
    assert!(watch_dir.join("done/02-good.toml").is_file());
    assert!(watch_dir.join("failed/03-bad.json").is_file());
    assert!(watch_dir.join("failed/03-bad.json.error.txt").is_file());

    // Clean inbox -> exit 0.
    let clean_dir = env.dir("watch-clean");
    let clean_inbox = clean_dir.join("inbox");
    std::fs::create_dir_all(&clean_inbox).unwrap();
    std::fs::write(
        clean_inbox.join("ok.json"),
        r#"{"version":1,"jobs":[{"job_id":"w-clean","kind":"build"}]}"#,
    )
    .unwrap();
    let mut clean_cmd = env.bilterm(&[
        "dispatch",
        "watch",
        "--dir",
        clean_dir.to_str().unwrap(),
        "--once",
    ]);
    clean_cmd.env("BILTERM_SOCKET", &sock);
    let clean_out = tokio::task::spawn_blocking(move || {
        common::run_with_deadline(clean_cmd, common::PROCESS_DEADLINE)
    })
    .await
    .unwrap();
    assert!(clean_out.status.success(), "stderr={}", common::stderr_of(&clean_out));
    assert!(clean_dir.join("done/ok.json").is_file());

    // Confirm all three dispatched jobs reached the server via `bilterm dispatch list`.
    let mut list_cmd = env.bilterm(&["dispatch", "list"]);
    list_cmd.env("BILTERM_SOCKET", &sock);
    let list_out = tokio::task::spawn_blocking(move || {
        common::run_with_deadline(list_cmd, common::PROCESS_DEADLINE)
    })
    .await
    .unwrap();
    assert!(list_out.status.success(), "stderr={}", common::stderr_of(&list_out));
    let stdout = common::stdout_of(&list_out);
    for id in ["w-json", "w-toml", "w-clean"] {
        assert!(stdout.contains(id), "dispatch list missing {id}: {stdout}");
    }

    server.abort();
}
