//! The delivery engine: one record per pane, typed only into an AI agent that is idle at an empty
//! prompt, exactly once; every other pane only gets a notice.

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use super::prompt::{PromptState, prompt_state};
use super::{DeliveryState, PaneWatch, WaitReason, WallDelivery, WallMessage, WallScope, preview, sanitize_message};
use crate::pane::{CompositePane, PaneId, PromptInjectionKind};
use crate::wm::agent_state::AgentState;
use crate::wm::fg_probe::{Foreground, probe_foreground};
use crate::wm::pane_names::{KindSignals, detect_agent};
use crate::wm::traffic::{TrafficEndpoint, TrafficKind};
use crate::wm::WindowManager;

/// An agent's output must be still this long before it counts as idle.
pub const QUIET: Duration = Duration::from_millis(1500);
/// How often waiting deliveries are looked at.
const EVAL_EVERY: Duration = Duration::from_millis(250);
/// Name of the quick terminal in delivery lists.
const QUICK_NAME: &str = "quick terminal";
/// Rate-limit key shared by every API caller, whatever name it claims.
const API_RATE_KEY: &str = "wall-api";
/// A foreground group holding one of these is not at the agent's prompt.
const NOT_A_PROMPT: [&str; 9] = ["vi", "vim", "nvim", "nano", "emacs", "hx", "less", "sudo", "su"];

/// Who sends a message.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WallSender {
    /// `operator`, or `api` / `api:<name>` for automation.
    pub label: String,
    pub from_api: bool,
    /// The sending pane; it is not sent its own message.
    pub from_pane: Option<PaneId>,
}

impl WallSender {
    pub fn operator() -> Self {
        Self { label: "operator".into(), from_api: false, from_pane: None }
    }
}

/// A pane a message can go to.
struct Target {
    session: String,
    pane: PaneId,
    name: String,
    spawn_gen: u64,
    agent: Option<String>,
}

enum Verdict {
    Wait(WaitReason),
    End(DeliveryState),
    Submit,
}

/// What actually reaches the prompt. The tag says it is a broadcast and from whom, and keeps a
/// leading `/`, `!` or `#` from being read as a command of the agent.
fn payload(sender: &str, from_api: bool, text: &str, bracketed: bool) -> String {
    let tag = if from_api { format!("[wall from {sender}]") } else { "[wall]".to_string() };
    let body = if bracketed { text.to_string() } else { text.replace('\n', " ") };
    format!("{tag} {body}")
}

impl WindowManager {
    /// Test seam: what `pane` of the active session runs in the foreground.
    #[doc(hidden)]
    pub fn set_wall_foreground(&mut self, pane: PaneId, fg: Option<Foreground>) {
        let Some(generation) = self.panes.get(&pane).map(CompositePane::spawn_generation) else { return };
        match fg {
            Some(fg) => self.wall.foreground.insert(generation, fg),
            None => self.wall.foreground.remove(&generation),
        };
    }

    fn wall_foreground(&self, pane: &CompositePane) -> Foreground {
        self.wall.foreground.get(&pane.spawn_generation()).cloned().unwrap_or_else(|| probe_foreground(pane))
    }

    /// The agent in `pane`, from its foreground program only: a title or a typed command could
    /// name one while a shell is in front.
    fn wall_agent(&self, pane: &CompositePane) -> Option<(String, Foreground)> {
        if pane.editor().is_some() || pane.is_browser_window() {
            return None;
        }
        let fg = self.wall_foreground(pane);
        if fg.shell {
            return None;
        }
        let signals = KindSignals {
            editor: false,
            origin: None,
            foreground: &fg.names,
            running_command: None,
            title: "",
            process: &fg.process,
        };
        let agent = detect_agent(&signals, &self.agent_profile_kinds())?;
        Some((agent, fg))
    }

