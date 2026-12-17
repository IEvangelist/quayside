pub mod cli;
mod docker;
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

/// A detected, runnable engine. Engine-specific knowledge lives in the `wslc`, `docker` and
/// `podman` modules; this type only routes to them.
#[derive(Clone, Debug)]
pub struct Backend {
    pub kind: EngineKind,
    pub exe: PathBuf,
    /// Arguments placed before every engine command, e.g. `-d Ubuntu --exec docker` when the
    /// Docker CLI lives inside a WSL distro and is reached through `wsl.exe`.
    pub prefix: Vec<String>,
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
    pub prefix: Vec<String>,
    pub state: EngineState,
}

impl Detection {
    pub fn info(&self) -> EngineInfo {
        EngineInfo {
            kind: self.kind,
            display_name: self.kind.display_name(),
            state: self.state.clone(),
            executable: self.exe.as_ref().map(|p| {
                let mut shown = p.display().to_string();
                for arg in &self.prefix {
                    shown.push(' ');
                    shown.push_str(arg);
                }
                shown
            }),
            capabilities: capabilities(self.kind),
        }
    }

    pub fn backend(&self) -> Option<Backend> {
        self.exe.clone().map(|exe| Backend { kind: self.kind, exe, prefix: self.prefix.clone() })
    }
}

pub async fn detect(kind: EngineKind) -> Detection {
    match kind {
        EngineKind::Wslc => wslc::detect().await,
        EngineKind::Docker => docker::detect().await,
        EngineKind::Podman => podman::detect().await,
    }
}

pub fn capabilities(kind: EngineKind) -> Vec<Capability> {
    let pause = match kind {
        EngineKind::Wslc => Support::Unsupported {
            reason: "WSL Containers can't pause containers. Stop the container instead, or switch to Docker Engine or Podman."
                .into(),
        },
        EngineKind::Docker | EngineKind::Podman => Support::Available,
    };
    vec![Capability { feature: "containers.pause", support: pause }]
}

/// WSL Containers and Docker Engine share Docker's CLI shape and Go-template JSON output.
fn docker_style(kind: EngineKind) -> bool {
    matches!(kind, EngineKind::Wslc | EngineKind::Docker)
}

impl Backend {
    /// The full argument list for an engine command, including any launcher prefix.
    pub fn argv(&self, args: Vec<String>) -> Vec<String> {
        self.prefix.iter().cloned().chain(args).collect()
    }

    async fn run(&self, args: Vec<String>, timeout: Duration) -> EngineResult<String> {
        cli::run(&self.exe, &self.argv(args), timeout).await
    }

    pub async fn containers(&self) -> EngineResult<Vec<Container>> {
        let out = self.run(self.args_list(ObjectType::Container), QUERY_TIMEOUT).await?;
        Ok(if docker_style(self.kind) { wslc::containers(&out) } else { podman::containers(&out) })
    }

    pub async fn images(&self) -> EngineResult<Vec<Image>> {
        let out = self.run(self.args_list(ObjectType::Image), QUERY_TIMEOUT).await?;
        Ok(if docker_style(self.kind) { wslc::images(&out) } else { podman::images(&out) })
    }

    pub async fn volumes(&self) -> EngineResult<Vec<Volume>> {
        let out = self.run(self.args_list(ObjectType::Volume), QUERY_TIMEOUT).await?;
        Ok(if docker_style(self.kind) { wslc::volumes(&out) } else { podman::volumes(&out) })
    }

    pub async fn networks(&self) -> EngineResult<Vec<Network>> {
        let out = self.run(self.args_list(ObjectType::Network), QUERY_TIMEOUT).await?;
        Ok(if docker_style(self.kind) { wslc::networks(&out) } else { podman::networks(&out) })
    }

    pub async fn stats(&self) -> EngineResult<Vec<ContainerStats>> {
        let args = match self.kind {
            EngineKind::Wslc => strings(&["stats", "--no-trunc", "--format", "json"]),
            EngineKind::Docker => strings(&["stats", "--no-stream", "--no-trunc", "--format", "{{json .}}"]),
            EngineKind::Podman => strings(&["stats", "--no-stream", "--format", "json"]),
        };
        let out = self.run(args, QUERY_TIMEOUT).await?;
        Ok(if docker_style(self.kind) { wslc::stats(&out) } else { podman::stats(&out) })
    }

    pub async fn inspect(&self, object: ObjectType, id: &str) -> EngineResult<Value> {
        let id = operand(id, "name or ID")?;
        let args = if docker_style(self.kind) {
            vec!["inspect".into(), "--type".into(), object_name(object).into(), id]
        } else {
            vec![object_name(object).into(), "inspect".into(), id]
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
            ContainerAction::Pause | ContainerAction::Unpause => {
                if let Support::Unsupported { reason } = &capabilities(self.kind)[0].support {
                    return Err(EngineError::Unsupported(reason.clone()));
                }
                if action == ContainerAction::Pause { "pause" } else { "unpause" }
            }
        };
        self.run(vec![verb.into(), id], ACTION_TIMEOUT).await.map(drop)
    }

