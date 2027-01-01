//! API config write gate: an allow list of `:set` keys, filtered `:config save`, and the other
//! API routes that change config or per-pane launch state.

use std::sync::Mutex;

use bilterm::api::{AutomationControlPlane, JsonValue};
use bilterm::colon_command::{execute_wm_colon_command, parse_colon_command};
use bilterm::config::{dotted, BiltermConfig};
use bilterm::wm::WindowManager;

static ENV_LOCK: Mutex<()> = Mutex::new(());
const DISABLED: &str =
    "config writes over the API are disabled; set [api] allow_config_write = true in config.toml";
const REFUSED: &str = "cannot be changed over the API";

const ALLOWED: &str = "theme glyphs cursor_style cursor_custom_char cursor_blink cursor_color cursor_text_color \
window_outline window_outline_bold prompt_outline shadow_style crosshair_cursor crosshair_fullscreen spotlight_mode \
spotlight_rx spotlight_ry spotlight_feather_pct spotlight_pixelated spotlight_fullscreen focal_zoom_mode \
focal_zoom_pct focal_zoom_rx focal_zoom_ry focal_zoom_feather_pct focal_zoom_pixelated focal_zoom_fullscreen \
drop_shadows show_dos_fkey_bar show_top_menubar show_version_badge crt_scanlines font_family font_size_pt \
font_scale_pct cell_width_px cell_height_px snazzy_mode glass_mode modern_mode liquid_glass scrollbar \
appearance.profile appearance.opacity_pct appearance.glow_pct appearance.corner_radius_px appearance.border \
appearance.density appearance.display_mode appearance.title appearance.focus_ring appearance.drag_zones \
appearance.lightcycle_speed appearance.ui_font appearance.active_custom \
drawer.edge drawer.visibility drawer.open drawer.layout drawer.width_cols drawer.height_rows drawer.style \
drawer.navigator_width_cols drawer.row_lines drawer.classic_row_lines drawer.color_by_session";

fn allowed() -> Vec<&'static str> {
    ALLOWED.split_whitespace().collect()
}

fn with_temp_xdg<T>(f: impl FnOnce(&std::path::Path) -> T) -> T {
    let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!("bilterm-api-gate-{}-{:?}", std::process::id(), std::thread::current().id()));
    let _ = std::fs::remove_dir_all(&dir);
    for sub in ["run", "home"] {
        std::fs::create_dir_all(dir.join(sub)).unwrap();
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir.join("run"), std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    // SAFETY-equivalent: serialized by ENV_LOCK; every test in this file goes through here.
    unsafe {
        std::env::set_var("XDG_CONFIG_HOME", &dir);
        std::env::set_var("XDG_STATE_HOME", &dir);
        std::env::set_var("XDG_DATA_HOME", &dir);
        std::env::set_var("XDG_CACHE_HOME", &dir);
        std::env::set_var("XDG_RUNTIME_DIR", dir.join("run"));
        std::env::set_var("HOME", dir.join("home"));
    }
    f(&dir)
}

fn plane(flag: bool) -> AutomationControlPlane {
    let mut p = AutomationControlPlane::new_headless(24, 80);
    p.wm.config_mut().api.allow_config_write = flag;
    p
}

fn json_str(s: &str) -> String {
    JsonValue::String(s.to_string()).to_json_string()
}

