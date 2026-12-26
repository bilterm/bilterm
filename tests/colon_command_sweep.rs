//! Colon-command sweep (macOS/Linux/Windows alike, headless).
//!
//! Source of truth: the completion table (`colon_command_table`) and the `:help` catalogue. Every
//! verb and sub-form they list goes through `parse_colon_command`; every form that stays inside the
//! process also goes through `WindowManager::apply` on a headless manager with isolated XDG dirs.
//! Targeted tests then check the effect of the `:drawer`, `:session` and `:window` verbs that order
//! or fold things.
//!
//! Platform notes (no verb here is `cfg(target_os)`-gated in its parser or in `apply`): GUI-only
//! verbs (`:drawer scale`, `:agents scale`, `:font*`) parse everywhere and are applied headless as
//! a status-only no-op, so a headless run proves the grammar and the no-panic contract, not pixels.

use bilterm::colon_command::parse_colon_command;
use bilterm::pane::completion::colon_command_table;
use bilterm::wm::{DrawerRowKind, WindowManager};

fn isolate_xdg() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let dir = std::env::temp_dir().join(format!("bilterm-colon-sweep-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        unsafe {
            std::env::set_var("XDG_CONFIG_HOME", dir.join("config"));
            std::env::set_var("XDG_STATE_HOME", dir.join("state"));
            std::env::set_var("XDG_DATA_HOME", dir.join("data"));
            std::env::set_var("HOME", dir.join("home"));
        }
    });
}

/// Verbs that reach outside the process (network, other hosts, speech/audio, VMs, job spawning).
/// They are parsed by the sweep but not applied.
const NOT_APPLIED: &[&str] = &[
    ":quit", ":q", ":detach", ":attach", ":daemon", ":ssh", ":ssh-tmux", ":sshtmux", ":remote", ":tmux", ":web",
    ":open-url", ":voice", ":stt", ":say", ":speak", ":tts", ":dos", ":mcp", ":hosts", ":dispatch", ":swarm",
];

/// Forms whose job is to end the program or the session.
const QUITS: &[&str] = &[":exit!", ":quit!", ":q!", ":session kill"];

fn table_forms() -> Vec<String> {
    let mut out = Vec::new();
    for (cmd, subs) in colon_command_table() {
        out.push((*cmd).to_string());
        out.extend(subs.iter().map(|s| format!("{cmd} {}", s.trim())));
    }
    out
}

/// `:verb [literal words]` taken from the first literal words of every `:colon` entry in `:help`.
fn help_forms() -> Vec<String> {
    let mut out = Vec::new();
    for (key, _) in bilterm::ui::modals::HELP_LINES {
        for seg in key.split(" / ") {
            let seg = seg.trim();
            if !seg.starts_with(':') {
                continue;
            }
            let mut form = Vec::new();
            for tok in seg.split_whitespace() {
                if tok.starts_with(['[', '<', '(']) || (tok.contains(['[', '<', '|', '(', '{']) && !form.is_empty()) {
                    break;
                }
                form.push(tok.trim_end_matches([',', ';']));
            }
            let f = form.join(" ");
            if f.len() > 1 && !out.contains(&f) {
                out.push(f);
            }
        }
    }
    out
}

fn is_usage_error(e: &str) -> bool {
    let l = e.to_ascii_lowercase();
    ["usage", "needs", "missing", "only a live", "invalid", "expected", "unknown"].iter().any(|k| l.contains(k))
}

#[test]
fn the_sweep_reads_a_real_table() {
    let t = table_forms();
    assert!(t.len() > 1000, "completion table shrank: {} forms", t.len());
    assert!(help_forms().len() > 200, "help catalogue shrank");
    for verb in [":drawer", ":session", ":window", ":font", ":director", ":quit"] {
        assert!(t.iter().any(|f| f == verb), "{verb} fell out of the completion table");
    }
}

#[test]
fn every_completion_form_is_recognised_and_errors_explain_themselves() {
    isolate_xdg();
    let mut unknown = vec![];
    let mut mute = vec![];
    for f in table_forms() {
        match parse_colon_command(&f) {
            None => unknown.push(f),
            Some(Err(e)) if !is_usage_error(&e) || e.trim().is_empty() => mute.push(format!("{f} => {e:?}")),
            Some(_) => {}
        }
    }
    assert!(unknown.is_empty(), "completion offers verbs the parser does not know: {unknown:?}");
    assert!(mute.is_empty(), "errors that do not say what was wrong: {mute:?}");
}

#[test]
fn every_help_catalogue_command_is_recognised() {
    isolate_xdg();
    let unknown: Vec<String> = help_forms().into_iter().filter(|f| parse_colon_command(f).is_none()).collect();
    assert!(unknown.is_empty(), ":help documents commands the parser does not know: {unknown:?}");
}

