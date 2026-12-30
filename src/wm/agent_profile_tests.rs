use std::collections::BTreeMap;
use std::path::Path;

use super::*;
use crate::pane::SavedAgent;
use crate::wm::agent_ident::capture_with;
use crate::wm::agent_scrape::{scrape, Claimant};
use crate::wm::fg_probe::FgMember;
use crate::wm::restore_run::RestoreEntry;
use crate::wm::restore_sched::{classify, LaunchClass};

/// (typed line, agent, foreground, variable value, profile name, expected resume line)
type Case = (&'static str, &'static str, Foreground, Option<String>, Option<&'static str>, String);

const ID: &str = "dc065859-42e4-47a3-836f-cf1c890a6dfb";

fn words(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

fn fg(program: &str, args: &[&str]) -> Foreground {
    Foreground { names: words(&[program]), process: program.into(), pid: Some(4242), start: Some(7), shell: false, args: words(args), members: Vec::new() }
}

/// An environment with the variable of `agent` set to `dir` (or unset).
fn env_is(dir: Option<String>) -> impl Fn(u32, &str) -> Option<Option<String>> {
    move |_, _| Some(dir.clone())
}

fn pidfile(dir: &Path, id: &str) {
    std::fs::create_dir_all(dir.join("sessions")).unwrap();
    std::fs::write(dir.join("sessions/4242.json"), format!(r#"{{"pid":4242,"sessionId":"{id}","procStart":"7"}}"#)).unwrap();
}

/// identify -> save -> load, as a checkpoint does.
fn saved(agent: &str, fg: &Foreground, typed: &str, home: &Path, dir: Option<String>) -> SavedAgent {
    let a = capture_with(agent, fg, Some(typed), None, home, 1, &env_is(dir));
    toml::from_str(&toml::to_string(&a).unwrap()).unwrap()
}

#[test]
fn every_agent_is_identified_saved_loaded_and_resumed_in_its_profile() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let at = |d: &str| h.join(d).to_str().unwrap().to_string();
    pidfile(&h.join(".claude"), "default-account-id");
    pidfile(&h.join(".claude-pro"), "pro-account-id-1");
    pidfile(&h.join(".claude-ultra"), "ultra-account-id");
    std::fs::create_dir_all(h.join(".grok")).unwrap();
    std::fs::write(h.join(".grok/active_sessions.json"), format!(r#"[{{"session_id":"{ID}","pid":4242,"pid_start":7}}]"#)).unwrap();
    let claude = fg("claude", &["claude"]);
    let cases: Vec<Case> = vec![
        ("claude", "claude", claude.clone(), None, None, "claude --resume default-account-id".into()),
        ("claude-pro", "claude", claude.clone(), Some(at(".claude-pro")), Some("claude-pro"), format!("CLAUDE_CONFIG_DIR={} claude --resume pro-account-id-1", at(".claude-pro"))),
        ("claude-ultra --model opus", "claude", claude.clone(), Some(at(".claude-ultra")), Some("claude-ultra"), format!("CLAUDE_CONFIG_DIR={} claude --model opus --resume ultra-account-id", at(".claude-ultra"))),
        ("codex", "codex", fg("codex", &["codex", "resume", ID]), None, None, format!("codex resume {ID}")),
        ("grok", "grok", fg("grok", &["grok"]), None, None, format!("grok --resume {ID}")),
        ("agy", "agy", fg("agy", &["agy", "--conversation", ID]), None, None, format!("agy --conversation {ID}")),
        ("opencode", "opencode", fg("opencode", &["opencode", "-s", ID]), Some(at("oc-work")), Some("oc-work"), format!("OPENCODE_CONFIG_DIR={} opencode --session {ID}", at("oc-work"))),
        ("pi", "pi", fg("pi", &["pi", "--session", ID]), Some(at(".pi-work/agent")), Some("pi-work"), format!("PI_CODING_AGENT_DIR={} pi --session {ID}", at(".pi-work/agent"))),
    ];
    for (typed, agent, f, dir, name, want) in cases {
        let a = saved(agent, &f, typed, h, dir.clone());
        assert_eq!(a.profile.as_ref().map(|p| p.dir.clone()), dir, "{typed}");
        assert_eq!(a.profile.as_ref().and_then(|p| p.name.as_deref()), name, "{typed}");
        let e = RestoreEntry::plan(1, typed, Some(&a));
        assert!(!e.park, "{typed}: {:?}", e.note);
        assert_eq!(e.command, want, "{typed}");
        assert_eq!(classify(&e.command), LaunchClass::Agent, "{typed}");
        if let Some(n) = name {
            assert!(e.note.as_deref().unwrap().contains(n), "{typed}: {:?}", e.note);
        }
    }
}

#[test]
fn a_pane_without_an_id_keeps_its_profile_in_the_parked_command() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let dir = format!("{}/.claude ultra", h.display());
    for typed in ["claude", "claude ultra-is-not-the-word"] {
        let a = saved("claude", &fg("claude", &["claude"]), typed, h, Some(dir.clone()));
        let e = RestoreEntry::plan(1, typed, Some(&a));
        assert!(e.park);
        assert_eq!(e.command, format!("CLAUDE_CONFIG_DIR='{dir}' {typed}"));
        assert_eq!(classify(&e.command), LaunchClass::Agent, "a quoted directory with a space is still the agent");
    }
    // A line that already names a directory is rebuilt with the detected one.
    let a = saved("claude", &fg("claude", &["claude"]), "claude", h, Some("/p/.claude-pro".into()));
    let e = RestoreEntry::plan(1, "CLAUDE_CONFIG_DIR=/old claude", Some(&a));
    assert_eq!(e.command, "CLAUDE_CONFIG_DIR=/p/.claude-pro claude");
}

#[test]
fn a_stale_typed_line_of_another_agent_is_ignored() {
    let a = SavedAgent { agent: "grok".into(), session_id: Some(ID.into()), resume_flags: words(&["--model", "grok-4"]), ..SavedAgent::default() };
    let e = RestoreEntry::plan(1, "claude --dangerously-skip-permissions", Some(&a));
    assert!(!e.park, "{:?}", e.note);
    assert_eq!(e.command, format!("grok --model grok-4 --resume {ID}"));
    let none = SavedAgent { session_id: None, ..a };
    let e = RestoreEntry::plan(1, "claude", Some(&none));
    assert!(e.park);
    assert_eq!(e.command, "grok --model grok-4");
}

#[test]
fn the_profile_is_read_from_the_agent_member_not_the_wrapper() {
    let home = tempfile::tempdir().unwrap();
    pidfile(&home.path().join(".claude-ultra"), "ultra-account-id");
    let dir = home.path().join(".claude-ultra").to_str().unwrap().to_string();
    let mut f = fg("bash", &["bash", "/bin/wrapper"]);
    f.pid = Some(100);
    f.members = vec![FgMember { pid: 4242, start: Some(7), names: words(&["claude"]), args: words(&["claude"]) }];
    let env = |pid: u32, _: &str| Some((pid == 4242).then(|| dir.clone()));
    let a = capture_with("claude", &f, Some("cu"), None, home.path(), 1, &env);
    assert_eq!(a.session_id.as_deref(), Some("ultra-account-id"));
    assert_eq!(a.profile.and_then(|p| p.name).as_deref(), Some("claude-ultra"));
}

#[test]
fn a_changed_profile_drops_the_old_id_and_the_shell_keeps_both() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let f = fg("claude", &["claude", "--resume", ID]);
    let first = capture_with("claude", &f, None, None, h, 1, &env_is(Some("/p/.claude-pro".into())));
    assert_eq!(first.profile.as_ref().map(|p| p.dir.as_str()), Some("/p/.claude-pro"));
    let other = capture_with("claude", &fg("claude", &["claude"]), None, Some(&first), h, 2, &env_is(Some("/p/.claude-ultra".into())));
    assert_eq!(other.session_id, None, "an id of one account is never paired with another");
    let mut shell = fg("bash", &[]);
    shell.shell = true;
    let kept = capture_with("claude", &shell, None, Some(&first), h, 3, &env_is(None));
    assert_eq!((kept.session_id, kept.profile), (first.session_id.clone(), first.profile.clone()));
    let unreadable = capture_with("claude", &f, None, Some(&first), h, 4, &|_, _| None);
    assert_eq!(unreadable.profile, first.profile);
}

#[test]
fn hostile_directories_are_refused() {
    let home = tempfile::tempdir().unwrap();
    pidfile(&home.path().join(".claude"), "default-account-id");
    for bad in ["relative/dir", "/a\nb", "", &format!("/{}", "x".repeat(600))] {
        let a = capture_with("claude", &fg("claude", &["claude"]), None, None, home.path(), 1, &env_is(Some(bad.to_string())));
        assert_eq!(a.profile, None, "{bad:?}");
        assert_eq!(a.session_id, None, "no fallback to the default account for {bad:?}");
    }
    assert_eq!(var_of("agy"), None);
}

#[test]
fn old_checkpoints_without_a_profile_load() {
    let a: SavedAgent = toml::from_str("agent = \"claude\"\nobserved_at = 3\n").unwrap();
    assert_eq!(a.profile, None);
}

#[test]
fn only_the_named_variable_is_taken_from_an_environment() {
    let env = b"SECRET=hunter2\0CLAUDE_CONFIG_DIR_X=/no\0CLAUDE_CONFIG_DIR=/yes\0CUT=/a";
    assert_eq!(env_value(env, "CLAUDE_CONFIG_DIR").as_deref(), Some("/yes"));
    assert_eq!(env_value(env, "CUT"), None, "an entry cut at the cap is ignored");
    let mut buf = 2i32.to_ne_bytes().to_vec();
    buf.extend(b"/bin/claude\0\0\0claude\0CODEX_HOME=/arg\0CODEX_HOME=/env\0");
    assert_eq!(env_value(procargs2_environ(&buf).unwrap(), "CODEX_HOME").as_deref(), Some("/env"));
}

#[cfg(target_os = "linux")]
#[test]
fn a_live_process_environment_is_read() {
    let mut child = std::process::Command::new("sleep").arg("30").env("CLAUDE_CONFIG_DIR", "/p/.claude-ultra").env_remove("CODEX_HOME").spawn().unwrap();
    let mut got = None;
    for _ in 0..200 {
        got = read_config_dir(child.id(), "claude");
        if matches!(&got, Some(Some(_))) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let unset = read_config_dir(child.id(), "codex");
    let _ = child.kill();
    let _ = child.wait();
    assert_eq!(got, Some(Some("/p/.claude-ultra".to_string())));
    assert_eq!(unset, Some(None));
}

#[test]
fn scraping_stays_inside_each_profile() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let meta = |root: &str, id: &str| {
        std::fs::create_dir_all(h.join(root).join("sessions")).unwrap();
        std::fs::write(h.join(root).join("sessions/1.json"), format!(r#"{{"sessionId":"{id}","cwd":"/proj","startedAt":500}}"#)).unwrap();
    };
    meta(".claude", "default-account-id");
    meta(".claude-ultra", "ultra-account-id");
    let claim = |pane, root: Option<&str>| Claimant { pane, agent: "claude".into(), cwd: "/proj".into(), started_ms: 100, root: root.map(|r| h.join(r)) };
    let got: BTreeMap<_, _> = scrape(h, &[claim(1, None), claim(2, Some(".claude-ultra"))], &Default::default()).into_iter().collect();
    assert_eq!(got, BTreeMap::from([(1, "default-account-id".to_string()), (2, "ultra-account-id".to_string())]));
}

#[test]
fn a_codex_subagent_rollout_is_never_taken_for_the_conversation() {
    let home = tempfile::tempdir().unwrap();
    let day = home.path().join(".codex/sessions/2026/01/02");
    std::fs::create_dir_all(&day).unwrap();
    std::fs::write(
        day.join(format!("rollout-2026-01-02T00-00-00-{ID}.jsonl")),
        "{\"type\":\"session_meta\",\"payload\":{\"cwd\":\"/proj\",\"source\":{\"subagent\":{\"other\":\"guardian\"}}}}\n",
    )
    .unwrap();
    let claim = Claimant { pane: 1, agent: "codex".into(), cwd: "/proj".into(), started_ms: 0, root: None };
    assert!(scrape(home.path(), &[claim], &Default::default()).is_empty());
}

#[test]
fn a_typed_alias_survives_a_parked_restore() {
    let home = tempfile::tempdir().unwrap();
    let a = saved("claude", &fg("claude", &["claude"]), "claude-ultra", home.path(), Some("/p/.claude-ultra".into()));
    let e = RestoreEntry::plan(1, "claude-ultra", Some(&a));
    assert!(e.park);
    assert_eq!(e.command, "CLAUDE_CONFIG_DIR=/p/.claude-ultra claude");
    // The restored line still names the agent, so the next checkpoint keeps the identity.
    assert_eq!(crate::wm::restore_sched::program_of(&e.command), "claude");
}

#[test]
fn a_restored_profile_pane_shows_its_profile_and_keeps_its_identity() {
    let mut wm = crate::wm::WindowManager::new_headless(24, 80);
    let id = wm.active_pane_id();
    wm.panes_mut().get_mut(&id).unwrap().prompt_mut().running_command = Some("claude-ultra".into());
    let mut snap = wm.snapshot_session("t");
    snap.panes[0].agent = Some(SavedAgent {
        agent: "claude".into(),
        session_id: Some(ID.into()),
        profile: Some(crate::pane::SavedProfile { name: Some("claude-ultra".into()), dir: "/p/.claude-ultra".into() }),
        ..SavedAgent::default()
    });
    let mut fresh = crate::wm::WindowManager::new_headless(24, 80);
    fresh.apply_saved_session_snapshot(&snap);
    let want = format!("CLAUDE_CONFIG_DIR=/p/.claude-ultra claude --resume {ID}");
    assert_eq!(fresh.panes()[&id].prompt().running_command.as_deref(), Some(want.as_str()));
    fresh.upgrade_auto_pane_names(std::time::Instant::now());
    assert!(fresh.panes()[&id].saved_agent().is_some(), "identity kept while the shell is in front");
    fresh.apply(crate::action::Action::RestoreStatus).unwrap();
    let data = fresh.take_command_data().unwrap();
    assert!(data.contains("\"profile\":\"claude-ultra\""), "{data}");
    assert!(fresh.pane_activity_json(id).to_json_string().contains("\"agent_profile\":\"claude-ultra\""));
    fresh.update_agent_states(std::time::Instant::now());
    let row = fresh.agents_list_rows().into_iter().find(|r| r.pane_id == id).unwrap();
    assert_eq!(row.profile.as_deref(), Some("claude-ultra"));
    assert!(row.name.contains("claude-ultra"), "{}", row.name);
}
