use super::alias::validate_alias;
use super::SemOp;
use crate::action::Action;
use crate::api::JsonValue;
use crate::colon_command::parse_colon_command;
use crate::wm::{SavedWorkspaceSession, WindowManager};

fn wm3() -> WindowManager {
    let mut w = WindowManager::new_headless(24, 80);
    w.apply(Action::SplitVertical).unwrap();
    w.apply(Action::SplitVertical).unwrap();
    for (id, t) in [(1, "cargo build"), (2, "make build"), (3, "notes")] {
        w.pane_mut(id).unwrap().set_title(t);
    }
    w
}

fn run(w: &mut WindowManager, line: &str) -> JsonValue {
    let a = parse_colon_command(line).expect("command").expect("parses");
    w.apply(a).unwrap();
    JsonValue::parse(&w.take_command_data().unwrap_or_default()).unwrap_or(JsonValue::Null)
}

fn err(v: &JsonValue) -> String {
    v.get("error").and_then(JsonValue::as_str).unwrap_or("").to_string()
}

#[test]
fn validation_accepts_safe_names_and_clear_words() {
    assert_eq!(validate_alias(" @build_2 ").unwrap().as_deref(), Some("build_2"));
    for w in ["clear", "CLEAR", "none", "off"] {
        assert_eq!(validate_alias(w).unwrap(), None, "{w}");
    }
    for bad in ["", "a b", "a/b", "..", "a.b", "\u{1b}[31m", "naïve", "NUL", &"x".repeat(65)] {
        assert!(validate_alias(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn set_and_clear_on_active_and_explicit_pane() {
    let mut w = wm3();
    let active = w.active_pane_id();
    let v = run(&mut w, ":alias mybox");
    assert_eq!(v.get("alias").and_then(JsonValue::as_str), Some("mybox"));
    assert_eq!(w.pane(active).unwrap().alias(), Some("mybox"));
    run(&mut w, ":alias other --pane 1");
    assert_eq!(w.pane(1).unwrap().alias(), Some("other"));
    run(&mut w, ":alias clear --pane 1");
    assert_eq!(w.pane(1).unwrap().alias(), None);
    let v = run(&mut w, ":alias x --pane 99");
    assert!(err(&v).contains("no such pane"));
    // an op built by hand with a bad name is refused and changes nothing
    w.apply(Action::Semantic(SemOp::Alias { name: Some("a/b".into()), pane: None })).unwrap();
    let v = JsonValue::parse(&w.take_command_data().unwrap()).unwrap();
    assert!(err(&v).contains("invalid alias"));
    assert_eq!(w.pane(active).unwrap().alias(), Some("mybox"));
}

#[test]
fn alias_is_the_strongest_signal_and_resolves_uniquely() {
    let mut w = wm3();
    // `build` alone is ambiguous between panes 1 and 2
    assert_eq!(run(&mut w, ":sem resolve @build").get("outcome").and_then(JsonValue::as_str), Some("ambiguous"));
    run(&mut w, ":alias build --pane 2");
    let v = run(&mut w, ":sem resolve @build");
    assert_eq!(v.get("outcome").and_then(JsonValue::as_str), Some("unique"));
    let row = &v.get("rows").and_then(JsonValue::as_array).unwrap()[0];
    assert_eq!(row.get("pane").and_then(JsonValue::as_i64), Some(2));
    assert_eq!(row.get("tier").and_then(JsonValue::as_str), Some("alias"));
}

#[test]
fn alias_survives_the_layout_save_and_restore_round_trip() {
    let mut w = wm3();
    run(&mut w, ":alias frontend --pane 3");
    let snap = w.snapshot_session("default");
    assert_eq!(snap.panes.iter().find(|p| p.id == 3).unwrap().alias.as_deref(), Some("frontend"));
    assert!(snap.panes.iter().filter(|p| p.id != 3).all(|p| p.alias.is_none()));
    let text = toml::to_string(&snap).unwrap();
    let back: SavedWorkspaceSession = toml::from_str(&text).unwrap();
    let mut fresh = WindowManager::new_headless(24, 80);
    fresh.apply_saved_session_snapshot(&back);
    assert_eq!(fresh.pane(3).unwrap().alias(), Some("frontend"));
    assert_eq!(fresh.pane(1).unwrap().alias(), None);
    // and it addresses the pane after restore
    assert_eq!(fresh.resolve_target("@frontend", None), Ok(3));
    // a second save of the restored workspace is stable
    assert_eq!(fresh.snapshot_session("default").panes.iter().find(|p| p.id == 3).unwrap().alias.as_deref(), Some("frontend"));
}

#[test]
fn older_session_files_load_and_hostile_aliases_are_dropped() {
    let mut w = wm3();
    run(&mut w, ":alias keep --pane 1");
    let mut snap = w.snapshot_session("default");
    for p in &mut snap.panes {
        p.alias = if p.id == 1 { Some("../etc".into()) } else { None };
    }
    let text = toml::to_string(&snap).unwrap();
    assert!(!text.contains("alias = \"keep\""));
    let mut old = text.clone();
    old = old.lines().filter(|l| !l.starts_with("alias")).collect::<Vec<_>>().join("\n");
    let mut fresh = WindowManager::new_headless(24, 80);
    fresh.apply_saved_session_snapshot(&toml::from_str(&old).unwrap());
    assert!(fresh.pane(1).unwrap().alias().is_none());
    let mut fresh = WindowManager::new_headless(24, 80);
    fresh.apply_saved_session_snapshot(&toml::from_str(&text).unwrap());
    assert!(fresh.pane(1).unwrap().alias().is_none(), "invalid alias in a hand-edited file is ignored");
}

#[test]
fn resolve_target_accepts_only_a_unique_match() {
    let mut w = wm3();
    let e = w.resolve_target("@build", None).unwrap_err();
    assert!(e.contains("ambiguous") && e.contains("refusing to guess") && e.contains("#1") && e.contains("#2"), "{e}");
    let e = w.resolve_target("@zzzzqx", None).unwrap_err();
    assert!(e.contains("matches no pane"), "{e}");
    assert_eq!(w.resolve_target("@notes", None), Ok(3));
    assert!(w.resolve_target("@notes", Some(3)).is_err(), "the caller's own pane is excluded");
    assert!(w.resolve_target("@", None).is_err());
    run(&mut w, ":alias build --pane 1");
    assert_eq!(w.resolve_target("build", None), Ok(1));
}

#[test]
fn acting_find_refuses_an_ambiguous_phrase_and_acts_on_a_unique_one() {
    let mut w = wm3();
    let v = run(&mut w, ":find-send --pane @build --send hello");
    let e = err(&v);
    assert!(e.contains("ambiguous") && e.contains("Candidates"), "{v:?}");
    assert!(v.get("acted").is_none());
    let v = run(&mut w, ":find-send --pane @nosuchthing --send hello");
    assert!(err(&v).contains("matches no pane"));
    // read-only locate refuses too (no silent first-match)
    assert!(err(&run(&mut w, ":find --pane @build")).contains("ambiguous"));
    let v = run(&mut w, ":find-focus --pane @notes");
    assert_eq!(v.get("acted").and_then(JsonValue::as_array).map(<[_]>::len), Some(1));
    assert_eq!(w.active_pane_id(), 3);
    // the phrase round-trips through the colon form
    let q = crate::wm::session_find::FindQuery { pane_sem: Some("@notes".into()), ..Default::default() };
    assert_eq!(q.colon_args(), "--pane @notes");
}
