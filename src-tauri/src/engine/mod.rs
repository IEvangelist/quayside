pub mod cli;
pub mod error;
pub mod model;
pub mod parse;
mod podman;
mod wslc;

use std::{path::PathBuf, time::Duration};

use serde_json::Value;

use self::{
    cli::operand,
    error::{EngineError, EngineResult},
    model::*,
};

pub const QUERY_TIMEOUT: Duration = Duration::from_secs(30);
pub const ACTION_TIMEOUT: Duration = Duration::from_secs(120);

/// A detected, runnable engine. All engine-specific knowledge lives in the `wslc` and
/// `podman` modules; this type only routes to them.
#[derive(Clone, Debug)]
pub struct Backend {
    pub kind: EngineKind,
    pub exe: PathBuf,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ContainerAction {
    Start,
    Stop,
    Restart,
    Kill,
    Pause,
    Unpause,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ObjectType {
    Container,
    Image,
    Volume,
    Network,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PruneTarget {
    Containers,
    DanglingImages,
    UnusedImages,
    Volumes,
    Networks,
}

pub struct Detection {
    pub kind: EngineKind,
    pub exe: Option<PathBuf>,
    pub state: EngineState,
}

impl Detection {
    pub fn info(&self) -> EngineInfo {
        EngineInfo {
            kind: self.kind,
            display_name: self.kind.display_name(),
            state: self.state.clone(),
            executable: self.exe.as_ref().map(|p| p.display().to_string()),
            capabilities: capabilities(self.kind),
        }
    }

    pub fn backend(&self) -> Option<Backend> {
        self.exe.clone().map(|exe| Backend { kind: self.kind, exe })
    }
}

pub async fn detect(kind: EngineKind) -> Detection {
    match kind {
        EngineKind::Wslc => wslc::detect().await,
        EngineKind::Podman => podman::detect().await,
    }
}

pub fn capabilities(kind: EngineKind) -> Vec<Capability> {
    let pause = match kind {
        EngineKind::Wslc => Support::Unsupported {
            reason: "WSL Containers can't pause containers. Stop the container instead, or switch to Podman."
                .into(),
        },
        EngineKind::Podman => Support::Available,
    };
    vec![Capability { feature: "containers.pause", support: pause }]
}

impl Backend {
    async fn run(&self, args: Vec<String>, timeout: Duration) -> EngineResult<String> {
        cli::run(&self.exe, &args, timeout).await
    }

    pub async fn containers(&self) -> EngineResult<Vec<Container>> {
        let out = self.run(self.args_list(ObjectType::Container), QUERY_TIMEOUT).await?;
        Ok(match self.kind {
            EngineKind::Wslc => wslc::containers(&out),
            EngineKind::Podman => podman::containers(&out),
        })
    }

    pub async fn images(&self) -> EngineResult<Vec<Image>> {
        let out = self.run(self.args_list(ObjectType::Image), QUERY_TIMEOUT).await?;
        Ok(match self.kind {
            EngineKind::Wslc => wslc::images(&out),
            EngineKind::Podman => podman::images(&out),
        })
    }

    pub async fn volumes(&self) -> EngineResult<Vec<Volume>> {
        let out = self.run(self.args_list(ObjectType::Volume), QUERY_TIMEOUT).await?;
        Ok(match self.kind {
            EngineKind::Wslc => wslc::volumes(&out),
            EngineKind::Podman => podman::volumes(&out),
        })
    }

    pub async fn networks(&self) -> EngineResult<Vec<Network>> {
        let out = self.run(self.args_list(ObjectType::Network), QUERY_TIMEOUT).await?;
        Ok(match self.kind {
            EngineKind::Wslc => wslc::networks(&out),
            EngineKind::Podman => podman::networks(&out),
        })
    }

    pub async fn stats(&self) -> EngineResult<Vec<ContainerStats>> {
        let args = match self.kind {
            EngineKind::Wslc => strings(&["stats", "--no-trunc", "--format", "json"]),
            EngineKind::Podman => strings(&["stats", "--no-stream", "--format", "json"]),
        };
        let out = self.run(args, QUERY_TIMEOUT).await?;
        Ok(match self.kind {
            EngineKind::Wslc => wslc::stats(&out),
            EngineKind::Podman => podman::stats(&out),
        })
    }

    pub async fn inspect(&self, object: ObjectType, id: &str) -> EngineResult<Value> {
        let id = operand(id, "name or ID")?;
        let args = match (self.kind, object) {
            (EngineKind::Wslc, _) => vec!["inspect".into(), "--type".into(), object_name(object).into(), id],
            (EngineKind::Podman, ObjectType::Container) => strings(&["container", "inspect"]).into_iter().chain([id]).collect(),
            (EngineKind::Podman, ObjectType::Image) => strings(&["image", "inspect"]).into_iter().chain([id]).collect(),
            (EngineKind::Podman, ObjectType::Volume) => strings(&["volume", "inspect"]).into_iter().chain([id]).collect(),
            (EngineKind::Podman, ObjectType::Network) => strings(&["network", "inspect"]).into_iter().chain([id]).collect(),
        };
        let out = self.run(args, QUERY_TIMEOUT).await?;
        let value: Value = serde_json::from_str(out.trim())
            .map_err(|e| EngineError::Command { message: "The engine returned unreadable details.".into(), detail: Some(e.to_string()) })?;
        Ok(match value {
            Value::Array(mut items) if items.len() == 1 => items.remove(0),
            other => other,
        })
    }

    pub async fn container_action(&self, id: &str, action: ContainerAction) -> EngineResult<()> {
        let id = operand(id, "container")?;
        let verb = match action {
            ContainerAction::Start => "start",
            ContainerAction::Stop => "stop",
            ContainerAction::Restart => "restart",
            ContainerAction::Kill => "kill",
            ContainerAction::Pause | ContainerAction::Unpause if self.kind == EngineKind::Wslc => {
                let Support::Unsupported { reason } = &capabilities(self.kind)[0].support else { unreachable!() };
                return Err(EngineError::Unsupported(reason.clone()));
            }
            ContainerAction::Pause => "pause",
            ContainerAction::Unpause => "unpause",
        };
        self.run(vec![verb.into(), id], ACTION_TIMEOUT).await.map(drop)
    }

    pub async fn remove(&self, object: ObjectType, id: &str, force: bool) -> EngineResult<()> {
        let id = operand(id, "name or ID")?;
        let mut args: Vec<String> = match (self.kind, object) {
            (EngineKind::Wslc, ObjectType::Container) => strings(&["remove"]),
            (EngineKind::Podman, ObjectType::Container) => strings(&["rm"]),
            (EngineKind::Wslc, ObjectType::Image) => strings(&["rmi"]),
            (EngineKind::Podman, ObjectType::Image) => strings(&["rmi"]),
            (EngineKind::Wslc, ObjectType::Volume) => strings(&["volume", "remove"]),
            (EngineKind::Podman, ObjectType::Volume) => strings(&["volume", "rm"]),
            (EngineKind::Wslc, ObjectType::Network) => strings(&["network", "remove"]),
            (EngineKind::Podman, ObjectType::Network) => strings(&["network", "rm"]),
        };
        if force && object == ObjectType::Container {
            args.push("--force".into());
        }
        args.push(id);
        self.run(args, ACTION_TIMEOUT).await.map(drop)
    }

    pub async fn create_volume(&self, name: &str) -> EngineResult<String> {
        let name = operand(name, "volume name")?;
        Ok(self.run(vec!["volume".into(), "create".into(), name], ACTION_TIMEOUT).await?.trim().to_string())
    }

    pub async fn create_network(&self, name: &str, internal: bool) -> EngineResult<String> {
        let name = operand(name, "network name")?;
        let mut args = strings(&["network", "create"]);
        if internal {
            args.push("--internal".into());
        }
        args.push(name);
        Ok(self.run(args, ACTION_TIMEOUT).await?.trim().to_string())
    }

    pub async fn prune(&self, target: PruneTarget) -> EngineResult<String> {
        let args = match target {
            PruneTarget::Containers => strings(&["container", "prune", "--force"]),
            PruneTarget::DanglingImages => strings(&["image", "prune", "--force"]),
            PruneTarget::UnusedImages => strings(&["image", "prune", "--all", "--force"]),
            PruneTarget::Volumes => strings(&["volume", "prune", "--force"]),
            PruneTarget::Networks => strings(&["network", "prune", "--force"]),
        };
        Ok(self.run(args, ACTION_TIMEOUT).await?.trim().to_string())
    }

    pub fn args_logs(&self, id: &str, tail: u32) -> EngineResult<Vec<String>> {
        let id = operand(id, "container")?;
        let tail = tail.min(10_000).to_string();
        Ok(match self.kind {
            EngineKind::Wslc => vec!["logs".into(), "--follow".into(), "--timestamps".into(), "--tail".into(), tail, id],
            EngineKind::Podman => vec!["logs".into(), "--follow".into(), "--timestamps".into(), "--tail".into(), tail, id],
        })
    }

    pub fn args_pull(&self, reference: &str) -> EngineResult<Vec<String>> {
        Ok(vec!["pull".into(), operand(reference, "image reference")?])
    }

    pub fn args_events(&self) -> Vec<String> {
        strings(&["events", "--format", "json"])
    }

    pub fn parse_event(&self, line: &str, generation: u64) -> Option<EngineEvent> {
        match self.kind {
            EngineKind::Wslc => wslc::event(line, generation),
            EngineKind::Podman => podman::event(line, generation),
        }
    }

    /// Arguments that bring a stopped engine to the ready state, if the engine has that concept.
    pub fn args_start(&self, machine: &str) -> EngineResult<Vec<String>> {
        match self.kind {
            EngineKind::Podman => Ok(vec!["machine".into(), "start".into(), operand(machine, "machine name")?]),
            EngineKind::Wslc => Err(EngineError::Unsupported("WSL Containers starts automatically when it's used.".into())),
        }
    }

    pub fn args_setup(&self) -> EngineResult<Vec<String>> {
        match self.kind {
            EngineKind::Podman => Ok(strings(&["machine", "init", "--now"])),
            EngineKind::Wslc => Err(EngineError::Unsupported("WSL Containers doesn't need a machine.".into())),
        }
    }

    fn args_list(&self, object: ObjectType) -> Vec<String> {
        strings(match (self.kind, object) {
            (EngineKind::Wslc, ObjectType::Container) => &["list", "--all", "--no-trunc", "--format", "json"],
            (EngineKind::Wslc, ObjectType::Image) => &["images", "--no-trunc", "--format", "json"],
            (EngineKind::Wslc, ObjectType::Volume) => &["volume", "list", "--format", "json"],
            (EngineKind::Wslc, ObjectType::Network) => &["network", "list", "--format", "json"],
            (EngineKind::Podman, ObjectType::Container) => &["ps", "--all", "--format", "json"],
            (EngineKind::Podman, ObjectType::Image) => &["images", "--format", "json"],
            (EngineKind::Podman, ObjectType::Volume) => &["volume", "ls", "--format", "json"],
            (EngineKind::Podman, ObjectType::Network) => &["network", "ls", "--format", "json"],
        })
    }
}

fn object_name(o: ObjectType) -> &'static str {
    match o {
        ObjectType::Container => "container",
        ObjectType::Image => "image",
        ObjectType::Volume => "volume",
        ObjectType::Network => "network",
    }
}

pub fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

/// Reads newline-delimited JSON objects, or a single JSON array, into a list of objects.
pub(crate) fn json_records(out: &str) -> Vec<serde_json::Map<String, Value>> {
    let trimmed = out.trim();
    if trimmed.starts_with('[') {
        if let Ok(Value::Array(items)) = serde_json::from_str::<Value>(trimmed) {
            return items.into_iter().filter_map(|v| v.as_object().cloned()).collect();
        }
    }
    trimmed
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l.trim()).ok())
        .filter_map(|v| v.as_object().cloned())
        .collect()
}

/// Case-insensitive field access returning a string for string, number or bool values.
pub(crate) fn field(map: &serde_json::Map<String, Value>, key: &str) -> Option<String> {
    let value = map.get(key).or_else(|| map.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v))?;
    match value {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
    .filter(|s| !s.is_empty())
}

pub(crate) fn field_value<'a>(map: &'a serde_json::Map<String, Value>, key: &str) -> Option<&'a Value> {
    map.get(key).or_else(|| map.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v))
}
