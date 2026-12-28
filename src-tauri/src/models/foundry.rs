//! Foundry Local: its service picks a port each time it starts, which `foundry service status`
//! says. The CLI is asked off the scan's path, at most once a minute, so a scan never waits on it;
//! the first scan reports Checking and the next one has the answer. Its HTTP API then lists the
//! models in its cache (`/openai/models`) and the catalog says their size and whether they call
//! tools (`/foundry/list`).

use std::{
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use serde_json::Value;

use super::{LIST, Miss, Model, ModelKind, Provider, Server, ServerState, get_json, loopback_address};
use crate::locks::LockExt;

/// Where Foundry Local is, as its CLI last said.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) enum Lookup {
    /// Its CLI isn't on this computer.
    #[default]
    NotInstalled,
    /// Its CLI is being asked.
    Checking,
    /// Its CLI says the service isn't running.
    NotRunning,
    /// Its service answers here.
    At(String),
}

/// How long an answer from the CLI holds.
const KEEP: Duration = Duration::from_secs(60);
static LAST: Mutex<Option<(Instant, Lookup)>> = Mutex::new(None);
static ASKING: AtomicBool = AtomicBool::new(false);

/// What the CLI said last, asking it again in the background when that's old.
pub(crate) fn lookup() -> Lookup {
    let last = LAST.lock_safe().clone();
    if let Some((at, found)) = &last
        && at.elapsed() < KEEP
    {
        return found.clone();
    }
    let Some(exe) = crate::engine::cli::find_executable("foundry", &[]) else {
        *LAST.lock_safe() = Some((Instant::now(), Lookup::NotInstalled));
        return Lookup::NotInstalled;
    };
    if !ASKING.swap(true, Ordering::SeqCst) {
        tauri::async_runtime::spawn(async move {
            let found = ask(&exe).await;
            *LAST.lock_safe() = Some((Instant::now(), found));
            ASKING.store(false, Ordering::SeqCst);
        });
    }
    last.map(|(_, found)| found).unwrap_or(Lookup::Checking)
}

async fn ask(exe: &std::path::Path) -> Lookup {
    // `service status` before Foundry Local 0.14 and `server status` from it.
    for group in ["service", "server"] {
        if let Ok(out) = crate::engine::cli::run(exe, &[group.into(), "status".into()], Duration::from_secs(8)).await {
            return parse_status(&out);
        }
    }
    Lookup::NotRunning
}

/// The address in `foundry service status`'s output, when it's on this computer.
pub(crate) fn parse_status(out: &str) -> Lookup {
    static URL: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"https?://(?:localhost|127\.0\.0\.1|\[::1\]):\d+").expect("url pattern"));
    match URL.find(out).and_then(|m| loopback_address(m.as_str()).ok()) {
        Some(address) => Lookup::At(address),
        None => Lookup::NotRunning,
    }
}

/// The catalog's facts about one model.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Entry {
    pub name: String,
    pub size_bytes: Option<u64>,
    pub tools: Option<bool>,
    pub task: Option<String>,
    pub device: Option<String>,
}

/// `/foundry/list`, a list or `{ "models": [...] }`.
pub(crate) fn catalog(value: &Value) -> Vec<Entry> {
    let list = value.as_array().or_else(|| value.get("models").and_then(Value::as_array));
    list.into_iter()
        .flatten()
        .filter_map(|m| {
            Some(Entry {
                name: m.get("name").and_then(Value::as_str)?.to_string(),
                size_bytes: m.get("fileSizeMb").and_then(Value::as_f64).map(|mb| (mb * 1024.0 * 1024.0) as u64),
                tools: m.get("supportsToolCalling").and_then(Value::as_bool),
                task: m.get("task").and_then(Value::as_str).map(str::to_string),
                device: m.pointer("/runtime/deviceType").and_then(Value::as_str).map(str::to_string),
            })
        })
        .collect()
}

pub(crate) fn models(cached: Vec<String>, loaded: &[String], catalog: &[Entry]) -> Vec<Model> {
    cached
        .into_iter()
        .map(|id| {
            let bare = id.split(':').next().unwrap_or(&id);
            let entry = catalog.iter().find(|e| e.name == id || e.name == bare);
            Model {
                kind: if entry.and_then(|e| e.task.as_deref()).is_some_and(|t| t.contains("embed")) { ModelKind::Embedding } else { ModelKind::Chat },
                format: Some("onnx".into()),
                size_bytes: entry.and_then(|e| e.size_bytes),
                tools: entry.and_then(|e| e.tools),
                family: entry.and_then(|e| e.device.clone()).map(|d| format!("{d} build")),
                loaded: loaded.iter().any(|l| l == &id || l == bare).then(super::Loaded::default),
                id,
                ..Default::default()
            }
        })
        .collect()
}

pub(crate) async fn probe(lookup: &Lookup) -> Server {
    let address = match lookup {
        Lookup::At(address) => address.clone(),
        Lookup::Checking => return Server { state: ServerState::Checking, ..Server::absent(Provider::FoundryLocal, String::new()) },
        Lookup::NotRunning => {
            return Server {
                note: Some("Foundry Local is installed, and its service isn't running. Start it with foundry service start.".into()),
                ..Server::absent(Provider::FoundryLocal, String::new())
            };
        }
        Lookup::NotInstalled => {
            return Server {
                note: Some("Quayside didn't find Foundry Local's foundry command, which says where it listens.".into()),
                ..Server::absent(Provider::FoundryLocal, String::new())
            };
        }
    };
    let started = Instant::now();
    let cached: Result<Vec<String>, Miss> = get_json(LIST, &format!("{address}/openai/models")).await;
    let cached = match cached {
        Ok(list) => list,
        Err(Miss::Absent) => return Server::absent(Provider::FoundryLocal, address),
        Err(miss) => {
            return Server { state: ServerState::Error { message: miss.sentence("Foundry Local") }, ..Server::found(Provider::FoundryLocal, &address, 0) };
        }
    };
    let mut server = Server::found(Provider::FoundryLocal, &address, started.elapsed().as_millis() as u32);
    let (loaded_url, list_url) = (format!("{address}/openai/loadedmodels"), format!("{address}/foundry/list"));
    let (loaded, list) = tokio::join!(get_json::<Vec<String>>(LIST, &loaded_url), get_json::<Value>(LIST, &list_url));
    let catalog = list.map(|v| catalog(&v)).unwrap_or_default();
    server.models = models(cached, &loaded.unwrap_or_default(), &catalog);
    server.models.sort_by(|a, b| a.id.cmp(&b.id));
    server
}
