//! Confirmation for MCP actions. Every action that changes something waits for the user to allow
//! it inside Quayside. This module is the bookkeeping: pending prompts with deadlines, the answers,
//! and what "Allow for this session" covers. Time is passed in, so the rules are tested without a clock.

use std::{
    collections::{BTreeMap, HashSet},
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use serde::{Deserialize, Serialize};
use tokio::sync::oneshot;

use crate::{engine::model::EngineKind, locks::LockExt};

/// How long a prompt waits for an answer before it counts as denied.
pub const CONFIRM_TIMEOUT: Duration = Duration::from_secs(120);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Decision {
    Allow,
    /// Allow, and don't ask again for this tool until the agent disconnects.
    AllowSession,
    Deny,
}

/// What the user sees: who's asking, and exactly what will happen.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Prompt {
    pub id: u64,
    /// The agent, by the name its MCP client gave when it connected.
    pub client: String,
    pub tool: String,
    /// A short question such as "Restart web-1?".
    pub title: String,
    /// Plain sentences naming everything the action does.
    pub detail: String,
    /// Destructive actions always ask, so they never offer "Allow for this session".
    pub destructive: bool,
    pub engine: EngineKind,
    /// Unix milliseconds after which the prompt counts as denied.
    pub expires_ms: u64,
    /// For a file edit, the change exactly as it will be written.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub diff: Option<Vec<crate::ai::fix::DiffLine>>,
    /// For a change that writes several files, each one as it will be written.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<PromptFile>,
    /// Settings that reach this computer past the container (privileged, its network or processes,
    /// devices, folders outside the app, commands run here), one sentence each. A prompt with any
    /// asks every time, as deleting does.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub host: Vec<String>,
    /// For a tool of an MCP server in the gateway: the server, and what it will be sent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub server: Option<PromptServer>,
}

impl Prompt {
    /// Deleting, and anything that reaches this computer, asks every time: no policy and no
    /// "Allow for this session" answers for it.
    pub fn always_asks(&self) -> bool {
        self.destructive || !self.host.is_empty()
    }
}

/// The MCP server a gateway tool belongs to, so the dialog names it rather than an engine.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PromptServer {
    /// Its toolset name.
    pub name: String,
    pub title: String,
    pub publisher: String,
    /// The arguments as the server gets them, secrets masked and cut short.
    pub arguments: String,
    /// It runs on this computer in a sandbox, rather than elsewhere.
    pub local: bool,
}

/// One file a prompt's change writes: where, whether it's new, and the diff.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PromptFile {
    pub path: String,
    pub created: bool,
    pub diff: Vec<crate::ai::fix::DiffLine>,
}

/// The answer that applies: "Allow for this session" on an action that always asks allows it once.
pub fn effective(decision: Decision, always_asks: bool) -> Decision {
    match decision {
        Decision::AllowSession if always_asks => Decision::Allow,
        other => other,
    }
}

/// What one agent connection has been allowed to do without asking again: a tool, on one target
/// (an engine, `k8s:<context>` or `sandbox:<id>`), so allowing it for a local app covers no cluster,
/// sandbox or other engine.
#[derive(Debug, Default)]
pub struct Grants(HashSet<(String, String)>);

impl Grants {
    /// Whether this connection was allowed `tool` on `scope` for the session. Never for an action
    /// that always asks (`Prompt::always_asks`).
    pub fn covers(&self, tool: &str, scope: &str, always_asks: bool) -> bool {
        !always_asks && self.0.contains(&(tool.to_string(), scope.to_string()))
    }

    /// Remembers an answer; only a session-wide allow of an action that may be remembered sticks.
    pub fn record(&mut self, tool: &str, scope: &str, decision: Decision, always_asks: bool) {
        if effective(decision, always_asks) == Decision::AllowSession {
            self.0.insert((tool.to_string(), scope.to_string()));
        }
    }
}

/// The grant scope for an action on a container engine.
pub fn engine_scope(engine: EngineKind) -> String {
    format!("engine:{engine:?}")
}

/// The grant scope for an action on a Kubernetes context.
pub fn kube_scope(context: &str) -> String {
    format!("k8s:{context}")
}

/// The grant scope for reading from one registry, so allowing one covers no other.
pub fn registry_scope(registry: &str) -> String {
    format!("registry:{}", registry.to_ascii_lowercase())
}

/// The grant scope for one sandbox, whatever runs it: a grant for one covers no other sandbox and no engine.
pub fn sandbox_scope(id: &str) -> String {
    format!("sandbox:{id}")
}

/// The grant scope for one Quayside extension's tools: allowing one covers no other extension.
pub fn extension_scope(id: &str) -> String {
    format!("extension:{id}")
}

/// The grant scope for one action on one Linux machine: allowing Start for the session covers no
/// Stop or Snapshot, on it or any other machine.
pub fn machine_scope(id: &str, action: &str) -> String {
    format!("machine:{id}:{action}")
}

