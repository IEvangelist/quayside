//! Container events in the timeline: what the engine reported, credited to the action of Quayside's
//! that set it off, or to the engine itself.

use std::time::{Duration, Instant};

use serde_json::Value;

use super::{
    Actor, Detail, Entry, Kind, Outcome, Subject,
    attribution::{self, Known},
    now_ms, recording,
    store::short,
    writer,
};
use crate::engine::{
    Backend, ObjectType, QUERY_TIMEOUT,
    model::{EngineEvent, EngineKind, EventDetails},
};

/// The furthest an engine's clock may stray from this computer's before Quayside uses its own: a
/// virtual machine's clock can lag after the computer sleeps.
const SKEW_MS: i64 = 120_000;
/// How long a container Quayside hasn't seen waits before it's looked up: Quayside's Compose runner,
/// or a container list, often names it first.
const LOOK_UP_AFTER: Duration = Duration::from_millis(300);

/// The timeline's kind for a container event, or `None` for one it leaves out: exec, attach, kill
/// and stop (the die that follows a kill or a stop says more).
pub fn kind_of(action: &str) -> Option<Kind> {
    let verb = action.split(':').next().unwrap_or_default().trim();
    Some(match verb {
        "create" => Kind::Create,
        "start" => Kind::Start,
        "die" | "died" => Kind::Die,
        "oom" => Kind::Oom,
        "health_status" => Kind::Health,
        "pause" => Kind::Pause,
        "unpause" => Kind::Unpause,
        "update" => Kind::Update,
        "rename" => Kind::Rename,
        "destroy" | "remove" => Kind::Destroy,
        _ => return None,
    })
}

/// The name Compose gives a container while it replaces it, `<12 hex>_<name>`, as `<name>`.
fn compose_temp(name: &str) -> Option<&str> {
    let (prefix, rest) = name.split_once('_')?;
    (prefix.len() == 12 && prefix.bytes().all(|b| b.is_ascii_hexdigit()) && !rest.is_empty()).then_some(rest)
}

/// Records a container event in the container's timeline, and its app's when it has one.
pub fn on_engine_event(backend: &Backend, event: &EngineEvent) {
    if !event.object_type.eq_ignore_ascii_case("container") || !recording() {
        return;
    }
    let Some(kind) = kind_of(&event.action) else { return };
    // Compose moving a container aside to replace it isn't a change of its own.
    if kind == Kind::Rename && event.name.as_deref().and_then(compose_temp).is_some() {
        return;
    }
    let (seen, arrived) = (Instant::now(), now_ms());
    let d = &event.details;
    let cached = attribution::known(event.engine, &event.id);
    let mut known = Known {
        name: event.name.clone().or_else(|| cached.as_ref().map(|k| k.name.clone())).unwrap_or_default(),
        app: d.project.clone().or_else(|| d.devcontainer.clone()).or_else(|| cached.as_ref().and_then(|k| k.app.clone())),
        service: d.service.clone().or_else(|| cached.as_ref().and_then(|k| k.service.clone())),
        image: d.image.clone().or_else(|| cached.as_ref().and_then(|k| k.image.clone())),
    };
    if let Some(name) = compose_temp(&known.name) {
        known.name = name.to_string();
    }
    if kind == Kind::Destroy {
        attribution::forget(event.engine, &event.id);
    } else {
        attribution::learn(event.engine, &event.id, known.clone());
    }
    // WSL Containers' events carry no labels, so a container Quayside hasn't seen is looked up first.
    if event.engine == EngineKind::Wslc && d.project.is_none() && cached.is_none() && kind != Kind::Destroy {
        let (backend, event) = (backend.clone(), event.clone());
        tauri::async_runtime::spawn(async move {
            let known = look_up(&backend, &event, known).await;
            record(&event, kind, seen, arrived, &known);
        });
        return;
    }
    record(event, kind, seen, arrived, &known);
}

