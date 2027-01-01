//! `LINK-05`: remote open-in-pane for `OriginKind::Ssh` and `OriginKind::TmuxLink`,
//! Copy/Insert-only for `AttachClient`/`RemoteDaemon`/`Other`, and thin `--remote` client rules.
//! No live `ssh`, `tmux`, or system opener is ever started.

use std::collections::VecDeque;
use std::io;
use std::sync::{Arc, Mutex};

use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::layout::Rect;

use bilterm::action::Action;
use bilterm::api::{AutomationControlPlane, JsonValue};
use bilterm::colon_command::parse_colon_command;
use bilterm::input::handle_wm_mouse_event;
use bilterm::links::OpenHow;
use bilterm::links::editor::{posix_shell_quote, remote_editor_command, remote_pager_command};
use bilterm::remote::RemoteHostProfile;
use bilterm::tmux::TmuxControlSubprocess;
use bilterm::tmux::link::{DriverPoll, LinkConnector, LinkDriver, LinkTarget, LinkTransport};
use bilterm::wm::WindowManager;
use bilterm::wm::link_menu::{LinkMenuItem, LinkMenuOp};
use bilterm::wm::pane_origin::OriginKind;
use bilterm::wm::url_open::UrlOpenTarget;

const W: u16 = 160;
const H: u16 = 35;

type Log = Arc<Mutex<Vec<String>>>;
type LineTx = tokio::sync::mpsc::UnboundedSender<String>;
type CmdRx = tokio::sync::mpsc::UnboundedReceiver<String>;

fn plane(write_gate: bool) -> (AutomationControlPlane, Log) {
    let mut plane = AutomationControlPlane::new_headless(H, W);
    let wm = &mut plane.wm;
    wm.config_mut().links.editor = "vim".into();
    wm.config_mut().links.pager = "less".into();
    wm.config_mut().api.allow_config_write = write_gate;
    wm.resize_all(Rect::new(0, 0, W, H)).unwrap();
    let log = Log::default();
    let sink = log.clone();
    wm.set_url_opener(Some(Box::new(move |r| {
        sink.lock().unwrap().push(format!("url:{}", r.url));
        Ok("ok".into())
    })));
    let sink = log.clone();
    wm.set_path_launcher(Some(Box::new(move |program, args| {
        sink.lock().unwrap().push(format!("path:{program} {args:?}"));
        Ok(())
    })));
    (plane, log)
}

fn find(wm: &WindowManager, needle: &str) -> (u16, u16) {
    let mut term = Terminal::new(TestBackend::new(W, H)).unwrap();
    term.draw(|f| f.render_widget(bilterm::ui::WorkspaceWidget::new(wm), f.area())).unwrap();
    let buf = term.backend().buffer();
    for y in 0..H {
        let line: String = (0..W).map(|x| buf[(x, y)].symbol().to_string()).collect();
        if let Some(byte) = line.find(needle) {
            return (line[..byte].chars().count() as u16, y);
        }
    }
    panic!("{needle:?} is not on screen");
}

fn right_click(wm: &mut WindowManager, needle: &str) {
    let (column, row) = find(wm, needle);
    let ev = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Right),
        column: column + 2,
        row,
        modifiers: KeyModifiers::NONE,
    };
    handle_wm_mouse_event(wm, ev, Rect::new(0, 0, W, H)).unwrap();
}

fn colon(wm: &mut WindowManager, cmd: &str) -> Result<(), String> {
    let action = parse_colon_command(cmd).expect("command").expect("parses");
    wm.apply(action).map(|_| ()).map_err(|e| e.to_string())
}

fn request(method: &str, params: JsonValue) -> String {
    JsonValue::obj(vec![
        ("jsonrpc", JsonValue::String("2.0".into())),
        ("id", JsonValue::Number(1)),
        ("method", JsonValue::String(method.into())),
        ("params", params),
    ])
    .to_json_string()
}

fn rpc(plane: &mut AutomationControlPlane, cmd: &str) -> Result<JsonValue, String> {
    let params = JsonValue::obj(vec![("command", JsonValue::String(cmd.into()))]);
    let reply = JsonValue::parse(&plane.handle_jsonrpc_line(&request("wm.command", params))).expect("json");
    match reply.get("error") {
        Some(e) => Err(e.get("message").and_then(JsonValue::as_str).unwrap_or_default().to_string()),
        None => Ok(reply.get("result").expect("result").clone()),
    }
}