    /// Every window of every session, the quick terminals included.
    fn wall_panes(&self) -> Vec<(String, String, &CompositePane)> {
        let active = self.config.history_session.clone();
        let name_of = |p: &CompositePane| super::clean_text(p.title()).replace('\n', " ");
        let mut out = Vec::new();
        for (&id, pane) in &self.panes {
            let name = self.agent_mail.name_for_pane(id).map_or_else(|| name_of(pane), str::to_string);
            out.push((active.clone(), name, pane));
        }
        let quick = &self.quick_terminal.pane;
        if quick.has_pty() || self.quick_terminal.visible {
            out.push((active.clone(), QUICK_NAME.to_string(), quick));
        }
        for (session, bg) in &self.window_manage.background_sessions {
            for pane in bg.panes.values() {
                out.push((session.clone(), name_of(pane), pane));
            }
            if let Some(q) = bg.quick_terminal.as_ref().filter(|q| q.pane.has_pty()) {
                out.push((session.clone(), QUICK_NAME.to_string(), &q.pane));
            }
        }
        out.retain(|(_, _, p)| !p.empty_placeholder);
        out
    }

    fn wall_targets(&self, scope: WallScope, from_pane: Option<PaneId>) -> Vec<Target> {
        let active = &self.config.history_session;
        self.wall_panes()
            .into_iter()
            .filter(|(session, name, p)| !(session == active && Some(p.id()) == from_pane && name != QUICK_NAME))
            .filter_map(|(session, name, p)| {
                let agent = self.wall_agent(p).map(|(a, _)| a);
                let wanted = match scope {
                    WallScope::Everyone => true,
                    WallScope::Agents => agent.is_some(),
                    WallScope::Terminals => agent.is_none() && p.editor().is_none() && !p.is_browser_window(),
                    WallScope::Session => session == *active,
                };
                wanted.then(|| Target { session, pane: p.id(), name, spawn_gen: p.spawn_generation(), agent })
            })
            .collect()
    }

    /// `(agents, other panes)` a message with `scope` would go to now.
    pub fn wall_recipients(&self, scope: WallScope) -> (usize, usize) {
        let targets = self.wall_targets(scope, None);
        let agents = targets.iter().filter(|t| t.agent.is_some()).count();
        (agents, targets.len() - agents)
    }

    fn wall_pane(&self, spawn_gen: u64) -> Option<&CompositePane> {
        self.wall_panes().into_iter().map(|(_, _, p)| p).find(|p| p.spawn_generation() == spawn_gen)
    }

    fn wall_pane_mut(&mut self, spawn_gen: u64) -> Option<&mut CompositePane> {
        let parked = self.window_manage.background_sessions.values_mut().flat_map(|bg| {
            bg.panes.values_mut().chain(bg.quick_terminal.as_mut().map(|q| &mut q.pane))
        });
        self.panes
            .values_mut()
            .chain(std::iter::once(&mut self.quick_terminal.pane))
            .chain(parked)
            .find(|p| p.spawn_generation() == spawn_gen)
    }

    /// The status-line notice and unread envelope of one pane. Nothing is typed.
    fn wall_notice_pane(&mut self, session: &str, id: PaneId, spawn_gen: u64, line: &str, now: Instant) {
        let active = self.config.history_session == session;
        if active && self.panes.get(&id).is_some_and(|p| p.spawn_generation() == spawn_gen) {
            self.note_pane_message(id, "wall", now);
        } else if let Some(bg) = self.window_manage.background_sessions.get_mut(session)
            && bg.panes.get(&id).is_some_and(|p| p.spawn_generation() == spawn_gen)
        {
            bg.pane_state.mail.note(id, "wall", now);
        }
        if let Some(pane) = self.wall_pane_mut(spawn_gen) {
            pane.set_status_message(Some(line.to_string()));
        }
    }

