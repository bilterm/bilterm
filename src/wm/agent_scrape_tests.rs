use super::*;

fn claim(pane: PaneId, agent: &str, cwd: &str, started_ms: u64) -> Claimant {
    Claimant { pane, agent: agent.into(), cwd: cwd.into(), started_ms, root: None }
}

fn conv(id: &str, created_ms: u64, cwd: Option<&str>) -> Conversation {
    Conversation { id: id.into(), created_ms, cwd: cwd.map(Into::into) }
}

#[test]
fn a_conversation_claimed_by_two_panes_goes_to_neither() {
    // agy records no directory: 1 claimant + 1 fresh file assigns; 2 claimants or 2 fresh files park.
    let found = BTreeMap::from([("agy".to_string(), vec![conv("conv-aaaa", 100, None), conv("conv-bbbb", 300, None)])]);
    let one = [claim(1, "agy", "/a", 200)];
    assert_eq!(assign(&one, &found, &BTreeSet::new()), vec![(1, "conv-bbbb".to_string())]);
    assert!(assign(&[claim(1, "agy", "/a", 50)], &found, &BTreeSet::new()).is_empty(), "two fresh files park");
    let two = [claim(1, "agy", "/a", 50), claim(2, "agy", "/b", 200)];
    assert!(assign(&two, &found, &BTreeSet::new()).is_empty());
    let shared = BTreeMap::from([("cursor-agent".to_string(), vec![conv("conv-bbbb", 300, Some("/a"))])]);
    let both = [claim(1, "cursor-agent", "/a", 50), claim(2, "cursor-agent", "/a", 50)];
    assert!(assign(&both, &shared, &BTreeSet::new()).is_empty(), "two panes, one file");
    let cursor = [claim(1, "cursor-agent", "/a", 50)];
    assert!(assign(&cursor, &shared, &BTreeSet::from(["conv-bbbb".to_string()])).is_empty());
    assert_eq!(assign(&cursor, &shared, &BTreeSet::new()), vec![(1, "conv-bbbb".to_string())]);
    assert!(assign(&[claim(1, "cursor-agent", "/a", 400)], &shared, &BTreeSet::new()).is_empty());
}

#[test]
fn two_files_in_one_directory_assign_nothing() {
    let found = BTreeMap::from([(
        "cursor-agent".to_string(),
        vec![conv("conv-aaaa", 100, Some("/a")), conv("conv-bbbb", 200, Some("/a"))],
    )]);
    assert!(assign(&[claim(1, "cursor-agent", "/a", 50)], &found, &BTreeSet::new()).is_empty());
    let one = BTreeMap::from([("cursor-agent".to_string(), vec![conv("conv-aaaa", 100, Some("/a"))])]);
    assert_eq!(assign(&[claim(1, "cursor-agent", "/a", 50)], &one, &BTreeSet::new()), vec![(1, "conv-aaaa".to_string())]);
}

#[test]
fn directories_separate_cursor_claims() {
    let found = BTreeMap::from([("cursor-agent".to_string(), vec![conv("conv-aaaa", 100, Some("/a")), conv("conv-bbbb", 90, Some("/b"))])]);
    let two = [claim(1, "cursor-agent", "/a", 10), claim(2, "cursor-agent", "/b", 10)];
    assert_eq!(assign(&two, &found, &BTreeSet::new()), vec![(1, "conv-aaaa".to_string()), (2, "conv-bbbb".to_string())]);
}

