//! What Quayside keeps about save points and backups, in `savepoints.json` in the data folder:
//! the limits from Settings, a record of each save point (the hidden volume holds the data), the
//! backup schedules, a short history of backups and which passphrases the credential store holds.
//! Passphrases themselves only ever live in the credential store.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Mutex,
};

use serde::{Deserialize, Serialize};

use crate::{
    engine::{
        error::{EngineError, EngineResult},
        model::EngineKind,
    },
    locks::LockExt,
    persist,
};

const FILE: &str = "savepoints.json";
/// Backups listed per engine; older entries drop off (the files stay).
pub const MAX_HISTORY: usize = 200;

/// Sizes are in SI units (1 GB = 1000 MB), as the engines' CLIs and the rest of Quayside show them.
pub const GB: u64 = 1_000_000_000;

/// Why a save point was taken.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Trigger {
    /// Someone took it from the volume's page, an app's page or an agent.
    Manual,
    /// Before Apply Changes recreated services that mount the volume.
    ApplyChanges { app: String },
    /// Before an image update recreated the containers that mount it.
    ImageUpdate { image: String },
    /// Before an agent, or Quayside's own assistant, applied changes to an app.
    Agent { app: String, client: String },
    /// Before a restore replaced what was in the volume.
    Restore { from: String },
    /// Before a backup was imported over what was in the volume.
    Import { from: String },
    /// On the engine without a record in Quayside, such as one made before Quayside was reinstalled.
    Found,
}

impl Trigger {
    /// Taken by Quayside on its own, so the limits in Settings apply and old ones go.
    pub fn automatic(&self) -> bool {
        !matches!(self, Trigger::Manual | Trigger::Found)
    }

    /// What happened next, for messages: "before Apply Changes to shop".
    pub fn before(&self) -> String {
        match self {
            Trigger::Manual | Trigger::Found => "on request".into(),
            Trigger::ApplyChanges { app } => format!("before Apply Changes to {app}"),
            Trigger::ImageUpdate { image } => format!("before the update of {image}"),
            Trigger::Agent { app, client } => format!("before {client} changed {app}"),
            Trigger::Restore { .. } => "before a restore".into(),
            Trigger::Import { .. } => "before an import".into(),
        }
    }
}

/// How a volume's containers were held while it was copied.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Hold {
    /// Copied while they ran.
    #[default]
    Running,
    Paused,
    Stopped,
}

/// One save point: a hidden volume, `quayside-sp-<volume>-<time>`, holding a copy of a volume.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SavePoint {
    /// The hidden volume's name.
    pub id: String,
    pub engine: EngineKind,
    /// The volume it's a copy of.
    pub volume: String,
    pub created_ms: u64,
    /// What `du` counted in the copy.
    pub size_bytes: Option<u64>,
    pub trigger: Trigger,
    /// Save points taken together share one: an app's volumes, or one Apply Changes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    /// The app the volume belongs to, when Quayside knows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
    #[serde(default)]
    pub hold: Hold,
    /// The containers stopped or paused while it was copied.
    #[serde(default)]
    pub held: Vec<String>,
    /// The volume's labels, so a restore can make it again with them if it's gone.
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
    /// Files whose extended attributes the copy didn't keep (BusyBox's cp copies none).
    #[serde(default)]
    pub xattr_files: u64,
    /// How long the copy took.
    #[serde(default)]
    pub took_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restored_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// The limits for save points Quayside takes on its own. Save points someone takes aren't held to
/// them, except that no save point is taken without room to spare on the engine's disk.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    /// Take one before Apply Changes, an image update or an agent recreates something with a volume.
    pub automatic: bool,
    /// Automatic save points kept per volume; older ones go.
    pub keep: u32,
    /// Every save point on an engine together, in bytes.
    pub max_total_bytes: u64,
    /// Volumes larger than this are skipped, since copying them takes too long.
    pub max_volume_bytes: u64,
}

impl Default for Settings {
    fn default() -> Self {
        Self { automatic: true, keep: 3, max_total_bytes: 10 * GB, max_volume_bytes: GB }
    }
}

impl Settings {
    /// Settings within the ranges Settings offers.
    pub fn clamped(mut self) -> Self {
        self.keep = self.keep.clamp(1, 20);
        self.max_total_bytes = self.max_total_bytes.clamp(GB / 2, 2000 * GB);
        self.max_volume_bytes = self.max_volume_bytes.clamp(GB / 20, 500 * GB);
        self
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Every {
    Hour,
    Day,
    Week,
}

impl Every {
    pub fn ms(self) -> u64 {
        match self {
            Every::Hour => 3_600_000,
            Every::Day => 86_400_000,
            Every::Week => 7 * 86_400_000,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum RunStatus {
    Done,
    Failed,
    /// The engine wasn't running, or the folder was missing.
    Skipped,
}

/// How a schedule's last run went.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Run {
    pub at_ms: u64,
    pub status: RunStatus,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bytes: Option<u64>,
}

/// Backs a volume up to a folder every hour, day or week, keeping the newest few there.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Schedule {
    pub id: String,
    pub engine: EngineKind,
    pub volume: String,
    pub folder: String,
    pub every: Every,
    /// Backups this schedule keeps in the folder; older ones it wrote go.
    pub keep: u32,
    /// The passphrase in the credential store, when backups are encrypted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    /// Stop the containers that use the volume while it's read.
    #[serde(default)]
    pub stop: bool,
    #[serde(default = "yes")]
    pub enabled: bool,
    pub created_ms: u64,
    pub next_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last: Option<Run>,
}

fn yes() -> bool {
    true
}

/// Where a backup went.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Destination {
    /// The archive file; its manifest sits beside it.
    Folder { file: String },
    /// The artifact's reference and manifest digest.
    Registry { reference: String, digest: String },
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Backup {
    pub id: String,
    pub engine: EngineKind,
    pub volume: String,
    pub created_ms: u64,
    pub destination: Destination,
    /// The archive's size, compressed (and encrypted).
    pub bytes: u64,
    /// The tar stream's size before compression.
    pub tar_bytes: u64,
    pub encrypted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schedule: Option<String>,
    #[serde(default)]
    pub took_ms: u64,
}

/// A passphrase the credential store holds, as `Quayside/backups/<id>`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Key {
    pub id: String,
    /// The volume it was made for.
    pub volume: String,
    pub created_ms: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Saved {
    pub settings: Settings,
    pub save_points: Vec<SavePoint>,
    pub schedules: Vec<Schedule>,
    pub backups: Vec<Backup>,
    pub keys: Vec<Key>,
}

static LOCK: Mutex<()> = Mutex::new(());

fn path(data_dir: &Path) -> PathBuf {
    data_dir.join(FILE)
}

pub fn load(data_dir: &Path) -> Saved {
    persist::load_json(&path(data_dir)).unwrap_or_default()
}

/// Reads, changes and saves `savepoints.json` as one step.
pub fn update<T>(data_dir: &Path, change: impl FnOnce(&mut Saved) -> T) -> EngineResult<T> {
    let _guard = LOCK.lock_safe();
    let mut saved = load(data_dir);
    let out = change(&mut saved);
    saved.backups.sort_by_key(|b| std::cmp::Reverse(b.created_ms));
    saved.backups.truncate(MAX_HISTORY);
    persist::write_json(&path(data_dir), &saved).map_err(|e| EngineError::Io(format!("Quayside couldn't save its list of save points: {e}")))?;
    Ok(out)
}

pub fn settings(data_dir: &Path) -> Settings {
    load(data_dir).settings
}