    /// Sends a message: records one delivery per pane, notices the panes that are never typed into
    /// and leaves the agents waiting for [`Self::wall_tick`]. Returns the message id.
    pub fn wall_send(&mut self, scope: WallScope, raw: &str, sender: WallSender, now: Instant) -> Result<u64, String> {
        let text = sanitize_message(raw)?;
        let targets = self.wall_targets(scope, sender.from_pane);
        if targets.is_empty() {
            return Err(format!("wall: nobody to send to ({})", scope.label()));
        }
        if sender.from_api {
            self.agent_mail.check_rate_limit(API_RATE_KEY, now)?;
        }
        let id = self.wall_next_id();
        let line = format!("WALL from {}: {}", sender.label, preview(&text, 120));
        let mut deliveries = Vec::with_capacity(targets.len());
        for t in targets {
            let state = match self.wall_evaluate_start(&t) {
                Verdict::Wait(r) => DeliveryState::Waiting(r),
                Verdict::End(s) => s,
                Verdict::Submit => DeliveryState::Waiting(WaitReason::Working),
            };
            if state == DeliveryState::Noticed {
                self.wall_notice_pane(&t.session, t.pane, t.spawn_gen, &line, now);
            }
            deliveries.push(WallDelivery {
                session: t.session,
                pane: t.pane,
                name: t.name,
                agent: t.agent,
                state,
                spawn_gen: Some(t.spawn_gen),
            });
        }
        if sender.from_api {
            // A message that arrived on its own is announced.
            self.wall.notice = Some(id);
        }
        let ts_ms = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
        let msg = WallMessage { id, ts_ms, sender: sender.label, text, scope, from_api: sender.from_api, deliveries };
        if msg.waiting() > 0 {
            self.wall.deadlines.insert(id, now + self.wall_ttl());
        }
        self.wall_push(msg);
        self.wall_flush();
        self.wall.counted = None;
        Ok(id)
    }

    fn wall_ttl(&self) -> Duration {
        Duration::from_secs(u64::from(self.config.wall.expire_minutes.clamp(1, 24 * 60)) * 60)
    }

    /// The part of the verdict that does not need the quiet clock.
    fn wall_evaluate_start(&self, t: &Target) -> Verdict {
        let Some(pane) = self.wall_pane(t.spawn_gen) else { return Verdict::End(DeliveryState::Failed("pane closed".into())) };
        if pane.editor().is_some() {
            return Verdict::End(DeliveryState::Skipped("editor window".into()));
        }
        if pane.is_browser_window() {
            return Verdict::End(DeliveryState::Skipped("browser window".into()));
        }
        if pane.has_exited() || pane.held_exited_shell().is_some() {
            return Verdict::End(DeliveryState::Skipped("exited".into()));
        }
        self.wall_evaluate(pane, &t.session)
    }

    /// May this pane be typed into now (the quiet clock aside)?
    fn wall_evaluate(&self, pane: &CompositePane, session: &str) -> Verdict {
        let notice = Verdict::End(DeliveryState::Noticed);
        if pane.is_read_only() || pane.is_injection_password_locked() {
            return notice;
        }
        let Some((agent, fg)) = self.wall_agent(pane) else { return notice };
        if fg.members.iter().any(|m| m.names.iter().any(|n| NOT_A_PROMPT.contains(&n.as_str()))) {
            return Verdict::Wait(WaitReason::Draft);
        }
        let state = prompt_state(&agent, pane);
        if state == PromptState::Question {
            return Verdict::Wait(WaitReason::Question);
        }
        let tracked = session == self.config.history_session
            && self.panes.get(&pane.id()).is_some_and(|p| p.spawn_generation() == pane.spawn_generation())
            && self.agent_state(pane.id()) == Some(AgentState::Working);
        if tracked || state == PromptState::Working {
            return Verdict::Wait(WaitReason::Working);
        }
        // A terminal at a canonical line is not a TUI's input box: never submit through the shell path.
        if state != PromptState::Empty || pane.prompt_injection_kind() == PromptInjectionKind::ShellPrompt {
            return Verdict::Wait(WaitReason::Draft);
        }
        Verdict::Submit
    }

