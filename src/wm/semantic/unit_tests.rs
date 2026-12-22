use super::concepts::Concepts;
use super::distance::{bounded_dl, max_edits, near};
use super::normalize::{query_tokens, split_tokens, stem, truncate_bytes};
use super::phonetic::sem_key;

#[test]
fn split_handles_case_styles() {
    assert_eq!(split_tokens("bilterm-ui_v2"), ["bilterm", "ui", "v2"]);
    assert_eq!(split_tokens("camelCaseName"), ["camel", "case", "name"]);
    assert_eq!(split_tokens("HTTPServer"), ["http", "server"]);
    assert_eq!(split_tokens("/home/bill/src"), ["home", "bill", "src"]);
    assert!(split_tokens("").is_empty());
    assert!(split_tokens("--- ///").is_empty());
}

#[test]
fn stem_light_suffixes() {
    assert_eq!(stem("builds"), "build");
    assert_eq!(stem("building"), "build");
    assert_eq!(stem("builder"), "build");
    assert_eq!(stem("running"), "run".to_string() + "");
    assert_eq!(stem("tests"), "test");
    assert_eq!(stem("nodes"), "node");
    assert_eq!(stem("processes"), "process");
    assert_eq!(stem("less"), "less");
    assert_eq!(stem("ls"), "ls");
    assert_eq!(stem("cargo"), "cargo");
}

#[test]
fn query_tokens_drop_stopwords_dedupe_sort() {
    assert_eq!(query_tokens("the build pane"), ["build"]);
    assert_eq!(
        query_tokens("Bilterm claude BILTERM"),
        ["bilterm", "claude"]
    );
    assert!(query_tokens("the pane").is_empty());
    assert!(query_tokens("").is_empty());
}

#[test]
fn query_caps() {
    let long = "word ".repeat(1000);
    assert!(query_tokens(&long).len() <= 16);
    let many: String = (0..100).map(|i| format!("w{i}x ")).collect();
    assert_eq!(query_tokens(&many).len(), 16);
    let s = "é".repeat(200);
    assert!(truncate_bytes(&s, 255).len() <= 255);
}

#[test]
fn edit_distance_bounds() {
    assert_eq!(max_edits(3), 0);
    assert_eq!(max_edits(4), 1);
    assert_eq!(max_edits(7), 1);
    assert_eq!(max_edits(8), 2);
    assert_eq!(bounded_dl("bilterm", "biltrem", 1), Some(1));
    assert_eq!(bounded_dl("kitten", "sitting", 3), Some(3));
    assert_eq!(bounded_dl("kitten", "sitting", 2), None);
    assert_eq!(bounded_dl("same", "same", 0), Some(0));
    assert_eq!(near("ls", "rm"), None);
    assert_eq!(near("cat", "cut"), None);
    assert_eq!(near("bilterm", "biltrem"), Some(1));
    assert_eq!(near("terminals", "terminal"), Some(1));
    assert_eq!(near("abcdefgh", "abcdxxgh"), Some(2));
}

#[test]
fn phonetic_keys() {
    assert_eq!(sem_key("claud"), sem_key("claude"));
    assert_eq!(sem_key("bilterm"), sem_key("biltrem"));
    assert_eq!(sem_key("phone"), sem_key("fone"));
    assert_eq!(sem_key("knight"), sem_key("night"));
    assert_eq!(sem_key("write"), sem_key("rite"));
    assert_ne!(sem_key("cargo"), sem_key("cargowatch"));
    assert_ne!(sem_key("ls"), sem_key("rm"));
    assert_ne!(sem_key("gpt4"), sem_key("gpt5"));
    assert!(sem_key("gpt4").ends_with('4'));
    assert_eq!(sem_key(""), "");
    assert!(sem_key("claude").starts_with('k'));
}

#[test]
fn concepts_builtin_and_user() {
    let c = Concepts::builtin();
    assert!(c.related(("build", "build"), ("cargo", "cargo")));
    assert!(!c.related(("build", "build"), ("vim", "vim")));
    assert!(c.related(("tests", "test"), ("verify", "verify")));
    let u = Concepts::with_user("# mine\nbuild~forge  # inline\nboard~kanban\n").unwrap();
    assert!(u.related(("forge", "forge"), ("build", "build")));
    assert!(!u.related(("forge", "forge"), ("cargo", "cargo")));
    assert!(u.related(("board", "board"), ("kanban", "kanban")));
    assert!(u.len() > Concepts::builtin().len());
}

#[test]
fn concepts_user_errors() {
    assert_eq!(Concepts::with_user("ok~fine\nlonely").unwrap_err().line, 2);
    assert_eq!(Concepts::with_user("two words~x").unwrap_err().line, 1);
    let big: String = (0..300).map(|i| format!("a{i}~b{i}\n")).collect();
    assert!(Concepts::with_user(&big).is_err());
    let wide = (0..20)
        .map(|i| format!("t{i}"))
        .collect::<Vec<_>>()
        .join("~");
    assert!(Concepts::with_user(&wide).is_err());
    assert!(!Concepts::with_user("").unwrap().is_empty());
    assert!(Concepts::empty().is_empty());
}

mod collect_tests {
    use crate::wm::semantic::collect::{RawFacts, facts_from};
    use std::path::Path;

    #[test]
    fn secret_command_line_is_dropped_and_cwd_split() {
        let fg = vec!["/usr/bin/cargo".to_string()];
        let f = facts_from(&RawFacts {
            id: 3,
            title: "t\u{1b}[31mitle",
            session: "main",
            cwd: Some(Path::new("/w/bilterm/src")),
            running: Some("deploy --password=hunter2"),
            foreground: &fg,
            profiles: &[],
            alias: Some("my\u{1b}[31mbox"),
            ..Default::default()
        });
        assert!(!f.alias.contains('\u{1b}') && f.alias.contains("box"));
        assert_eq!(f.cwd, ["w", "bilterm", "src"]);
        assert_eq!(f.argv, ["cargo"]);
        assert!(!f.title.contains('\u{1b}'));
        let ok = facts_from(&RawFacts {
            id: 1,
            running: Some("claude -p hi"),
            ..Default::default()
        });
        assert_eq!(ok.argv, ["claude", "-p", "hi"]);
        assert_eq!(ok.agent, "claude");
    }
}

#[test]
fn secret_looking_title_is_reduced_to_its_head_word() {
    use super::collect::{RawFacts, facts_from};
    let raw = RawFacts {
        title: "mysql --password=hunter2 prod",
        ..Default::default()
    };
    let f = facts_from(&raw);
    assert_eq!(f.title, "mysql");
    assert!(!format!("{f:?}").contains("hunter2"));
    let ok = facts_from(&RawFacts {
        title: "cargo build watch",
        ..Default::default()
    });
    assert_eq!(ok.title, "cargo build watch");
}

#[test]
fn uniform_session_fact_is_dropped_but_differing_kept() {
    use super::Facts;
    use super::collect::drop_uniform_session;
    let mk = |id, s: &str| Facts {
        id,
        session: s.into(),
        ..Facts::default()
    };
    let mut same = vec![mk(1, "main"), mk(2, "main")];
    drop_uniform_session(&mut same);
    assert!(same.iter().all(|f| f.session.is_empty()));
    let mut diff = vec![mk(1, "main"), mk(2, "other")];
    drop_uniform_session(&mut diff);
    assert_eq!(diff[0].session, "main");
}

#[test]
fn builtin_concepts_are_shared() {
    assert!(std::ptr::eq(
        Concepts::builtin_ref(),
        Concepts::builtin_ref()
    ));
}