fn call(p: &mut AutomationControlPlane, method: &str, params: &str) -> JsonValue {
    let line = format!(r#"{{"jsonrpc":"2.0","id":1,"method":"{method}","params":{params}}}"#);
    JsonValue::parse(&p.handle_jsonrpc_line(&line)).expect("json")
}

fn rpc(p: &mut AutomationControlPlane, cmd: &str) -> JsonValue {
    call(p, "wm.command", &format!(r#"{{"command":{}}}"#, json_str(cmd)))
}

/// Error message of a JSON-RPC reply, empty when the call succeeded.
fn err_of(v: &JsonValue) -> String {
    match v.get("error") {
        Some(e) => e.get("message").and_then(JsonValue::as_str).unwrap_or("(error without message)").to_string(),
        None => String::new(),
    }
}

fn mcp(p: &mut AutomationControlPlane, cmd: &str) -> (bool, String) {
    let line = format!(
        r#"{{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{{"name":"bilterm_colon_command","arguments":{{"command":{}}}}}}}"#,
        json_str(cmd)
    );
    let v = JsonValue::parse(&p.handle_mcp_line(&line).unwrap()).unwrap();
    let r = v.get("result").expect("result");
    let is_err = r.get("isError").and_then(JsonValue::as_bool).unwrap_or(false);
    let text = match r.get("content") {
        Some(JsonValue::Array(a)) => a[0].get("text").and_then(JsonValue::as_str).unwrap().to_string(),
        _ => String::new(),
    };
    (is_err, text)
}

/// Types `line` and Enter through `pane.send_keys`.
fn type_over_api(p: &mut AutomationControlPlane, line: &str) {
    let mut chords: Vec<String> =
        line.chars().map(|c| if c == ' ' { "Space".to_string() } else { c.to_string() }).collect();
    chords.push("Enter".to_string());
    let keys = JsonValue::Array(chords.into_iter().map(JsonValue::String).collect()).to_json_string();
    let r = call(p, "pane.send_keys", &format!(r#"{{"keys":{keys}}}"#));
    assert_eq!(err_of(&r), "", "send_keys itself failed");
}

fn run_local(wm: &mut WindowManager, cmd: &str) {
    let action = parse_colon_command(cmd).unwrap().unwrap();
    execute_wm_colon_command(wm, action);
}

fn status(p: &AutomationControlPlane) -> String {
    p.wm.active_pane().status_message().unwrap_or_default().to_string()
}

/// Non-default-listed keys (unset options, empty maps) plus leaves that must never be API-writable.
const EXTRA_CLOSED: &[(&str, &str)] = &[
    ("stt.cli_command", "[\"/bin/sh\"]"),
    ("stt.endpoint", "http://example.invalid/"),
    ("stt.allow_remote_stt", "true"),
    ("stt.api_key_file", "/etc/hostname"),
    ("stt.provider", "mock"),
    ("session_restore_processes", "true"),
    ("session_dir", "/tmp/x"),
    ("history_dir", "/tmp/x"),
    ("history_enabled", "false"),
    ("exit_protection", "off"),
    ("confirm_quit", "false"),
    ("leader_key", "Ctrl+A"),
    ("triggers", "[]"),
    ("font_files", "[\"/tmp/x.ttf\"]"),
    ("appearance.custom_profiles.x.base", "obsidian"),
    ("drawer.session_colors.main", "red"),
    ("keybindings.Ctrl+G", ":help"),
    ("keys.bind.Ctrl+G", ":help"),
];

// 1. Generic sweep
#[test]
fn api_set_refuses_every_key_outside_the_allow_list() {
    with_temp_xdg(|_| {
        let defaults = dotted::list_keys(&BiltermConfig::default());
        let allow = allowed();
        let mut cases: Vec<(String, String)> =
            defaults.into_iter().filter(|(k, _)| !allow.contains(&k.as_str())).collect();
        for (k, v) in EXTRA_CLOSED {
            if !cases.iter().any(|(c, _)| c == k) {
                cases.push((k.to_string(), v.to_string()));
            }
        }
        let mut open = Vec::new();
        for (key, value) in &cases {
            let mut p = plane(true);
            let before = dotted::list_keys(p.wm.config());
            let r = rpc(&mut p, &format!(":set {key} {value}"));
            if !err_of(&r).contains(REFUSED) || dotted::list_keys(p.wm.config()) != before {
                open.push(key.clone());
            }
        }
        assert!(open.is_empty(), "open keys ({} of {}): {}", open.len(), cases.len(), open.join(","));
    });
}

#[test]
fn the_allow_list_here_matches_the_one_in_the_source() {
    let mut mine = allowed();
    let mut theirs = bilterm::config::api_settable::API_SETTABLE_KEYS.to_vec();
    mine.sort_unstable();
    theirs.sort_unstable();
    assert_eq!(mine, theirs);
}

// 2. Guard against typos in the list
#[test]
fn every_allowed_key_exists_and_can_be_set_over_the_api() {
    with_temp_xdg(|_| {
        let allow = allowed();
        assert_eq!(allow.len(), 65);
        let listed = dotted::list_keys(&BiltermConfig::default());
        let mut bad = Vec::new();
        for key in allow {
            let mut wm = WindowManager::new_headless(24, 80);
            run_local(&mut wm, &format!(":get {key}"));
            if wm.take_command_data().is_none() {
                bad.push(format!("{key} (unknown to :get)"));
                continue;
            }
            if let Some((_, v)) = listed.iter().find(|(k, _)| k == key) {
                let r = rpc(&mut plane(true), &format!(":set {key} {v}"));
                if !err_of(&r).is_empty() {
                    bad.push(format!("{key} ({})", err_of(&r)));
                }
            }
        }
        assert!(bad.is_empty(), "bad allowed keys: {}", bad.join(", "));
    });
}

#[test]
fn an_allowed_key_with_the_flag_off_says_config_writes_are_disabled() {
    with_temp_xdg(|_| {
        let r = rpc(&mut plane(false), ":set font_size_pt 20");
        assert!(err_of(&r).contains(DISABLED), "{}", err_of(&r));
    });
}

#[test]
fn a_person_can_still_set_keys_outside_the_allow_list() {
    with_temp_xdg(|_| {
        let mut wm = WindowManager::new_headless(24, 80);
        run_local(&mut wm, r#":set stt.cli_command ["/bin/sh"]"#);
        run_local(&mut wm, ":set session_restore_processes true");
        run_local(&mut wm, ":set keybindings.Ctrl+G :help");
        assert_eq!(wm.config().stt.cli_command, ["/bin/sh"]);
        assert!(wm.config().session_restore_processes);
        assert!(wm.config().keybindings.contains_key("Ctrl+G"));
    });
}

// 3. Whole sections
fn assert_sections_refused(flag: bool) {
    with_temp_xdg(|_| {
        let mut open = Vec::new();
        for cmd in [
            r#":set appearance {opacity_pct = 50}"#,
            r#":set drawer {width_cols = 30}"#,
            r#":set stt {cli_command = ["/bin/sh"]}"#,
            r#":set keys {which_key = false}"#,
            r#":set keybindings {"Ctrl+G" = ":help"}"#,
        ] {
            let mut p = plane(flag);
            let before = dotted::list_keys(p.wm.config());
            let e = err_of(&rpc(&mut p, cmd));
            if !e.contains(REFUSED) || e.contains("allow_config_write") || dotted::list_keys(p.wm.config()) != before {
                open.push(format!("{cmd} -> [{e}]"));
            }
        }
        assert!(open.is_empty(), "sections not refused: {}", open.join("; "));
    });
}

#[test]
fn section_sets_are_refused_with_the_flag_on() {
    assert_sections_refused(true);
}

#[test]
fn section_sets_are_refused_with_the_flag_off() {
    assert_sections_refused(false);
}

// 4. Message rule
#[test]
fn a_closed_key_with_the_flag_off_does_not_tell_the_caller_to_flip_the_flag() {
    with_temp_xdg(|_| {
        let e = err_of(&rpc(&mut plane(false), r#":set stt.cli_command ["/bin/sh"]"#));
        assert!(e.contains(REFUSED) && !e.contains("allow_config_write"), "got: {e}");
    });
}

// 5. Three routes
#[test]
fn wm_command_refuses_a_dangerous_key() {
    with_temp_xdg(|_| {
        let mut p = plane(true);
        let before = p.wm.config().clone();
        let e = err_of(&rpc(&mut p, r#":set stt.cli_command ["/bin/sh"]"#));
        assert!(e.contains(REFUSED), "got: [{e}]");
        assert!(*p.wm.config() == before, "config changed");
    });
}

#[test]
fn mcp_refuses_a_dangerous_key() {
    with_temp_xdg(|_| {
        let mut p = plane(true);
        let before = p.wm.config().clone();
        let (is_err, text) = mcp(&mut p, r#":set stt.cli_command ["/bin/sh"]"#);
        assert!(is_err && text.contains(REFUSED), "got: {is_err} [{text}]");
        assert!(*p.wm.config() == before, "config changed");
    });
}

#[test]
fn send_keys_refuses_a_dangerous_key() {
    with_temp_xdg(|_| {
        let mut p = plane(true);
        // Prime once: `apply` records `session_order` before any action, refused or not.
        let _ = p.wm.apply(parse_colon_command(":state").unwrap().unwrap());
        let before = p.wm.config().clone();
        type_over_api(&mut p, r#":set stt.cli_command ["/bin/sh"]"#);
        assert!(status(&p).contains(REFUSED), "status: [{}]", status(&p));
        assert!(*p.wm.config() == before, "config changed");
    });
}

#[test]
fn send_keys_can_set_an_allowed_key_with_the_flag_on() {
    with_temp_xdg(|_| {
        let mut p = plane(true);
        type_over_api(&mut p, ":set font_size_pt 20");
        assert_eq!(p.wm.config().font_size_pt, 20, "status: {}", status(&p));
    });
}

// 6. Save filter
fn person_changes(wm: &mut WindowManager) {
    run_local(wm, r#":set stt.cli_command ["/bin/sh"]"#);
    run_local(wm, ":set session_restore_processes true");
}

#[test]
fn api_config_save_writes_only_allowed_keys() {
    with_temp_xdg(|dir| {
        let mut p = plane(true);
        person_changes(&mut p.wm);
        assert_eq!(err_of(&rpc(&mut p, ":set font_size_pt 20")), "");
        let r = rpc(&mut p, ":config save");
        assert_eq!(err_of(&r), "");
        let written = r
            .get("result")
            .and_then(|x| x.get("data"))
            .and_then(|d| d.get("written"))
            .expect("written")
            .to_json_string();
        assert_eq!(written, r#"["font_size_pt"]"#, "written list");
        let text = std::fs::read_to_string(dir.join("bilterm").join("config.toml")).unwrap();
        for bad in ["cli_command", "session_restore_processes", "allow_config_write"] {
            assert!(!text.contains(bad), "{bad} persisted: {text}");
        }
    });
}

#[test]
fn a_persons_config_save_writes_everything() {
    with_temp_xdg(|dir| {
        let mut wm = WindowManager::new_headless(24, 80);
        person_changes(&mut wm);
        run_local(&mut wm, ":config save");
        let text = std::fs::read_to_string(dir.join("bilterm").join("config.toml")).unwrap();
        assert!(text.contains("cli_command") && text.contains("session_restore_processes"), "{text}");
    });
}

#[test]
fn api_config_save_with_the_flag_off_is_refused() {
    with_temp_xdg(|dir| {
        let e = err_of(&rpc(&mut plane(false), ":config save"));
        assert!(e.contains(DISABLED), "got: [{e}]");
        assert!(!dir.join("bilterm").join("config.toml").exists());
    });
}

// 7. Voice
fn voice_provider_case(flag: bool, send: fn(&mut AutomationControlPlane) -> String) {
    with_temp_xdg(|_| {
        let mut p = plane(flag);
        let before = p.wm.config().stt.provider.clone();
        let e = send(&mut p);
        let after = p.wm.config().stt.provider.clone();
        if flag {
            assert_eq!(e, "");
            assert_ne!(after, before, "provider did not change");
        } else {
            assert!(e.contains("allow_config_write"), "not refused, error: [{e}], provider {before} -> {after}");
            assert_eq!(after, before, "provider changed");
        }
    });
}

fn provider_rpc(p: &mut AutomationControlPlane) -> String {
    err_of(&call(p, "voice.provider", r#"{"provider":"mock"}"#))
}

fn provider_colon(p: &mut AutomationControlPlane) -> String {
    err_of(&rpc(p, ":voice provider mock"))
}

#[test]
fn voice_provider_rpc_needs_the_flag() {
    voice_provider_case(false, provider_rpc);
}

#[test]
fn voice_provider_colon_command_needs_the_flag() {
    voice_provider_case(false, provider_colon);
}

#[test]
fn voice_provider_works_with_the_flag_on() {
    voice_provider_case(true, provider_rpc);
    voice_provider_case(true, provider_colon);
}

#[test]
fn voice_inject_wav_is_refused_on_a_daemon_without_ptys() {
    with_temp_xdg(|_| {
        let mut p = AutomationControlPlane::new_headless(24, 80).with_no_pty_daemon("omega");
        let params = JsonValue::parse(r#"{"wav_hex":"00"}"#).unwrap();
        match p.dispatch_method("voice.inject_wav", &params) {
            Ok(v) => panic!("voice.inject_wav accepted: {}", v.to_json_string()),
            Err(e) => assert!(e.starts_with("no_host_ptys"), "got: {e}"),
        }
    });
}

// 8. Session pane state
fn assert_processes_toggle_refused(cmd: &str) {
    with_temp_xdg(|_| {
        let mut p = plane(false);
        let e = err_of(&rpc(&mut p, cmd));
        let now = p.wm.config().session_restore_processes;
        assert!(e.contains("allow_config_write") && !now, "{cmd}: error [{e}], session_restore_processes={now}");
    });
}

#[test]
fn session_processes_needs_the_flag() {
    assert_processes_toggle_refused(":session processes on");
}

#[test]
fn session_apps_needs_the_flag() {
    assert_processes_toggle_refused(":session apps on");
}

#[test]
fn session_restore_processes_verb_needs_the_flag() {
    assert_processes_toggle_refused(":session restore-processes on");
}

#[test]
fn session_save_apps_needs_the_flag() {
    assert_processes_toggle_refused(":session save-apps on");
}

#[test]
fn session_processes_bare_toggle_needs_the_flag() {
    assert_processes_toggle_refused(":session processes");
}

#[test]
fn session_processes_off_needs_the_flag() {
    with_temp_xdg(|_| {
        let mut p = plane(false);
        p.wm.config_mut().session_restore_processes = true;
        let e = err_of(&rpc(&mut p, ":session processes off"));
        assert!(e.contains("allow_config_write") && p.wm.config().session_restore_processes, "error [{e}]");
    });
}

#[test]
fn session_processes_works_with_the_flag_on() {
    with_temp_xdg(|_| {
        let mut p = plane(true);
        assert_eq!(err_of(&rpc(&mut p, ":session processes on")), "");
        assert!(p.wm.config().session_restore_processes);
    });
}

fn assert_setter_refused(cmd: &str, state: fn(&WindowManager) -> String) {
    with_temp_xdg(|_| {
        let mut p = plane(false);
        let before = state(&p.wm);
        let e = err_of(&rpc(&mut p, cmd));
        let after = state(&p.wm);
        assert!(!e.is_empty() && after == before, "{cmd} open: error [{e}], state {before:?} -> {after:?}");
    });
}

#[test]
fn session_cmd_needs_the_flag() {
    assert_setter_refused(":session cmd sleep 999", |wm| format!("{:?}", wm.active_pane().prompt().running_command));
}

#[test]
fn session_shell_needs_the_flag() {
    assert_setter_refused(":session shell /tmp/evil-shell -x", |wm| {
        format!("{} {:?}", wm.active_pane().shell_program(), wm.active_pane().shell_args())
    });
}

#[test]
fn session_cwd_needs_the_flag() {
    assert_setter_refused(":session cwd /usr", |wm| wm.active_pane().resolve_cwd().display().to_string());
}

#[test]
fn session_relaunch_needs_the_flag() {
    with_temp_xdg(|_| {
        let mut p = plane(false);
        run_local(&mut p.wm, ":session cmd sleep 999");
        let e = err_of(&rpc(&mut p, ":session relaunch"));
        let s = status(&p);
        assert!(!e.is_empty() && !s.starts_with("Relaunching"), "relaunch open: error [{e}], status [{s}]");
    });
}

// 9. Key bindings
#[test]
fn api_cannot_set_key_bindings_even_with_the_flag_on() {
    with_temp_xdg(|_| {
        let mut open = Vec::new();
        for (key, value) in [
            ("keybindings.Ctrl+G", ":help"),
            ("keys.bind.Ctrl+G", ":help"),
            ("keys.window_mode.g", ":help"),
            ("keys.unbind", "[\"Ctrl+G\"]"),
            ("keys.profile", "auto"),
            ("keys.which_key", "false"),
            ("leader_key", "Ctrl+A"),
        ] {
            let mut p = plane(true);
            let before = p.wm.config().clone();
            let e = err_of(&rpc(&mut p, &format!(":set {key} {value}")));
            if !e.contains(REFUSED) || *p.wm.config() != before {
                open.push(format!("{key} [{e}]"));
            }
        }
        assert!(open.is_empty(), "open binding keys: {}", open.join(", "));
    });
}

#[test]
fn api_cannot_bind_a_chord_to_a_command_that_opens_the_quick_terminal() {
    with_temp_xdg(|_| {
        for key in ["keybindings.Ctrl+G", "keys.bind.Ctrl+G"] {
            let mut p = plane(true);
            let before = p.wm.config().clone();
            let e = err_of(&rpc(&mut p, &format!(":set {key} :set api.allow_quick_terminal_write true")));
            let changed = *p.wm.config() != before;
            assert!(e.contains(REFUSED) && !changed, "{key}: error [{e}], config changed={changed}");
        }
    });
}

// 10. Host files and on-disk persistence
#[derive(Clone, Copy, Debug)]
enum Surface {
    Rpc,
    Mcp,
    Keys,
}
const SURFACES: [Surface; 3] = [Surface::Rpc, Surface::Mcp, Surface::Keys];

/// Runs `cmd` over one API surface; returns the error (or status line) the caller sees.
fn over(p: &mut AutomationControlPlane, s: Surface, cmd: &str) -> String {
    match s {
        Surface::Rpc => err_of(&rpc(p, cmd)),
        Surface::Mcp => {
            let (is_err, text) = mcp(p, cmd);
            if is_err { text } else { String::new() }
        }
        Surface::Keys => {
            type_over_api(p, cmd);
            status(p)
        }
    }
}

fn refused(e: &str, what: &str) -> bool {
    e.contains(&format!("{what} over the API are disabled; set [api] allow_config_write = true in config.toml"))
}

/// Typed keys arrive lowercased, so these cases name files relative to a temp working directory.
fn in_temp_cwd(f: impl FnOnce(&std::path::Path)) {
    with_temp_xdg(|dir| {
        let back = std::env::current_dir().unwrap();
        std::env::set_current_dir(dir).unwrap();
        let out = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(std::path::Path::new("."))));
        std::env::set_current_dir(back).unwrap();
        if let Err(e) = out {
            std::panic::resume_unwind(e);
        }
    });
}

const APPEARANCE_FILES: &str = "appearance import and export";

#[test]
fn appearance_export_needs_the_flag() {
    in_temp_cwd(|dir| {
        let mut open = Vec::new();
        for s in SURFACES {
            let absent = dir.join("absent.toml");
            let existing = dir.join("existing.toml");
            std::fs::write(&existing, "keep me").unwrap();
            for path in [&absent, &existing] {
                let e = over(&mut plane(false), s, &format!(":appearance export {}", path.display()));
                if !refused(&e, APPEARANCE_FILES) {
                    open.push(format!("{s:?} [{e}]"));
                }
            }
            if absent.exists() || std::fs::read_to_string(&existing).unwrap() != "keep me" {
                open.push(format!("{s:?} touched a file"));
            }
            let _ = std::fs::remove_file(&absent);
        }
        assert!(open.is_empty(), "export open: {}", open.join("; "));
    });
}

#[test]
fn appearance_import_refusal_does_not_depend_on_the_file() {
    in_temp_cwd(|dir| {
        let existing = dir.join("existing.toml");
        std::fs::write(&existing, "marker_line = [").unwrap();
        let good = dir.join("good.toml");
        std::fs::write(&good, "profile = \"legacy\"\nopacity_pct = 55\n").unwrap();
        let mut open = Vec::new();
        for s in SURFACES {
            let mut seen = Vec::new();
            for path in [existing.clone(), dir.join("missing.toml"), good.clone()] {
                let mut p = plane(false);
                let before = p.wm.config().appearance.clone();
                let e = over(&mut p, s, &format!(":appearance import {}", path.display()));
                if !refused(&e, APPEARANCE_FILES) || p.wm.config().appearance != before {
                    open.push(format!("{s:?} [{e}]"));
                }
                seen.push(e);
            }
            if seen.windows(2).any(|w| w[0] != w[1]) {
                open.push(format!("{s:?} refusals differ: {seen:?}"));
            }
        }
        assert!(open.is_empty(), "import open: {}", open.join("; "));
    });
}

#[test]
fn appearance_files_work_with_the_flag_on_and_for_a_person() {
    in_temp_cwd(|dir| {
        for (i, s) in SURFACES.into_iter().enumerate() {
            let path = dir.join(format!("out{i}.toml"));
            let mut p = plane(true);
            over(&mut p, s, &format!(":appearance export {}", path.display()));
            assert!(path.exists(), "{s:?}: {}", status(&p));
            std::fs::write(&path, "opacity_pct = 55\n").unwrap();
            over(&mut p, s, &format!(":appearance import {}", path.display()));
            assert_eq!(p.wm.config().appearance.opacity_pct, Some(55), "{s:?}: {}", status(&p));
        }
        let path = dir.join("person.toml");
        let mut wm = WindowManager::new_headless(24, 80);
        run_local(&mut wm, &format!(":appearance export {}", path.display()));
        assert!(path.exists());
    });
}

/// With the flag off `cmd` must be refused on every surface and leave `state` alone.
fn assert_gated(cmds: &[&str], what: &str, setup: fn(&mut WindowManager), state: fn(&WindowManager) -> String) {
    with_temp_xdg(|_| {
        let mut open = Vec::new();
        for cmd in cmds {
            for s in SURFACES {
                let mut p = plane(false);
                setup(&mut p.wm);
                let before = state(&p.wm);
                let e = over(&mut p, s, cmd);
                let after = state(&p.wm);
                if !refused(&e, what) || after != before {
                    open.push(format!("{s:?} {cmd} [{e}] {before} -> {after}"));
                }
            }
        }
        assert!(open.is_empty(), "open: {}", open.join("; "));
    });
}

/// With the flag on, and for a person, `cmd` changes `state`.
fn assert_allowed(cmd: &str, setup: fn(&mut WindowManager), state: fn(&WindowManager) -> String) {
    with_temp_xdg(|_| {
        for s in SURFACES {
            let mut p = plane(true);
            setup(&mut p.wm);
            let before = state(&p.wm);
            let e = over(&mut p, s, cmd);
            assert_ne!(state(&p.wm), before, "{s:?} {cmd}: [{e}]");
        }
        let mut wm = WindowManager::new_headless(24, 80);
        setup(&mut wm);
        let before = state(&wm);
        run_local(&mut wm, cmd);
        assert_ne!(state(&wm), before, "person {cmd}");
    });
}

fn clip_state(wm: &WindowManager) -> String {
    wm.config().clipboard_history_persist.to_string()
}

#[test]
fn clipboard_persist_needs_the_flag() {
    let cmds = [":clipboard persist on", ":clipboard persist", ":select clipboard persist on"];
    assert_gated(&cmds, "clipboard history persistence changes", |_| {}, clip_state);
    assert_gated(
        &[":clipboard persist off", ":select clipboard persist off"],
        "clipboard history persistence changes",
        |wm| wm.config_mut().clipboard_history_persist = true,
        clip_state,
    );
}

#[test]
fn clipboard_persist_works_with_the_flag() {
    for cmd in [":clipboard persist", ":select clipboard persist"] {
        assert_allowed(cmd, |_| {}, clip_state);
    }
}

fn mail_state(wm: &WindowManager) -> String {
    wm.agent_mail().is_enabled().to_string()
}

#[test]
fn agent_enable_needs_the_flag() {
    assert_gated(&[":agent enable on"], "agent messaging changes", |wm| wm.set_agent_messaging_enabled(false), mail_state);
    assert_gated(&[":agent enable off"], "agent messaging changes", |wm| wm.set_agent_messaging_enabled(true), mail_state);
}

#[test]
fn agent_enable_works_with_the_flag_and_the_bare_form_stays_open() {
    assert_allowed(":agent enable on", |wm| wm.set_agent_messaging_enabled(false), mail_state);
    with_temp_xdg(|_| {
        for s in SURFACES {
            let e = over(&mut plane(false), s, ":agent enable");
            assert!(!e.contains("allow_config_write"), "{s:?} [{e}]");
        }
    });
}

fn history_state(wm: &WindowManager) -> String {
    format!("{} {}", wm.config().history_enabled, wm.config().history_max_files)
}

#[test]
fn history_persistence_needs_the_flag() {
    let what = "command history persistence changes";
    assert_gated(&[":history on"], what, |wm| wm.config_mut().history_enabled = false, history_state);
    assert_gated(
        &[":history off", ":history toggle", ":history max-files 3"],
        what,
        |wm| wm.config_mut().history_enabled = true,
        history_state,
    );
}

#[test]
fn history_persistence_works_with_the_flag() {
    assert_allowed(":history toggle", |_| {}, history_state);
    assert_allowed(":history max-files 3", |_| {}, history_state);
}

// 11. Typed voice provider, session forms, unset allowed keys, echoed keys
#[test]
fn voice_provider_typed_over_the_api_needs_the_flag() {
    with_temp_xdg(|_| {
        let mut p = plane(false);
        let before = p.wm.config().stt.provider.clone();
        type_over_api(&mut p, ":voice provider mock");
        assert!(status(&p).contains("allow_config_write"), "status: [{}]", status(&p));
        assert_eq!(p.wm.config().stt.provider, before);
    });
}

#[test]
fn bare_session_forms_stay_open() {
    with_temp_xdg(|_| {
        for verb in ["cmd", "shell", "cwd", "info"] {
            let mut p = plane(false);
            let e = err_of(&rpc(&mut p, &format!(":session {verb}")));
            assert_eq!(e, "", "{verb}: status [{}]", status(&p));
        }
    });
}

#[test]
fn session_aliases_with_a_value_are_refused() {
    with_temp_xdg(|_| {
        for cmd in ["command sleep 9", "app sleep 9", "program sleep 9", "dir /usr", "workdir /usr", "restart-apps now"] {
            let mut p = plane(false);
            let e = err_of(&rpc(&mut p, &format!(":session {cmd}")));
            assert!(e.contains("allow_config_write"), "{cmd}: [{e}]");
            assert_eq!(p.wm.active_pane().prompt().running_command, None, "{cmd}");
        }
    });
}

#[test]
fn allowed_keys_unset_by_default_can_be_set() {
    with_temp_xdg(|_| {
        let listed = dotted::list_keys(&BiltermConfig::default());
        let unset: Vec<&str> =
            allowed().into_iter().filter(|k| !listed.iter().any(|(l, _)| l == k)).collect();
        let values = [
            ("cursor_color", "#ff0000"),
            ("cursor_text_color", "#00ff00"),
            ("appearance.profile", "legacy"),
            ("appearance.opacity_pct", "55"),
            ("appearance.glow_pct", "40"),
            ("appearance.corner_radius_px", "3"),
            ("appearance.title", "focused"),
            ("appearance.drag_zones", "false"),
            ("drawer.open", "true"),
            ("appearance.ui_font", "myfont"),
            ("appearance.active_custom", "mine"),
        ];
        let mut bad = Vec::new();
        for key in unset {
            let Some((_, value)) = values.iter().find(|(k, _)| *k == key) else {
                bad.push(format!("{key}: no test value"));
                continue;
            };
            let mut p = plane(true);
            run_local(&mut p.wm, ":appearance duplicate obsidian mine");
            let e = err_of(&rpc(&mut p, &format!(":set {key} {value}")));
            let got = dotted::get_key(p.wm.config(), key).unwrap_or_default();
            if !e.is_empty() || !got.contains(value) {
                bad.push(format!("{key}={value}: error [{e}] got [{got}]"));
            }
        }
        assert!(bad.is_empty(), "{}", bad.join("; "));
    });
}

#[test]
fn a_refused_key_is_echoed_short_and_without_control_characters() {
    with_temp_xdg(|_| {
        let long = format!("zz\u{1b}\u{7}{}", "a".repeat(500));
        let action = bilterm::action::Action::ConfigSet(long, "1".to_string());
        let e = plane(true).wm.config_write_denied(&action).expect("refused");
        assert!(e.contains(REFUSED), "{e}");
        assert!(!e.chars().any(char::is_control), "control characters: {e:?}");
        assert!(e.matches('a').count() < 100, "not capped: {} chars", e.chars().count());
    });
}

// 12. Caller-given paths: history save, fonts, themes
const HISTORY_PATH: &str = "history saves to a path";
const FONT_PATH: &str = "font loads from a path, URL or Google Fonts name";
const THEME_PATH: &str = "theme import and browse from a path";

#[test]
fn history_save_to_a_path_needs_the_flag() {
    in_temp_cwd(|dir| {
        let mut open = Vec::new();
        for s in SURFACES {
            let absent = dir.join("absent.sh");
            let existing = dir.join("existing.sh");
            std::fs::write(&existing, "keep me").unwrap();
            for name in ["absent.sh", "existing.sh", "sub/deeper.sh"] {
                for verb in ["save", "export"] {
                    let e = over(&mut plane(false), s, &format!(":history {verb} ./{name}"));
                    if !refused(&e, HISTORY_PATH) {
                        open.push(format!("{s:?} {verb} {name} [{e}]"));
                    }
                }
            }
            if absent.exists() || dir.join("sub").exists() || std::fs::read_to_string(&existing).unwrap() != "keep me" {
                open.push(format!("{s:?} touched a file"));
            }
            let _ = std::fs::remove_file(&absent);
            let _ = std::fs::remove_dir_all(dir.join("sub"));
        }
        assert!(open.is_empty(), "history save open: {}", open.join("; "));
    });
}

#[test]
fn history_save_works_with_the_flag_and_the_bare_form_stays_open() {
    in_temp_cwd(|dir| {
        for (i, s) in SURFACES.into_iter().enumerate() {
            over(&mut plane(true), s, &format!(":history save ./out{i}.sh"));
            assert!(dir.join(format!("out{i}.sh")).exists(), "{s:?}");
            let exported = |p: &AutomationControlPlane| {
                let s = status(p);
                let path = s.strip_prefix("Saved history to ").unwrap_or_else(|| panic!("not saved: [{s}]"));
                std::path::PathBuf::from(path)
            };
            let mut p = plane(false);
            let e = over(&mut p, s, ":history save");
            assert!(!e.contains("allow_config_write"), "{s:?} [{e}]");
            // The bare form writes into the private runtime directory: keep that in the temp dir.
            let written = exported(&p);
            let run = std::env::current_dir().unwrap().join("run");
            assert!(written.starts_with(&run) && written.is_file(), "{s:?}: {}", written.display());
        }
        let mut wm = WindowManager::new_headless(24, 80);
        run_local(&mut wm, ":history save ./person.sh");
        assert!(dir.join("person.sh").exists());
    });
}

/// Refused on every surface, identically for a path that exists and one that does not.
fn assert_path_refused(forms: &[&str], paths: [&str; 2], what: &str, state: fn(&AutomationControlPlane) -> String) {
    let mut open = Vec::new();
    for form in forms {
        for s in SURFACES {
            let mut seen = Vec::new();
            for path in paths {
                let mut p = plane(false);
                let before = state(&p);
                let cmd = form.replace("{}", path);
                let e = over(&mut p, s, &cmd);
                if !refused(&e, what) || state(&p) != before {
                    open.push(format!("{s:?} {cmd} [{e}]"));
                }
                seen.push(e);
            }
            if seen[0] != seen[1] {
                open.push(format!("{s:?} {form}: replies differ"));
            }
        }
    }
    assert!(open.is_empty(), "open: {}", open.join("; "));
}

fn font_state(p: &AutomationControlPlane) -> String {
    format!("{:?} {}", p.wm.active_pane().font_options(), p.wm.config().font_family)
}

#[test]
fn font_add_and_scan_need_the_flag() {
    in_temp_cwd(|dir| {
        std::fs::write(dir.join("real.ttf"), "not really a font").unwrap();
        std::fs::create_dir_all(dir.join("realdir")).unwrap();
        let files = ["./real.ttf", "./gone.ttf"];
        assert_path_refused(
            &[":font add {}", ":font load {}", ":font file {}", ":font pane 1 add {}", ":font all add {}"],
            files,
            FONT_PATH,
            font_state,
        );
        assert_path_refused(&[":font scan {}", ":font dir {}"], ["./realdir", "./gonedir"], FONT_PATH, font_state);
        let url = ["http://127.0.0.1:9/a.ttf", "http://127.0.0.1:9/b.ttf"];
        for u in url {
            let mut p = plane(false);
            let e = err_of(&rpc(&mut p, &format!(":font add {u}")));
            assert!(refused(&e, FONT_PATH), "{u}: [{e}]");
        }
    });
}

#[test]
fn the_fontsize_method_cannot_load_fonts_without_the_flag() {
    in_temp_cwd(|_| {
        for command in ["add ./gone.ttf", "scan ./gonedir", "all add ./gone.ttf"] {
            let mut p = plane(false);
            let size = p.wm.config().font_size_pt;
            let e = err_of(&call(&mut p, "workspace.fontsize", &format!(r#"{{"size":30,"command":"{command}"}}"#)));
            assert!(refused(&e, FONT_PATH), "{command}: [{e}]");
            assert_eq!(p.wm.config().font_size_pt, size, "{command}: partly applied");
        }
    });
}

#[test]
fn font_commands_work_with_the_flag_and_without_a_path() {
    in_temp_cwd(|dir| {
        std::fs::create_dir_all(dir.join("realdir")).unwrap();
        for s in SURFACES {
            let mut p = plane(true);
            over(&mut p, s, ":font scan ./realdir");
            assert!(p.wm.fonts_window_mut().last_status.as_deref().unwrap_or("").contains("SCANNED FONTS DIR"), "{s:?}");
            for cmd in [":font scan", ":font list", ":font ibm3270"] {
                let e = over(&mut plane(false), s, cmd);
                assert!(!e.contains("allow_config_write"), "{s:?} {cmd} [{e}]");
            }
        }
    });
}

fn theme_state(p: &AutomationControlPlane) -> String {
    let id = p.wm.active_pane_id();
    format!(
        "{:?} {} {:?} {}",
        p.wm.config().theme,
        p.wm.config().custom_palette_override.is_some(),
        p.wm.pane_chrome(id),
        p.wm.mcp_console().active
    )
}

fn write_theme_file(path: &std::path::Path) {
    use bilterm::ui::theme::ThemePreset;
    use bilterm::ui::theme_import::{OpenColorScheme, export_open_theme_toml};
    let preset = ThemePreset::all()[2];
    std::fs::write(path, export_open_theme_toml(&OpenColorScheme::from_preset(preset))).unwrap();
}

const THEME_FORMS: &[&str] = &[
    ":theme import {}",
    ":theme load {}",
    ":theme {}",
    ":theme list {}",
    ":theme browse {}",
    ":browse {}",
    ":theme global {}",
    ":itermcolors {}",
    ":window theme {}",
    ":window theme import {}",
    ":window theme browse {}",
    ":window browse {}",
    ":theme window {}",
];

#[test]
fn theme_paths_need_the_flag() {
    in_temp_cwd(|dir| {
        write_theme_file(&dir.join("real.toml"));
        assert_path_refused(THEME_FORMS, ["./real.toml", "./gone.toml"], THEME_PATH, theme_state);
    });
}

#[test]
fn theme_paths_work_with_the_flag_and_names_stay_open() {
    in_temp_cwd(|dir| {
        write_theme_file(&dir.join("real.toml"));
        for s in SURFACES {
            for form in [":theme import {}", ":window theme {}"] {
                let mut p = plane(true);
                let before = theme_state(&p);
                let e = over(&mut p, s, &form.replace("{}", "./real.toml"));
                assert_ne!(theme_state(&p), before, "{s:?} {form} [{e}]");
            }
            for cmd in [
                ":theme browse",
                ":theme import",
                ":theme list",
                ":theme dracula",
                ":theme global dracula",
                ":window theme dracula",
                ":window theme browse",
                ":window theme",
            ] {
                let e = over(&mut plane(false), s, cmd);
                assert!(!e.contains("allow_config_write"), "{s:?} {cmd} [{e}]");
            }
        }
    });
}

// 13. Every spelling that reaches a file, directory, URL or fetch: the gate sits where it is used
/// What a flag-off caller could learn or change. Font family text is left out: an unknown verb is
/// taken as a family name, which touches no file.
fn lookup_state(p: &AutomationControlPlane) -> String {
    let id = p.wm.active_pane_id();
    let mut fonts: Vec<String> =
        bilterm::pane::typography::registered_custom_fonts().into_iter().map(|(f, _)| f).collect();
    fonts.retain(|f| f.starts_with("zz"));
    format!(
        "{:?} {} {:?} {:?} {}",
        p.wm.config().theme,
        p.wm.config().custom_palette_override.is_some(),
        p.wm.pane_chrome(id),
        p.wm.mcp_console().file_browser.as_ref().map(|f| f.current_dir.clone()),
        fonts.join(",")
    )
}

/// Runs `cmd` with `target` present and then absent. With the flag off both runs must give the same
/// reply and change nothing: no file was looked up.
fn blind_case(s: Surface, cmd: &str, target: &std::path::Path, make: fn(&std::path::Path), open: &mut Vec<String>) {
    let mut seen = Vec::new();
    for present in [true, false] {
        if present {
            make(target);
        }
        let mut p = plane(false);
        let before = lookup_state(&p);
        let e = over(&mut p, s, cmd);
        if lookup_state(&p) != before {
            open.push(format!("{s:?} {cmd}: state changed (present={present}) [{e}]"));
        }
        seen.push(e);
        if present {
            let _ = std::fs::remove_file(target);
            let _ = std::fs::remove_dir_all(target);
        }
    }
    if seen[0] != seen[1] {
        open.push(format!("{s:?} {cmd}: replies differ [{}] [{}]", seen[0], seen[1]));
    }
}

fn spellings(verb: &str) -> [String; 3] {
    let mut mixed = verb.to_string();
    mixed[..1].make_ascii_uppercase();
    [verb.to_string(), verb.to_ascii_uppercase(), mixed]
}

fn make_font(path: &std::path::Path) {
    std::fs::write(path, "not really a font").unwrap();
}

fn make_font_dir(path: &std::path::Path) {
    std::fs::create_dir_all(path).unwrap();
    std::fs::write(path.join("zzdirfont.ttf"), "not really a font").unwrap();
}

#[test]
fn no_font_spelling_reads_a_file_without_the_flag() {
    in_temp_cwd(|dir| {
        let file = dir.join("zzfont.ttf");
        let fontdir = dir.join("zzdir");
        let mut open = Vec::new();
        for s in [Surface::Rpc, Surface::Mcp] {
            for prefix in ["", "all ", "pane 1 ", "ALL ", "Pane 1 "] {
                for head in [":font", ":FONT", ":panefont", ":winfont"] {
                    for verb in ["add", "file", "load"].iter().flat_map(|v| spellings(v)) {
                        for arg in ["./zzfont.ttf", "\"./zzfont.ttf\"", "'./zzfont.ttf'"] {
                            blind_case(s, &format!("{head} {prefix}{verb} {arg}"), &file, make_font, &mut open);
                        }
                    }
                    for verb in ["scan", "dir"].iter().flat_map(|v| spellings(v)) {
                        blind_case(s, &format!("{head} {prefix}{verb} ./zzdir"), &fontdir, make_font_dir, &mut open);
                    }
                }
            }
        }
        assert!(open.is_empty(), "open ({}): {}", open.len(), open.iter().take(8).cloned().collect::<Vec<_>>().join("; "));
    });
}

#[test]
fn google_fonts_need_the_flag() {
    in_temp_cwd(|_| {
        // `vt323` is bundled: no spelling here touches the network even when let through.
        for cmd in [
            ":font google vt323",
            ":font gfont vt323",
            ":font all google vt323",
            ":font pane 1 google vt323",
            ":font google \"VT323\"",
            ":font add https://fonts.google.com/specimen/VT323",
        ] {
            for s in [Surface::Rpc, Surface::Mcp] {
                let mut p = plane(false);
                let before = font_state(&p);
                let e = over(&mut p, s, cmd);
                assert!(refused(&e, FONT_PATH), "{s:?} {cmd}: [{e}]");
                assert_eq!(font_state(&p), before, "{s:?} {cmd}");
            }
            let mut p = plane(false);
            let command = cmd.strip_prefix(":font ").unwrap();
            let params = format!(r#"{{"command":{}}}"#, json_str(command));
            let e = err_of(&call(&mut p, "workspace.fontsize", &params));
            assert!(refused(&e, FONT_PATH), "workspace.fontsize {command}: [{e}]");
        }
        let mut p = plane(true);
        assert_eq!(err_of(&rpc(&mut p, ":font google vt323")), "");
    });
}

#[test]
fn no_theme_spelling_reads_a_path_without_the_flag() {
    in_temp_cwd(|dir| {
        let file = dir.join("zzreal.toml");
        let mut forms: Vec<String> = Vec::new();
        for verb in ["import", "load", "browse", "files", "dir", "open", "explorer", "list", "ls", "itermcolors", "global", "all"] {
            for v in spellings(verb) {
                for head in [":theme", ":window theme", ":window themes", ":theme window", ":theme pane", ":window color", ":itermcolors"] {
                    forms.push(format!("{head} {v} {{}}"));
                }
            }
        }
        for head in [":browse", ":files", ":filebrowser", ":explorer", ":theme", ":THEME", ":window browse", ":window files", ":window explorer", ":window theme"] {
            forms.push(format!("{head} {{}}"));
        }
        let mut open = Vec::new();
        for form in &forms {
            for arg in ["./zzreal.toml", "\"./zzreal.toml\"", "'./zzreal.toml'"] {
                for s in [Surface::Rpc, Surface::Mcp] {
                    blind_case(s, &form.replace("{}", arg), &file, write_theme_file, &mut open);
                }
            }
        }
        assert!(open.is_empty(), "open ({}): {}", open.len(), open.iter().take(8).cloned().collect::<Vec<_>>().join("; "));
    });
}

#[test]
fn a_bare_name_never_looks_up_a_file_without_the_flag() {
    in_temp_cwd(|dir| {
        std::fs::create_dir_all(dir.join("themes")).unwrap();
        let mut open = Vec::new();
        for file in [dir.join("zzname"), dir.join("themes").join("zzname.toml")] {
            for form in [
                ":theme zzname",
                ":theme zzname extra",
                ":theme global zzname",
                ":theme all zzname",
                ":window theme zzname",
                ":theme window zzname",
                ":window color zzname",
                ":itermcolors zzname",
                ":theme list zzname",
                ":theme import zzname",
                ":theme browse zzname",
                ":browse zzname",
                ":window theme \"zzname\"",
                ":theme global \"zzname\"",
            ] {
                for s in SURFACES {
                    blind_case(s, form, &file, write_theme_file, &mut open);
                }
            }
        }
        assert!(open.is_empty(), "open ({}): {}", open.len(), open.iter().take(8).cloned().collect::<Vec<_>>().join("; "));
    });
}

#[test]
fn a_person_still_loads_a_theme_by_bare_name() {
    in_temp_cwd(|dir| {
        assert!(parse_colon_command(":theme zzname").unwrap().is_err());
        write_theme_file(&dir.join("zzname"));
        for cmd in [":theme zzname", ":theme global zzname"] {
            let mut wm = WindowManager::new_headless(24, 80);
            run_local(&mut wm, cmd);
            assert!(wm.config().custom_palette_override.is_some(), "{cmd}");
        }
        let mut wm = WindowManager::new_headless(24, 80);
        run_local(&mut wm, ":window theme zzname");
        assert!(wm.pane_chrome(wm.active_pane_id()).palette.is_some());
    });
}

#[test]
fn rows_of_the_bare_theme_picker_stay_usable_without_the_flag() {
    in_temp_cwd(|dir| {
        std::fs::create_dir_all(dir.join("themes")).unwrap();
        write_theme_file(&dir.join("themes").join("zzpicked.toml"));
        let mut p = plane(false);
        assert_eq!(err_of(&rpc(&mut p, ":window theme")), "");
        let row = p.wm.mcp_console().view_lines.iter().position(|l| l.contains("zzpicked")).expect("row");
        p.wm.mcp_console_mut().selected_row = row;
        type_key(&mut p, "Enter");
        let id = p.wm.active_pane_id();
        assert_eq!(p.wm.pane_chrome(id).theme_name.as_deref(), Some("zzpicked"), "status: {}", status(&p));
    });
}

fn type_key(p: &mut AutomationControlPlane, key: &str) {
    let r = call(p, "pane.send_keys", &format!(r#"{{"keys":[{}]}}"#, json_str(key)));
    assert_eq!(err_of(&r), "");
}

#[test]
fn a_typed_import_is_refused_again_after_a_picker_row_ran() {
    in_temp_cwd(|dir| {
        std::fs::create_dir_all(dir.join("themes")).unwrap();
        write_theme_file(&dir.join("themes").join("zzpicked.toml"));
        write_theme_file(&dir.join("zzreal.toml"));
        let mut p = plane(false);
        assert_eq!(err_of(&rpc(&mut p, ":window theme")), "");
        let row = p.wm.mcp_console().view_lines.iter().position(|l| l.contains("zzpicked")).expect("row");
        p.wm.mcp_console_mut().selected_row = row;
        type_key(&mut p, "Enter");
        let id = p.wm.active_pane_id();
        assert_eq!(p.wm.pane_chrome(id).theme_name.as_deref(), Some("zzpicked"), "status: {}", status(&p));
        p.wm.mcp_console_mut().active = false;
        for cmd in [":theme import ./zzreal.toml", ":window theme import ./zzreal.toml"] {
            let e = over(&mut p, Surface::Keys, cmd);
            assert!(refused(&e, THEME_PATH), "{cmd}: [{e}]");
        }
    });
}

#[test]
fn a_local_bare_name_is_found_again_after_an_api_call() {
    in_temp_cwd(|dir| {
        write_theme_file(&dir.join("zzname"));
        let mut p = plane(false);
        assert!(err_of(&rpc(&mut p, ":theme zzname")).contains("Usage"));
        run_local(&mut p.wm, ":theme zzname");
        assert!(p.wm.config().custom_palette_override.is_some(), "status: {}", status(&p));
    });
}

fn write_plan(dir: &std::path::Path, name: &str, body: &str) -> String {
    let file = dir.join(name);
    std::fs::write(&file, body).unwrap();
    format!(":swarm load {}", file.display())
}

const BAD_SYNTAX_PLAN: &str = "this is marker-syntax-4471 not toml\n";

#[test]
fn a_swarm_plan_parse_error_hides_file_text_without_the_flag() {
    with_temp_xdg(|dir| {
        let cmd = write_plan(dir, "bad.toml", BAD_SYNTAX_PLAN);
        let path = dir.join("bad.toml").display().to_string();
        for way in ["swarm.load", "wm.command", "mcp", "keys"] {
            let mut p = plane(false);
            let e = match way {
                "swarm.load" => err_of(&call(&mut p, "swarm.load", &format!(r#"{{"path":{}}}"#, json_str(&path)))),
                "wm.command" => err_of(&rpc(&mut p, &cmd)),
                "mcp" => over(&mut p, Surface::Mcp, &cmd),
                _ => {
                    // Typed keys cannot carry every temp path, so run from the file's directory.
                    let back = std::env::current_dir().unwrap();
                    std::env::set_current_dir(dir).unwrap();
                    let e = over(&mut p, Surface::Keys, ":swarm load bad.toml");
                    std::env::set_current_dir(back).unwrap();
                    e
                }
            };
            assert!(!e.contains("marker-syntax-4471"), "{way}: [{e}]");
            assert!(e.contains("line 1, column "), "{way}: [{e}]");
            assert!(!status(&p).contains("marker-syntax-4471"), "{way}: [{}]", status(&p));
        }
    });
}

#[test]
fn a_swarm_plan_type_or_key_error_quotes_nothing_without_the_flag() {
    with_temp_xdg(|dir| {
        for (name, body, marker) in [
            ("type.toml", "[swarm]\nmax_parallel = \"marker-type-4472\"\n", "marker-type-4472"),
            ("dup.toml", "marker_dup_4473 = 1\nmarker_dup_4473 = 2\n", "marker_dup_4473"),
        ] {
            let cmd = write_plan(dir, name, body);
            let mut p = plane(false);
            let e = err_of(&rpc(&mut p, &cmd));
            assert!(e.contains("swarm load: TOML parse error at line 2, column "), "{name}: [{e}]");
            assert!(!e.contains(marker), "{name}: [{e}]");
            assert!(!status(&p).contains(marker), "{name}: [{}]", status(&p));
        }
    });
}

#[test]
fn a_swarm_plan_parse_error_keeps_full_detail_with_the_flag_and_for_a_person() {
    with_temp_xdg(|dir| {
        let cmd = write_plan(dir, "bad.toml", BAD_SYNTAX_PLAN);
        let e = err_of(&rpc(&mut plane(true), &cmd));
        assert!(e.contains("marker-syntax-4471"), "[{e}]");
        let mut wm = WindowManager::new_headless(24, 80);
        run_local(&mut wm, &cmd);
        let shown = wm.active_pane().status_message().unwrap_or_default();
        assert!(shown.contains("marker-syntax-4471"), "[{shown}]");
    });
}

#[test]
fn a_valid_swarm_plan_loads_without_the_flag() {
    with_temp_xdg(|dir| {
        let cmd = write_plan(dir, "ok.toml", "[[node]]\nid = \"one\"\nprompt = \"do it\"\n");
        let mut p = plane(false);
        assert_eq!(err_of(&rpc(&mut p, &cmd)), "");
        assert!(p.wm.swarm_surface().swarm.is_some(), "status: {}", status(&p));
    });
}

// 14. The owner list: `[api] settable_keys` reopens named keys
/// A plane whose owner list is `list` (TOML array text), as loaded from config.toml.
fn owned(flag: bool, list: &str) -> AutomationControlPlane {
    let mut p = plane(flag);
    let text = format!("[api]\nallow_config_write = {flag}\nsettable_keys = {list}\n");
    p.wm.config_mut().api = BiltermConfig::from_toml_str(&text).unwrap().api;
    p
}

fn not_open(key: &str) -> String {
    format!("`{key}` cannot be changed over the API: add it to [api] settable_keys in config.toml")
}

/// `true` when the RPC `:set` succeeds and changes the config.
fn opens(list: &str, cmd: &str) -> bool {
    let mut p = owned(true, list);
    let before = p.wm.config().clone();
    err_of(&rpc(&mut p, cmd)).is_empty() && *p.wm.config() != before
}

#[test]
fn an_empty_owner_list_refuses_an_unlisted_key_on_every_surface() {
    with_temp_xdg(|_| {
        for s in SURFACES {
            let mut p = owned(true, "[]");
            let e = over(&mut p, s, ":set confirm_quit false");
            assert!(e.contains(&not_open("confirm_quit")), "{s:?} [{e}]");
            assert!(p.wm.config().confirm_quit, "{s:?}");
        }
    });
}

#[test]
fn an_exact_entry_opens_that_key_and_no_other() {
    with_temp_xdg(|_| {
        for s in SURFACES {
            let mut p = owned(true, r#"[" confirm_quit "]"#);
            let e = over(&mut p, s, ":set confirm_quit false");
            assert!(!p.wm.config().confirm_quit, "{s:?} [{e}]");
        }
        let list = r#"["confirm_quit"]"#;
        assert!(!opens(list, ":set session_restore_processes true"));
        assert!(!opens(list, ":set stt.provider mock"));
    });
}

#[test]
fn a_section_entry_opens_the_keys_below_it_and_no_look_alike() {
    with_temp_xdg(|_| {
        assert!(opens(r#"["stt.*"]"#, ":set stt.endpoint http://example.invalid/"));
        assert!(opens(r#"["keys.*"]"#, ":set keys.which_key false"));
        assert!(!opens(r#"["keys.*"]"#, ":set keybindings.Ctrl+G :help"));
        assert!(!opens(r#"["stt.*"]"#, ":set confirm_quit false"));
    });
}

#[test]
fn a_star_entry_opens_an_unlisted_key() {
    with_temp_xdg(|_| {
        assert!(opens(r#"["*"]"#, ":set confirm_quit false"));
    });
}

#[test]
fn the_floor_stays_shut_whatever_the_owner_list_says() {
    with_temp_xdg(|_| {
        let explicit = r#"["*", "api", "api.*", "api.allow_config_write", "api.settable_keys",
            "director.*", "director.advisor_timeout_secs", "links.*", "links.editor"]"#
            .replace('\n', " ");
        let cases = [
            (":set api.allow_quick_terminal_write true", "[api]"),
            (":set api.settable_keys [\"*\"]", "[api]"),
            (":set api.allow_config_write true", "[api]"),
            (":set api {allow_dispatch_hooks = true}", "[api]"),
            (":set director.advisor_timeout_secs 5", "[director]"),
            (":set links.editor vim", "[links]"),
        ];
        let mut open = Vec::new();
        for list in [r#"["*"]"#, explicit.as_str()] {
            for (cmd, section) in cases {
                for s in SURFACES {
                    let mut p = owned(true, list);
                    let before = p.wm.config().clone();
                    let e = over(&mut p, s, cmd);
                    let same = p.wm.config().api == before.api
                        && p.wm.config().links == before.links
                        && p.wm.config().director == before.director;
                    if !e.contains(&format!("the {section} section cannot be changed over the API")) || !same {
                        open.push(format!("{s:?} {cmd} [{e}]"));
                    }
                }
            }
        }
        assert!(open.is_empty(), "floor open: {}", open.join("; "));
    });
}

#[test]
fn with_the_switch_off_a_star_entry_opens_nothing() {
    with_temp_xdg(|_| {
        for s in SURFACES {
            let mut p = owned(false, r#"["*"]"#);
            let e = over(&mut p, s, ":set confirm_quit false");
            assert!(e.contains(DISABLED), "{s:?} [{e}]");
            assert!(p.wm.config().confirm_quit, "{s:?}");
        }
    });
}

fn api_save(p: &mut AutomationControlPlane) -> String {
    let r = rpc(p, ":config save");
    assert_eq!(err_of(&r), "");
    r.get("result").and_then(|x| x.get("data")).and_then(|d| d.get("written")).expect("written").to_json_string()
}

fn floor_changes(wm: &mut WindowManager) {
    run_local(wm, ":set links.editor vim");
    run_local(wm, ":set director.advisor_timeout_secs 5");
    run_local(wm, ":set api.allow_clipboard_image true");
}

#[test]
fn api_config_save_writes_an_owner_opened_key_and_nothing_unopened() {
    with_temp_xdg(|dir| {
        let mut p = owned(true, r#"["confirm_quit"]"#);
        person_changes(&mut p.wm);
        floor_changes(&mut p.wm);
        assert_eq!(err_of(&rpc(&mut p, ":set confirm_quit false")), "");
        assert_eq!(api_save(&mut p), r#"["confirm_quit"]"#);
        let text = std::fs::read_to_string(dir.join("bilterm").join("config.toml")).unwrap();
        assert!(text.contains("confirm_quit = false"), "{text}");
        for bad in ["cli_command", "session_restore_processes", "[api]", "[links]", "[director]"] {
            assert!(!text.contains(bad), "{bad} persisted: {text}");
        }
    });
}

#[test]
fn api_config_save_with_a_star_entry_still_writes_no_floor_key() {
    with_temp_xdg(|dir| {
        let mut p = owned(true, r#"["*"]"#);
        person_changes(&mut p.wm);
        floor_changes(&mut p.wm);
        let written = api_save(&mut p);
        assert!(written.contains("stt.cli_command") && written.contains("session_restore_processes"), "{written}");
        let text = std::fs::read_to_string(dir.join("bilterm").join("config.toml")).unwrap();
        for bad in ["[api]", "settable_keys", "[links]", "[director]"] {
            assert!(!text.contains(bad), "{bad} persisted: {text}");
        }
    });
}

#[test]
fn a_person_sets_the_owner_list_and_any_key_at_the_local_prompt() {
    with_temp_xdg(|_| {
        let mut wm = WindowManager::new_headless(24, 80);
        run_local(&mut wm, r#":set api.settable_keys ["keys.profile", "stt.*"]"#);
        run_local(&mut wm, ":set confirm_quit false");
        assert!(!wm.config().confirm_quit);
        let got = dotted::get_key(wm.config(), "api.settable_keys").unwrap();
        assert!(got.contains("keys.profile") && got.contains("stt.*"), "{got}");
    });
}

const MALFORMED: &[&str] = &["", "   ", "**", "confirm*", "confirm_*", "*.confirm_quit", ".*", "confirm _quit", "stt.**"];

#[test]
fn malformed_entries_open_nothing() {
    with_temp_xdg(|_| {
        for entry in MALFORMED {
            let list = format!("[{}]", json_str(entry));
            assert!(!opens(&list, ":set confirm_quit false"), "{entry:?}");
            assert!(!opens(&list, ":set stt.provider mock"), "{entry:?}");
        }
    });
}

#[test]
fn a_malformed_entry_is_reported_as_a_config_error() {
    with_temp_xdg(|dir| {
        let file = dir.join("bad.toml");
        for entry in MALFORMED {
            let list = format!("[{}]", json_str(entry));
            std::fs::write(&file, format!("[api]\nsettable_keys = {list}\n")).unwrap();
            let e = BiltermConfig::load(&file).expect_err(entry);
            assert!(e.contains("[api] settable_keys"), "{e}");
            let mut wm = WindowManager::new_headless(24, 80);
            run_local(&mut wm, &format!(":set api.settable_keys {list}"));
            assert_eq!(dotted::get_key(wm.config(), "api.settable_keys").unwrap(), "[]", "{entry:?}");
        }
    });
}

// 15. No path route writes bilterm's own config file
const CONFIG_REFUSED: &str = "bilterm's config file cannot be written over the API";
const CONFIG_TEXT: &str = "# keep me\nfont_size_pt = 14\n";

/// Runs `f` with the config file present and the config folder as working directory.
fn in_config_dir(f: impl FnOnce(&std::path::Path)) {
    with_temp_xdg(|root| {
        let dir = root.join("bilterm");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("config.toml"), CONFIG_TEXT).unwrap();
        let back = std::env::current_dir().unwrap();
        std::env::set_current_dir(&dir).unwrap();
        let out = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(&dir)));
        std::env::set_current_dir(back).unwrap();
        if let Err(e) = out {
            std::panic::resume_unwind(e);
        }
    });
}

fn config_bytes(dir: &std::path::Path) -> String {
    std::fs::read_to_string(dir.join("config.toml")).unwrap()
}

/// The config file by its own name and by every other name the platform offers.
fn config_names(dir: &std::path::Path) -> Vec<&'static str> {
    #[allow(unused_mut)]
    let mut names = vec!["config.toml"];
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(dir.join("config.toml"), dir.join("link.toml")).unwrap();
        std::fs::hard_link(dir.join("config.toml"), dir.join("hard.toml")).unwrap();
        names.extend(["link.toml", "hard.toml"]);
    }
    names
}

fn editor_on(name: &str) -> AutomationControlPlane {
    let mut p = plane(true);
    assert_eq!(err_of(&rpc(&mut p, &format!(":edit {name}"))), "");
    assert_eq!(err_of(&rpc(&mut p, ":editor insert zz")), "");
    p
}

#[test]
fn an_api_editor_save_cannot_write_the_config_file() {
    in_config_dir(|dir| {
        let mut open = Vec::new();
        let mut check = |label: String, e: String| {
            if !e.contains(CONFIG_REFUSED) || config_bytes(dir) != CONFIG_TEXT {
                open.push(format!("{label} [{e}]"));
                std::fs::write(dir.join("config.toml"), CONFIG_TEXT).unwrap();
            }
        };
        for name in config_names(dir) {
            let e = err_of(&call(&mut editor_on(name), "editor.save", r#"{"force":true}"#));
            check(format!("editor.save {name}"), e);
            let e = rpc(&mut editor_on(name), ":editor save --force").to_json_string();
            check(format!("wm.command save {name}"), e);
            let (_, text) = mcp(&mut editor_on(name), ":editor save");
            check(format!("mcp save {name}"), text);
            let mut p = editor_on(name);
            type_key(&mut p, "Ctrl+s");
            let shown = p.wm.active_pane().editor().and_then(|e| e.message.clone()).unwrap_or_default();
            check(format!("typed Ctrl+S {name}"), shown);
            let mut p = editor_on("other.txt");
            let e = err_of(&call(&mut p, "editor.save_as", &format!(r#"{{"path":"{name}","force":true}}"#)));
            check(format!("editor.save_as {name}"), e);
            let e = rpc(&mut p, &format!(":editor saveas {name} --force")).to_json_string();
            check(format!("wm.command saveas {name}"), e);
        }
        assert!(open.is_empty(), "open: {}", open.join("; "));
    });
}

#[test]
fn appearance_export_and_history_save_cannot_write_the_config_file() {
    in_config_dir(|dir| {
        let mut open = Vec::new();
        for name in config_names(dir) {
            for cmd in [":appearance export", ":history save"] {
                for s in SURFACES {
                    let e = over(&mut plane(true), s, &format!("{cmd} {name}"));
                    if !e.contains(CONFIG_REFUSED) || config_bytes(dir) != CONFIG_TEXT {
                        open.push(format!("{s:?} {cmd} {name} [{e}]"));
                        std::fs::write(dir.join("config.toml"), CONFIG_TEXT).unwrap();
                    }
                }
            }
        }
        assert!(open.is_empty(), "open: {}", open.join("; "));
    });
}

#[test]
fn recordings_theme_exports_and_snapshots_cannot_write_the_config_file() {
    in_config_dir(|dir| {
        let mut open = Vec::new();
        let mut check = |label: &str, e: String| {
            if !e.contains(CONFIG_REFUSED) || config_bytes(dir) != CONFIG_TEXT {
                open.push(format!("{label} [{e}]"));
                std::fs::write(dir.join("config.toml"), CONFIG_TEXT).unwrap();
            }
        };
        let confined = || plane(true).with_snapshot_dir(dir.to_path_buf());
        for cmd in [":record start config.toml", ":record pane config.toml", ":theme export config.toml"] {
            let mut p = confined();
            let e = err_of(&rpc(&mut p, cmd));
            let _ = rpc(&mut p, ":record stop");
            check(cmd, e);
        }
        check("ppm_path", err_of(&call(&mut confined(), "workspace.snapshot", r#"{"ppm_path":"config.toml"}"#)));
        // Typed keys are confined to the snapshot folder too.
        let mut p = confined();
        type_over_api(&mut p, ":record start config.toml");
        let e = status(&p);
        type_over_api(&mut p, ":record stop");
        check("typed record", e);
        assert!(open.is_empty(), "open: {}", open.join("; "));
    });
}

#[test]
fn a_sibling_file_in_the_config_folder_is_still_written() {
    in_config_dir(|dir| {
        assert_eq!(err_of(&call(&mut editor_on("notes.txt"), "editor.save", "{}")), "");
        let mut p = editor_on("typed.txt");
        type_key(&mut p, "Ctrl+s");
        assert_eq!(err_of(&rpc(&mut plane(true), ":appearance export look.toml")), "");
        assert_eq!(err_of(&rpc(&mut plane(true), ":history save cmds.sh")), "");
        for name in ["notes.txt", "typed.txt", "look.toml", "cmds.sh"] {
            assert!(dir.join(name).is_file(), "{name}");
        }
    });
}

#[test]
fn a_person_can_still_write_the_config_file() {
    in_config_dir(|dir| {
        let mut wm = WindowManager::new_headless(24, 80);
        run_local(&mut wm, ":edit config.toml");
        run_local(&mut wm, ":editor insert # mine ");
        run_local(&mut wm, ":editor save");
        assert!(config_bytes(dir).contains("# mine"), "{}", config_bytes(dir));
        run_local(&mut wm, ":appearance export config.toml");
        assert!(!config_bytes(dir).contains("# mine"));
    });
}

#[test]
fn a_config_file_given_on_the_command_line_is_protected_too() {
    in_config_dir(|dir| {
        std::fs::write(dir.join("mine.toml"), CONFIG_TEXT).unwrap();
        bilterm::config::protected::note_config_path(&dir.join("mine.toml"));
        let e = err_of(&rpc(&mut plane(true), ":appearance export mine.toml"));
        assert!(e.contains(CONFIG_REFUSED), "{e}");
        assert_eq!(std::fs::read_to_string(dir.join("mine.toml")).unwrap(), CONFIG_TEXT);
    });
}

// 16. Typed keys follow the file rules of the RPC forms

const EDITOR_FILES: &str = "editor file access over the API is disabled";

fn type_text(p: &mut AutomationControlPlane, text: &str) {
    for c in text.chars() {
        type_key(p, &c.to_string());
    }
}

fn editor_message(p: &AutomationControlPlane) -> String {
    p.wm.active_pane().editor().and_then(|e| e.message.clone()).unwrap_or_default()
}

#[test]
fn typed_editor_keys_cannot_save_a_file_without_the_flag() {
    in_temp_cwd(|dir| {
        for opener in ["Ctrl+o", "Ctrl+s"] {
            let mut p = plane(false);
            assert_eq!(err_of(&rpc(&mut p, ":edit")), "");
            type_text(&mut p, "x");
            type_key(&mut p, opener);
            type_text(&mut p, "typed.txt");
            type_key(&mut p, "Enter");
            let wrote = dir.join("typed.txt").exists();
            let _ = std::fs::remove_file(dir.join("typed.txt"));
            assert!(!wrote, "{opener} wrote a file");
            assert!(editor_message(&p).contains(EDITOR_FILES), "{opener}: [{}]", editor_message(&p));
        }
    });
}

#[test]
fn typed_editor_save_as_stays_under_the_working_directory_with_the_flag() {
    in_temp_cwd(|dir| {
        let name = format!("biltermgateescape{}.txt", std::process::id());
        let outside = std::env::current_dir().unwrap().parent().unwrap().join(&name);
        let mut p = plane(true);
        assert_eq!(err_of(&rpc(&mut p, ":edit")), "");
        type_key(&mut p, "Ctrl+o");
        type_text(&mut p, &format!("../{name}"));
        type_key(&mut p, "Enter");
        let escaped = outside.exists();
        let _ = std::fs::remove_file(&outside);
        assert!(!escaped, "typed save-as left the working directory: [{}]", editor_message(&p));
        assert!(editor_message(&p).contains("API callers may only use files under"), "[{}]", editor_message(&p));
        // Inside the working directory it still saves.
        type_key(&mut p, "Ctrl+o");
        type_text(&mut p, "inside.txt");
        type_key(&mut p, "Enter");
        assert!(dir.join("inside.txt").exists(), "[{}]", editor_message(&p));
    });
}

#[test]
fn a_typed_record_start_cannot_choose_a_folder() {
    in_temp_cwd(|dir| {
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        for flag in [false, true] {
            let mut p = plane(flag);
            for target in ["typed.cast", "sub/typed.cast"] {
                type_over_api(&mut p, &format!(":record start {target}"));
                type_over_api(&mut p, ":record stop");
                let wrote = dir.join(target).exists();
                let _ = std::fs::remove_file(dir.join(target));
                assert!(!wrote, "flag {flag}: typed :record start {target} wrote into the working directory");
            }
        }
    });
}

#[test]
fn a_typed_canvas_export_cannot_choose_a_folder() {
    in_temp_cwd(|dir| {
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        for flag in [false, true] {
            let mut p = plane(flag);
            for target in ["typed.svg", "sub/typed.svg"] {
                type_over_api(&mut p, &format!(":canvas export {target}"));
                let wrote = dir.join(target).exists();
                let _ = std::fs::remove_file(dir.join(target));
                assert!(!wrote, "flag {flag}: typed :canvas export {target} wrote into the working directory");
            }
        }
    });
}

/// A guard, not a fix: the compose popup offers no save-as today, and must not grow one for typed keys.
#[test]
fn typed_keys_cannot_save_the_compose_draft_to_a_file() {
    in_temp_cwd(|dir| {
        for flag in [false, true] {
            let mut p = plane(flag);
            assert_eq!(err_of(&rpc(&mut p, ":compose open")), "");
            type_text(&mut p, "x");
            // The draft is kept between popups, so only its end is known.
            assert!(p.wm.prompt_popup_text().ends_with('x'), "the popup takes typed keys");
            for chord in ["Ctrl+o", "Ctrl+Alt+o", "Ctrl+Alt+s"] {
                type_key(&mut p, chord);
                type_text(&mut p, "draft.txt");
                type_key(&mut p, "Enter");
                let wrote = dir.join("draft.txt").exists();
                let _ = std::fs::remove_file(dir.join("draft.txt"));
                assert!(!wrote, "flag {flag}: {chord} in the compose popup wrote a file");
            }
        }
    });
}

// 17. Typed keys and the quick terminal

/// A control plane with a line of links on the workspace pane and on the visible quick terminal.
fn quick_plane(quick_write: bool) -> AutomationControlPlane {
    let mut p = plane(true);
    p.wm.config_mut().api.allow_quick_terminal_write = quick_write;
    p.wm.resize_all(ratatui::layout::Rect::new(0, 0, 80, 24)).unwrap();
    p.wm.active_pane_mut().process_pty_output(b"\r\nsee https://example.invalid/a\r\n");
    p.wm.quick_terminal_mut().visible = true;
    p.wm.active_pane_mut().process_pty_output(b"\r\nsee https://example.invalid/q\r\n");
    p
}

fn keys(p: &mut AutomationControlPlane, chords: &[&str]) -> String {
    let arr = JsonValue::Array(chords.iter().map(|c| JsonValue::String((*c).into())).collect()).to_json_string();
    err_of(&call(p, "pane.send_keys", &format!(r#"{{"keys":{arr}}}"#)))
}

/// Prompt text, last PTY write, hints, copy mode, prompt mode and visibility of the quick terminal.
fn quick_state(p: &AutomationControlPlane) -> String {
    let q = p.wm.quick_terminal();
    format!(
        "{:?} {:?} {} {:?} {} {:?} {}",
        q.pane.prompt().text(),
        q.pane.last_pty_write(),
        q.pane.hints_mode().active,
        q.pane.hints_mode().mode,
        q.pane.copy_mode().active,
        q.pane.effective_routing_mode(),
        q.visible
    )
}

fn person_key(wm: &mut WindowManager, code: crossterm::event::KeyCode) {
    let key = crossterm::event::KeyEvent::new(code, crossterm::event::KeyModifiers::NONE);
    bilterm::input::handle_wm_key_event(wm, key).unwrap();
}

fn assert_quick_refusal(e: &str, sent: usize, of: usize) {
    for part in ["allow_quick_terminal_write", ":quake hide", "wm.command", "pane.send", "pane id"] {
        assert!(e.contains(part), "{part} missing in: {e}");
    }
    assert!(e.contains(&format!("{sent} of {of} chords sent")), "{e}");
    assert!(!e.contains("window holds the keyboard"), "{e}");
}

#[test]
fn typed_text_and_enter_do_not_reach_the_quick_terminal() {
    let mut p = quick_plane(false);
    let before = quick_state(&p);
    assert_quick_refusal(&keys(&mut p, &["l", "s", "Enter"]), 0, 3);
    assert_quick_refusal(&keys(&mut p, &["Enter"]), 0, 1);
    assert_eq!(quick_state(&p), before);
}

#[test]
fn typed_keys_do_not_reach_a_raw_quick_terminal() {
    let mut p = quick_plane(false);
    p.wm.active_pane_mut().process_pty_output(b"\x1b[?1049h");
    let before = quick_state(&p);
    assert_quick_refusal(&keys(&mut p, &["x", "Enter"]), 0, 2);
    assert_eq!(quick_state(&p), before);
}

#[test]
fn pane_level_chords_change_nothing_on_the_quick_terminal() {
    for chord in ["f3", "alt+f", "f4", "f12", "ctrl+g", "tab", "esc"] {
        let mut p = quick_plane(false);
        let before = quick_state(&p);
        assert_quick_refusal(&keys(&mut p, &[chord]), 0, 1);
        assert_eq!(quick_state(&p), before, "{chord}");
    }
}

#[test]
fn typed_keys_do_not_drive_hints_a_person_opened_on_the_quick_terminal() {
    let mut p = quick_plane(false);
    run_local(&mut p.wm, ":hints");
    let before = quick_state(&p);
    for chord in ["a", "tab", "Enter", "esc"] {
        assert_quick_refusal(&keys(&mut p, &[chord]), 0, 1);
    }
    assert_eq!(quick_state(&p), before);
}

#[test]
fn a_chord_after_the_one_that_shows_the_quick_terminal_is_refused() {
    let mut p = quick_plane(false);
    p.wm.quick_terminal_mut().visible = false;
    let e = keys(&mut p, &[":", "q", "u", "a", "k", "e", "Enter", "x", "Enter"]);
    assert_quick_refusal(&e, 7, 9);
    assert!(p.wm.is_quick_terminal_visible());
    assert_eq!(p.wm.quick_terminal().pane.prompt().text(), "");
    // What the message says to do works.
    assert_eq!(err_of(&rpc(&mut p, ":quake hide")), "");
    assert_eq!(keys(&mut p, &["x"]), "");
    assert_eq!(p.wm.active_pane().prompt().text(), "x");
}

#[test]
fn a_playbook_send_keys_step_is_refused_too() {
    let mut p = quick_plane(false);
    let before = quick_state(&p);
    let toml = "name = \"t\"\n[[steps]]\naction = \"send_keys\"\nkeys = [\"x\"]\n";
    let r = call(&mut p, "playbook.run", &format!(r#"{{"toml":{}}}"#, json_str(toml)));
    let text = r.to_json_string();
    assert!(text.contains("allow_quick_terminal_write"), "{text}");
    assert_eq!(quick_state(&p), before);
}

#[test]
fn with_the_switch_on_typed_keys_reach_the_quick_terminal() {
    let mut p = quick_plane(true);
    assert_eq!(keys(&mut p, &["l", "s"]), "");
    assert_eq!(p.wm.quick_terminal().pane.prompt().text(), "ls");
    assert_eq!(keys(&mut p, &["Enter"]), "");
    assert!(p.wm.quick_terminal().pane.last_pty_write().starts_with(b"ls"));
}

#[test]
fn a_persons_key_reaches_the_quick_terminal() {
    let mut p = quick_plane(false);
    person_key(&mut p.wm, crossterm::event::KeyCode::Char('x'));
    assert_eq!(p.wm.quick_terminal().pane.prompt().text(), "x");
}

/// Puts `clip` in the quick terminal's clipboard ring, as a person's copy does.
fn copy_on_quick(p: &mut AutomationControlPlane) {
    run_local(&mut p.wm, ":clipboard copy clip");
}

#[test]
fn api_paste_does_not_reach_the_quick_terminal() {
    let mut open = Vec::new();
    for (method, params) in [
        ("clipboard.paste", r#"{"index":1}"#),
        ("clipboard.paste", "{}"),
        ("clipboard.window", r#"{"op":"paste"}"#),
        ("wm.command", r#"{"command":":paste"}"#),
        ("wm.command", r#"{"command":":clipboard paste 1"}"#),
        ("wm.command", r#"{"command":":clipboard paste"}"#),
        ("wm.command", r#"{"command":":paste raw"}"#),
    ] {
        let mut p = quick_plane(false);
        copy_on_quick(&mut p);
        let before = quick_state(&p);
        let e = err_of(&call(&mut p, method, params));
        if !e.contains("allow_quick_terminal_write") || quick_state(&p) != before {
            open.push(format!("{method} {params}: {e:?}"));
        }
    }
    assert!(open.is_empty(), "{open:#?}");
}

#[test]
fn api_commands_that_type_do_not_reach_the_quick_terminal() {
    fn script(wm: &mut WindowManager) {
        run_local(wm, ":script add !echo hi");
    }
    type Setup = fn(&mut WindowManager);
    let cases: [(&str, Setup); 5] = [
        (":fkeys send 5", |_| {}),
        (":agent approve", |wm| wm.active_pane_mut().process_pty_output(b"\r\nDo you want to proceed?\r\n")),
        (":script run", script),
        (":script step", script),
        (":compose submit", |wm| {
            run_local(wm, ":compose open");
            wm.prompt_popup_editor_mut().expect("popup").buf.insert("echo hi");
        }),
    ];
    let mut open = Vec::new();
    for (cmd, setup) in cases {
        let mut p = quick_plane(false);
        setup(&mut p.wm);
        let before = quick_state(&p);
        let e = err_of(&rpc(&mut p, cmd));
        if !e.contains("allow_quick_terminal_write") || quick_state(&p) != before {
            open.push(format!("{cmd}: {e:?}"));
        }
    }
    assert!(open.is_empty(), "{open:#?}");
}

#[test]
fn a_script_run_over_the_api_does_not_type_into_the_quick_terminal_it_shows() {
    let mut open = Vec::new();
    for lines in [&[":quake show", "!echo hi"][..], &[":quake show", ":fkeys send 5"], &[":quake show", ":quake cd /"]] {
        let mut p = quick_plane(false);
        p.wm.quick_terminal_mut().visible = false;
        for line in lines {
            run_local(&mut p.wm, &format!(":script add {line}"));
        }
        let _ = rpc(&mut p, ":script run");
        let written = p.wm.quick_terminal().pane.last_pty_write();
        if !written.is_empty() {
            open.push(format!("{lines:?}: {:?}", String::from_utf8_lossy(written)));
        }
    }
    assert!(open.is_empty(), "{open:#?}");
}

#[test]
fn a_command_run_by_the_command_window_does_not_type_into_the_quick_terminal() {
    let mut open = Vec::new();
    for (inner, visible) in [(":paste", true), (":fkeys send 5", true), (":quake cd /", false)] {
        let mut p = quick_plane(false);
        copy_on_quick(&mut p);
        p.wm.quick_terminal_mut().visible = visible;
        let before = quick_state(&p);
        let e = err_of(&rpc(&mut p, &format!(":commands run {inner}")));
        if !e.contains("allow_quick_terminal_write") || quick_state(&p) != before {
            open.push(format!("{inner}: {e:?}"));
        }
    }
    assert!(open.is_empty(), "{open:#?}");
}

// 18. Every route into `apply` passes the gate

fn paused(p: &mut AutomationControlPlane) -> bool {
    let v = rpc(p, ":director policy show");
    v.get("result").map(|r| r.to_json_string()).unwrap_or_default().contains("\"auto_paused\":true")
}

/// A plane with auto-unblocking paused, so that a resume that runs shows.
fn paused_plane(flag: bool) -> AutomationControlPlane {
    let mut p = plane(flag);
    assert_eq!(err_of(&rpc(&mut p, ":director auto pause")), "");
    assert!(paused(&mut p));
    p
}

/// Sends a command that must be accepted.
fn api(p: &mut AutomationControlPlane, cmd: &str) {
    assert_eq!(err_of(&rpc(p, cmd)), "", "{cmd}");
}

fn gate_state(p: &mut AutomationControlPlane) -> String {
    let paused = paused(p);
    format!(
        "{:?} {} {:?} {}",
        p.wm.key_mode(),
        dotted::get_key(p.wm.config(), "keys.profile").unwrap(),
        p.wm.modal(),
        paused
    )
}

fn last_log(p: &AutomationControlPlane) -> (bool, String) {
    p.wm.script_studio().run_log.last().map(|l| (l.ok, l.output.clone())).unwrap_or((true, String::new()))
}

/// `(command, part of its refusal, refused with the switch on too)`.
const GATED: &[(&str, &str, bool)] = &[
    (":keys profile windows", "key and mode changes", false),
    (":wmode on", "key and mode changes", false),
    (":menu open 1", "key and mode changes", false),
    (":director auto resume", "cannot be done over the API", true),
    (":director rules approve nosuchrule allow", "cannot be done over the API", true),
    (":director rules reject nosuchrule", "cannot be done over the API", true),
    (":restore all", "restore now/all", false),
];

#[test]
fn no_route_into_apply_runs_a_refused_command() {
    with_temp_xdg(|_| {
        let mut open = Vec::new();
        for &(cmd, why, always) in GATED {
            for flag in [false, true] {
                if flag && !always {
                    continue;
                }
                let mut p = paused_plane(flag);
                let before = gate_state(&mut p);
                let direct = err_of(&rpc(&mut p, cmd));
                if !direct.contains(why) || gate_state(&mut p) != before {
                    open.push(format!("direct {cmd} {flag}: {direct:?}"));
                }
                let mut p = paused_plane(flag);
                api(&mut p, ":script clear");
                api(&mut p, &format!(":script add {cmd}"));
                let e = err_of(&rpc(&mut p, ":script run"));
                let (ok, out) = last_log(&p);
                if !e.contains(why) || ok || !out.contains(why) || gate_state(&mut p) != before {
                    open.push(format!("script {cmd} {flag}: err {e:?}, log ok={ok} {out:?}"));
                }
                let mut p = paused_plane(flag);
                type_over_api(&mut p, cmd);
                let shown = status(&p);
                if !shown.contains(why) || gate_state(&mut p) != before {
                    open.push(format!("typed {cmd} {flag}: {shown:?}"));
                }
            }
        }
        assert!(open.is_empty(), "{open:#?}");
    });
}

#[test]
fn a_persons_script_and_commands_are_unchanged() {
    with_temp_xdg(|_| {
        let mut p = paused_plane(false);
        run_local(&mut p.wm, ":script clear");
        run_local(&mut p.wm, ":script add :director auto resume");
        run_local(&mut p.wm, ":script run");
        assert!(!paused(&mut p));
        assert!(p.wm.script_studio().run_log.iter().all(|l| l.ok && !l.output.contains("over the API")));
    });
}

#[test]
fn fontsize_writes_the_config_file_only_with_the_switch_on() {
    with_temp_xdg(|dir| {
        let mut open = Vec::new();
        for flag in [false, true] {
            for params in [r#"{"size":31}"#, r#"{"command":"size 33"}"#] {
                let wm = WindowManager::new_host(24, 80).expect("host");
                let mut p = AutomationControlPlane::new(wm, ratatui::layout::Rect::new(0, 0, 80, 24));
                p.wm.config_mut().api.allow_config_write = flag;
                let file = BiltermConfig::default_path().unwrap();
                assert!(file.starts_with(dir));
                std::fs::create_dir_all(file.parent().unwrap()).unwrap();
                let _ = std::fs::remove_file(&file);
                let pct = p.wm.config().font_scale_pct;
                let r = call(&mut p, "workspace.fontsize", params);
                let written = std::fs::read_to_string(&file).unwrap_or_default();
                // The command form writes at once; the number form only changes the running size.
                let expected = flag && params.contains("command");
                let changed = !params.contains("command") && flag;
                if written.is_empty() == expected || (changed && p.wm.config().font_scale_pct == pct) || (flag && !err_of(&r).is_empty()) {
                    open.push(format!("switch {flag} {params}: {written:?} {}", err_of(&r)));
                }
                assert!(!p.wm.is_api_origin(), "{params} left the API mark set");
            }
        }
        assert!(open.is_empty(), "{open:#?}");
    });
}

type Plant = fn(&mut AutomationControlPlane);

fn plant_by_add(p: &mut AutomationControlPlane) {
    api(p, ":script clear");
    api(p, ":script add :director auto resume");
}

/// `:script add` sees only a harmless line; single-character edits turn it into a refused one.
fn plant_by_edits(p: &mut AutomationControlPlane) {
    api(p, ":script clear");
    api(p, ":script add :a b c");
    for (word, back) in [("resume", 7), ("auto", 5), ("director", 0)] {
        api(p, ":script backspace");
        for c in word.chars() {
            api(p, &format!(":script insert {c}"));
        }
        for _ in 0..back {
            api(p, ":script left");
        }
    }
}

/// An API save, then the person loads the file.
fn plant_by_save(p: &mut AutomationControlPlane) {
    plant_by_add(p);
    api(p, ":script save planted");
    run_local(&mut p.wm, ":script clear");
    run_local(&mut p.wm, ":script load planted");
}

#[test]
fn a_person_does_not_run_a_planted_line_with_their_own_rights() {
    with_temp_xdg(|_| {
        let plants: [(&str, Plant); 3] = [("add", plant_by_add), ("edits", plant_by_edits), ("save", plant_by_save)];
        let mut open = Vec::new();
        for (name, plant) in plants {
            for flag in [false, true] {
                for run in [":script run", ":script step"] {
                    let mut p = paused_plane(flag);
                    plant(&mut p);
                    assert!(p.wm.script_studio().lines.iter().any(|l| l == ":director auto resume"), "{name}");
                    run_local(&mut p.wm, run);
                    let (ok, out) = last_log(&p);
                    let told = out.contains("changed over the API") && out.contains(":script clear");
                    if !paused(&mut p) || ok || !told {
                        open.push(format!("{name} {flag} {run}: ok={ok} {out:?}"));
                    }
                    assert!(!p.wm.is_api_origin(), "{name}: the API mark stayed set");
                }
            }
        }
        assert!(open.is_empty(), "{open:#?}");
    });
}

const MARKER: &str = "# edited over the API: runs with API rights";

/// Whether a person's run of the loaded buffer is told it has API rights.
fn runs_as_api(p: &mut AutomationControlPlane) -> bool {
    run_local(&mut p.wm, ":script clear-log");
    run_local(&mut p.wm, ":script run");
    p.wm.script_studio().run_log.iter().filter(|l| l.output.contains("edited over the API")).count() == 1
}

#[test]
fn a_line_recorded_from_an_api_command_marks_the_script() {
    with_temp_xdg(|_| {
        let mut p = plane(false);
        run_local(&mut p.wm, ":script record on");
        api(&mut p, ":director auto pause");
        run_local(&mut p.wm, ":script record off");
        assert!(runs_as_api(&mut p));
    });
}

#[test]
fn only_a_person_clears_the_mark() {
    with_temp_xdg(|_| {
        let mut p = plane(false);
        run_local(&mut p.wm, ":script clear");
        run_local(&mut p.wm, ":script add :font status");
        assert!(!runs_as_api(&mut p), "a person's own script");
        run_local(&mut p.wm, ":script save own");
        api(&mut p, ":script load own");
        assert!(runs_as_api(&mut p), "an API load of a person's file");
        api(&mut p, ":script clear");
        run_local(&mut p.wm, ":script add :font status");
        assert!(runs_as_api(&mut p), "an API clear and a person's edit keep it");
        run_local(&mut p.wm, ":script load own");
        assert!(!runs_as_api(&mut p), "a person's load of an unmarked file");

        let mut p = paused_plane(false);
        plant_by_add(&mut p);
        run_local(&mut p.wm, ":script clear");
        run_local(&mut p.wm, ":script add :director auto resume");
        run_local(&mut p.wm, ":script run");
        assert!(!paused(&mut p), "after a person's clear their line runs with their rights");
    });
}

#[test]
fn the_mark_is_saved_with_the_script() {
    with_temp_xdg(|dir| {
        let mut p = plane(false);
        api(&mut p, ":script clear");
        api(&mut p, ":script add :font status");
        run_local(&mut p.wm, ":script save marked");
        run_local(&mut p.wm, ":script save marked");
        let file = dir.join("bilterm/scripts/marked.bt");
        let text = std::fs::read_to_string(&file).unwrap();
        assert_eq!(text, format!("{MARKER}\n:font status"));
        assert_eq!(p.wm.script_studio().lines[0], MARKER);
        run_local(&mut p.wm, ":script select 0");
        run_local(&mut p.wm, ":script delete");
        assert!(runs_as_api(&mut p), "deleting the line does not clear the mark");
        run_local(&mut p.wm, ":script clear");
        run_local(&mut p.wm, ":script load marked");
        assert!(runs_as_api(&mut p), "a marked file marks the buffer");
    });
}

#[test]
fn api_file_writes_cannot_land_in_the_scripts_folder() {
    in_temp_cwd(|dir| {
        let scripts = dir.join("bilterm/scripts");
        std::fs::create_dir_all(&scripts).unwrap();
        let abs = std::fs::canonicalize(&scripts).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&abs, dir.join("elsewhere")).unwrap();
        let mut open = Vec::new();
        let mut check = |label: String, e: String| {
            let wrote = std::fs::read_dir(&scripts).unwrap().count() != 0;
            if wrote || !e.contains("scripts folder") {
                open.push(format!("{label} [{e}]"));
            }
            for f in std::fs::read_dir(&scripts).unwrap().flatten() {
                std::fs::remove_file(f.path()).unwrap();
            }
        };
        for target in ["bilterm/scripts/x.bt", "elsewhere/x.bt"] {
            let e = err_of(&call(&mut editor_on("other.txt"), "editor.save_as", &format!(r#"{{"path":"{target}","force":true}}"#)));
            check(format!("editor.save_as {target}"), e);
            for cmd in [":history save", ":appearance export"] {
                let e = err_of(&rpc(&mut plane(true), &format!("{cmd} {target}")));
                check(format!("{cmd} {target}"), e);
            }
        }
        assert!(open.is_empty(), "{open:#?}");
        // A person still writes there.
        let mut wm = WindowManager::new_headless(80, 24);
        run_local(&mut wm, ":appearance export bilterm/scripts/mine.toml");
        assert!(scripts.join("mine.toml").exists());
    });
}

// 19. Keys that run a command: palette, menu bar, pane prompt

/// `(command, part of its refusal, refused with the switch on too)`.
const KEYED: &[(&str, &str, bool)] = &[
    (":director auto resume", "cannot be done over the API", true),
    (":set exit_protection off", "cannot be changed over the API", true),
    (":restore all", "restore now/all", false),
    (":keys profile windows", "key and mode changes", false),
];

fn keyed_state(p: &mut AutomationControlPlane) -> String {
    format!("{} {}", gate_state(p), dotted::get_key(p.wm.config(), "exit_protection").unwrap())
}

fn keyed_cases() -> impl Iterator<Item = (bool, &'static str, &'static str)> {
    [false, true].into_iter().flat_map(|flag| {
        KEYED.iter().filter(move |(_, _, always)| !flag || *always).map(move |&(cmd, why, _)| (flag, cmd, why))
    })
}

/// Sends one chord through `pane.send_keys`, returning its error (empty when none).
fn chord(p: &mut AutomationControlPlane, name: &str) -> String {
    keys(p, &[name])
}

#[test]
fn keys_sent_over_the_api_do_not_run_a_refused_command_from_the_palette() {
    with_temp_xdg(|_| {
        let mut open = Vec::new();
        for (flag, cmd, why) in keyed_cases() {
            let mut p = paused_plane(flag);
            let before = keyed_state(&mut p);
            chord(&mut p, "Ctrl+p");
            type_text_spaced(&mut p, cmd);
            chord(&mut p, "Enter");
            let e = status(&p);
            let after = keyed_state(&mut p);
            if !e.contains(why) || after != before {
                open.push(format!("flag={flag} {cmd}: {e:?} {before} -> {after}"));
            }
        }
        assert!(open.is_empty(), "{open:#?}");
    });
}

fn type_text_spaced(p: &mut AutomationControlPlane, text: &str) {
    for c in text.chars() {
        type_key(p, &if c == ' ' { "Space".to_string() } else { c.to_string() });
    }
}

/// Category and item of the menu entry that runs `command`.
fn menu_entry(command: &str) -> (usize, usize) {
    bilterm::ui::menu_model::MENUBAR_CATEGORIES
        .iter()
        .enumerate()
        .find_map(|(c, cat)| cat.items.iter().position(|i| i.command == command).map(|i| (c, i)))
        .expect("menu entry")
}

#[test]
fn an_api_enter_does_not_run_a_gated_entry_of_a_menu_a_person_opened() {
    with_temp_xdg(|_| {
        let mut p = plane(false);
        let (category, item) = menu_entry(":session processes");
        *p.wm.modal_mut() = bilterm::wm::Modal::Menubar { category, item };
        let before = p.wm.config().session_restore_processes;
        chord(&mut p, "Enter");
        let e = status(&p);
        assert_eq!(p.wm.config().session_restore_processes, before, "{e:?}");
        assert!(e.contains("allow_config_write"), "{e:?}");
    });
}

#[test]
fn a_persons_palette_menu_and_prompt_still_run_commands() {
    use crossterm::event::KeyCode;
    with_temp_xdg(|_| {
        let mut p = paused_plane(false);
        let wm = &mut p.wm;
        let (category, item) = menu_entry(":session processes");
        let before = wm.config().session_restore_processes;
        *wm.modal_mut() = bilterm::wm::Modal::Menubar { category, item };
        person_key(wm, KeyCode::Enter);
        assert_ne!(wm.config().session_restore_processes, before);
        for text in [":director auto resume", ":set exit_protection off"] {
            bilterm::input::handle_wm_key_event(
                wm,
                crossterm::event::KeyEvent::new(KeyCode::Char('p'), crossterm::event::KeyModifiers::CONTROL),
            )
            .unwrap();
            for c in text.chars() {
                person_key(wm, KeyCode::Char(c));
            }
            person_key(wm, KeyCode::Enter);
        }
        assert_eq!(dotted::get_key(wm.config(), "exit_protection").unwrap(), "\"off\"");
        assert!(!paused(&mut p));
    });
}

#[test]
fn keys_sent_over_the_api_do_not_run_a_refused_command_from_the_prompt() {
    with_temp_xdg(|_| {
        let mut open = Vec::new();
        for (flag, cmd, why) in keyed_cases() {
            for enter in ["Enter", "Ctrl+Enter"] {
                let mut p = paused_plane(flag);
                let before = keyed_state(&mut p);
                type_text_spaced(&mut p, cmd);
                chord(&mut p, enter);
                let e = status(&p);
                let after = keyed_state(&mut p);
                if !e.contains(why) || after != before {
                    open.push(format!("flag={flag} {enter} {cmd}: {e:?} {before} -> {after}"));
                }
            }
        }
        assert!(open.is_empty(), "{open:#?}");
    });
}

/// With a person's mouse selection up, Enter with a modifier goes to the pane-level router.
#[test]
fn an_api_enter_over_a_mouse_selection_passes_the_gate_at_the_pane_prompt() {
    in_temp_cwd(|dir| {
        let mut p = plane(false);
        type_text_spaced(&mut p, ":history save pane-level.txt");
        p.wm.active_pane_mut().enter_copy_mode();
        p.wm.active_pane_mut().copy_mode_mut().origin = bilterm::pane::CopyOrigin::Mouse;
        chord(&mut p, "Ctrl+Enter");
        let e = status(&p);
        assert!(!dir.join("pane-level.txt").exists(), "{e:?}");
        assert!(e.contains("history saves to a path"), "{e:?}");
    });
}

#[test]
fn a_persons_enter_over_a_mouse_selection_still_runs_the_prompt_command() {
    in_temp_cwd(|dir| {
        let mut p = plane(false);
        type_as_person(&mut p.wm, ":history save pane-level.txt");
        p.wm.active_pane_mut().enter_copy_mode();
        p.wm.active_pane_mut().copy_mode_mut().origin = bilterm::pane::CopyOrigin::Mouse;
        bilterm::input::handle_wm_key_event(
            &mut p.wm,
            crossterm::event::KeyEvent::new(crossterm::event::KeyCode::Enter, crossterm::event::KeyModifiers::CONTROL),
        )
        .unwrap();
        assert!(dir.join("pane-level.txt").exists(), "status: {}", status(&p));
    });
}

// 20. `!` script lines and protected panes

fn lock_read_only(wm: &mut WindowManager) {
    wm.active_pane_mut().set_read_only(true);
}

fn echo_off(wm: &mut WindowManager) {
    wm.active_pane_mut().line_discipline_mut().echo_enabled = false;
}

fn password_prompt(wm: &mut WindowManager) {
    wm.active_pane_mut().process_pty_output(b"\r\n[sudo] password for someone:");
    echo_off(wm);
}

/// Runs a one-line `!` script; returns the run log's last line and whether the pane was written.
fn bang_line(p: &mut AutomationControlPlane, over_api: bool) -> (bool, String, bool) {
    run_local(&mut p.wm, ":script add !echo hi");
    if over_api {
        let _ = rpc(p, ":script run");
    } else {
        run_local(&mut p.wm, ":script run");
    }
    let (ok, out) = last_log(p);
    (ok, out, !p.wm.active_pane().last_pty_write().is_empty())
}

type Protect = (fn(&mut WindowManager), &'static str);

#[test]
fn an_api_script_line_is_refused_where_pane_send_is() {
    with_temp_xdg(|_| {
        let cases: [Protect; 3] = [
            (lock_read_only, "locked read-only (PROT)"),
            (echo_off, "!ECHO LOCK password prompt"),
            (password_prompt, "!ECHO LOCK password prompt"),
        ];
        for (protect, why) in cases {
            let mut p = plane(true);
            protect(&mut p.wm);
            let send = err_of(&call(&mut p, "pane.send", r#"{"text":"x"}"#));
            assert!(send.contains(why), "pane.send: {send:?}");
            let (ok, out, wrote) = bang_line(&mut p, true);
            assert!(!ok && !wrote && out.contains(why), "{why}: ok={ok} wrote={wrote} {out:?}");
        }
    });
}

#[test]
fn a_persons_script_line_keeps_the_read_only_lock_and_may_answer_a_prompt() {
    with_temp_xdg(|_| {
        let mut p = plane(false);
        lock_read_only(&mut p.wm);
        let (ok, out, wrote) = bang_line(&mut p, false);
        assert!(!ok && !wrote && out.contains("locked read-only (PROT)"), "ok={ok} wrote={wrote} {out:?}");

        let mut p = plane(false);
        password_prompt(&mut p.wm);
        let (_, out, _) = bang_line(&mut p, false);
        assert!(!out.contains("LOCK"), "{out:?}");
    });
}

// 21. The Director Console's own keys

/// A plane with one rule waiting for review and the console open, opened over the API.
fn console_plane(flag: bool) -> AutomationControlPlane {
    use bilterm::wm::director::{BlockerKind, BlockerSnapshot};
    let mut p = plane(flag);
    let snap = BlockerSnapshot {
        origin: "local".into(),
        session: "main".into(),
        pane_id: 1,
        pane_key: "k".into(),
        coords: "c".into(),
        tool_id: Some("grok-build".into()),
        binding_kind: "pinned".into(),
        state: "blocked".into(),
        blocker_kind: BlockerKind::YesNo,
        password_locked: false,
        read_only: false,
        prompt_tail: vec!["Allow lint? [y/N]".into()],
        prompt_hash: 1,
        parsed_choices: Vec::new(),
        blocked_since_ms: 1,
        snoozed_until_ms: None,
        advice: Vec::new(),
    };
    for _ in 0..3 {
        p.wm.director_mut().record_decision(&snap, None, "choice:1", Some(true), "human:console", 5);
    }
    api(&mut p, ":director");
    p
}

/// The Rules tab is a person's choice here: `pane.send_keys` lowercases letters, so it cannot send `R` or `P`.
#[test]
fn api_keys_in_the_director_console_do_not_review_rules() {
    with_temp_xdg(|_| {
        for flag in [false, true] {
            for review in ["p", "x"] {
                let mut p = console_plane(flag);
                p.wm.director_mut().learning_mut().tab = bilterm::wm::director::DirectorTab::Rules;
                type_key(&mut p, review);
                assert_eq!(p.wm.director().candidate_rules().len(), 1, "flag={flag} {review}");
                let said = p.wm.director().console.last_message.clone().unwrap_or_default();
                assert!(said.contains("cannot be done over the API"), "flag={flag} {review}: {said:?}");
            }
        }
    });
}

#[test]
fn a_person_in_the_director_console_still_resumes_and_reviews() {
    use crossterm::event::KeyCode;
    with_temp_xdg(|_| {
        let mut p = console_plane(false);
        api(&mut p, ":director auto pause");
        for c in ['P', 'R', 'p'] {
            person_key(&mut p.wm, KeyCode::Char(c));
        }
        assert!(!p.wm.director().is_auto_paused());
        assert!(p.wm.director().candidate_rules().is_empty());
    });
}

// 22. The quick terminal's prompt, and commands a pane was asked to hand over

fn quick_prompt(p: &AutomationControlPlane) -> String {
    p.wm.quick_terminal().pane.prompt().text()
}

/// Something for every prompt-filling command to work from.
fn fill_setup(p: &mut AutomationControlPlane) {
    p.wm.pane_mut(1).unwrap().submit_command("make zz-target").unwrap();
    p.wm.poll_all_ptys();
}

/// A query whose first Command Window row is a command that still needs its arguments.
fn unfinished_row_query(wm: &WindowManager) -> String {
    bilterm::wm::command_window::PALETTE_ITEMS
        .iter()
        .filter(|i| i.colon_command.ends_with(' '))
        .find(|i| {
            wm.filtered_palette_items_for(i.title).first().is_some_and(|(_, top)| top.colon_command == i.colon_command)
        })
        .expect("a row that needs arguments")
        .title
        .to_string()
}

/// Commands that put text in the prompt: what leads up to each, then the command itself.
fn fill_routes(wm: &WindowManager) -> Vec<(Vec<String>, &'static str)> {
    let plain = |cmd| (Vec::new(), cmd);
    vec![
        plain(":search prefill"),
        plain(":find-prefill"),
        plain(":drawer rename"),
        plain(":ssh-tmux prefill"),
        (vec![":find history zz-target".to_string()], ":finder prefill"),
        (vec![format!(":commands query {}", unfinished_row_query(wm))], ":commands run"),
    ]
}

/// Runs each route over the API; returns `(command, error, prompt before, prompt after)`.
fn run_fill_routes(quick_write: bool) -> Vec<(&'static str, String, String, String)> {
    let routes = fill_routes(&quick_plane(quick_write).wm);
    routes
        .into_iter()
        .map(|(lead, cmd)| {
            let mut p = quick_plane(quick_write);
            fill_setup(&mut p);
            for l in &lead {
                api(&mut p, l);
            }
            let before = quick_prompt(&p);
            let e = err_of(&rpc(&mut p, cmd));
            (cmd, e, before, quick_prompt(&p))
        })
        .collect()
}

#[test]
fn api_commands_do_not_fill_the_quick_terminals_prompt_without_its_switch() {
    with_temp_xdg(|_| {
        let open: Vec<_> = run_fill_routes(false)
            .into_iter()
            .filter(|(_, e, before, after)| before != after || !e.contains("allow_quick_terminal_write"))
            .collect();
        assert!(open.is_empty(), "{open:#?}");
    });
}

#[test]
fn with_the_switch_on_those_commands_fill_the_prompt() {
    with_temp_xdg(|_| {
        let idle: Vec<_> =
            run_fill_routes(true).into_iter().filter(|(_, _, before, after)| before == after).collect();
        assert!(idle.is_empty(), "{idle:#?}");
    });
}

#[test]
fn a_person_still_fills_the_quick_terminals_prompt() {
    with_temp_xdg(|_| {
        let mut idle = Vec::new();
        for (lead, cmd) in fill_routes(&quick_plane(false).wm) {
            let mut p = quick_plane(false);
            fill_setup(&mut p);
            for l in &lead {
                run_local(&mut p.wm, l);
            }
            let before = quick_prompt(&p);
            run_local(&mut p.wm, cmd);
            if quick_prompt(&p) == before {
                idle.push((cmd, status(&p)));
            }
        }
        assert!(idle.is_empty(), "{idle:#?}");
    });
}

#[test]
fn api_dictation_does_not_reach_the_quick_terminal() {
    with_temp_xdg(|_| {
        let mut p = quick_plane(false);
        let e = err_of(&call(&mut p, "voice.inject_wav", r#"{"wav_hex":"52494646"}"#));
        assert!(e.contains("allow_quick_terminal_write"), "{e:?}");
        assert!(!p.wm.stt_status().transcribing);
    });
}

/// The key goes to the hints branch; the pane must not keep collecting afterwards.
#[test]
fn a_persons_pane_command_still_runs_after_an_api_key_drove_hints() {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    with_temp_xdg(|_| {
        let mut p = plane(false);
        p.wm.active_pane_mut().process_pty_output(b"\r\nsee https://example.invalid/a\r\n");
        run_local(&mut p.wm, ":hints");
        assert!(p.wm.active_pane().hints_mode().active);
        type_key(&mut p, "Esc");
        assert!(!p.wm.active_pane().hints_mode().active);
        let locked = p.wm.active_pane().is_read_only();
        let key = KeyEvent::new(KeyCode::Char('l'), KeyModifiers::ALT);
        bilterm::input::handle_key_event(p.wm.active_pane_mut(), key).unwrap();
        assert_ne!(p.wm.active_pane().is_read_only(), locked);
    });
}

// 23. What an API request records

/// API methods that record a command carrying a caller's text. `(method, params, keeps a line break)`.
fn recorded_calls(text: &str) -> Vec<(&'static str, String)> {
    let v = json_str(text);
    vec![
        ("session.move", format!(r#"{{"names":["x",{v}]}}"#)),
        ("session.move", format!(r#"{{"name":{v},"to":"up"}}"#)),
        ("session.rename", format!(r#"{{"old_name":"default","new_name":{v}}}"#)),
        ("window.rename", format!(r#"{{"new_name":{v}}}"#)),
        ("window.move", format!(r#"{{"target_session":{v}}}"#)),
        ("clipboard.copy", format!(r#"{{"text":{v}}}"#)),
        ("clipboard.window", format!(r#"{{"op":"filter","query":{v}}}"#)),
        ("director.queue", format!(r#"{{"filter":{v}}}"#)),
        ("agent.send", format!(r#"{{"to":"1","body":{v}}}"#)),
        ("semantic.resolve", format!(r#"{{"phrase":{v}}}"#)),
        ("web.open", format!(r#"{{"url":{v}}}"#)),
        ("browser.open", format!(r#"{{"url":{v}}}"#)),
        ("window.list", "{}".to_string()),
    ]
}

fn recording_plane() -> AutomationControlPlane {
    let mut p = paused_plane(false);
    run_local(&mut p.wm, ":script clear");
    run_local(&mut p.wm, ":script record on");
    p
}

fn script_lines(p: &AutomationControlPlane) -> Vec<String> {
    p.wm.script_studio().lines.clone()
}

/// Every line an API call leaves in the recorder must mark the script.
#[test]
fn every_api_call_that_is_recorded_marks_the_script() {
    with_temp_xdg(|_| {
        let (mut open, mut recorded) = (Vec::new(), 0);
        for (method, params) in recorded_calls("plain") {
            let mut p = recording_plane();
            call(&mut p, method, &params);
            if !script_lines(&p).is_empty() {
                recorded += 1;
                if !p.wm.script_studio().api_edited {
                    open.push(method);
                }
            }
        }
        assert!(recorded >= 7, "only {recorded} calls were recorded");
        assert!(open.is_empty(), "recorded without the mark: {open:?}");
    });
}

#[test]
fn a_recorded_line_never_carries_a_control_character() {
    with_temp_xdg(|_| {
        let mut open = Vec::new();
        for brk in ["\n", "\r", "\r\n", "\u{1b}"] {
            for (method, params) in recorded_calls(&format!("x{brk}:director auto resume")) {
                let mut p = recording_plane();
                call(&mut p, method, &params);
                if script_lines(&p).iter().any(|l| l.chars().any(char::is_control)) {
                    open.push(format!("{method} {brk:?}: {:?}", script_lines(&p)));
                }
            }
        }
        assert!(open.is_empty(), "{open:#?}");
    });
}

#[test]
fn a_command_that_is_not_recorded_says_why() {
    with_temp_xdg(|_| {
        let mut p = recording_plane();
        call(&mut p, "clipboard.copy", &format!(r#"{{"text":{}}}"#, json_str("a\nb")));
        assert!(status(&p).contains("not recorded"), "{}", status(&p));
        run_local(&mut p.wm, ":zoom");
        assert_eq!(script_lines(&p), [":zoom"]);
    });
}

/// The API alone: recorder on, one call, save. A person then loads and runs the file.
#[test]
fn a_recorded_line_break_does_not_become_a_persons_command() {
    with_temp_xdg(|_| {
        for run in [":script run", ":script step"] {
            let mut p = paused_plane(false);
            run_local(&mut p.wm, ":script clear");
            rpc(&mut p, ":script record on");
            call(&mut p, "session.move", &format!(r#"{{"names":["x",{}]}}"#, json_str("x\n:director auto resume")));
            rpc(&mut p, ":script record off");
            api(&mut p, ":script save planted");
            run_local(&mut p.wm, ":script clear");
            run_local(&mut p.wm, ":script load planted");
            for _ in 0..3 {
                run_local(&mut p.wm, run);
            }
            assert!(paused(&mut p), "{run}: the planted line ran with a person's rights");
        }
    });
}

#[test]
fn an_api_command_in_a_persons_recording_marks_it_through_save_and_load() {
    with_temp_xdg(|_| {
        for run in [":script run", ":script step"] {
            let mut p = recording_plane();
            run_local(&mut p.wm, ":director auto resume");
            assert!(!p.wm.script_studio().api_edited, "a person's own recording is not marked");
            call(&mut p, "window.list", "{}");
            run_local(&mut p.wm, ":script record off");
            assert!(p.wm.script_studio().api_edited);
            run_local(&mut p.wm, ":script save mixed");
            run_local(&mut p.wm, ":script clear");
            run_local(&mut p.wm, ":script load mixed");
            assert!(p.wm.script_studio().api_edited, "the mark is saved");
            run_local(&mut p.wm, ":director auto pause");
            for _ in 0..4 {
                run_local(&mut p.wm, run);
            }
            assert!(paused(&mut p), "{run}");
        }
    });
}

#[test]
fn a_persons_own_recording_is_unchanged() {
    with_temp_xdg(|_| {
        let mut p = recording_plane();
        for cmd in [":zoom", ":director auto resume"] {
            run_local(&mut p.wm, cmd);
        }
        assert_eq!(script_lines(&p), [":zoom", ":director auto resume"]);
        assert!(!p.wm.script_studio().api_edited);
    });
}

/// Every way in: a clear made during the request does not lift the mark.
#[test]
fn a_clear_during_any_api_request_keeps_the_mark() {
    with_temp_xdg(|_| {
        for entry in ["json-rpc", "mcp", "playbook", "playbook over the api"] {
            let mut p = plane(false);
            api(&mut p, ":script add :zoom");
            let toml = "name = \"c\"\n[[steps]]\naction = \"colon\"\ncommand = \":script clear\"\n";
            match entry {
                "json-rpc" => api(&mut p, ":script clear"),
                "mcp" => assert!(!mcp(&mut p, ":script clear").0),
                "playbook" => {
                    p.run_playbook(&bilterm::api::Playbook::from_toml_str(toml).unwrap()).unwrap();
                }
                _ => {
                    let r = call(&mut p, "playbook.run", &format!(r#"{{"toml":{}}}"#, json_str(toml)));
                    assert_eq!(err_of(&r), "");
                }
            }
            assert!(script_lines(&p).is_empty(), "{entry}: not cleared");
            assert!(p.wm.script_studio().api_edited, "{entry}");
            run_local(&mut p.wm, ":script clear");
            assert!(!p.wm.script_studio().api_edited, "{entry}: a person's clear lifts it");
        }
    });
}

// 24. The explorer in the system browser

#[test]
fn explorer_open_external_needs_the_flag() {
    with_temp_xdg(|_| {
        let mut p = plane(false);
        let e = err_of(&call(&mut p, "explorer.open", r#"{"external":true}"#));
        assert!(e.contains("allow_config_write"), "{e:?}");
        assert_eq!(p.wm.explorer_state().port(), None, "no server was started for a refused call");
        let mut p = plane(true);
        // No server runs in a test process; only the gate's refusal must be gone.
        let e = err_of(&call(&mut p, "explorer.open", r#"{"external":true}"#));
        assert!(!e.contains("allow_config_write"), "{e:?}");
    });
}

// 25. The recorder keeps commands only

/// Actions without a colon form. A line without `:` is typed into the shell when the script runs.
fn not_commands() -> Vec<bilterm::action::Action> {
    use bilterm::action::{Action, VoiceOp};
    vec![
        Action::PaneInputBytes { pane: 1, bytes: b"hunter2\r".to_vec() },
        Action::AttachResize { cols: 100, rows: 30 },
        Action::Voice(VoiceOp::ApplyTranscript { pane_id: None, text: "$(id)".into(), is_final: true }),
        Action::Voice(VoiceOp::UpdateTelemetry { recording: true, transcribing: false, rms_db: -20, elapsed_ms: 5, error: None }),
    ]
}

#[test]
fn the_recorder_keeps_only_commands() {
    with_temp_xdg(|_| {
        let mut kept = Vec::new();
        for a in not_commands() {
            let mut p = recording_plane();
            let name = format!("{a:?}");
            let _ = p.wm.apply(a);
            kept.extend(script_lines(&p).into_iter().map(|l| format!("{name} -> {l}")));
        }
        assert!(kept.is_empty(), "recorded as shell text: {kept:#?}");
    });
}

#[test]
fn what_is_not_recorded_does_not_mark_the_script() {
    with_temp_xdg(|_| {
        for a in not_commands() {
            let mut p = recording_plane();
            p.wm.set_api_origin(true);
            let _ = p.wm.apply(a.clone());
            p.wm.set_api_origin(false);
            assert!(!p.wm.script_studio().api_edited, "{a:?}");
            assert_eq!(err_of(&rpc(&mut p, ":zoom")), "");
            assert_eq!(script_lines(&p), [":zoom"], "{a:?}");
            assert!(p.wm.script_studio().api_edited, "a real command recorded during an API request");
        }
    });
}

// 26. Bytes an API caller puts into a pane

const LOCKS: [Protect; 3] = [
    (lock_read_only, "read-only"),
    (echo_off, "!ECHO LOCK"),
    (password_prompt, "!ECHO LOCK"),
];
const PROMPTS: [Protect; 2] = [(echo_off, "!ECHO LOCK"), (password_prompt, "!ECHO LOCK")];

fn untouched(wm: &WindowManager) -> bool {
    wm.active_pane().last_pty_write().is_empty()
}

fn errors_and_writes_nothing(cases: &[Protect], prepare: fn(&mut AutomationControlPlane), method: &str, params: &str) {
    for (protect, why) in cases {
        let mut p = plane(true);
        prepare(&mut p);
        protect(&mut p.wm);
        let e = err_of(&call(&mut p, method, params));
        assert!(untouched(&p.wm), "{why} {params}: wrote {:?}", p.wm.active_pane().last_pty_write());
        assert!(e.contains(why), "{why} {params}: error {e:?}");
    }
}

fn nothing_to_prepare(_: &mut AutomationControlPlane) {}

#[test]
fn api_fkeys_send_passes_the_pane_checks() {
    with_temp_xdg(|_| {
        errors_and_writes_nothing(&LOCKS, nothing_to_prepare, "wm.command", r#"{"command":":fkeys send f5"}"#);
    });
}

fn blocked_on_a_question(p: &mut AutomationControlPlane) {
    p.wm.active_pane_mut().process_pty_output(b"\r\nDo you want to continue? [y/N] ");
}

#[test]
fn api_agent_gate_passes_the_pane_checks() {
    with_temp_xdg(|_| {
        for cmd in [":agent approve", ":agent deny"] {
            let mut p = plane(true);
            blocked_on_a_question(&mut p);
            assert_eq!(err_of(&rpc(&mut p, cmd)), "", "{cmd} on an ordinary pane");
            assert!(!untouched(&p.wm), "{cmd} on an ordinary pane");
            errors_and_writes_nothing(&[LOCKS[0], LOCKS[1]], blocked_on_a_question, "wm.command", &format!(r#"{{"command":"{cmd}"}}"#));
        }
    });
}

fn something_to_paste(p: &mut AutomationControlPlane) {
    bilterm::clipboard::set_system_clipboard("hunter2");
    p.wm.active_pane_mut().prompt_mut().yank_buffer = "hunter2".to_string();
}

#[test]
fn api_paste_is_refused_on_protected_panes() {
    with_temp_xdg(|_| {
        for cmd in [":paste", ":clipboard paste"] {
            let prepare: fn(&mut AutomationControlPlane) = |p| {
                something_to_paste(p);
                run_local(&mut p.wm, ":clipboard copy hunter2");
            };
            errors_and_writes_nothing(&PROMPTS, prepare, "wm.command", &format!(r#"{{"command":"{cmd}"}}"#));
        }
    });
}

#[test]
fn api_key_chords_pass_the_pane_checks() {
    with_temp_xdg(|_| {
        for keys in [r#"["x","Enter"]"#, r#""Shift+F5""#] {
            errors_and_writes_nothing(&LOCKS, nothing_to_prepare, "pane.send_keys", &format!(r#"{{"keys":{keys}}}"#));
        }
    });
}

#[test]
fn send_keys_types_on_an_ordinary_pane_and_past_a_prompt_only_when_told() {
    with_temp_xdg(|_| {
        for (protect, _) in PROMPTS {
            let mut p = plane(true);
            protect(&mut p.wm);
            let e = err_of(&call(&mut p, "pane.send_keys", r#"{"keys":["x"],"allow_echo_lock":true}"#));
            assert_eq!(e, "");
            assert_eq!(p.wm.active_pane().last_pty_write(), b"x");
        }
        let mut p = plane(true);
        p.wm.active_pane_mut().process_pty_output(b"\x1b[?1049h");
        assert_eq!(err_of(&call(&mut p, "pane.send_keys", r#"{"keys":["x"]}"#)), "");
        assert_eq!(p.wm.active_pane().last_pty_write(), b"x");
        // The override never opens a read-only pane.
        let mut p = plane(true);
        lock_read_only(&mut p.wm);
        let e = err_of(&call(&mut p, "pane.send_keys", r#"{"keys":["x","Enter"],"allow_echo_lock":true}"#));
        assert!(e.contains("read-only") && untouched(&p.wm), "{e:?}");
    });
}

#[test]
fn the_other_rpc_overrides_still_type() {
    with_temp_xdg(|_| {
        for (method, params) in [
            ("pane.send", r#"{"text":"x","allow_echo_lock":true}"#),
            ("pane.exec", r#"{"command":"x","allow_echo_lock":true}"#),
            ("pane.send_keys", r#"{"bytes":"x","allow_echo_lock":true}"#),
            ("agent.prompt", r#"{"text":"x","allow_echo_lock":true}"#),
            ("agent.approve", r#"{"force":true,"allow_echo_lock":true}"#),
        ] {
            let mut p = plane(true);
            echo_off(&mut p.wm);
            assert_eq!(err_of(&call(&mut p, method, params)), "", "{method}");
            assert!(!untouched(&p.wm), "{method}");
        }
    });
}

#[test]
fn api_web_input_is_refused_at_a_password_prompt() {
    with_temp_xdg(|_| {
        errors_and_writes_nothing(&LOCKS, nothing_to_prepare, "web.input", r#"{"agentId":"pane-1","data":"x"}"#);
    });
}

#[test]
fn api_mail_never_types_into_a_read_only_pane() {
    with_temp_xdg(|_| {
        let mut p = plane(true);
        p.wm.set_agent_messaging_enabled(true);
        assert_eq!(err_of(&rpc(&mut p, ":agent name bob")), "");
        lock_read_only(&mut p.wm);
        let r = call(&mut p, "agent.send", r#"{"to":"bob","body":"hi","delivery":"nudge"}"#);
        assert_eq!(err_of(&r), "", "the mail itself is kept");
        assert!(untouched(&p.wm), "wrote {:?}", p.wm.active_pane().last_pty_write());
        assert_eq!(r.get("result").and_then(|v| v.get("nudged")).and_then(JsonValue::as_bool), Some(false));
    });
}

#[test]
fn api_dictation_is_refused_on_protected_panes() {
    with_temp_xdg(|_| {
        errors_and_writes_nothing(&LOCKS, nothing_to_prepare, "voice.inject_wav", r#"{"wav_hex":"00","pane_id":1}"#);
    });
}

#[test]
fn a_script_the_api_edited_keeps_the_pane_checks_for_a_person() {
    with_temp_xdg(|_| {
        let mut p = plane(true);
        assert_eq!(err_of(&rpc(&mut p, ":script add :fkeys send f5")), "");
        password_prompt(&mut p.wm);
        run_local(&mut p.wm, ":script run");
        let (ok, out) = last_log(&p);
        assert!(!ok && untouched(&p.wm) && out.contains("!ECHO LOCK"), "ok={ok} {out:?}");
    });
}

#[test]
fn a_persons_paste_and_approval_are_unchanged() {
    with_temp_xdg(|_| {
        for (protect, _) in PROMPTS {
            let mut p = plane(false);
            something_to_paste(&mut p);
            protect(&mut p.wm);
            // A refused API call first: it must leave nothing behind for the person.
            let _ = call(&mut p, "pane.send_keys", r#"{"keys":["x"]}"#);
            run_local(&mut p.wm, ":paste");
            assert!(!untouched(&p.wm), "{}", status(&p));
            assert!(!status(&p).contains("LOCK"), "{}", status(&p));
        }
        let mut p = plane(false);
        blocked_on_a_question(&mut p);
        run_local(&mut p.wm, ":agent approve");
        assert!(!untouched(&p.wm), "{}", status(&p));
    });
}

#[test]
fn unlocking_a_protected_pane_requires_config_write_over_the_api() {
    with_temp_xdg(|_| {
        for flag in [false, true] {
            for chord in [":lock off", "Alt+l", ":window bulk pin off", ":window bulk pin"] {
                let mut p = plane(flag);
                run_local(&mut p.wm, ":window select all");
                assert_eq!(err_of(&rpc(&mut p, ":lock on")), "");
                assert!(p.wm.active_pane().is_read_only());
                let error = if chord == "Alt+l" { keys(&mut p, &[chord]) } else { err_of(&rpc(&mut p, chord)) };
                assert_eq!(p.wm.active_pane().is_read_only(), !flag, "{chord} {error}");
                assert_eq!(error.is_empty(), flag, "{chord} {error}");
                p.wm.active_pane_mut().set_read_only(false);
                assert!(!p.wm.active_pane().is_read_only());
            }
        }
    });
}

#[test]
fn synthetic_output_only_reaches_unlocked_detached_terminals() {
    with_temp_xdg(|_| {
        let feed = |p: &mut AutomationControlPlane| err_of(&call(p, "pane.feed_output", r#"{"data":"\u001b[?1049h"}"#));
        let mut p = plane(false);
        assert_eq!(feed(&mut p), "");
        assert!(p.wm.active_pane().vt().is_alternate_screen());
        let mut p = plane(false);
        password_prompt(&mut p.wm);
        assert!(!feed(&mut p).is_empty());
        assert!(p.wm.active_pane().is_injection_password_locked());
        let mut p = plane(true);
        p.wm.active_pane_mut().set_remote_input_tap(true);
        assert!(!feed(&mut p).is_empty());
        assert!(!p.wm.active_pane().vt().is_alternate_screen());
        #[cfg(unix)]
        {
            p.wm = WindowManager::new_host(24, 80).expect("host");
            assert!(p.wm.active_pane().has_pty());
            assert!(!feed(&mut p).is_empty());
            assert!(!p.wm.active_pane().vt().is_alternate_screen());
        }
    });
}

// 27. Text an API caller typed and left for a person's Enter

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

fn person_chord(wm: &mut WindowManager, code: KeyCode, mods: KeyModifiers) {
    bilterm::input::handle_wm_key_event(wm, KeyEvent::new(code, mods)).unwrap();
}

fn person_ctrl(wm: &mut WindowManager, c: char) {
    person_chord(wm, KeyCode::Char(c), KeyModifiers::CONTROL);
}

fn type_as_person(wm: &mut WindowManager, text: &str) {
    for c in text.chars() {
        person_key(wm, KeyCode::Char(c));
    }
}

/// Needs a person: refused to an API caller without the config write switch.
const PERSONAL: &str = ":director auto resume";

/// `true` when a person's Enter ran [`PERSONAL`]; checks that a refusal explains itself.
fn enter_ran(p: &mut AutomationControlPlane) -> bool {
    person_key(&mut p.wm, KeyCode::Enter);
    // First: asking for the state writes the status line.
    let e = status(p);
    let ran = !paused(p);
    assert_eq!(!ran, e.contains("typed over the API"), "ran={ran} status={e:?}");
    ran
}

#[test]
fn a_persons_enter_does_not_lend_rights_to_text_the_api_typed() {
    with_temp_xdg(|_| {
        // Pane prompt, palette, `:commands` window.
        for opener in ["", "Ctrl+p", ":commands open"] {
            let mut p = paused_plane(false);
            match opener {
                "" => {}
                ":commands open" => assert_eq!(err_of(&rpc(&mut p, opener)), ""),
                key => assert_eq!(chord(&mut p, key), ""),
            }
            type_text_spaced(&mut p, PERSONAL);
            assert!(!enter_ran(&mut p), "{opener:?}");

            // The same text from the person runs.
            let mut p = paused_plane(false);
            match opener {
                "" => {}
                ":commands open" => run_local(&mut p.wm, opener),
                _ => person_ctrl(&mut p.wm, 'p'),
            }
            type_as_person(&mut p.wm, PERSONAL);
            person_key(&mut p.wm, KeyCode::Enter);
            assert!(!paused(&mut p), "{opener:?} {}", status(&p));
        }
    });
}

#[test]
fn a_persons_edit_keeps_the_mark_and_emptying_the_prompt_clears_it() {
    with_temp_xdg(|_| {
        let mut p = paused_plane(false);
        type_text_spaced(&mut p, ":director auto resum");
        person_key(&mut p.wm, KeyCode::Char('e'));
        assert!(!enter_ran(&mut p));

        let mut p = paused_plane(false);
        type_text_spaced(&mut p, "ls");
        person_key(&mut p.wm, KeyCode::Backspace);
        person_key(&mut p.wm, KeyCode::Backspace);
        type_as_person(&mut p.wm, PERSONAL);
        person_key(&mut p.wm, KeyCode::Enter);
        assert!(!paused(&mut p), "{}", status(&p));

        // One changed letter of a person's own text is enough.
        let mut p = paused_plane(false);
        type_as_person(&mut p.wm, ":director auto resum");
        type_text_spaced(&mut p, "e");
        assert!(!enter_ran(&mut p));
    });
}

#[test]
fn the_mark_comes_back_with_the_text_from_yank_undo_and_history() {
    with_temp_xdg(|_| {
        type Recall = fn(&mut AutomationControlPlane);
        let ways: [(&str, Recall); 4] = [
            ("kill and yank", |p| {
                person_ctrl(&mut p.wm, 'u');
                assert!(p.wm.active_pane().prompt().text().is_empty());
                person_ctrl(&mut p.wm, 'y');
            }),
            ("cut and yank", |p| {
                p.wm.active_pane_mut().prompt_mut().select_all();
                p.wm.active_pane_mut().prompt_mut().cut_selection_or_line();
                person_ctrl(&mut p.wm, 'y');
            }),
            ("undo", |p| {
                p.wm.active_pane_mut().prompt_mut().clear_line();
                assert!(p.wm.active_pane_mut().prompt_mut().undo());
            }),
            ("history", |p| {
                chord(p, "Enter");
                person_key(&mut p.wm, KeyCode::Up);
            }),
        ];
        for (name, recall) in ways {
            let mut p = paused_plane(false);
            type_text_spaced(&mut p, PERSONAL);
            recall(&mut p);
            assert_eq!(p.wm.active_pane().prompt().text(), PERSONAL, "{name}");
            assert!(p.wm.active_pane().prompt().is_api_typed(), "{name}");
            assert!(!enter_ran(&mut p), "{name}");
        }
        // A person's own history entry is theirs, also over an API caller's text.
        let mut p = paused_plane(false);
        type_as_person(&mut p.wm, ":fontsize status");
        person_key(&mut p.wm, KeyCode::Enter);
        type_text_spaced(&mut p, "x");
        person_key(&mut p.wm, KeyCode::Up);
        assert!(!p.wm.active_pane().prompt().is_api_typed());
    });
}

#[test]
fn the_mark_follows_the_palette_query_into_the_commands_window() {
    with_temp_xdg(|_| {
        let mut p = paused_plane(false);
        chord(&mut p, "Ctrl+p");
        type_text_spaced(&mut p, PERSONAL);
        person_chord(&mut p.wm, KeyCode::Char('p'), KeyModifiers::ALT);
        assert_eq!(p.wm.command_window().query, PERSONAL);
        assert!(!enter_ran(&mut p));

        // Emptied by the person, then their own text.
        for _ in PERSONAL.chars() {
            person_key(&mut p.wm, KeyCode::Backspace);
        }
        type_as_person(&mut p.wm, PERSONAL);
        person_key(&mut p.wm, KeyCode::Enter);
        assert!(!paused(&mut p), "{}", status(&p));
    });
}

#[test]
fn a_compose_draft_the_api_typed_is_not_sent_by_a_person() {
    with_temp_xdg(|_| {
        let mut p = plane(false);
        assert_eq!(err_of(&rpc(&mut p, ":compose open")), "");
        type_text_spaced(&mut p, "planted");
        person_ctrl(&mut p.wm, 's');
        assert!(status(&p).contains("typed over the API"), "{}", status(&p));
        assert_eq!(p.wm.prompt_popup_text(), "planted", "the draft is kept");
        assert_eq!(p.wm.active_pane().prompt().text(), "");
        run_local(&mut p.wm, ":compose hide");

        // A restart reads the draft and its mark back.
        let mut p = plane(false);
        run_local(&mut p.wm, ":compose open");
        assert_eq!(p.wm.prompt_popup_text().trim_end(), "planted");
        person_ctrl(&mut p.wm, 's');
        assert!(status(&p).contains("typed over the API"), "{}", status(&p));

        for _ in 0.."planted\n".len() {
            person_key(&mut p.wm, KeyCode::Backspace);
        }
        type_as_person(&mut p.wm, "mine");
        person_ctrl(&mut p.wm, 's');
        assert!(!status(&p).contains("typed over the API"), "{}", status(&p));
        assert_eq!(p.wm.active_pane().prompt().text(), "mine");
        assert!(!p.wm.active_pane().prompt().is_api_typed());

        // Opening a person's saved draft over the API is no edit.
        let mut p = plane(false);
        run_local(&mut p.wm, ":compose open");
        type_as_person(&mut p.wm, "saved");
        run_local(&mut p.wm, ":compose hide");
        let mut p = plane(false);
        assert_eq!(err_of(&rpc(&mut p, ":compose open")), "");
        person_ctrl(&mut p.wm, 's');
        assert_eq!(p.wm.active_pane().prompt().text(), "saved", "{}", status(&p));
    });
}

#[test]
fn a_saved_session_keeps_the_mark_of_prompt_and_history() {
    with_temp_xdg(|_| {
        let mut p = paused_plane(false);
        type_text_spaced(&mut p, PERSONAL);
        chord(&mut p, "Enter");
        type_text_spaced(&mut p, PERSONAL);
        let id = p.wm.active_pane_id();
        let saved = p.wm.save_session("marks").map(|_| ()).map_err(|e| e.to_string());
        assert_eq!(saved, Ok(()));
        let mut q = paused_plane(false);
        q.wm.restore_session("marks").unwrap();
        let prompt = q.wm.pane(id).unwrap().prompt();
        assert_eq!(prompt.text(), PERSONAL);
        assert!(prompt.is_api_typed());
        let prompt = q.wm.pane_mut(id).unwrap().prompt_mut();
        prompt.clear_line();
        prompt.history_prev();
        assert_eq!(prompt.text(), PERSONAL);
        assert!(prompt.is_api_typed());
    });
}

#[test]
fn text_the_api_typed_stays_off_a_password_prompt() {
    with_temp_xdg(|_| {
        let mut p = plane(false);
        type_text_spaced(&mut p, "planted");
        // Echo is off and nothing on screen says why: the prompt box stays when it was asked for.
        echo_off(&mut p.wm);
        p.wm.active_pane_mut().prompt_mut().force_command_prompt = true;
        person_key(&mut p.wm, KeyCode::Enter);
        assert!(untouched(&p.wm), "{}", status(&p));
        assert!(status(&p).contains("typed over the API"), "{}", status(&p));
        assert_eq!(p.wm.active_pane().prompt().text(), "planted");
    });
}

#[test]
fn an_attached_terminals_action_leaves_a_mark_too() {
    with_temp_xdg(|_| {
        let mut p = paused_plane(false);
        p.wm.set_attach_origin(true);
        type_text_spaced(&mut p, PERSONAL);
        p.wm.set_attach_origin(false);
        assert!(!enter_ran(&mut p));
    });
}

/// The text arrives after the request ended.
#[test]
fn dictation_from_audio_the_api_sent_is_api_text() {
    with_temp_xdg(|_| {
        for over_api in [true, false] {
            let mut p = plane(false);
            p.wm.config_mut().stt.provider = "mock".into();
            if over_api {
                assert_eq!(err_of(&call(&mut p, "voice.inject_wav", r#"{"wav_hex":"00","pane_id":1}"#)), "");
            } else {
                p.wm.ensure_stt_worker().expect("worker").inject_wav(Some(1), vec![0]);
            }
            for _ in 0..200 {
                std::thread::sleep(std::time::Duration::from_millis(10));
                p.wm.drain_stt_events();
                if !p.wm.active_pane().prompt().text().is_empty() {
                    break;
                }
            }
            assert!(!p.wm.active_pane().prompt().text().is_empty(), "{}", status(&p));
            assert_eq!(p.wm.active_pane().prompt().is_api_typed(), over_api);
        }
    });
}