#[test]
fn every_in_process_form_applies_without_panic_and_only_quit_forms_quit() {
    isolate_xdg();
    let mut bad = vec![];
    let mut applied = 0usize;
    let all: Vec<String> = table_forms().into_iter().chain(help_forms()).chain(QUITS.iter().map(|s| s.to_string())).collect();
    for f in all {
        let head = f.split_whitespace().next().unwrap();
        if NOT_APPLIED.contains(&head) && !QUITS.contains(&f.as_str()) {
            continue;
        }
        let Some(Ok(cmd)) = parse_colon_command(&f) else { continue };
        applied += 1;
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut wm = WindowManager::new_headless(30, 100);
            wm.apply(cmd)
        }));
        match r {
            Err(_) => bad.push(format!("PANIC {f}")),
            Ok(Err(e)) => bad.push(format!("ERR {f} => {e}")),
            Ok(Ok(a)) => {
                let quit = format!("{a:?}") == "Quit";
                if quit != QUITS.contains(&f.as_str()) {
                    bad.push(format!("{f}: quit={quit}"));
                }
            }
        }
    }
    assert!(applied > 1000, "only {applied} forms applied");
    assert!(bad.is_empty(), "{bad:#?}");
}

// ---------------------------------------------------------------- :drawer

fn run(wm: &mut WindowManager, cmd: &str) {
    let parsed = parse_colon_command(cmd).unwrap_or_else(|| panic!("{cmd} not recognised"));
    let parsed = parsed.unwrap_or_else(|e| panic!("{cmd}: {e}"));
    wm.apply(parsed).unwrap_or_else(|e| panic!("{cmd}: {e}"));
}

fn manager(dir: &std::path::Path, saved: &[&str]) -> WindowManager {
    isolate_xdg();
    let mut wm = WindowManager::new_headless(30, 100);
    wm.config_mut().session_dir = Some(dir.to_str().unwrap().to_string());
    for n in saved {
        std::fs::write(dir.join(format!("{n}.toml")), "").unwrap();
    }
    run(&mut wm, ":set drawer.style navigator");
    wm
}

fn headers(wm: &WindowManager) -> Vec<String> {
    wm.drawer_rows()
        .into_iter()
        .filter_map(|r| match r.kind {
            DrawerRowKind::SessionHeader(n) => Some(n),
            _ => None,
        })
        .collect()
}

#[test]
fn every_documented_drawer_form_parses_to_a_drawer_command() {
    isolate_xdg();
    let forms = [
        ":drawer", ":drawer toggle", ":drawer focus", ":drawer open", ":drawer left", ":drawer right", ":drawer top",
        ":drawer bottom", ":drawer edge left", ":drawer dock right", ":drawer fixed", ":drawer pin", ":drawer unpin",
        ":drawer autohide", ":drawer ondemand", ":drawer float", ":drawer push", ":drawer mode float",
        ":drawer mode push", ":drawer attention", ":drawer fold", ":drawer unfold", ":drawer fold-up", ":drawer enter",
        ":drawer activate", ":drawer raise", ":drawer next", ":drawer prev", ":drawer down", ":drawer up",
        ":drawer row 1", ":drawer hover 1", ":drawer hover off", ":drawer scroll +3", ":drawer scroll -3",
        ":drawer widen +2", ":drawer widen -2", ":drawer expand all", ":drawer collapse all", ":drawer add window",
        ":drawer add window dev", ":drawer add pane", ":drawer add pane v", ":drawer add pane h", ":drawer menu",
        ":drawer menu 3 4", ":drawer menu close", ":drawer menu pick 1", ":drawer new-session", ":drawer new-pane",
        ":drawer new-window", ":drawer rename", ":drawer rename work", ":drawer close-pane", ":drawer delete", ":drawer end", ":drawer end work",
        ":drawer delete work", ":drawer delete-session work", ":drawer rm work", ":drawer drag-cancel", ":drawer comms",
        ":drawer comms-focus on", ":drawer comms-focus off", ":drawer style", ":drawer style toggle",
        ":drawer style classic", ":drawer style navigator", ":drawer rows 1", ":drawer rows 2", ":drawer preview",
        ":drawer preview on", ":drawer preview off", ":drawer preview row 1", ":drawer minimize", ":drawer maximize",
        ":drawer expand", ":drawer size 30", ":drawer scale 120", ":navigator", ":navigator expand all",
        ":peek", ":peek off",
    ];
    for f in forms {
        match parse_colon_command(f) {
            Some(Ok(_)) => {}
            other => panic!("{f} must parse, got {other:?}"),
        }
    }
    for (bad, verb) in [
        (":drawer row", ":drawer row"),
        (":drawer row 0", ":drawer row"),
        (":drawer collapse", "collapse all"),
        (":drawer rows 3", ":drawer rows"),
        (":drawer comms-focus maybe", ":drawer comms-focus"),
        (":drawer style purple", ":drawer style"),
        (":drawer bogus", ":drawer"),
    ] {
        let Some(Err(e)) = parse_colon_command(bad) else { panic!("{bad} must be a usage error") };
        assert!(e.contains(verb), "{bad}: usage must name `{verb}`: {e}");
    }
}