fn argv(v: &JsonValue) -> Option<Vec<String>> {
    match v {
        JsonValue::Object(map) => match map.get("argv") {
            Some(JsonValue::Array(a)) => Some(a.iter().filter_map(|i| i.as_str().map(str::to_string)).collect()),
            _ => map.values().find_map(argv),
        },
        JsonValue::Array(a) => a.iter().find_map(argv),
        _ => None,
    }
}

fn command_argv(wm: &mut WindowManager) -> Vec<String> {
    let data = wm.take_command_data().expect("command data");
    argv(&JsonValue::parse(&data).expect("json")).expect("argv")
}

struct Quiet;
impl LinkDriver for Quiet {
    fn pump(&mut self) -> DriverPoll {
        DriverPoll::default()
    }
    fn write_raw(&mut self, _: &[u8]) -> io::Result<()> {
        Ok(())
    }
    fn resize(&mut self, _: u16, _: u16) {}
    fn kill(&mut self) {}
}

struct Remote {
    dest: String,
    session: String,
    tx: LineTx,
    rx: CmdRx,
}

impl Remote {
    fn feed(&self, line: &str) {
        self.tx.send(line.to_string()).unwrap();
    }

    fn cmds(&mut self) -> Vec<String> {
        let mut out = Vec::new();
        while let Ok(c) = self.rx.try_recv() {
            out.push(c);
        }
        out
    }
}

#[derive(Clone, Default)]
struct Hub(Arc<Mutex<VecDeque<Remote>>>);

impl LinkConnector for Hub {
    fn connect(&mut self, target: &LinkTarget, _size: (u16, u16)) -> io::Result<LinkTransport> {
        let (cmd_tx, cmd_rx) = tokio::sync::mpsc::unbounded_channel::<String>();
        let (line_tx, line_rx) = tokio::sync::mpsc::unbounded_channel::<String>();
        let control = TmuxControlSubprocess::from_channels(&target.session, cmd_tx, line_rx);
        self.0.lock().unwrap().push_back(Remote {
            dest: target.dest().to_string(),
            session: target.session.clone(),
            tx: line_tx,
            rx: cmd_rx,
        });
        Ok(LinkTransport { control, driver: Some(Box::new(Quiet)) })
    }

    fn boxed_clone(&self) -> Option<Box<dyn LinkConnector>> {
        Some(Box::new(self.clone()))
    }
}

impl Hub {
    fn take(&self, dest: &str, session: &str) -> Remote {
        let mut g = self.0.lock().unwrap();
        let i = g.iter().position(|r| r.dest == dest && r.session == session).expect("transport");
        g.remove(i).unwrap()
    }
}

#[test]
fn ssh_origin_menu_offers_remote_editor_and_pager_with_not_checked_note() {
    let (mut p, log) = plane(true);
    let mut prof = RemoteHostProfile::new("prod", "ops@prod.example");
    prof.port = Some(2222);
    prof.identity_file = Some("/home/ops/.ssh/id_secret".into());
    p.wm.config_mut().remotes.insert("prod".into(), prof);
    let ssh_id = p.wm.spawn_ssh_pane("prod", None, vec![]).unwrap();
    p.wm.focus_and_raise(ssh_id);
    assert_eq!(p.wm.pane_origin(ssh_id).kind, OriginKind::Ssh);

    p.wm.active_pane_mut().process_pty_output(b"\r\n\r\n\r\n/etc/hosts:12:3\r\n");
    right_click(&mut p.wm, "/etc/hosts:12:3");
    let menu = p.wm.link_menu().expect("menu open");
    assert_eq!(
        menu.items,
        [
            LinkMenuItem::Path(OpenHow::Editor),
            LinkMenuItem::Path(OpenHow::Pager),
            LinkMenuItem::Copy,
            LinkMenuItem::Path(OpenHow::Insert),
        ]
    );
    assert_eq!(menu.label(&menu.items[0]), "Open in remote editor pane");
    assert_eq!(menu.label(&menu.items[1]), "Open in remote pager pane");
    assert!(menu.note.as_deref().is_some_and(|n| n.contains("(not checked)")), "{:?}", menu.note);

    let before = p.wm.pane_count();
    colon(&mut p.wm, ":link-menu pick 1").unwrap();
    assert_eq!(p.wm.pane_count(), before + 1);
    let got = command_argv(&mut p.wm);
    assert_eq!(got[0], "ssh");
    assert!(got.windows(2).any(|w| w == ["-p", "2222"]), "{got:?}");
    assert!(got.windows(2).any(|w| w == ["-i", "<key>"]), "{got:?}");
    assert!(!got.iter().any(|a| a.contains("id_secret")), "{got:?}");
    let sep = got.iter().position(|a| a == "--").expect("-- before dest");
    assert_eq!(got[sep + 1], "ops@prod.example");
    assert_eq!(got[sep + 2], "'vim' '+12' '/etc/hosts'");
    assert!(log.lock().unwrap().is_empty(), "local opener must never be called");
}

