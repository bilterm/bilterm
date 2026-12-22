use super::calls::{TicketStore, MAX_TICKETS, TICKET_TTL};
use super::*;
use std::time::{Duration, Instant};

#[test]
fn target_parse_splits_hosts_and_tags() {
    assert_eq!(CallTarget::parse("box-1").unwrap(), CallTarget::Host("box-1".into()));
    assert_eq!(CallTarget::parse("@gpu").unwrap(), CallTarget::Tag("gpu".into()));
    assert_eq!(CallTarget::parse("@a_b.c-1").unwrap(), CallTarget::Tag("a_b.c-1".into()));
    for bad in ["", "@", "@a b", "@a/b", "@@x", "@é", "a b", "../x"] {
        assert!(CallTarget::parse(bad).is_err(), "{bad:?}");
    }
}

#[cfg(unix)]
mod live {
    use super::*;
    use crate::api::json::JsonValue;
    use crate::remote::RemoteHostProfile;
    use std::collections::BTreeMap;

    fn remotes(tagged: &[(&str, &[&str])]) -> BTreeMap<String, RemoteHostProfile> {
        tagged
            .iter()
            .map(|(name, tags)| {
                let mut p = RemoteHostProfile::new(*name, *name);
                p.tags = tags.iter().map(ToString::to_string).collect();
                ((*name).to_string(), p)
            })
            .collect()
    }

    fn fast() -> LinkConfig {
        LinkConfig {
            backoff_base: Duration::from_millis(20),
            backoff_max: Duration::from_millis(80),
            heartbeat: Duration::from_secs(5),
            handshake: Duration::from_secs(5),
            exchange: Duration::from_secs(5),
        }
    }