#[test]
fn drawer_commands_all_run_headless_in_both_styles() {
    let dir = tempfile::tempdir().unwrap();
    for style in ["navigator", "classic"] {
        let mut wm = manager(dir.path(), &["alpha", "beta"]);
        run(&mut wm, &format!(":drawer style {style}"));
        run(&mut wm, ":drawer");
        for cmd in [
            ":drawer next", ":drawer prev", ":drawer row 1", ":drawer hover 1", ":drawer hover off", ":drawer fold",
            ":drawer unfold", ":drawer fold-up", ":drawer expand all", ":drawer collapse all", ":drawer scroll +2",
            ":drawer scroll -2", ":drawer widen +1", ":drawer widen -1", ":drawer rows 1", ":drawer rows 2",
            ":drawer comms", ":drawer comms-focus on", ":drawer comms-focus off", ":drawer menu 2 2",
            ":drawer menu pick 1", ":drawer menu close", ":drawer attention", ":drawer preview", ":drawer preview off",
            ":drawer left", ":drawer right", ":drawer top", ":drawer bottom", ":drawer float", ":drawer push",
            ":drawer fixed", ":drawer autohide", ":drawer ondemand", ":drawer size 40", ":drawer minimize",
            ":drawer maximize", ":drawer toggle", ":drawer toggle", ":drawer drag-cancel",
        ] {
            run(&mut wm, cmd);
        }
        // Whatever the verbs did, the drawer still builds rows without panicking.
        let _ = wm.drawer_rows();
    }
}

#[test]
fn drawer_style_switches_and_rows_setting_is_applied() {
    let dir = tempfile::tempdir().unwrap();
    let mut wm = manager(dir.path(), &[]);
    run(&mut wm, ":drawer style classic");
    assert_eq!(format!("{:?}", wm.config().drawer.style), "Classic");
    run(&mut wm, ":drawer style navigator");
    assert_eq!(format!("{:?}", wm.config().drawer.style), "Navigator");
    run(&mut wm, ":drawer rows 1");
    assert_eq!(wm.config().drawer.navigator_row_lines(), 1);
    run(&mut wm, ":drawer rows 2");
    assert_eq!(wm.config().drawer.navigator_row_lines(), 2);
    run(&mut wm, ":drawer style");
    assert_eq!(format!("{:?}", wm.config().drawer.style), "Classic", "bare :drawer style toggles");
}

#[test]
fn expand_all_and_collapse_all_round_trip_the_row_list() {
    let dir = tempfile::tempdir().unwrap();
    let mut wm = manager(dir.path(), &["alpha"]);
    run(&mut wm, ":vsplit");
    run(&mut wm, ":vsplit");
    run(&mut wm, ":drawer");
    run(&mut wm, ":drawer expand all");
    let expanded = wm.drawer_rows().len();
    assert!(wm.drawer_rows().iter().filter(|r| matches!(r.kind, DrawerRowKind::Pane(_))).count() >= 3, "every window of the live session is listed once expanded");
    run(&mut wm, ":drawer collapse all");
    let collapsed = wm.drawer_rows().len();
    assert!(collapsed < expanded, "collapse all must hide the windows ({collapsed} vs {expanded})");
    assert!(wm.drawer_rows().iter().all(|r| !matches!(r.kind, DrawerRowKind::Pane(_))), "no window row survives collapse all");
    run(&mut wm, ":drawer collapse all");
    assert_eq!(wm.drawer_rows().len(), expanded, "a second collapse all toggles back to expanded");
    run(&mut wm, ":drawer collapse all");
    run(&mut wm, ":drawer expand all");
    assert_eq!(wm.drawer_rows().len(), expanded, "expand all restores every row");
    run(&mut wm, ":drawer expand all");
    assert_eq!(wm.drawer_rows().len(), expanded, "expand all is idempotent");
}

#[test]
fn expand_all_lists_the_windows_of_every_running_session() {
    let dir = tempfile::tempdir().unwrap();
    let mut wm = manager(dir.path(), &[]);
    run(&mut wm, ":vsplit");
    run(&mut wm, ":session new second");
    run(&mut wm, ":vsplit");
    run(&mut wm, ":drawer");
    run(&mut wm, ":drawer expand all");
    let names = headers(&wm);
    assert!(names.len() >= 2, "two running sessions expected, got {names:?}");
    let panes = wm.drawer_rows().iter().filter(|r| matches!(r.kind, DrawerRowKind::Pane(_))).count();
    assert!(panes >= 4, "windows of the active AND the parked session are listed, got {panes} pane rows");
}