#[test]
fn ssh_origin_pager_and_colon_parity_and_hostile_quoting() {
    let (mut p, log) = plane(true);
    let first_id = p.wm.active_pane_id();
    p.wm.active_pane_mut().set_remote_target(Some("alice@box".into()));
    let path = "/tmp/it's $(id);ls";

    // Menu pick and :open-path RPC produce the exact same single-quoted SSH command.
    p.wm.apply(Action::LinkMenu(LinkMenuOp::Open { target: Some(path.into()), at: None })).unwrap();
    colon(&mut p.wm, ":link-menu pick 2").unwrap();
    let from_menu = command_argv(&mut p.wm);

    p.wm.focus_and_raise(first_id);
    let from_rpc = argv(&rpc(&mut p, &format!(":open-path \"{path}\" pager")).unwrap()).expect("argv");

    assert_eq!(from_menu, from_rpc);
    assert_eq!(from_menu[0], "ssh");
    assert_eq!(
        from_menu.last().map(String::as_str),
        Some("'less' '/tmp/it'\\''s $(id);ls'")
    );
    assert!(log.lock().unwrap().is_empty());

    // Verify pure helper matches exactly.
    assert_eq!(
        remote_pager_command(&["less".into()], path, None).unwrap(),
        "'less' '/tmp/it'\\''s $(id);ls'"
    );
    assert_eq!(
        remote_editor_command(&["vim".into()], path, Some(4), Some(1)).unwrap(),
        "'vim' '+4' '/tmp/it'\\''s $(id);ls'"
    );
    assert_eq!(
        remote_editor_command(&["vim".into()], "+!id", Some(4), None).unwrap(),
        "'vim' '+4' '--' '+!id'"
    );
    assert_eq!(posix_shell_quote("a'b").unwrap(), "'a'\\''b'");
    assert!(posix_shell_quote("/tmp/a\\b").is_err());
    let prof = RemoteHostProfile::new("box", "alice@box");
    assert!(prof.build_ssh_command_args(None, "'vim' '/tmp/a\u{202e}b'").is_err());
    let mut secret_prof = RemoteHostProfile::new("box", "alice@box");
    secret_prof.identity_file = Some("/secret/id_ed25519".into());
    let raw = secret_prof.build_ssh_command_args(Some(std::path::Path::new("/tmp/bt-ctl")), "'vim' '/etc/hosts'").unwrap();
    let redacted = bilterm::remote::redact_ssh_args(&raw);
    assert!(redacted.windows(2).any(|w| w == ["-i", "<key>"]), "{redacted:?}");
    assert!(redacted.iter().any(|a| a == "ControlPath=<private>"), "{redacted:?}");
    assert!(!redacted.iter().any(|a| a.contains("id_ed25519") || a.contains("/tmp/bt-ctl")), "{redacted:?}");
}