    /// Links `ok1`, `ok2` (working fake remotes) and `dead` (cannot start), all settled.
    async fn three(dir: &tempfile::TempDir) -> HostLinks {
        let ok = crate::hosts::test_support::fake_remote(dir.path());
        let mut links = HostLinks::new();
        links.connect_with_template("ok1", &ok, fast()).unwrap();
        links.connect_with_template("ok2", &ok, fast()).unwrap();
        links.connect_with_template("dead", "/nonexistent/bt-no-such-cmd {dest}", fast()).unwrap();
        for _ in 0..200 {
            let s = links.snapshots();
            if s.iter().filter(|s| s.state == "up").count() == 2 && s.iter().any(|s| s.state == "down") {
                return links;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("links did not settle: {:?}", links.snapshots());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn resolve_target_uses_profile_tags_and_existing_links() {
        let dir = tempfile::tempdir().unwrap();
        let links = three(&dir).await;
        // `ghost` is tagged but has no link; `zz` has a link but no profile.
        let r = remotes(&[("ok2", &["gpu"]), ("ok1", &["gpu", "gpu"]), ("dead", &["db"]), ("ghost", &["gpu"])]);
        assert_eq!(links.resolve_target(&CallTarget::Tag("gpu".into()), &r).unwrap(), ["ok1", "ok2"]);
        assert_eq!(links.resolve_target(&CallTarget::Host("dead".into()), &r).unwrap(), ["dead"]);
        assert_eq!(links.resolve_target(&CallTarget::Tag("none".into()), &r).unwrap_err(), "no host links tagged @none");
        assert!(links.resolve_target(&CallTarget::Host("ghost".into()), &r).unwrap_err().contains("no link 'ghost'"));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn fan_out_reports_every_host_and_never_fails_as_a_whole() {
        let dir = tempfile::tempdir().unwrap();
        let links = three(&dir).await;
        let wait = Duration::from_secs(5);
        let names = |h: &[&str]| h.iter().map(ToString::to_string).collect::<Vec<_>>();

        let all = links.fan_out(&names(&["ok1", "ok2"]), "workspace.status", "{}", wait);
        assert!(all.iter().all(|r| r.ok && r.error.is_none()), "{all:?}");
        assert_eq!(all[0].result.as_ref().and_then(|v| v.get("panes")).and_then(JsonValue::as_i64), Some(3));

        let some = links.fan_out(&names(&["dead", "ok1", "nope"]), "workspace.status", "{}", wait);
        assert_eq!(some.iter().map(|r| (r.host.as_str(), r.ok)).collect::<Vec<_>>(), [("dead", false), ("ok1", true), ("nope", false)]);
        assert!(some[0].error.as_deref().unwrap().contains("down"), "{some:?}");
        assert!(some[2].error.as_deref().unwrap().contains("no link 'nope'"), "{some:?}");

        let boom = links.fan_out(&names(&["ok1"]), "x.boom", "{}", wait);
        assert_eq!((boom[0].ok, boom[0].error.as_deref(), &boom[0].result), (false, Some("bad boom"), &None));
        assert_eq!(boom[0].to_json().to_json_string(), r#"{"error":"bad boom","host":"ok1","ok":false}"#);
        assert_eq!(all[1].to_json().to_json_string(), r#"{"host":"ok2","ok":true,"result":{"panes":3}}"#);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn fan_out_runs_hosts_concurrently() {
        let dir = tempfile::tempdir().unwrap();
        let links = three(&dir).await;
        let start = Instant::now();
        let r = links.fan_out(&["ok1".into(), "ok2".into()], "x.slow", "{}", Duration::from_secs(5));
        assert!(r.iter().all(|r| r.ok), "{r:?}");
        assert!(start.elapsed() < Duration::from_millis(1900), "serialised: {:?}", start.elapsed());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn submit_is_pending_then_done_and_validates_first() {
        let dir = tempfile::tempdir().unwrap();
        let mut links = three(&dir).await;
        let wait = Duration::from_secs(5);
        let hosts = vec!["ok1".to_string(), "dead".to_string()];
        assert!(links.submit(hosts.clone(), "bad method!", "{}", wait).is_err());
        assert!(links.submit(hosts.clone(), "a.b", "{nope", wait).is_err());
        let ticket = links.submit(hosts.clone(), "x.slow", "{}", wait).unwrap();
        assert!(ticket.len() == 32 && ticket.bytes().all(|b| b.is_ascii_hexdigit()), "{ticket}");
        match links.result(&ticket) {
            Some(CallStatus::Pending { hosts: h, .. }) => assert_eq!(h, hosts),
            other => panic!("not pending: {other:?}"),
        }
        for _ in 0..200 {
            if let Some(CallStatus::Done(r)) = links.result(&ticket) {
                assert_eq!(r.iter().map(|r| r.ok).collect::<Vec<_>>(), [true, false]);
                assert!(matches!(links.result(&ticket), Some(CallStatus::Done(_))), "reading does not consume");
                assert_eq!(links.result("0123"), None);
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("never finished");
    }
}

#[test]
fn finished_tickets_expire_and_pending_ones_do_not() {
    let t0 = Instant::now();
    let mut store = TicketStore::default();
    let done = store.insert("a".into(), vec![], t0).unwrap();
    *done.lock().unwrap() = Some((t0, vec![]));
    store.insert("b".into(), vec!["h".into()], t0).unwrap();
    assert!(store.status("a", t0 + TICKET_TTL - Duration::from_secs(1)).is_some());
    assert_eq!(store.status("a", t0 + TICKET_TTL), None);
    assert_eq!(store.status("b", t0 + TICKET_TTL * 2), Some(CallStatus::Pending { started_ms_ago: 2 * TICKET_TTL.as_millis() as u64, hosts: vec!["h".into()] }));
}

#[test]
fn the_store_is_capped_and_evicts_the_oldest_finished_first() {
    let t0 = Instant::now();
    let mut store = TicketStore::default();
    let slots: Vec<_> = (0..MAX_TICKETS).map(|i| store.insert(format!("t{i}"), vec![], t0).unwrap()).collect();
    assert_eq!(MAX_TICKETS, 256);
    assert!(store.insert("full".into(), vec![], t0).is_err(), "all pending");
    *slots[7].lock().unwrap() = Some((t0 + Duration::from_secs(2), vec![]));
    *slots[9].lock().unwrap() = Some((t0 + Duration::from_secs(1), vec![]));
    let now = t0 + Duration::from_secs(3);
    store.insert("new".into(), vec![], now).unwrap();
    assert_eq!(store.status("t9", now), None, "oldest finished goes first");
    assert!(store.status("t7", now).is_some());
}

#[test]
fn pending_tickets_cap_their_host_threads() {
    let mut store = TicketStore::default();
    let now = Instant::now();
    let hosts = |n: usize| (0..n).map(|i| format!("h{i}")).collect::<Vec<_>>();
    let mut slots = Vec::new();
    for i in 0..8 {
        slots.push(store.insert(format!("t{i}"), hosts(64), now).unwrap());
    }
    let err = store.insert("over".into(), hosts(1), now).err().unwrap();
    assert_eq!(err, "too many host calls in flight");
    // A finished call frees its threads.
    *slots[0].lock().unwrap() = Some((now, Vec::new()));
    assert!(store.insert("next".into(), hosts(64), now).is_ok());
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn tags_follow_the_profile_a_link_was_made_from() {
    use crate::wm::WindowManager;
    let mut wm = WindowManager::new_headless(80, 24);
    let mut profile = crate::remote::RemoteHostProfile::new("prod-db", "prod-db.invalid");
    profile.tags = vec!["db".into()];
    wm.config_mut().remotes.insert("prod-db".into(), profile);
    let action = crate::colon_command::parse_colon_command(":hosts connect prod-db as m1").unwrap().unwrap();
    wm.apply(action).unwrap();
    let tag = CallTarget::parse("@db").unwrap();
    assert_eq!(wm.host_links().resolve_target(&tag, &wm.config().remotes).unwrap(), ["m1"]);
    // Reusing the link name for another destination forgets the old profile.
    let action = crate::colon_command::parse_colon_command(":hosts connect other.invalid as m1").unwrap().unwrap();
    wm.apply(action).unwrap();
    assert!(wm.host_links().resolve_target(&tag, &wm.config().remotes).is_err());
}
