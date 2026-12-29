//! What Settings > Resource saver keeps in `resource-saver.json`: how long each engine sits idle
//! before it rests, and whether Quayside's Kubernetes cluster or Watch keep it awake.

use std::{collections::BTreeMap, time::Duration};

use serde::{Deserialize, Serialize};

use crate::engine::{
    error::{EngineError, EngineResult},
    model::EngineKind,
};

pub const FILE: &str = "resource-saver.json";
pub const DEFAULT_MINUTES: u32 = 10;
/// A day: past that, turning the feature off says it better.
pub const MAX_MINUTES: u32 = 24 * 60;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    /// Minutes idle before each engine rests, by engine id. Ids a later Quayside adds are kept.
    pub minutes: BTreeMap<String, u32>,
    /// Stay awake while Quayside's Kubernetes cluster runs.
    pub awake_for_cluster: bool,
    /// Stay awake while Watch rebuilds an app.
    pub awake_for_watch: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self { minutes: BTreeMap::new(), awake_for_cluster: true, awake_for_watch: true }
    }
}

pub fn id(kind: EngineKind) -> &'static str {
    match kind {
        EngineKind::Wslc => "wslc",
        EngineKind::Docker => "docker",
        EngineKind::Podman => "podman",
        EngineKind::Apple => "apple",
        EngineKind::WindowsContainers => "windows",
    }
}

impl Settings {
    pub fn minutes(&self, kind: EngineKind) -> u32 {
        self.minutes.get(id(kind)).copied().filter(|m| (1..=MAX_MINUTES).contains(m)).unwrap_or(DEFAULT_MINUTES)
    }

    pub fn idle_after(&self, kind: EngineKind) -> Duration {
        Duration::from_secs(u64::from(self.minutes(kind)) * 60)
    }

    /// Refuses minutes out of range or for an engine Quayside doesn't know.
    pub fn check(&self) -> EngineResult<()> {
        for (engine, minutes) in &self.minutes {
            if !EngineKind::ALL.iter().any(|k| id(*k) == engine) {
                let shown: String = engine.chars().filter(|c| !c.is_control()).take(40).collect();
                return Err(EngineError::InvalidInput(format!("Quayside has no engine named {shown}.")));
            }
            if !(1..=MAX_MINUTES).contains(minutes) {
                return Err(EngineError::InvalidInput(format!("Choose between 1 and {MAX_MINUTES} minutes.")));
            }
        }
        Ok(())
    }
}