#[test]
fn ssh_origin_refuses_control_hidden_chars_and_missing_target() {
    let (mut p, log) = plane(true);
    p.wm.active_pane_mut().set_remote_target(Some("alice@box".into()));
    let before = p.wm.pane_count();
    for bad in ["/tmp/a\nrm -rf /", "/tmp/a\x1bb", "/tmp/a\u{202e}b", "/tmp/a\\b"] {
        let e = p
            .wm
            .apply_automation(
                Action::OpenPath { path: bad.into(), line: None, col: None, how: OpenHow::Editor },
                None,
            )
            .unwrap_err();
        assert!(
            e.contains("control") || e.contains("invisible") || e.contains("'\\'"),
            "{bad:?}: {e}"
        );
    }
    assert_eq!(p.wm.pane_count(), before);

    // Invalid SSH target falls back to Copy + Insert only and never spawns locally.
    p.wm.active_pane_mut().set_remote_target(Some("-oProxyCommand=evil".into()));
    p.wm.apply(Action::LinkMenu(LinkMenuOp::Open { target: Some("/etc/hosts".into()), at: None })).unwrap();
    let menu = p.wm.link_menu().expect("menu open");
    assert_eq!(menu.items, [LinkMenuItem::Copy, LinkMenuItem::Path(OpenHow::Insert)]);
    assert!(menu.note.as_deref().is_some_and(|n| n.contains("unavailable")), "{:?}", menu.note);
    colon(&mut p.wm, ":link-menu close").unwrap();

    let e = p
        .wm
        .apply_automation(
            Action::OpenPath { path: "/etc/hosts".into(), line: None, col: None, how: OpenHow::Editor },
            None,
        )
        .unwrap_err();
    assert!(e.contains("SSH target"), "{e}");
    assert_eq!(p.wm.pane_count(), before);
    assert!(log.lock().unwrap().is_empty());
}

#[test]
fn tmux_link_origin_routes_editor_and_pager_through_new_window() {
    let (mut p, log) = plane(true);
    let hub = Hub::default();
    p.wm.set_link_connector(Box::new(hub.clone()));
    let pane_id = p.wm.connect_ssh_tmux("ops@tmuxbox", "work", vec![]).unwrap();
    let mut remote = hub.take("ops@tmuxbox", "work");
    remote.feed("%begin 1 1 0");
    remote.feed("%end 1 1 0");
    p.wm.tick_tmux_link(10);
    p.wm.focus_and_raise(pane_id);
    assert_eq!(p.wm.pane_origin(pane_id).kind, OriginKind::TmuxLink);

    // Drain any initial greeting commands.
    let _ = remote.cmds();

    p.wm.apply(Action::LinkMenu(LinkMenuOp::Open { target: Some("/var/log/app's.log:9".into()), at: None })).unwrap();
    let menu = p.wm.link_menu().expect("menu open");
    assert_eq!(
        menu.items,
        [
            LinkMenuItem::Path(OpenHow::Editor),
            LinkMenuItem::Path(OpenHow::Pager),
            LinkMenuItem::Copy,
            LinkMenuItem::Path(OpenHow::Insert),
        ]
    );
    assert!(menu.note.as_deref().is_some_and(|n| n.contains("(not checked)")), "{:?}", menu.note);

    colon(&mut p.wm, ":link-menu pick 1").unwrap();
    let data_argv = command_argv(&mut p.wm);
    assert_eq!(data_argv[0], "tmux");
    assert!(data_argv[1].starts_with("new-window "), "{}", data_argv[1]);
    assert!(data_argv[1].contains("vim"), "{}", data_argv[1]);
    assert!(data_argv[1].contains("/var/log/app"), "{}", data_argv[1]);
    p.wm.tick_tmux_link(20);
    let sent = remote.cmds();
    assert!(
        sent.iter().any(|c| c.trim_end_matches('\n') == data_argv[1]),
        "expected {:?} in {:?}",
        data_argv[1],
        sent
    );

    // Oversized remote tmux command is refused without queuing onto the control channel.
    let huge = format!("/var/log/{}.log", "a".repeat(1100));
    let e = p
        .wm
        .apply_automation(
            Action::OpenPath { path: huge, line: None, col: None, how: OpenHow::Editor },
            None,
        )
        .unwrap_err();
    assert!(e.contains("exceeds") && e.contains("1000"), "{e}");
    p.wm.tick_tmux_link(30);
    assert!(remote.cmds().iter().all(|c| !c.starts_with("new-window ")));

    // Local opener is never called; App/Reveal are still refused.
    let e = rpc(&mut p, ":open-path /etc/hosts app").unwrap_err();
    assert!(e.contains("remote"), "{e}");
    assert!(log.lock().unwrap().is_empty());
}

