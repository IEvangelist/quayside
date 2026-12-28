//! The change timeline (`change-timeline` in Settings > Labs): what happened to each app and
//! container, when, and who did it.
//!
//! - Engine events: create, start, die with its exit code, out of memory, health, pause, update,
//!   rename and destroy, read from the event stream Quayside already follows
//!   (`streams::watch_events`).
//! - Quayside's own actions: Apply Changes with what it recreated, why, and the compose diff since
//!   the last apply; recreating a container with new settings; image changes with the old and new
//!   image IDs; scaling; Watch rebuilds; file edits by agents and the AI assistant; and the actions
//!   agents take, by the agent's name.
//! - Compose file changes: a hash and a capped diff, noticed whenever Quayside reads the file.
//!
//! Each app and container has a JSON lines file under `timeline/<engine>/` in the data folder, kept
//! to [`CAP_BYTES`] and [`RETENTION_MS`]. An engine event that one of Quayside's actions set off
//! names who asked for it (`attribution`); the rest are the engine's own: a restart policy, a crash,
//! or a command run elsewhere. Nothing is recorded while the flag is off, and recording never waits
//! on the disk: entries go to a writer thread, which tells the window which timelines changed.

mod attribution;
mod changes;
pub mod commands;
mod compose;
mod events;
mod store;
mod writer;

#[cfg(test)]
mod tests;

use std::path::Path;

use serde::{Deserialize, Serialize};
use tauri::AppHandle;

use crate::{ai::fix::DiffLine, features::FeatureId};

pub use attribution::{Expect, Scope, Target, acting, by, same_id, saw};
pub use changes::{Converging, Report, action_failed, app_op, edited_title, file_edited, rebuild_failed, recreated, renamed};
pub use commands::logs_around;
pub use events::on_engine_event;
/// The store's own append and read, for the benches (`crate::bench`).
pub(crate) use store::{Query, append, read};
pub use store::{evidence, for_agent, utc};

/// The most one app's or container's file holds; past it, the oldest entries go first.
pub const CAP_BYTES: u64 = 5 << 20;
/// What a file is trimmed to once it passes the cap, so the next append doesn't trim it again.
pub const KEEP_BYTES: u64 = 4 << 20;
/// How long an entry is kept.
pub const RETENTION_MS: i64 = 30 * 24 * 60 * 60 * 1000;
/// Sent to the window with the timelines that changed, so an open Timeline tab reads again.
pub const EVENT: &str = "timeline://changed";

/// What an entry records.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    // What the engine reported.
    Create,
    Start,
    Die,
    Oom,
    Health,
    Pause,
    Unpause,
    Update,
    Rename,
    Destroy,
    // What Quayside did.
    /// Apply Changes, or Start on an app: what it created, recreated, started and removed.
    Apply,
    /// A container recreated, with new settings or after a rebuild.
    Recreate,
    /// A container moved to another image.
    Image,
    /// Watch, or an agent, rebuilt a service and recreated it.
    Rebuild,
    /// The compose file changed on disk.
    Compose,
    /// Quayside, an agent or the assistant edited a file of the app's.
    Edit,
    /// Start, stop, restart or remove, for a whole app, or one that failed.
    Action,
    /// Written by a newer Quayside.
    #[default]
    #[serde(other)]
    Other,
}

impl Kind {
    /// Whether it's an event the engine reported, rather than something Quayside did.
    pub fn is_event(self) -> bool {
        matches!(
            self,
            Kind::Create | Kind::Start | Kind::Die | Kind::Oom | Kind::Health | Kind::Pause | Kind::Unpause | Kind::Update | Kind::Rename | Kind::Destroy
        )
    }
}

/// Who did it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Actor {
    /// Someone in Quayside's window.
    #[default]
    You,
    /// Watch, acting on a saved file.
    Watch,
    /// An MCP agent, by the name its client gave.
    Agent { name: String },
    /// Quayside's own AI assistant, once you approved.
    Assistant,
    /// Nothing in Quayside asked for it: a restart policy, a crash, or a command run elsewhere.
    Engine,
    /// A file changed on disk without Quayside changing it: an editor, git, another tool.
    Outside,
    #[serde(other)]
    Unknown,
}

impl Actor {
    /// The actor behind an MCP call: Quayside's own assistant, or an agent by its client's name.
    pub fn from_client(client: &str) -> Actor {
        if client == crate::ai::AGENT_CLIENT {
            return Actor::Assistant;
        }
        let name: String = client.chars().filter(|c| !c.is_control()).take(60).collect();
        let name = name.trim();
        Actor::Agent { name: if name.is_empty() { "An agent".into() } else { name.to_string() } }
    }

    /// Who, as the end of a sentence: "by you", "by Claude Code".
    pub fn by(&self) -> String {
        match self {
            Actor::You => "by you".into(),
            Actor::Watch => "by Watch".into(),
            Actor::Agent { name } => format!("by {name}"),
            Actor::Assistant => "by Quayside's assistant".into(),
            Actor::Engine => "by the engine".into(),
            Actor::Outside => "outside Quayside".into(),
            Actor::Unknown => String::new(),
        }
    }
}

