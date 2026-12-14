use std::os::unix::fs::PermissionsExt;

use super::*;

const FOREIGN: &str = r#"{
  "zeta": 1,
  "hooks": {
    "SessionStart": [
      { "hooks": [ { "type": "command", "command": "bash '/x/herdr-agent-state.sh' session", "timeout": 10 } ] }
    ],
    "Stop": [ { "hooks": [ { "type": "command", "command": "other" } ] } ]
  },
  "alpha": { "n": 2.5 }
}"#;

fn args(v: &[&str]) -> Vec<String> {
    v.iter().map(ToString::to_string).collect()
}

fn dirs(home: &Path) -> Dirs {
    Dirs::under(home, PathBuf::from("/opt/it's/bilterm"))
}

fn text(p: &Path) -> String {
    std::fs::read_to_string(p).unwrap()
}

fn mode(p: &Path) -> u32 {
    std::fs::metadata(p).unwrap().permissions().mode() & 0o777
}

#[test]
fn install_merges_is_idempotent_and_uninstall_restores() {
    for agent in AGENTS {
        let home = tempfile::tempdir().unwrap();
        let d = dirs(home.path());
        let t = target(agent, &d);
        // The foreign content a user already has (herdr's hooks, other keys).
        let foreign = if *agent == "agy" {
            r#"{"herdr":{"PreInvocation":[{"command":"bash '/x/herdr-agent-state.sh' session","type":"command"}]}}"#
        } else {
            FOREIGN
        };
        std::fs::create_dir_all(t.config.parent().unwrap()).unwrap();
        std::fs::write(&t.config, foreign).unwrap();
        std::fs::set_permissions(&t.config, std::fs::Permissions::from_mode(0o640)).unwrap();
        let before = Node::parse(foreign).unwrap();

        let (out, code) = run(&args(&["install", agent]), &d);
        assert_eq!(code, 0, "{out}");
        let once = text(&t.config);
        assert!(once.contains(SCRIPT) && once.contains("herdr-agent-state.sh"), "{once}");
        assert_eq!(mode(&t.config), 0o640);
        assert_eq!(mode(&t.script), 0o700);
        let bak = PathBuf::from(format!("{}{}", t.config.display(), files::BACKUP_SUFFIX));
        assert_eq!(text(&bak), foreign);

        let (out, _) = run(&args(&["install", agent]), &d);
        assert!(out.contains("already installed"), "{out}");
        assert_eq!(text(&t.config), once);
        assert!(run(&args(&["status", agent]), &d).0.contains(": current"));

        assert!(run(&args(&["uninstall", agent]), &d).0.contains("removed"));
        assert_eq!(Node::parse(&text(&t.config)).unwrap(), before, "{agent}: only our entries go");
        assert!(!t.script.exists());
        assert_eq!(text(&bak), foreign, "the first backup is never overwritten");
        assert!(run(&args(&["status", agent]), &d).0.contains("not installed"));
        assert!(run(&args(&["uninstall", agent]), &d).0.contains("not installed"));
    }
}

#[test]
fn key_order_and_symlinked_settings_survive() {
    let home = tempfile::tempdir().unwrap();
    let d = dirs(home.path());
    let real_dir = home.path().join("dotfiles");
    std::fs::create_dir_all(&real_dir).unwrap();
    let real = real_dir.join("settings.json");
    std::fs::write(&real, FOREIGN).unwrap();
    std::fs::create_dir_all(&d.claude).unwrap();
    std::os::unix::fs::symlink(&real, d.claude.join("settings.json")).unwrap();
    assert_eq!(run(&args(&["install", "claude"]), &d).1, 0);
    assert!(std::fs::symlink_metadata(d.claude.join("settings.json")).unwrap().file_type().is_symlink());
    let t = text(&real);
    assert!(t.find("zeta").unwrap() < t.find("hooks").unwrap() && t.find("hooks").unwrap() < t.find("alpha").unwrap(), "{t}");
}

#[test]
fn a_symlink_to_a_non_settings_file_is_refused() {
    let home = tempfile::tempdir().unwrap();
    let d = dirs(home.path());
    let bashrc = home.path().join(".bashrc");
    std::fs::write(&bashrc, "export KEEP=1\n").unwrap();
    std::fs::create_dir_all(&d.claude).unwrap();
    std::os::unix::fs::symlink(&bashrc, d.claude.join("settings.json")).unwrap();
    let (out, code) = run(&args(&["install", "claude"]), &d);
    assert_ne!(code, 0, "{out}");
    assert_eq!(text(&bashrc), "export KEEP=1\n");
}

#[test]
fn unreadable_configs_and_foreign_scripts_are_left_alone() {
    let home = tempfile::tempdir().unwrap();
    let d = dirs(home.path());
    std::fs::create_dir_all(&d.claude).unwrap();
    std::fs::write(d.claude.join("settings.json"), "{ // comment\n}").unwrap();
    let (out, code) = run(&args(&["install", "claude"]), &d);
    assert_eq!(code, 1, "{out}");
    assert_eq!(text(&d.claude.join("settings.json")), "{ // comment\n}");
    let t = target("codex", &d);
    std::fs::create_dir_all(&d.codex).unwrap();
    std::fs::write(&t.script, "mine").unwrap();
    assert_eq!(run(&args(&["install", "codex"]), &d).1, 1);
    assert_eq!(text(&t.script), "mine");
    assert!(!t.config.exists());
}

#[test]
fn install_all_skips_agents_that_are_not_set_up() {
    let home = tempfile::tempdir().unwrap();
    let d = dirs(home.path());
    std::fs::create_dir_all(&d.grok).unwrap();
    let (out, code) = run(&args(&["install"]), &d);
    assert_eq!(code, 0);
    assert!(out.contains("claude: skipped") && out.contains("grok: installed"), "{out}");
    assert!(!d.claude.exists() && !d.codex.exists() && !d.gemini.exists());
    run(&args(&["uninstall"]), &d);
    assert!(!target("grok", &d).config.exists(), "our own file is deleted, not left empty");
}

#[test]
fn hook_payloads_yield_only_a_valid_own_session_id() {
    let none = |_: &str| None;
    let id = "dc065859-42e4-47a3-836f-cf1c890a6dfb";
    let body = |k: &str| format!(r#"{{"{k}":"{id}","transcript_path":"/secret"}}"#);
    assert_eq!(hook::session_id("claude", &body("session_id"), &none).as_deref(), Some(id));
    assert_eq!(hook::session_id("agy", &body("conversationId"), &none).as_deref(), Some(id));
    assert_eq!(hook::session_id("grok", &body("sessionId"), &none).as_deref(), Some(id));
    assert_eq!(hook::session_id("codex", &body("session_id"), &|_| Some("another-thread".into())), None);
    assert_eq!(hook::session_id("claude", &format!(r#"{{"session_id":"{id}","agent_id":"sub"}}"#), &none), None);
    for hostile in [r#"{"session_id":"a; rm -rf ~"}"#, r#"{"session_id":"$(id)xxxxxxxx"}"#, "not json", "{}"] {
        assert_eq!(hook::session_id("claude", hostile, &none), None, "{hostile}");
    }
}