/// The grant scope for an MCP server's tools in the gateway, by its toolset name: allowing one of
/// its tools for a session covers no tool of another server, and nothing of Quayside's own.
pub fn gateway_scope(server: &str) -> String {
    format!("mcp:{server}")
}

#[derive(Debug, PartialEq, Eq)]
pub enum RespondError {
    /// Already answered, withdrawn, or never asked.
    Unknown,
    /// Answered after the deadline; it was already denied.
    Expired,
}

struct Entry {
    prompt: Prompt,
    session: u64,
    reply: oneshot::Sender<Decision>,
}

/// Prompts waiting for an answer, oldest first.
#[derive(Default)]
pub struct Book {
    next: AtomicU64,
    pending: Mutex<BTreeMap<u64, Entry>>,
}

impl Book {
    /// Opens a prompt for `session`, filling in its id and deadline.
    pub fn open(&self, session: u64, mut prompt: Prompt, now_ms: u64) -> (Prompt, oneshot::Receiver<Decision>) {
        prompt.id = self.next.fetch_add(1, Ordering::Relaxed) + 1;
        prompt.expires_ms = now_ms + CONFIRM_TIMEOUT.as_millis() as u64;
        let (reply, answer) = oneshot::channel();
        self.pending.lock_safe().insert(prompt.id, Entry { prompt: prompt.clone(), session, reply });
        (prompt, answer)
    }

    /// Delivers the user's answer. A late answer is refused: the agent was already told "denied".
    pub fn respond(&self, id: u64, decision: Decision, now_ms: u64) -> Result<(), RespondError> {
        let entry = self.pending.lock_safe().remove(&id).ok_or(RespondError::Unknown)?;
        if now_ms > entry.prompt.expires_ms {
            return Err(RespondError::Expired);
        }
        entry.reply.send(decision).map_err(|_| RespondError::Unknown)
    }

    /// Removes a prompt nobody will answer (timed out, or the agent gave up). True if it was pending.
    pub fn withdraw(&self, id: u64) -> bool {
        self.pending.lock_safe().remove(&id).is_some()
    }

    /// Removes every prompt from one connection (it disconnected), returning their ids.
    pub fn withdraw_session(&self, session: u64) -> Vec<u64> {
        let mut pending = self.pending.lock_safe();
        let ids: Vec<u64> = pending.iter().filter(|(_, e)| e.session == session).map(|(id, _)| *id).collect();
        for id in &ids {
            pending.remove(id);
        }
        ids
    }

    /// Removes every prompt (the conversation asking them ended), returning their ids.
    pub fn withdraw_all(&self) -> Vec<u64> {
        let mut pending = self.pending.lock_safe();
        let ids: Vec<u64> = pending.keys().copied().collect();
        pending.clear();
        ids
    }