#[test]
fn drawer_row_next_prev_and_enter_move_the_selection_and_never_the_order() {
    let dir = tempfile::tempdir().unwrap();
    let mut wm = manager(dir.path(), &["alpha", "beta"]);
    run(&mut wm, ":drawer");
    let before = headers(&wm);
    run(&mut wm, ":drawer row 1");
    let first = wm.drawer().selected_index;
    run(&mut wm, ":drawer next");
    assert_eq!(wm.drawer().selected_index, first + 1);
    run(&mut wm, ":drawer prev");
    assert_eq!(wm.drawer().selected_index, first);
    for _ in 0..3 {
        run(&mut wm, ":drawer next");
        run(&mut wm, ":drawer enter");
    }
    let after = headers(&wm);
    let mut a = before.clone();
    let mut b = after.clone();
    a.sort();
    b.sort();
    assert_eq!(a, b, "entering rows must not add or lose sessions");
}

// ---------------------------------------------------------------- :session / :window order

fn order(wm: &WindowManager) -> Vec<String> {
    wm.ordered_sessions_with_active()
}

#[test]
fn session_move_and_reorder_set_the_order_and_it_survives_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let mut wm = manager(dir.path(), &["alpha", "beta", "gamma"]);
    let all = order(&wm);
    assert!(["alpha", "beta", "gamma"].iter().all(|n| all.iter().any(|x| x == n)), "{all:?}");

    run(&mut wm, ":session reorder gamma beta alpha");
    let o = order(&wm);
    let pos = |n: &str| o.iter().position(|x| x == n).unwrap();
    assert!(pos("gamma") < pos("beta") && pos("beta") < pos("alpha"), "reorder: {o:?}");

    run(&mut wm, ":session move alpha top");
    assert_eq!(order(&wm)[0], "alpha");
    run(&mut wm, ":session move alpha bottom");
    assert_eq!(order(&wm).last().unwrap(), "alpha");
    run(&mut wm, ":session move alpha up");
    let o = order(&wm);
    assert_eq!(o[o.len() - 2], "alpha", "up moves one slot: {o:?}");
    run(&mut wm, ":session move alpha down");
    assert_eq!(order(&wm).last().unwrap(), "alpha");
    run(&mut wm, ":session move beta 1");
    assert_eq!(order(&wm)[0], "beta");

    let want = order(&wm);
    let mut again = manager(dir.path(), &[]);
    assert_eq!(order(&again), want, "the order is persisted and read back by a fresh manager");
    run(&mut again, ":drawer");
    let shown: Vec<String> = headers(&again);
    let in_order: Vec<&String> = want.iter().filter(|n| shown.contains(n)).collect();
    assert_eq!(shown.iter().collect::<Vec<_>>(), in_order, "the drawer lists sessions in the persisted order");
}

#[test]
fn session_move_rejects_bad_specs_with_a_usage_error() {
    let dir = tempfile::tempdir().unwrap();
    let mut wm = manager(dir.path(), &["alpha", "beta"]);
    let before = order(&wm);
    for bad in [":session move", ":session move a b c", ":session reorder", ":session move alpha sideways"] {
        match parse_colon_command(bad) {
            Some(Err(e)) => assert!(e.contains(":session"), "{bad}: {e}"),
            Some(Ok(cmd)) => {
                let _ = wm.apply(cmd);
            }
            None => panic!("{bad} not recognised"),
        }
    }
    assert_eq!(order(&wm), before, "a rejected move leaves the order alone");
}

#[test]
fn window_reorder_moves_a_window_within_its_session() {
    let dir = tempfile::tempdir().unwrap();
    let mut wm = manager(dir.path(), &[]);
    run(&mut wm, ":vsplit");
    run(&mut wm, ":vsplit");
    let ids = wm.ordered_pane_ids();
    assert!(ids.len() >= 3, "{ids:?}");
    let last = *ids.last().unwrap();
    run(&mut wm, &format!(":window reorder {last} top"));
    assert_eq!(wm.ordered_pane_ids()[0], last);
    run(&mut wm, &format!(":window reorder {last} bottom"));
    assert_eq!(*wm.ordered_pane_ids().last().unwrap(), last);
    run(&mut wm, &format!(":window reorder {last} 2"));
    assert_eq!(wm.ordered_pane_ids()[1], last);
    let mut sorted = wm.ordered_pane_ids();
    sorted.sort();
    let mut want = ids.clone();
    want.sort();
    assert_eq!(sorted, want, "reordering never adds or drops a window");
}
