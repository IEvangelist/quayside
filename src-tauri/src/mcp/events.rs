//! What happened on the engines lately, for agents: the engine's own event stream kept for a while,
//! and passed on to agents that subscribed to a resource it changes.

use std::{
    collections::VecDeque,
    sync::{LazyLock, Mutex},
};

use serde::Serialize;
use tokio::sync::broadcast;

use crate::{
    engine::model::{EngineEvent, EngineKind},
    locks::LockExt,
};

/// How many events are kept, across engines, and for how long.
const KEEP: usize = 500;
const KEEP_MS: u64 = 60 * 60_000;

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Recorded {
    /// When Quayside saw it, in Unix milliseconds.
    pub at_ms: u64,
    pub kind: String,
    pub action: String,
    pub id: String,
    pub name: Option<String>,
    #[serde(skip)]
    pub engine: Option<EngineKind>,
}

static RECENT: LazyLock<Mutex<VecDeque<Recorded>>> = LazyLock::new(Default::default);
static CHANGES: LazyLock<broadcast::Sender<EngineEvent>> = LazyLock::new(|| broadcast::channel(256).0);

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or_default()
}

/// Called for every engine event Quayside follows.
pub fn publish(event: &EngineEvent) {
    keep(event, now_ms());
    let _ = CHANGES.send(event.clone());
}

fn keep(event: &EngineEvent, at_ms: u64) {
    let mut recent = RECENT.lock_safe();
    while recent.front().is_some_and(|r| r.at_ms + KEEP_MS < at_ms) || recent.len() >= KEEP {
        recent.pop_front();
    }
    // exec_create and friends carry the command after a colon; it can hold secrets and says little.
    let action = event.action.split(':').next().unwrap_or_default().trim().to_string();
    recent.push_back(Recorded { at_ms, kind: event.object_type.clone(), action, id: event.id.clone(), name: event.name.clone(), engine: Some(event.engine) });
}

/// The engine's events in the last `since_ms`, oldest first, at most `limit`.
pub fn recent(engine: EngineKind, since_ms: u64, limit: usize) -> Vec<Recorded> {
    let from = now_ms().saturating_sub(since_ms);
    let recent = RECENT.lock_safe();
    let mut list: Vec<Recorded> = recent.iter().filter(|r| r.engine == Some(engine) && r.at_ms >= from).cloned().collect();
    let skip = list.len().saturating_sub(limit);
    list.drain(..skip);
    list
}

pub fn subscribe() -> broadcast::Receiver<EngineEvent> {
    CHANGES.subscribe()
}

/// Whether an event may change what a resource URI reads. Generous: a notice is only a hint to read again.
pub fn affects(event: &EngineEvent, uri: &str) -> bool {
    let Some(path) = uri.strip_prefix("quayside://") else { return false };
    if path == "events" {
        return true;
    }
    let matches = |segment: &str| {
        let segment = segment.replace("%2F", "/").replace("%2f", "/");
        event.name.as_deref() == Some(segment.as_str()) || (segment.len() >= 6 && (event.id.starts_with(&segment) || segment.starts_with(&event.id)))
    };
    let parts: Vec<&str> = path.split('/').collect();
    match (event.object_type.as_str(), parts.as_slice()) {
        ("container", ["containers"] | ["apps"] | ["insights"]) => true,
        ("container", ["containers", c, ..]) => matches(c),
        ("container", ["apps", _, ..]) => true,
        ("image", ["images"] | ["insights"]) => true,
        ("image", ["images", i, ..]) => matches(i),
        ("volume", ["volumes"]) => true,
        ("network", ["networks"] | ["network", "findings"]) => true,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(kind: &str, action: &str, id: &str, name: &str) -> EngineEvent {
        EngineEvent { engine: EngineKind::Docker, generation: 1, object_type: kind.into(), action: action.into(), id: id.into(), name: Some(name.into()), time: None, details: Default::default() }
    }

    #[test]
    fn a_container_event_reaches_the_resources_it_changes() {
        let died = event("container", "die", "abc123def456", "shop-api-1");
        for uri in ["quayside://containers", "quayside://apps", "quayside://insights", "quayside://events", "quayside://containers/shop-api-1", "quayside://containers/abc123/logs", "quayside://apps/shop"] {
            assert!(affects(&died, uri), "{uri}");
        }
        for uri in ["quayside://images", "quayside://volumes", "quayside://containers/web-1", "quayside://containers/abc", "https://containers"] {
            assert!(!affects(&died, uri), "{uri}");
        }
        let pulled = event("image", "pull", "sha256:1", "nginx:1.27");
        assert!(affects(&pulled, "quayside://images") && affects(&pulled, "quayside://images/nginx:1.27/scan") && !affects(&pulled, "quayside://containers"));
        assert!(affects(&event("network", "connect", "n1", "shop_default"), "quayside://network/findings"));
    }

    #[test]
    fn recent_events_are_per_engine_without_exec_commands() {
        keep(&event("container", "exec_start: sh -c echo $TOKEN", "zz9", "probe"), now_ms());
        keep(&EngineEvent { engine: EngineKind::Podman, ..event("container", "start", "pp1", "other") }, now_ms());
        let docker = recent(EngineKind::Docker, KEEP_MS, 100);
        let probe = docker.iter().find(|r| r.id == "zz9").unwrap();
        assert_eq!(probe.action, "exec_start");
        assert!(!docker.iter().any(|r| r.id == "pp1"));
        assert_eq!(recent(EngineKind::Docker, KEEP_MS, 1).len(), 1);
    }
}
