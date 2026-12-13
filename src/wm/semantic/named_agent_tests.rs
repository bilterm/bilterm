//! A pane that has an alias, a mail name and an agent keeps all of them across a saved session
//! and across a live hand-off to another process.
use crate::pane::{CompositePane, PaneMailName, SavedAgent};
use crate::wm::{SavedWorkspaceSession, WindowManager};

fn agent() -> SavedAgent {
    SavedAgent {
        agent: "claude".into(),
        session_id: Some("abc-123".into()),
        resume_flags: vec!["--model".into(), "opus".into()],
        ..Default::default()
    }
}

fn named_agent_pane(w: &mut WindowManager) {
    let p = w.pane_mut(1).unwrap();
    p.set_alias(Some("frontend".into()));
    p.set_mail_name(Some(PaneMailName { name: "builder".into(), auto: false }));
    p.seed_saved_agent(Some(agent()));
}

#[test]
fn saved_session_keeps_alias_name_agent_and_command() {
    for typed in [None, Some("claude --resume abc-123")] {
        let mut w = WindowManager::new_headless(24, 80);
        named_agent_pane(&mut w);
        w.agent_mail.register_name(1, "builder").unwrap();
        w.pane_mut(1).unwrap().prompt_mut().running_command = typed.map(str::to_string);
        let snap = w.snapshot_session("default");
        let command = snap.panes[0].running_command.clone();
        assert!(command.as_deref().is_some_and(|c| c.starts_with("claude")), "{command:?}");
        if let Some(t) = typed {
            assert_eq!(command.as_deref(), Some(t));
        }

        let back: SavedWorkspaceSession = toml::from_str(&toml::to_string(&snap).unwrap()).unwrap();
        let mut fresh = WindowManager::new_headless(24, 80);
        fresh.apply_saved_session_snapshot(&back);
        let p = fresh.pane(1).unwrap();
        assert_eq!(p.alias(), Some("frontend"));
        assert_eq!(p.mail_name().map(|m| m.name.as_str()), Some("builder"));
        assert_eq!(p.saved_agent(), Some(&agent()));
        assert_eq!(p.prompt().running_command, command);
    }
}

#[cfg(unix)]
#[test]
fn handover_bundle_keeps_alias_name_agent_and_command() {
    use crate::pty::handover::AdoptMeta;
    use crate::pty::{PtyConfig, PtySession};

    let mut w = WindowManager::new_headless(24, 80);
    named_agent_pane(&mut w);
    let pane = w.pane_mut(1).unwrap();
    pane.prompt_mut().running_command = Some("claude --resume abc-123".into());
    let bundle = pane.export_bundle(AdoptMeta { pid: 1, rows: 24, cols: 80 });
    let bundle = serde_json::from_str(&serde_json::to_string(&bundle).unwrap()).unwrap();

    let pty = PtySession::spawn(PtyConfig::default()).unwrap();
    let p = CompositePane::from_bundle(&bundle, pty);
    assert_eq!(p.alias(), Some("frontend"));
    assert_eq!(p.mail_name().map(|m| m.name.as_str()), Some("builder"));
    assert_eq!(p.saved_agent(), Some(&agent()));
    assert_eq!(p.prompt().running_command.as_deref(), Some("claude --resume abc-123"));
}