    pub async fn remove(&self, object: ObjectType, id: &str, force: bool) -> EngineResult<()> {
        let id = operand(id, "name or ID")?;
        let wslc = self.kind == EngineKind::Wslc;
        let mut args: Vec<String> = match object {
            ObjectType::Container => strings(&[if wslc { "remove" } else { "rm" }]),
            ObjectType::Image => strings(&["rmi"]),
            ObjectType::Volume => strings(&["volume", if wslc { "remove" } else { "rm" }]),
            ObjectType::Network => strings(&["network", if wslc { "remove" } else { "rm" }]),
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
        Ok(self.argv(vec!["logs".into(), "--follow".into(), "--timestamps".into(), "--tail".into(), tail, id]))
    }

    pub fn args_pull(&self, reference: &str) -> EngineResult<Vec<String>> {
        Ok(self.argv(vec!["pull".into(), operand(reference, "image reference")?]))
    }

    pub fn args_events(&self) -> Vec<String> {
        let format = if self.kind == EngineKind::Docker { "{{json .}}" } else { "json" };
        self.argv(strings(&["events", "--format", format]))
    }

    pub fn parse_event(&self, line: &str, generation: u64) -> Option<EngineEvent> {
        if docker_style(self.kind) {
            wslc::event(self.kind, line, generation)
        } else {
            podman::event(line, generation)
        }
    }

    /// Arguments that bring a stopped engine to the ready state, if the engine has that concept.
    pub fn args_start(&self, machine: &str) -> EngineResult<Vec<String>> {
        match self.kind {
            EngineKind::Podman => Ok(self.argv(vec!["machine".into(), "start".into(), operand(machine, "machine name")?])),
            EngineKind::Wslc => Err(EngineError::Unsupported("WSL Containers starts automatically when it's used.".into())),
            EngineKind::Docker => Err(EngineError::Unsupported(docker::START_HINT.into())),
        }
    }

    pub fn args_setup(&self) -> EngineResult<Vec<String>> {
        match self.kind {
            EngineKind::Podman => Ok(self.argv(strings(&["machine", "init", "--now"]))),
            EngineKind::Wslc => Err(EngineError::Unsupported("WSL Containers doesn't need a machine.".into())),
            EngineKind::Docker => Err(EngineError::Unsupported(docker::START_HINT.into())),
        }
    }

    fn args_list(&self, object: ObjectType) -> Vec<String> {
        strings(match (self.kind, object) {
            (EngineKind::Wslc, ObjectType::Container) => &["list", "--all", "--no-trunc", "--format", "json"],
            (EngineKind::Wslc, ObjectType::Image) => &["images", "--no-trunc", "--format", "json"],
            (EngineKind::Wslc, ObjectType::Volume) => &["volume", "list", "--format", "json"],
            (EngineKind::Wslc, ObjectType::Network) => &["network", "list", "--format", "json"],
            (EngineKind::Docker, ObjectType::Container) => &["ps", "--all", "--no-trunc", "--format", "{{json .}}"],
            (EngineKind::Docker, ObjectType::Image) => &["images", "--no-trunc", "--format", "{{json .}}"],
            (EngineKind::Docker, ObjectType::Volume) => &["volume", "ls", "--format", "{{json .}}"],
            (EngineKind::Docker, ObjectType::Network) => &["network", "ls", "--no-trunc", "--format", "{{json .}}"],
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wsl_hosted_docker_prefixes_every_command() {
        let backend = Backend {
            kind: EngineKind::Docker,
            exe: "wsl.exe".into(),
            prefix: strings(&["-d", "Ubuntu", "--exec", "docker"]),
        };
        assert_eq!(backend.args_pull("redis:8").unwrap(), strings(&["-d", "Ubuntu", "--exec", "docker", "pull", "redis:8"]));
        assert_eq!(backend.args_events(), strings(&["-d", "Ubuntu", "--exec", "docker", "events", "--format", "{{json .}}"]));
        assert_eq!(backend.args_list(ObjectType::Container)[0], "ps");
        assert!(backend.args_pull("--privileged").is_err());
    }

    #[test]
    fn only_wslc_lacks_pause() {
        let unsupported = |k| matches!(capabilities(k)[0].support, Support::Unsupported { .. });
        assert!(unsupported(EngineKind::Wslc));
        assert!(!unsupported(EngineKind::Docker));
        assert!(!unsupported(EngineKind::Podman));
    }
}
