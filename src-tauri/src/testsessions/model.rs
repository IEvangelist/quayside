//! What a test session is, as `testcontainers.json` keeps it and the Tests page shows it.

use serde::{Deserialize, Serialize};

use crate::engine::model::EngineKind;

/// How a session ended, once it has.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub enum Outcome {
    /// Its tests are still going, or Quayside hasn't seen them end.
    #[default]
    Running,
    /// The tests removed every container they made.
    Finished,
    /// Ryuk, or something other than the tests, removed what they left.
    CleanedUp,
    /// Containers were still there after the session ended.
    LeftBehind,
    /// Written by a newer Quayside.
    #[serde(other)]
    Unknown,
}

/// Who removed a container.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum RemovedBy {
    /// The tests asked for it.
    Test,
    /// Testcontainers' reaper, once the tests were done.
    Ryuk,
    /// Quayside: Release, or Remove Leftovers.
    Quayside,
    /// Something else, such as `docker rm`.
    #[serde(other)]
    Other,
}

/// How Quayside knows a container was ready.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ReadyBy {
    /// Its health check passed.
    HealthCheck,
    /// The tests stopped following its log.
    Log,
    /// The tests stopped checking on it and moved on.
    Wait,
    #[serde(other)]
    Other,
}

/// A container port and where it's published on this computer.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct PortMap {
    pub port: u16,
    pub protocol: String,
    /// The port on this computer; none while it isn't published.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub host_port: Option<u16>,
}

/// One container a session made, with the moments of its life, in milliseconds since 1970.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct TestContainer {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    /// Testcontainers' reaper, which removes what a session leaves once its tests are done.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub ryuk: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ready: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ready_by: Option<ReadyBy>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exited: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub removed: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub removed_by: Option<RemovedBy>,
    /// The removal time is an estimate: Quayside found it gone rather than seeing it go.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub approx: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ports: Vec<PortMap>,
    /// The trace the tests created it in, from the create request's W3C `traceparent` header when
    /// their client sent one: 32 lowercase hex digits, as a collector shows it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trace_id: Option<String>,
    /// The last time the tests checked on it while it started up: an inspect, its log, an exec.
    #[serde(skip)]
    pub(crate) last_wait: Option<i64>,
    /// The tests asked to remove it and the engine hasn't answered yet.
    #[serde(skip)]
    pub(crate) removing: bool,
}

impl TestContainer {
    pub fn gone(&self) -> bool {
        self.removed.is_some()
    }

    /// The name, or the start of its ID.
    pub fn label(&self) -> String {
        self.name.clone().unwrap_or_else(|| self.id.chars().take(12).collect())
    }
}

/// One run of a test process: everything Testcontainers did through Quayside's endpoint under one
/// session ID.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Session {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub engine: Option<EngineKind>,
    /// The Testcontainers library: `java`, `go`, `dotnet`, `node`, `python`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lang: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// The project's folder, when the library says (Testcontainers for Go does).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    /// The WSL distro the tests ran in, when they came through Quayside's WSL bridge.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub distro: Option<String>,
    pub started: i64,
    pub last_seen: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ended: Option<i64>,
    pub outcome: Outcome,
    /// Docker API requests the session made.
    pub requests: u64,
    pub containers: Vec<TestContainer>,
    /// What Quayside knows only while it runs.
    #[serde(skip)]
    pub(crate) live: Live,
}

/// A session's state that never reaches the disk.
#[derive(Clone, Debug, PartialEq, Default)]
pub(crate) struct Live {
    /// The test processes, when Quayside could tell which they are.
    pub processes: Vec<super::client::Process>,
    /// When the last of them exited.
    pub gone: Option<i64>,
    /// When Quayside last asked the engine which of its containers are still there.
    pub checked: Option<i64>,
    /// Keep Containers let it go: its removals pass from here on.
    pub released: bool,
}

impl Session {
    /// The containers the tests made, without Ryuk.
    pub fn work(&self) -> impl Iterator<Item = &TestContainer> {
        self.containers.iter().filter(|c| !c.ryuk)
    }

    pub fn ryuk(&self) -> Option<&TestContainer> {
        self.containers.iter().find(|c| c.ryuk)
    }

    pub fn running(&self) -> bool {
        self.ended.is_none()
    }

    /// How it ended, from what happened to its containers.
    pub fn settle(&mut self) {
        self.outcome = outcome(self);
    }
}

pub fn outcome(s: &Session) -> Outcome {
    if s.ended.is_none() {
        return Outcome::Running;
    }
    if s.work().any(|c| !c.gone()) {
        Outcome::LeftBehind
    } else if s.work().all(|c| c.removed_by == Some(RemovedBy::Test)) {
        Outcome::Finished
    } else {
        Outcome::CleanedUp
    }
}

/// A container port from an image that also listens on a fixed port on 127.0.0.1.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct StablePort {
    /// The image, as you'd pull it: `postgres`, `postgres:17-alpine`, `ghcr.io/me/api`.
    pub image: String,
    pub container_port: u16,
    pub host_port: u16,
}

/// What `testcontainers.json` holds.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Saved {
    pub version: u32,
    /// Record sessions at all (Settings > Test sessions).
    pub record: bool,
    /// Keep Containers: hold back removals until Release. Applies while `testcontainers-control` is on.
    pub keep: bool,
    pub stable_ports: Vec<StablePort>,
    /// Newest first, at most [`super::MAX_SESSIONS`].
    pub sessions: Vec<Session>,
}

impl Default for Saved {
    fn default() -> Self {
        Saved { version: 1, record: true, keep: false, stable_ports: Vec::new(), sessions: Vec::new() }
    }
}