#[test]
fn stores_under_a_temp_home_are_read() {
    let home = tempfile::tempdir().unwrap();
    let agy = home.path().join(".gemini/antigravity-cli/conversations");
    std::fs::create_dir_all(&agy).unwrap();
    std::fs::write(agy.join("11111111-agy.db"), b"x").unwrap();
    std::fs::write(agy.join("11111111-agy.db-wal"), b"x").unwrap();
    std::fs::write(agy.join("bad id;.db"), b"x").unwrap();
    let chat = home.path().join(".cursor/chats/hash/22222222-cur");
    std::fs::create_dir_all(&chat).unwrap();
    std::fs::write(chat.join("meta.json"), r#"{"cwd":"/w","createdAtMs":5000000000000,"hasConversation":true}"#).unwrap();
    let got = scrape(home.path(), &[claim(1, "agy", "/w", 0), claim(2, "cursor-agent", "/w", 0)], &BTreeSet::new());
    if created_ms(&agy.join("11111111-agy.db")).is_some() {
        assert_eq!(got, vec![(1, "11111111-agy".to_string()), (2, "22222222-cur".to_string())]);
    } else {
        assert_eq!(got, vec![(2, "22222222-cur".to_string())]);
    }
}

#[test]
fn claude_scrape_matches_sessions_json_and_falls_back_to_projects_jsonl() {
    assert!(supports("claude"));
    let home = tempfile::tempdir().unwrap();
    let sessions = home.path().join(".claude/sessions");
    std::fs::create_dir_all(&sessions).unwrap();
    let sid1 = "aaaaaaaa-1111-4000-8000-000000000001";
    let sid2 = "bbbbbbbb-2222-4000-8000-000000000002";
    std::fs::write(
        sessions.join("11.json"),
        format!(r#"{{"pid":11,"sessionId":"{sid1}","cwd":"/proj/a","startedAt":5000}}"#),
    )
    .unwrap();
    // Single matching session succeeds.
    assert_eq!(scrape(home.path(), &[claim(1, "claude", "/proj/a", 4000)], &BTreeSet::new()), vec![(1, sid1.to_string())]);
    // Two panes in the same cwd are ambiguous and stay parked.
    assert!(scrape(home.path(), &[claim(1, "claude", "/proj/a", 4000), claim(2, "claude", "/proj/a", 4000)], &BTreeSet::new()).is_empty());

    // Fallback to ~/.claude/projects/<encoded-cwd>/*.jsonl when sessions/*.json has no match for cwd.
    let proj = home.path().join(".claude/projects/-proj-b");
    std::fs::create_dir_all(&proj).unwrap();
    let jpath = proj.join(format!("{sid2}.jsonl"));
    std::fs::write(&jpath, "{}\n").unwrap();
    if created_ms(&jpath).is_some() {
        assert_eq!(scrape(home.path(), &[claim(3, "claude", "/proj/b", 0)], &BTreeSet::new()), vec![(3, sid2.to_string())]);
        // Adding a second fresh jsonl makes it ambiguous -> parked.
        std::fs::write(proj.join("cccccccc-3333-4000-8000-000000000003.jsonl"), "{}\n").unwrap();
        assert!(scrape(home.path(), &[claim(3, "claude", "/proj/b", 0)], &BTreeSet::new()).is_empty());
    }
}

#[test]
fn agy_history_gives_two_panes_their_own_conversations() {
    let home = tempfile::tempdir().unwrap();
    let base = home.path().join(".gemini/antigravity-cli");
    std::fs::create_dir_all(base.join("conversations")).unwrap();
    std::fs::write(base.join("conversations/aaaa1111-new.db"), b"x").unwrap();
    std::fs::write(base.join("conversations/bbbb2222-new.db"), b"x").unwrap();
    // `cccc3333-old` has no fresh file: it was resumed in /c after the agent started.
    let h = concat!(
        r#"{"display":"hi","timestamp":9000000000000,"workspace":"/a"}"#, "\n",
        r#"{"display":"hi","timestamp":9000000000000,"workspace":"/a","conversationId":"aaaa1111-new"}"#, "\n",
        r#"{"display":"yo","timestamp":9000000000001,"workspace":"/b","conversationId":"bbbb2222-new"}"#, "\n",
        r#"{"display":"re","timestamp":9000000000002,"workspace":"/c","conversationId":"cccc3333-old"}"#, "\n",
        r#"{"display":"old","timestamp":1,"workspace":"/d","conversationId":"dddd4444-old"}"#, "\n",
        "not json\n",
    );
    std::fs::write(base.join("history.jsonl"), h).unwrap();
    // Three agy panes in three directories: each gets its own conversation, which the files
    // alone (no directory) could not give.
    let claims = [claim(1, "agy", "/a", 0), claim(2, "agy", "/b", 0), claim(3, "agy", "/c", 0)];
    let got = scrape(home.path(), &claims, &BTreeSet::new());
    assert_eq!(got, vec![(1, "aaaa1111-new".to_string()), (2, "bbbb2222-new".to_string()), (3, "cccc3333-old".to_string())]);
    // A claimant that started after every prompt gets nothing.
    assert!(scrape(home.path(), &[claim(1, "agy", "/a", 9_100_000_000_000)], &BTreeSet::new()).is_empty());
}

#[test]
fn codex_rollout_files_give_the_id_and_directory() {
    let home = tempfile::tempdir().unwrap();
    let day = home.path().join(".codex/sessions/2026/12/23");
    std::fs::create_dir_all(&day).unwrap();
    let a = "5973b6c0-94b8-487b-a530-2aeb6098ae0e";
    let b = "11111111-2222-4333-8444-555555555555";
    let big = "x".repeat(20_000); // an embedded instructions block larger than a meta file
    std::fs::write(day.join(format!("rollout-2026-12-23T10-00-00-{a}.jsonl")), format!("{{\"type\":\"session_meta\",\"payload\":{{\"id\":\"{a}\",\"cwd\":\"/p1\",\"instructions\":\"{big}\"}}}}\n{{}}\n")).unwrap();
    std::fs::write(day.join(format!("rollout-2026-12-23T10-00-01-{b}.jsonl")), format!("{{\"id\":\"{b}\",\"cwd\":\"/p2\"}}\n")).unwrap();
    std::fs::write(day.join("rollout-bad.jsonl"), b"{}\n").unwrap();
    std::fs::write(day.join("notes.txt"), b"x").unwrap();
    let claims = [claim(1, "codex", "/p1", 0), claim(2, "codex", "/p2", 0)];
    assert!(supports("codex"));
    let mut got = scrape(home.path(), &claims, &BTreeSet::new());
    got.sort();
    assert_eq!(got, vec![(1, a.to_string()), (2, b.to_string())]);
}
