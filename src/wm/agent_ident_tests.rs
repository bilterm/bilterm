//! Parsers on fixture strings, hostile ids, pid-reuse mismatches, and the file readers.

use super::*;

const UUID: &str = "259c2b40-5a98-4f69-abc7-347736894d51";

fn args(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

fn claude_file(pid: u64, id: &str, start: &str) -> String {
    format!(
        r#"{{"pid":{pid},"sessionId":"{id}","cwd":"/work/proj","startedAt":1796850898650,"procStart":"{start}","version":"2.1.341","kind":"interactive","entrypoint":"cli","status":"idle"}}"#
    )
}

#[test]
fn id_validation_is_strict() {
    assert!(valid_id(UUID));
    assert!(valid_id("abcdef12"));
    assert!(valid_id(&"a".repeat(64)));
    for bad in [
        "", "short", "1234567", &"a".repeat(65), "has space in id", "semi;colon-id", "../../../etc", "id\nnewline-x", "id\0nul-bytes", "$(touch-x)", "`x`xxxxxxx",
        "-leadingdash1", "_leadingunder", "quote'quote1", "dq\"dq1234", "uni\u{e9}code12", "tab\tabcdef", "back\\slash1", "a/b/c/d/e/f", "x=y=z=w=1",
    ] {
        assert!(!valid_id(bad), "{bad:?} must be rejected");
    }
}

#[test]
fn claude_pidfile_is_matched_by_pid_and_start() {
    let t = claude_file(133_919, UUID, "683873");
    assert_eq!(parse_claude_pidfile(&t, 133_919, Some(683_873)).as_deref(), Some(UUID));
    assert_eq!(parse_claude_pidfile(&t, 133_919, None), None, "an unknown foreground start is not a match");
    let no_start = format!(r#"{{"pid":133919,"sessionId":"{UUID}"}}"#);
    assert_eq!(parse_claude_pidfile(&no_start, 133_919, Some(683_873)), None, "a pidfile without procStart is ignored");
    // Pid reuse: same pid, different process start.
    assert_eq!(parse_claude_pidfile(&t, 133_919, Some(999_999)), None);
    // A file that belongs to another pid.
    assert_eq!(parse_claude_pidfile(&t, 42, Some(683_873)), None);
    // procStart as a JSON number is accepted too.
    let n = t.replace("\"683873\"", "683873");
    assert_eq!(parse_claude_pidfile(&n, 133_919, Some(683_873)).as_deref(), Some(UUID));
}

#[test]
fn claude_pidfile_hostile_contents_are_rejected() {
    for t in [
        "",
        "not json",
        "[]",
        "null",
        r#"{"pid":1}"#,
        r#"{"pid":1,"sessionId":42}"#,
        r#"{"pid":1,"sessionId":""}"#,
        r#"{"pid":1,"sessionId":"x; rm -rf /"}"#,
        r#"{"pid":1,"sessionId":"../../../../etc/passwd"}"#,
        &format!(r#"{{"pid":1,"sessionId":"{}"}}"#, "a".repeat(10_000)),
        r#"{"pid":1,"sessionId":"abc\ndef-ghijk"}"#,
        r#"{"pid":"1; evil","sessionId":"abcdef123456"}"#,
    ] {
        assert_eq!(parse_claude_pidfile(t, 1, None), None, "{t:.60}");
    }
}

#[test]
fn grok_registry_picks_the_entry_of_the_foreground_pid() {
    let t = r#"[
      {"session_id":"472103c0-40e3-46d6-8252-693d6a9ab7e6","pid":3472249,"pid_start":37681389,"cwd":"/a","opened_at":"2026-12-01T21:47:40Z"},
      {"session_id":"ac7a9043-6092-4efc-a7ad-28290e0947af","pid":2603664,"pid_start":38026681,"cwd":"/b","opened_at":"2026-12-01T22:45:11Z"}
    ]"#;
    assert_eq!(parse_grok_active(t, 2_603_664, Some(38_026_681)).as_deref(), Some("ac7a9043-6092-4efc-a7ad-28290e0947af"));
    assert_eq!(parse_grok_active(t, 3_472_249, None), None, "an unknown foreground start is not a match");
    assert_eq!(parse_grok_active(t, 3_472_249, Some(37_681_389)).as_deref(), Some("472103c0-40e3-46d6-8252-693d6a9ab7e6"));
    // pid reuse: right pid, wrong start.
    assert_eq!(parse_grok_active(t, 2_603_664, Some(1)), None);
    // Unknown pid, object instead of array, garbage.
    assert_eq!(parse_grok_active(t, 7, None), None);
    assert_eq!(parse_grok_active(r#"{"pid":7}"#, 7, None), None);
    assert_eq!(parse_grok_active("###", 7, None), None);
    // The same pid twice with different ids is ambiguous.
    let dup = r#"[{"session_id":"aaaaaaaa-1","pid":5,"pid_start":9},{"session_id":"bbbbbbbb-2","pid":5,"pid_start":9}]"#;
    assert_eq!(parse_grok_active(dup, 5, Some(9)), None);
    // An invalid id never leaks through.
    let bad = r#"[{"session_id":"x y;z","pid":5}]"#;
    assert_eq!(parse_grok_active(bad, 5, None), None);
}

#[test]
fn argv_ids_per_agent() {
    assert_eq!(id_from_argv("codex", &args(&["codex", "resume", UUID])).as_deref(), Some(UUID));
    assert_eq!(id_from_argv("codex", &args(&["codex", "--model", "o3", "resume", UUID])).as_deref(), Some(UUID));
    assert_eq!(id_from_argv("codex", &args(&["codex", "resume", "--last"])), None);
    assert_eq!(id_from_argv("codex", &args(&["codex"])), None);
    assert_eq!(id_from_argv("agy", &args(&["agy", "--conversation", UUID])).as_deref(), Some(UUID));
    assert_eq!(id_from_argv("agy", &args(&["agy", "-r", UUID])).as_deref(), Some(UUID));
    assert_eq!(id_from_argv("agy", &args(&["agy", &format!("--conversation={UUID}")])).as_deref(), Some(UUID));
    assert_eq!(id_from_argv("cursor-agent", &args(&["cursor-agent", "--resume", UUID])).as_deref(), Some(UUID));
    assert_eq!(id_from_argv("grok", &args(&["grok", "--resume", UUID, "--model", "x"])).as_deref(), Some(UUID));
    assert_eq!(id_from_argv("claude", &args(&["node", "/x/claude", "--resume", UUID])).as_deref(), Some(UUID));
    // Wrong flag for the agent, missing value, hostile value, unknown agent.
    // agy's own `--resume` is an alias of `--conversation` (`agy --help`); pi takes `--session`, not `--resume`.
    assert_eq!(id_from_argv("agy", &args(&["agy", "--resume", UUID])).as_deref(), Some(UUID));
    assert_eq!(id_from_argv("pi", &args(&["pi", "--resume", UUID])), None);
    assert_eq!(id_from_argv("claude", &args(&["claude", "--resume"])), None);
    assert_eq!(id_from_argv("claude", &args(&["claude", "--resume", "latest"])), None, "not an id");
    assert_eq!(id_from_argv("claude", &args(&["claude", "--resume", "a;b;c;d;e;f;g"])), None);
    // The last valid occurrence wins.
    let two = args(&["agy", "-r", "11111111-aaaa", "--conversation", UUID]);
    assert_eq!(id_from_argv("agy", &two).as_deref(), Some(UUID));
}

#[test]
fn source_precedence_orders_hook_pidfile_argv_scrape() {
    assert!(IdSource::Hook < IdSource::Pidfile && IdSource::Pidfile < IdSource::Argv && IdSource::Argv < IdSource::Scrape && IdSource::Scrape < IdSource::None);
    let mk = |s, src| Some(Ident { session_id: s, source: src });
    let hook = mk("hookhookhook".into(), IdSource::Hook);
    let pf = mk("pidfilepidfile".into(), IdSource::Pidfile);
    let argv = mk("argvargvargv".into(), IdSource::Argv);
    assert_eq!(stronger(hook.clone(), pf.clone()), hook, "a hook id is never replaced by a pidfile");
    assert_eq!(stronger(pf.clone(), argv.clone()), pf);
    assert_eq!(stronger(argv.clone(), pf.clone()), pf, "a stronger fresh source wins");
    let pf2 = mk("pidfile-newer".into(), IdSource::Pidfile);
    assert_eq!(stronger(pf.clone(), pf2.clone()), pf2, "same source: the fresh id wins (agent switched conversation)");
    assert_eq!(stronger(None, argv.clone()), argv);
    assert_eq!(stronger(pf.clone(), None), pf);
}

fn fg(pid: u32, start: Option<u64>, args: &[&str]) -> Foreground {
    Foreground {
        names: vec!["claude".into()],
        process: "claude".into(),
        pid: Some(pid),
        start,
        shell: false,
        args: self::args(args),
        members: Vec::new(),
    }
}

#[test]
fn identify_reads_pidfiles_under_a_fake_home() {
    let home = tempfile::tempdir().unwrap();
    let sessions = home.path().join(".claude/sessions");
    std::fs::create_dir_all(&sessions).unwrap();
    std::fs::write(sessions.join("4242.json"), claude_file(4242, UUID, "777")).unwrap();
    let got = identify("claude", &fg(4242, Some(777), &["claude"]), home.path()).unwrap();
    assert_eq!((got.session_id.as_str(), got.source), (UUID, IdSource::Pidfile));
    // A pidfile beats argv.
    let both = identify("claude", &fg(4242, Some(777), &["claude", "--resume", "other-id-1234"]), home.path()).unwrap();
    assert_eq!(both.session_id, UUID);
    // Pid reuse, or a file with no start: the pidfile is ignored. Argv still applies.
    assert_eq!(identify("claude", &fg(4242, Some(1), &["claude"]), home.path()), None);
    assert_eq!(identify("claude", &fg(4242, None, &["claude"]), home.path()), None);
    let a = identify("claude", &fg(4242, Some(1), &["claude", "--resume", "other-id-1234"]), home.path()).unwrap();
    assert_eq!((a.session_id.as_str(), a.source), ("other-id-1234", IdSource::Argv));
    // The shell in front, or no pid: nothing.
    let mut shell = fg(4242, Some(777), &[]);
    shell.shell = true;
    assert_eq!(identify("claude", &shell, home.path()), None);
    assert_eq!(identify("claude", &Foreground::default(), home.path()), None);
    // Grok registry.
    std::fs::create_dir_all(home.path().join(".grok")).unwrap();
    std::fs::write(home.path().join(".grok/active_sessions.json"), r#"[{"session_id":"ac7a9043-6092-4efc-a7ad-28290e0947af","pid":99,"pid_start":5,"cwd":"/x"}]"#).unwrap();
    let g = identify("grok", &fg(99, Some(5), &["grok"]), home.path()).unwrap();
    assert_eq!(g.source, IdSource::Pidfile);
}

#[test]
fn oversized_and_irregular_files_are_ignored() {
    let home = tempfile::tempdir().unwrap();
    let sessions = home.path().join(".claude/sessions");
    std::fs::create_dir_all(&sessions).unwrap();
    // Valid JSON padded past the cap.
    let mut big = claude_file(7, UUID, "1");
    big.push_str(&" ".repeat(FILE_CAP as usize + 10));
    std::fs::write(sessions.join("7.json"), big).unwrap();
    assert_eq!(identify("claude", &fg(7, Some(1), &["claude"]), home.path()), None);
    // A directory where the file should be.
    std::fs::create_dir_all(sessions.join("8.json")).unwrap();
    assert_eq!(identify("claude", &fg(8, Some(1), &["claude"]), home.path()), None);
}

#[test]
fn capture_merges_with_the_previous_identity() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let mk = |id: &str, src, start| SavedAgent {
        agent: "claude".into(),
        session_id: Some(id.into()),
        id_source: src,
        fg_pid_start: start,
        ..SavedAgent::default()
    };
    let prev = mk("hookhookhook", IdSource::Hook, Some(5));
    let f = fg(10, Some(5), &["claude", "--resume", "argvargvargv"]);
    // Same process: a hook id is never replaced by a weaker argv id.
    let c = capture("claude", &f, Some("claude --model x"), Some(&prev), h, 99);
    assert_eq!((c.session_id.as_deref(), c.id_source, c.observed_at), (Some("hookhookhook"), IdSource::Hook, 99));
    assert_eq!(c.resume_flags, vec!["--model", "x"]);
    // A different process (the agent was restarted): the old id is stale; argv names the new one.
    let c = capture("claude", &fg(11, Some(6), &["claude", "--resume", "argvargvargv"]), None, Some(&prev), h, 1);
    assert_eq!((c.session_id.as_deref(), c.id_source, c.fg_pid_start), (Some("argvargvargv"), IdSource::Argv, Some(6)));
    // A restarted agent with nothing to name it carries no id.
    let c = capture("claude", &fg(11, Some(6), &["claude"]), None, Some(&prev), h, 1);
    assert_eq!((c.session_id, c.id_source), (None, IdSource::None));
    // The shell momentarily in front keeps the previous identity.
    let mut shell = fg(10, Some(77), &[]);
    shell.shell = true;
    let c = capture("claude", &shell, None, Some(&prev), h, 1);
    assert_eq!((c.session_id.as_deref(), c.fg_pid_start), (Some("hookhookhook"), Some(5)));
    // A corrupt previous id is not carried forward; another agent's identity is not either.
    let bad = mk("bad id;", IdSource::Pidfile, None);
    assert_eq!(capture("claude", &shell, None, Some(&bad), h, 1).session_id, None);
    assert_eq!(capture("agy", &shell, None, Some(&prev), h, 1).session_id, None);
}

#[test]
fn wrapper_leader_resolves_member_pidfile_and_start() {
    let home = tempfile::tempdir().unwrap();
    let sessions = home.path().join(".claude/sessions");
    std::fs::create_dir_all(&sessions).unwrap();
    std::fs::write(sessions.join("105.json"), claude_file(105, UUID, "520")).unwrap();
    std::fs::create_dir_all(home.path().join(".grok")).unwrap();
    let grok_id = "ac7a9043-6092-4efc-a7ad-28290e0947af";
    std::fs::write(
        home.path().join(".grok/active_sessions.json"),
        format!(r#"[{{"session_id":"{grok_id}","pid":205,"pid_start":620,"cwd":"/x"}}]"#),
    )
    .unwrap();

    let member = crate::wm::fg_probe::FgMember {
        pid: 105,
        start: Some(520),
        names: vec!["claude".into()],
        args: args(&["claude"]),
    };
    let wrapper = Foreground {
        names: vec!["bash".into(), "claude".into()],
        process: "bash".into(),
        pid: Some(100),
        start: Some(500),
        shell: false,
        args: args(&["bash", "/usr/local/bin/cc"]),
        members: vec![member],
    };
    let got = identify("claude", &wrapper, home.path()).unwrap();
    assert_eq!((got.session_id.as_str(), got.source), (UUID, IdSource::Pidfile));

    // capture records the matched member start time, not the wrapper leader's start time.
    let saved = capture("claude", &wrapper, Some("claude"), None, home.path(), 42);
    assert_eq!((saved.session_id.as_deref(), saved.fg_pid_start), (Some(UUID), Some(520)));

    // Same wrapper leader, restarted member with a new start tick and no pidfile drops stale id.
    let restarted = Foreground {
        members: vec![crate::wm::fg_probe::FgMember {
            pid: 106,
            start: Some(900),
            names: vec!["claude".into()],
            args: args(&["claude"]),
        }],
        ..wrapper.clone()
    };
    let next = capture("claude", &restarted, Some("claude"), Some(&saved), home.path(), 43);
    assert_eq!((next.session_id, next.fg_pid_start), (None, Some(900)));

    // Two conflicting member pidfiles are ambiguous and return None.
    let other_uuid = "11111111-2222-3333-4444-555555555555";
    std::fs::write(sessions.join("107.json"), claude_file(107, other_uuid, "521")).unwrap();
    let mut ambig = wrapper.clone();
    ambig.members.push(crate::wm::fg_probe::FgMember {
        pid: 107,
        start: Some(521),
        names: vec!["claude".into()],
        args: args(&["claude"]),
    });
    assert_eq!(identify("claude", &ambig, home.path()), None);

    // grok-build member resolves via grok active_sessions.json.
    let grok_wrapper = Foreground {
        names: vec!["sh".into(), "grok-build".into()],
        process: "sh".into(),
        pid: Some(200),
        start: Some(600),
        shell: false,
        args: args(&["sh", "-c", "grok-build"]),
        members: vec![crate::wm::fg_probe::FgMember {
            pid: 205,
            start: Some(620),
            names: vec!["grok-build".into()],
            args: args(&["grok-build"]),
        }],
    };
    let g = identify("grok-build", &grok_wrapper, home.path()).unwrap();
    assert_eq!((g.session_id.as_str(), g.source), (grok_id, IdSource::Pidfile));

    // Member argv fallback when no pidfile exists.
    let argv_wrapper = Foreground {
        names: vec!["bash".into(), "agy".into()],
        process: "bash".into(),
        pid: Some(300),
        start: Some(700),
        shell: false,
        args: args(&["bash", "run-agy"]),
        members: vec![crate::wm::fg_probe::FgMember {
            pid: 305,
            start: Some(710),
            names: vec!["agy".into()],
            args: args(&["agy", "--conversation", UUID]),
        }],
    };
    let a = identify("agy", &argv_wrapper, home.path()).unwrap();
    assert_eq!((a.session_id.as_str(), a.source), (UUID, IdSource::Argv));
}