    /// Prompts still open, oldest first, so a reloaded window can show them again.
    pub fn open_prompts(&self, now_ms: u64) -> Vec<Prompt> {
        self.pending.lock_safe().values().filter(|e| e.prompt.expires_ms >= now_ms).map(|e| e.prompt.clone()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prompt(destructive: bool) -> Prompt {
        Prompt {
            id: 0,
            client: "Visual Studio Code".into(),
            tool: "restart_container".into(),
            title: "Restart web-1?".into(),
            detail: "Stops and starts web-1.".into(),
            destructive,
            engine: EngineKind::Wslc,
            expires_ms: 0,
            diff: None,
            files: Vec::new(),
            host: Vec::new(),
            server: None,
        }
    }

    #[test]
    fn a_prompt_that_reaches_this_computer_always_asks() {
        let mut reaching = prompt(false);
        assert!(!reaching.always_asks());
        reaching.host = vec!["web runs privileged.".into()];
        assert!(reaching.always_asks(), "as deleting does");
        assert!(prompt(true).always_asks());
        assert_eq!(effective(Decision::AllowSession, reaching.always_asks()), Decision::Allow, "allowed once, not for the session");

        let wslc = engine_scope(EngineKind::Wslc);
        let mut grants = Grants::default();
        grants.record("start_app", &wslc, Decision::AllowSession, false);
        assert!(grants.covers("start_app", &wslc, false), "an ordinary start is remembered");
        assert!(!grants.covers("start_app", &wslc, reaching.always_asks()), "a start that reaches this computer asks again");
        let serialized = serde_json::to_value(&reaching).unwrap();
        assert_eq!(serialized["host"], serde_json::json!(["web runs privileged."]));
        assert!(serde_json::to_value(prompt(false)).unwrap().get("host").is_none(), "left out when there's nothing to say");
    }

    #[test]
    fn an_answer_in_time_reaches_the_waiting_action() {
        let book = Book::default();
        let (p, mut answer) = book.open(1, prompt(false), 1_000);
        assert_eq!(p.expires_ms, 1_000 + CONFIRM_TIMEOUT.as_millis() as u64);
        assert_eq!(book.open_prompts(1_000).len(), 1);
        assert_eq!(book.respond(p.id, Decision::Allow, 5_000), Ok(()));
        assert_eq!(answer.try_recv(), Ok(Decision::Allow));
        assert_eq!(book.respond(p.id, Decision::Allow, 5_000), Err(RespondError::Unknown), "answered once only");
        assert!(book.open_prompts(5_000).is_empty());
    }

    #[test]
    fn a_late_answer_is_refused_and_the_action_stays_denied() {
        let book = Book::default();
        let (p, mut answer) = book.open(1, prompt(false), 0);
        let late = p.expires_ms + 1;
        assert!(book.open_prompts(late).is_empty(), "expired prompts aren't shown again");
        assert_eq!(book.respond(p.id, Decision::Allow, late), Err(RespondError::Expired));
        assert!(answer.try_recv().is_err(), "nothing allowed it");
    }

    #[test]
    fn withdrawing_closes_the_prompt() {
        let book = Book::default();
        let (a, mut first) = book.open(1, prompt(false), 0);
        let (b, _second) = book.open(2, prompt(true), 0);
        let (c, _third) = book.open(1, prompt(false), 0);
        assert!(book.withdraw(a.id));
        assert!(!book.withdraw(a.id));
        assert!(first.try_recv().is_err(), "a withdrawn prompt never allows anything");
        assert_eq!(book.withdraw_session(1), vec![c.id], "a disconnected agent's prompts close");
        assert_eq!(book.open_prompts(0).iter().map(|p| p.id).collect::<Vec<_>>(), vec![b.id]);
    }

    #[test]
    fn destructive_actions_always_ask() {
        assert_eq!(effective(Decision::AllowSession, true), Decision::Allow);
        assert_eq!(effective(Decision::AllowSession, false), Decision::AllowSession);

        let wslc = engine_scope(EngineKind::Wslc);
        let mut grants = Grants::default();
        grants.record("remove_container", &wslc, Decision::AllowSession, true);
        assert!(!grants.covers("remove_container", &wslc, true));

        grants.record("restart_container", &wslc, Decision::Allow, false);
        assert!(!grants.covers("restart_container", &wslc, false), "allow once doesn't stick");
        grants.record("restart_container", &wslc, Decision::AllowSession, false);
        assert!(grants.covers("restart_container", &wslc, false));
        assert!(!grants.covers("stop_container", &wslc, false), "grants are per tool");
        assert!(!Grants::default().covers("restart_container", &wslc, false), "and per connection");
    }

    #[test]
    fn grants_are_per_engine_and_cluster() {
        let local = engine_scope(EngineKind::Wslc);
        let mut grants = Grants::default();
        grants.record("restart_app", &local, Decision::AllowSession, false);
        assert!(grants.covers("restart_app", &local, false));
        assert!(!grants.covers("restart_app", &kube_scope("prod"), false), "a local grant covers no cluster");
        assert!(!grants.covers("restart_app", &engine_scope(EngineKind::Docker), false), "nor another engine");
        grants.record("restart_app", &kube_scope("dev"), Decision::AllowSession, false);
        assert!(grants.covers("restart_app", &kube_scope("dev"), false));
        assert!(!grants.covers("restart_app", &kube_scope("prod"), false), "one cluster doesn't cover another");
    }

    #[test]
    fn a_sandbox_grant_covers_only_that_sandbox() {
        let mut grants = Grants::default();
        grants.record("exec_in_sandbox", &sandbox_scope("1a2b3c4d"), Decision::AllowSession, false);
        assert!(grants.covers("exec_in_sandbox", &sandbox_scope("1a2b3c4d"), false));
        assert!(!grants.covers("exec_in_sandbox", &sandbox_scope("9f8e7d6c"), false), "nor another sandbox");
        assert!(!grants.covers("exec_in_sandbox", &engine_scope(EngineKind::Docker), false), "nor the engine running it");
    }

    #[test]
    fn a_machine_grant_covers_one_action_on_one_machine() {
        let mut grants = Grants::default();
        grants.record("machine_action", &machine_scope("wsl/dev", "start"), Decision::AllowSession, false);
        assert!(grants.covers("machine_action", &machine_scope("wsl/dev", "start"), false));
        for other in ["stop", "snapshot"] {
            assert!(!grants.covers("machine_action", &machine_scope("wsl/dev", other), false), "Start covers no {other}");
        }
        assert!(!grants.covers("machine_action", &machine_scope("wsl/other", "start"), false), "nor another machine");
        grants.record("machine_action", &machine_scope("wsl/dev", "snapshot"), Decision::AllowSession, false);
        assert!(!grants.covers("machine_action", &machine_scope("wsl/dev", "snapshot"), true), "a snapshot that deletes one asks every time");
    }
}