/// What Quayside knows about a container the engine's event didn't describe: its name, app, service
/// and image, from the container itself.
pub(super) async fn look_up(backend: &Backend, event: &EngineEvent, known: Known) -> Known {
    tokio::time::sleep(LOOK_UP_AFTER).await;
    if let Some(k) = attribution::known(event.engine, &event.id).filter(|k| k.app.is_some()) {
        return k;
    }
    let Ok(Ok(raw)) = tokio::time::timeout(QUERY_TIMEOUT, backend.inspect(ObjectType::Container, &event.id)).await else { return known };
    let raw = match raw {
        Value::Array(items) => items.into_iter().next().unwrap_or(Value::Null),
        other => other,
    };
    let label = |key: &str| raw.pointer("/Config/Labels").and_then(|l| l.get(key)).and_then(Value::as_str).map(str::to_string);
    let devcontainer = label(crate::devcontainers::LABEL_FOLDER)
        .map(|folder| crate::devcontainers::timeline_app(&folder, label(crate::devcontainers::LABEL_CONFIG).as_deref()));
    let found = Known {
        name: raw.get("Name").and_then(Value::as_str).map(|n| n.trim_start_matches('/').to_string()).filter(|n| !n.is_empty()).unwrap_or(known.name),
        app: label("com.docker.compose.project").or(devcontainer).or(known.app),
        service: label("com.docker.compose.service").or(known.service),
        image: raw.pointer("/Config/Image").and_then(Value::as_str).map(str::to_string).or(known.image),
    };
    attribution::learn(event.engine, &event.id, found.clone());
    found
}

fn record(event: &EngineEvent, kind: Kind, seen: Instant, arrived: i64, known: &Known) {
    let name = Some(known.name.as_str()).filter(|n| !n.is_empty());
    let (by, cause) = attribution::attribute(event.engine, kind, seen, &event.id, name, known.app.as_deref(), known.service.as_deref())
        .map_or((Actor::Engine, None), |(actor, cause)| (actor, Some(cause)));
    let entry = Entry { by, cause, ..entry(event, kind, known, arrived) };
    let mut subjects = Vec::new();
    if let Some(name) = name {
        subjects.push(Subject::Container(name.to_string()));
    }
    if let Some(app) = &known.app {
        subjects.push(Subject::App(app.clone()));
    }
    writer::append(event.engine, subjects, entry);
}

/// The entry for an event, credited to the engine until something says otherwise.
pub(super) fn entry(event: &EngineEvent, kind: Kind, known: &Known, arrived: i64) -> Entry {
    let d = &event.details;
    let reported = d.time_ms.or_else(|| event.time.map(|s| s.saturating_mul(1000)));
    let at = reported.filter(|t| (t - arrived).abs() <= SKEW_MS).unwrap_or(arrived);
    let (title, outcome) = title(kind, d, known.image.as_deref());
    Entry {
        at,
        kind,
        by: Actor::Engine,
        title,
        app: known.app.clone(),
        service: known.service.clone(),
        container: Some(known.name.clone()).filter(|n| !n.is_empty()),
        container_id: Some(short(&event.id).to_string()),
        outcome,
        detail: Detail {
            exit_code: d.exit_code.filter(|_| kind == Kind::Die),
            health: d.health.clone().filter(|_| kind == Kind::Health),
            old_name: d.old_name.clone().filter(|_| kind == Kind::Rename),
            image: known.image.clone().filter(|_| kind == Kind::Create),
            ..Detail::default()
        },
        ..Entry::default()
    }
}

fn title(kind: Kind, d: &EventDetails, image: Option<&str>) -> (String, Option<Outcome>) {
    match kind {
        Kind::Create => (image.map_or_else(|| "Created".into(), |i| format!("Created from {i}")), None),
        Kind::Start => ("Started".into(), Some(Outcome::Ok)),
        Kind::Die => match d.exit_code {
            Some(code @ (0 | 143)) => (format!("Stopped (exit code {code})"), Some(Outcome::Ok)),
            Some(137) => ("Killed (exit code 137)".into(), Some(Outcome::Warn)),
            Some(code) => (format!("Exited with code {code}"), Some(Outcome::Failed)),
            None => ("Stopped".into(), None),
        },
        Kind::Oom => ("Ran out of memory".into(), Some(Outcome::Failed)),
        Kind::Health => match d.health.as_deref() {
            Some("healthy") => ("Became healthy".into(), Some(Outcome::Ok)),
            Some("unhealthy") => ("Became unhealthy".into(), Some(Outcome::Failed)),
            Some(other) => (format!("Health check {other}"), Some(Outcome::Warn)),
            None => ("Health changed".into(), None),
        },
        Kind::Pause => ("Paused".into(), None),
        Kind::Unpause => ("Resumed".into(), Some(Outcome::Ok)),
        Kind::Update => ("Settings updated".into(), None),
        Kind::Rename => (d.old_name.as_deref().map_or_else(|| "Renamed".into(), |old| format!("Renamed from {old}")), None),
        Kind::Destroy => ("Removed".into(), None),
        _ => ("Changed".into(), None),
    }
}
