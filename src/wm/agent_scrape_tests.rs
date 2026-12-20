use super::*;

fn claim(pane: PaneId, agent: &str, cwd: &str, started_ms: u64) -> Claimant {
    Claimant { pane, agent: agent.into(), cwd: cwd.into(), started_ms }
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