/// How it went, for the lamp. Left out where the kind already says it.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Outcome {
    Ok,
    Warn,
    Failed,
    #[serde(other)]
    Other,
}

/// One thing that happened to an app or container: a line in its file.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Entry {
    /// When it happened, in milliseconds since 1970.
    pub at: i64,
    pub kind: Kind,
    pub by: Actor,
    pub title: String,
    /// An action's own id, which the engine events it set off carry as their `cause`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cause: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub service: Option<String>,
    /// The container's name; its ID changes when it's recreated, the name usually doesn't.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub container: Option<String>,
    /// The container's short ID at the time.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub container_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outcome: Option<Outcome>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub took_ms: Option<u64>,
    #[serde(skip_serializing_if = "Detail::is_empty")]
    pub detail: Detail,
}

/// What an entry adds to its title. Values Quayside masks (environment values, secrets) never
/// reach a timeline file.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Detail {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub health: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub old_name: Option<String>,
    /// The image a container was created from.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<ImageChange>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub services: Vec<ServiceChange>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub scaled: Vec<Scaled>,
    /// Services an apply left as they were.
    #[serde(skip_serializing_if = "is_zero")]
    pub kept: usize,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub settings: Vec<SettingChange>,
    /// The file a diff or a hash is about.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hash: Option<Hashes>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub diff: Vec<DiffLine>,
    /// Lines of the diff left out past the cap.
    #[serde(skip_serializing_if = "is_zero")]
    pub diff_cut: usize,
    /// Only values Quayside masks changed, so the diff can't show them.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub masked: bool,
    /// Files whose change set it off (Watch).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// The MCP tool an agent called.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

impl Detail {
    pub fn is_empty(&self) -> bool {
        self == &Detail::default()
    }
}

/// A container that moved from one image to another. `from` and `to` are image IDs or digests
/// that Compare can open.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct ImageChange {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub service: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub container: Option<String>,
    /// The reference it runs, such as `nginx:1.29-alpine`.
    pub reference: String,
    pub from: String,
    pub to: String,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub enum Change {
    Created,
    Recreated,
    Started,
    Removed,
    #[default]
    #[serde(other)]
    Other,
}

/// What an apply did to one service's container.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct ServiceChange {
    pub service: String,
    pub container: String,
    pub change: Change,
    /// Why, in a few words: "its settings changed", "its image changed".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Scaled {
    pub service: String,
    pub from: usize,
    pub to: usize,
}

/// One setting a recreate changed. Environment values are never kept, only which keys changed.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct SettingChange {
    pub setting: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Hashes {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    pub to: String,
}

/// Whose timeline: an app (a Compose project) or a container, by name.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Hash)]
#[serde(tag = "kind", content = "name", rename_all = "camelCase")]
pub enum Subject {
    App(String),
    Container(String),
}

impl Subject {
    pub fn name(&self) -> &str {
        match self {
            Subject::App(n) | Subject::Container(n) => n,
        }
    }
}

/// Whether the change timeline records now: the flag, after the policy and `QUAYSIDE_FEATURES`.
pub fn recording() -> bool {
    crate::features::enabled(FeatureId::ChangeTimeline)
}

static FOLLOWING: std::sync::Mutex<Option<crate::engine::model::EngineKind>> = std::sync::Mutex::new(None);

/// The engine whose events Quayside follows, set as their stream connects: the timeline records
/// Quayside's own file edits on that engine's apps.
pub fn following(engine: crate::engine::model::EngineKind) {
    *crate::locks::LockExt::lock_safe(&FOLLOWING) = Some(engine);
}

pub fn followed() -> Option<crate::engine::model::EngineKind> {
    *crate::locks::LockExt::lock_safe(&FOLLOWING)
}

/// Records that a container now runs another image: an update, a rollback, a rebuild. `title` says
/// what happened in a few words, such as "Updated to the latest nginx:1.29-alpine" or "Rolled back
/// to the previous image"; `change.from` and `change.to` are image IDs or digests Compare can open.
/// Credited to whoever is acting (`by`), you by default.
#[allow(dead_code)] // Image updates (w1-image-updates-trust) call this once they recreate containers.
pub fn image_changed(engine: crate::engine::model::EngineKind, change: ImageChange, title: &str) {
    changes::image_changed(engine, change, title);
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or_default()
}

/// Where the timeline lives in the data folder, and the window to tell. Recording starts and stops
/// with the flag: turning it on opens a recording period, turning it off closes it and drops what
/// Quayside was holding in memory to attribute events.
pub fn init(app: &AppHandle, data_dir: &Path) {
    writer::init(Some(app.clone()), data_dir.join("timeline"));
    let on = recording();
    writer::run(move |store| store.mark(on, now_ms()));
    let mut changes = crate::features::subscribe();
    tauri::async_runtime::spawn(async move {
        let mut was = on;
        while changes.changed().await.is_ok() {
            let on = recording();
            if on == was {
                continue;
            }
            was = on;
            writer::run(move |store| store.mark(on, now_ms()));
            if !on {
                attribution::forget_all();
            }
        }
    });
}