#[test]
fn remote_input_tap_only_pane_is_copy_and_insert_only() {
    let (mut p, log) = plane(true);
    let id = p.wm.active_pane_id();
    p.wm.active_pane_mut().set_remote_input_tap(true);
    assert_eq!(p.wm.pane_origin(id).kind, OriginKind::Other);
    let before = p.wm.pane_count();

    p.wm.apply(Action::LinkMenu(LinkMenuOp::Open { target: Some("/etc/hosts".into()), at: None })).unwrap();
    let menu = p.wm.link_menu().expect("menu open");
    assert_eq!(menu.items, [LinkMenuItem::Copy, LinkMenuItem::Path(OpenHow::Insert)]);
    colon(&mut p.wm, ":link-menu close").unwrap();

    for how in [OpenHow::Default, OpenHow::Editor, OpenHow::Pager] {
        let e = p
            .wm
            .apply_automation(
                Action::OpenPath { path: "/etc/hosts".into(), line: None, col: None, how },
                None,
            )
            .unwrap_err();
        assert!(e.contains("copy and insert"), "{how:?}: {e}");
    }
    for how in [OpenHow::App, OpenHow::Reveal, OpenHow::NewPaneHere] {
        let e = p
            .wm
            .apply_automation(
                Action::OpenPath { path: "/etc/hosts".into(), line: None, col: None, how },
                None,
            )
            .unwrap_err();
        assert!(e.contains("remote") && e.contains("not allowed"), "{how:?}: {e}");
    }
    assert_eq!(p.wm.pane_count(), before);
    assert!(log.lock().unwrap().is_empty());
}

#[test]
fn thin_remote_client_hides_app_and_reveal_and_allows_remote_open_on_host() {
    let dir = tempfile::tempdir().unwrap();
    let local_file = bilterm::links::path::canonical(&dir.path().join("notes.txt")).unwrap_or_else(|_| {
        let f = dir.path().join("notes.txt");
        std::fs::write(&f, "hello\n").unwrap();
        bilterm::links::path::canonical(&f).unwrap()
    });
    if !local_file.exists() {
        std::fs::write(&local_file, "hello\n").unwrap();
    }
    let (mut p, log) = plane(true);
    p.wm.set_url_open_target(UrlOpenTarget::Client {
        browsers: vec!["firefox".into()],
        can_open: true,
        local_files: false,
    });

    // Local host pane with thin --remote client: App/With/Reveal hidden, Editor/Pager run on host.
    p.wm.apply(Action::LinkMenu(LinkMenuOp::Open {
        target: Some(local_file.display().to_string()),
        at: None,
    }))
    .unwrap();
    let items = p.wm.link_menu().expect("menu").items.clone();
    for hidden in [OpenHow::App, OpenHow::With, OpenHow::Reveal] {
        assert!(!items.contains(&LinkMenuItem::Path(hidden)), "{items:?}");
    }
    assert!(items.contains(&LinkMenuItem::Path(OpenHow::Editor)));
    colon(&mut p.wm, ":link-menu close").unwrap();
    for refused in [OpenHow::App, OpenHow::Reveal] {
        let e = p
            .wm
            .apply_automation(
                Action::OpenPath {
                    path: local_file.display().to_string(),
                    line: None,
                    col: None,
                    how: refused,
                },
                None,
            )
            .unwrap_err();
        assert!(e.contains("local client"), "{refused:?}: {e}");
    }

    // SSH pane with thin --remote client: remote Editor still spawns on host, never calls client.
    let ssh_id = p.wm.spawn_ssh_pane("alice@box", None, vec![]).unwrap();
    p.wm.focus_and_raise(ssh_id);
    let before = p.wm.pane_count();
    p.wm.apply(Action::LinkMenu(LinkMenuOp::Open { target: Some("/etc/hosts:2".into()), at: None })).unwrap();
    let menu = p.wm.link_menu().expect("menu");
    assert_eq!(
        menu.items,
        [
            LinkMenuItem::Path(OpenHow::Editor),
            LinkMenuItem::Path(OpenHow::Pager),
            LinkMenuItem::Copy,
            LinkMenuItem::Path(OpenHow::Insert),
        ]
    );
    colon(&mut p.wm, ":link-menu pick 1").unwrap();
    assert_eq!(p.wm.pane_count(), before + 1);
    let got = command_argv(&mut p.wm);
    assert_eq!(got[0], "ssh");
    assert_eq!(got.last().map(String::as_str), Some("'vim' '+2' '/etc/hosts'"));
    assert!(p.wm.take_client_url_opens().is_empty());
    assert!(log.lock().unwrap().is_empty());
}
