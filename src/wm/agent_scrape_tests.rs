use super::*;

fn claim(pane: PaneId, agent: &str, cwd: &str, started_ms: u64) -> Claimant {
    Claimant { pane, agent: agent.into(), cwd: cwd.into(), started_ms }
}

fn conv(id: &str, created_ms: u64, cwd: Option<&str>) -> Conversation {
    Conversation { id: id.into(), created_ms, cwd: cwd.map(Into::into) }
}

#[test]
fn a_conversation_claimed_by_two_panes_goes_to_neither() {
    // agy records no directory, so a global newest file is never assigned.
    let found = BTreeMap::from([("agy".to_string(), vec![conv("conv-aaaa", 100, None), conv("conv-bbbb", 300, None)])]);
    let one = [claim(1, "agy", "/a", 200)];
    assert!(assign(&one, &found, &BTreeSet::new()).is_empty());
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
    // agy files have no directory, so only the cursor chat (one file, cwd /w) is assigned.
    assert_eq!(got, vec![(2, "22222222-cur".to_string())]);
    let _ = created_ms(&agy.join("11111111-agy.db"));
}