    /// Advances the waiting deliveries: expiry, closed panes, and submission to agents that became
    /// idle with an empty prompt. `true` when anything changed.
    pub fn wall_tick(&mut self, now: Instant) -> bool {
        let recounted = self.wall_recount(now);
        if self.wall.deadlines.is_empty() {
            self.wall.watch.clear();
            return recounted;
        }
        if self.wall.last_eval.is_some_and(|t| now.saturating_duration_since(t) < EVAL_EVERY) {
            return recounted;
        }
        self.wall.last_eval = Some(now);
        let waiting: Vec<(u64, usize)> = self
            .wall
            .history
            .iter()
            .flat_map(|m| m.deliveries.iter().enumerate().filter(|(_, d)| d.state.is_waiting()).map(|(i, _)| (m.id, i)))
            .collect();
        let mut changed = false;
        // One submission per pane and tick; later messages queue behind the oldest.
        let mut busy = std::collections::BTreeSet::new();
        for (id, index) in waiting {
            changed |= self.wall_advance(id, index, &mut busy, now);
        }
        let history = &self.wall.history;
        self.wall.deadlines.retain(|id, _| history.iter().any(|m| m.id == *id && m.waiting() > 0));
        if changed {
            self.wall_flush();
        }
        changed || recounted
    }

    /// The open window's recipient count follows programs starting and ending.
    fn wall_recount(&mut self, now: Instant) -> bool {
        let every = Duration::from_secs(1);
        if !self.wall.window.active || self.wall.counted.is_some_and(|t| now.saturating_duration_since(t) < every) {
            return false;
        }
        self.wall.counted = Some(now);
        let before = self.wall.window.recipients;
        self.wall_refresh_recipients();
        before != self.wall.window.recipients
    }

    fn wall_advance(&mut self, id: u64, index: usize, busy: &mut std::collections::BTreeSet<u64>, now: Instant) -> bool {
        let Some(msg) = self.wall.history.iter().find(|m| m.id == id) else { return false };
        let Some(d) = msg.deliveries.get(index).cloned() else { return false };
        let (sender, from_api, text) = (msg.sender.clone(), msg.from_api, msg.text.clone());
        let Some(generation) = d.spawn_gen else { return self.wall_set(id, index, DeliveryState::Cancelled) };
        if self.wall.deadlines.get(&id).is_none_or(|&t| now >= t) {
            return self.wall_set(id, index, DeliveryState::Failed("expired".into()));
        }
        // A window moved to another session keeps its delivery.
        let Some((session, pane_id)) = self
            .wall_panes()
            .into_iter()
            .find(|(_, _, p)| p.spawn_generation() == generation)
            .map(|(s, _, p)| (s, p.id()))
        else {
            return self.wall_set(id, index, DeliveryState::Failed("pane closed".into()));
        };
        let Some(pane) = self.wall_pane_mut(generation) else { return false };
        // Parked panes are not refreshed by the poll loop.
        pane.refresh_line_discipline();
        let bytes = pane.vt().total_bytes_processed();
        if pane.has_exited() || pane.held_exited_shell().is_some() {
            return self.wall_set(id, index, DeliveryState::Failed("pane exited".into()));
        }
        let watch = self.wall.watch.entry(generation).or_insert(PaneWatch { bytes, since: now, submitted_bytes: None });
        if watch.bytes != bytes {
            watch.bytes = bytes;
            watch.since = now;
        }
        let quiet = now.saturating_duration_since(watch.since) >= QUIET && watch.submitted_bytes != Some(bytes);
        if !busy.insert(generation) {
            return false;
        }
        let Some(pane) = self.wall_pane(generation) else { return false };
        match self.wall_evaluate(pane, &session) {
            Verdict::Wait(r) => self.wall_set(id, index, DeliveryState::Waiting(r)),
            Verdict::End(state) => {
                if state == DeliveryState::Noticed {
                    let line = format!("WALL from {sender}: {}", preview(&text, 120));
                    self.wall_notice_pane(&session, pane_id, generation, &line, now);
                }
                self.wall_set(id, index, state)
            }
            Verdict::Submit if !quiet => self.wall_set(id, index, DeliveryState::Waiting(WaitReason::Working)),
            Verdict::Submit => {
                let Some(pane) = self.wall_pane_mut(generation) else { return false };
                let bracketed = pane.prompt_injection_kind() == PromptInjectionKind::RawBracketedPaste;
                let line = payload(&sender, from_api, &text, bracketed);
                let state = match pane.inject_prompt(&line) {
                    Ok(_) => DeliveryState::Submitted,
                    Err(e) => DeliveryState::Failed(e.to_string()),
                };
                if let Some(w) = self.wall.watch.get_mut(&generation) {
                    w.submitted_bytes = Some(bytes);
                    w.since = now;
                }
                if state == DeliveryState::Submitted && session == self.config.history_session {
                    let from = if from_api { TrafficEndpoint::Api } else { TrafficEndpoint::User };
                    self.record_traffic_with(from, TrafficEndpoint::Pane(pane_id), TrafficKind::Broadcast, &text, false, now);
                }
                self.wall_set(id, index, state)
            }
        }
    }

    /// Changes one delivery; `true` when it differs.
    fn wall_set(&mut self, id: u64, index: usize, state: DeliveryState) -> bool {
        let Some(d) = self.wall.history.iter_mut().find(|m| m.id == id).and_then(|m| m.deliveries.get_mut(index)) else {
            return false;
        };
        if d.state == state {
            return false;
        }
        d.state = state;
        self.wall.changed.insert(id);
        true
    }

    fn wall_message_mut(&mut self, id: u64) -> Result<&mut WallMessage, String> {
        self.wall_load();
        self.wall.history.iter_mut().find(|m| m.id == id).ok_or_else(|| format!("wall: no message #{id}"))
    }

    /// Cancels the waiting deliveries of a message; returns how many.
    pub fn wall_cancel(&mut self, id: u64) -> Result<usize, String> {
        let msg = self.wall_message_mut(id)?;
        let mut n = 0;
        for d in msg.deliveries.iter_mut().filter(|d| d.state.is_waiting()) {
            d.state = DeliveryState::Cancelled;
            n += 1;
        }
        if n == 0 {
            return Err(format!("wall: nothing is waiting in message #{id}"));
        }
        self.wall.changed.insert(id);
        self.wall.deadlines.remove(&id);
        self.wall_flush();
        Ok(n)
    }

    /// Lets the cancelled and failed deliveries of a message wait again.
    pub fn wall_retry(&mut self, id: u64, now: Instant) -> Result<usize, String> {
        let ttl = self.wall_ttl();
        let msg = self.wall_message_mut(id)?;
        let mut n = 0;
        for d in msg.deliveries.iter_mut() {
            if d.spawn_gen.is_some() && matches!(d.state, DeliveryState::Cancelled | DeliveryState::Failed(_)) {
                d.state = DeliveryState::Waiting(WaitReason::Working);
                n += 1;
            }
        }
        if n == 0 {
            return Err(format!("wall: nothing to retry in message #{id} (send it again instead)"));
        }
        self.wall.changed.insert(id);
        self.wall.deadlines.insert(id, now + ttl);
        self.wall_flush();
        Ok(n)
    }

    /// Removes a message from the history; what still waited is not sent.
    pub fn wall_delete(&mut self, id: u64) -> Result<(), String> {
        self.wall_message_mut(id)?;
        self.wall.history.retain(|m| m.id != id);
        self.wall.deadlines.remove(&id);
        self.wall.created.remove(&id);
        self.wall.removed.insert(id);
        self.wall_flush();
        Ok(())
    }

    /// Empties the history and cancels everything that waits; returns how many were removed.
    pub fn wall_clear(&mut self) -> usize {
        self.wall_load();
        let n = self.wall.history.len();
        let ids: Vec<u64> = self.wall.history.iter().map(|m| m.id).collect();
        self.wall.history.clear();
        self.wall.deadlines.clear();
        self.wall.created.clear();
        self.wall.removed.extend(ids);
        self.wall_flush();
        n
    }
}

#[cfg(test)]
#[path = "deliver_tests.rs"]
mod tests;
