//! BuildKit's builders and build cache. Docker Engine builds with BuildKit, and so does WSL
//! Containers: its session runs Docker Engine, whose own `docker` CLI (with Buildx) Quayside
//! reaches through `wslc system session run docker`. Podman builds with Buildah, which keeps cached
//! steps as images, and Apple's builder keeps its cache inside its own builder VM.

use serde::Serialize;
use serde_json::Value;

use super::{
    Backend, QUERY_TIMEOUT,
    disk::{UsageCategory, UsageKind, parse_system_df},
    error::{EngineError, EngineResult},
    field, field_value, json_records,
    model::{EngineKind, Support},
};

/// One builder from `docker buildx ls`.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Builder {
    pub name: String,
    /// `docker`, `docker-container`, `kubernetes` or `remote`.
    pub driver: Option<String>,
    /// The one `docker buildx build` uses.
    pub current: bool,
    /// `running`, `inactive`, `stopped` or `error`, from its first node.
    pub status: String,
    /// BuildKit's version on its first node.
    pub buildkit: Option<String>,
    /// Every platform its nodes build for, in the order they list them.
    pub platforms: Vec<String>,
    pub nodes: usize,
    pub error: Option<String>,
}

/// Whether the engine has BuildKit builders and a build cache Quayside can list and clear.
pub fn cache_support(kind: EngineKind) -> Support {
    match kind {
        EngineKind::Docker | EngineKind::Wslc => Support::Available,
        EngineKind::Podman => {
            Support::Unsupported { reason: "Podman builds with Buildah, which keeps cached steps as images. Removing unused images clears them.".into() }
        }
        EngineKind::Apple => Support::Unsupported { reason: "Apple's builder keeps its cache inside its own VM, which Quayside can't read yet.".into() },
    }
}

pub fn clears_cache(kind: EngineKind) -> bool {
    cache_support(kind) == Support::Available
}

fn unsupported(kind: EngineKind) -> EngineError {
    match cache_support(kind) {
        Support::Unsupported { reason } => EngineError::Unsupported(reason),
        Support::Available => EngineError::Unsupported(String::new()),
    }
}

/// Parses `docker buildx ls --format json`: one object per builder. Older Buildx leaves out
/// `Current` and can print a builder twice; a builder Docker can't reach has `Err` and no nodes.
pub fn parse_builders(out: &str) -> Vec<Builder> {
    let mut list: Vec<Builder> = Vec::new();
    for r in json_records(out) {
        let Some(name) = field(&r, "Name") else { continue };
        if list.iter().any(|b| b.name == name) {
            continue;
        }
        let nodes: Vec<&serde_json::Map<String, Value>> = field_value(&r, "Nodes")
            .and_then(Value::as_array)
            .map(|n| n.iter().filter_map(Value::as_object).filter(|n| field(n, "Name").is_some()).collect())
            .unwrap_or_default();
        let mut platforms: Vec<String> = Vec::new();
        for node in &nodes {
            for p in field_value(node, "Platforms").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
                if !platforms.iter().any(|q| q == p) {
                    platforms.push(p.to_string());
                }
            }
        }
        let first = nodes.first();
        let error = field(&r, "Err").or_else(|| first.and_then(|n| field(n, "Err")));
        let status = if error.is_some() {
            "error".to_string()
        } else {
            first.and_then(|n| field(n, "Status")).map(|s| s.to_lowercase()).unwrap_or_else(|| "inactive".into())
        };
        list.push(Builder {
            name,
            driver: field(&r, "Driver"),
            current: field_value(&r, "Current").and_then(Value::as_bool).unwrap_or(false),
            status,
            buildkit: first.and_then(|n| field(n, "Version")),
            platforms,
            nodes: nodes.len(),
            error,
        });
    }
    // Buildx before 0.13 doesn't say which builder is current; with one builder, that's it.
    if list.len() == 1 && !list.iter().any(|b| b.current) {
        list[0].current = true;
    }
    list
}

impl Backend {
    /// A `docker` command as this engine runs it against its BuildKit daemon: inside WSL
    /// Containers' session, or as is for Docker Engine. `None` for engines without BuildKit.
    pub(crate) fn docker_args(&self, args: &[&str]) -> Option<Vec<String>> {
        let args = args.iter().map(|a| a.to_string());
        match self.kind {
            EngineKind::Wslc => Some(["system", "session", "run", "docker"].iter().map(|a| a.to_string()).chain(args).collect()),
            EngineKind::Docker => Some(args.collect()),
            EngineKind::Podman | EngineKind::Apple => None,
        }
    }

    pub async fn builders(&self) -> EngineResult<Vec<Builder>> {
        let args = self.docker_args(&["buildx", "ls", "--format", "json"]).ok_or_else(|| unsupported(self.kind))?;
        Ok(parse_builders(&self.run(args, QUERY_TIMEOUT).await?))
    }

    pub(crate) fn args_prune_build_cache(&self, all: bool) -> EngineResult<Vec<String>> {
        let args: &[&str] = if all { &["builder", "prune", "--all", "--force"] } else { &["builder", "prune", "--force"] };
        self.docker_args(args).ok_or_else(|| unsupported(self.kind))
    }

    /// The build cache row of `system df`, for WSL Containers, whose own CLI doesn't report it.
    pub(crate) async fn session_build_cache(&self) -> Option<UsageCategory> {
        let args = self.docker_args(&["system", "df", "--format", "{{json .}}"])?;
        let out = self.run(args, QUERY_TIMEOUT).await.ok()?;
        parse_system_df(&out).into_iter().find(|c| c.kind == UsageKind::BuildCache)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_docker_engine_29_builders() {
        // Docker Engine 29.10.2 with Buildx 0.39.1 in a WSL distro, trimmed of its GC policy and labels.
        let out = r#"{"Current":true,"Driver":"docker","Dynamic":false,"LastActivity":"2026-12-20T19:02:56Z","Name":"default","Nodes":[{"Endpoint":"default","GCPolicy":[{"all":false,"filter":null,"keepDuration":0}],"IDs":["hcw0jh1m3gzbipz1x45fujc50"],"Labels":{"org.mobyproject.buildkit.worker.executor":"containerd"},"Name":"default","Platforms":["linux/amd64","linux/amd64/v2","linux/amd64/v3"],"Status":"running","Version":"v0.35.2"}]}
{"Current":false,"Driver":"docker-container","Dynamic":false,"LastActivity":"2026-12-21T08:00:00Z","Name":"multi","Nodes":[{"Endpoint":"unix:///var/run/docker.sock","Name":"multi0","Platforms":["linux/amd64","linux/arm64"],"Status":"inactive"},{"Endpoint":"ssh://pi","Name":"multi1","Platforms":["linux/arm64","linux/arm/v7"],"Status":"running","Version":"v0.20.1"}]}"#;
        let b = parse_builders(out);
        assert_eq!(
            b[0],
            Builder {
                name: "default".into(),
                driver: Some("docker".into()),
                current: true,
                status: "running".into(),
                buildkit: Some("v0.35.2".into()),
                platforms: vec!["linux/amd64".into(), "linux/amd64/v2".into(), "linux/amd64/v3".into()],
                nodes: 1,
                error: None,
            }
        );
        assert_eq!((b[1].status.as_str(), b[1].nodes, b[1].current), ("inactive", 2, false));
        assert_eq!(b[1].platforms, ["linux/amd64", "linux/arm64", "linux/arm/v7"], "platforms of every node, once each");
    }

    #[test]
    fn reads_wsl_containers_session_builders() {
        // WSL Containers 3.1.0's session (Docker CLI 25.0.7): no Current, and the builder twice.
        let row = r#"{"Name":"default","Driver":"docker","LastActivity":"2026-12-21T00:48:41Z","Dynamic":false,"Nodes":[{"Name":"default","Endpoint":"default","Status":"running","Version":"v0.12.5","IDs":["969c669b-8e2c-4214-8f85-8feb2eeaf19b"],"Platforms":["linux/amd64","linux/amd64/v2","linux/amd64/v3","linux/386"],"Labels":{"org.mobyproject.buildkit.worker.moby.host-gateway-ip":"172.17.0.1"}}]}"#;
        let b = parse_builders(&format!("{row}\n{row}\n"));
        assert_eq!(b.len(), 1);
        assert!(b[0].current, "the only builder is the one builds use");
        assert_eq!((b[0].buildkit.as_deref(), b[0].platforms.len()), (Some("v0.12.5"), 4));
    }

    #[test]
    fn a_builder_docker_cant_reach_says_why() {
        // Docker Desktop's contexts while it isn't running.
        let out = r#"{"Current":false,"Driver":"","Dynamic":false,"Err":"failed to connect to the docker API at npipe:////./pipe/docker_engine; check if the path is correct and if the daemon is running: open //./pipe/docker_engine: The system cannot find the file specified.","LastActivity":"0001-01-01T00:00:00Z","Name":"default","Nodes":[{"Endpoint":"","Name":""}]}
{"Current":true,"Driver":"","Dynamic":false,"Err":"failed to connect to the docker API at npipe:////./pipe/dockerDesktopLinuxEngine","LastActivity":"2026-12-10T16:39:16Z","Name":"desktop-linux","Nodes":[{"Endpoint":"","Name":""}]}"#;
        let b = parse_builders(out);
        assert_eq!(b.len(), 2);
        assert_eq!((b[0].status.as_str(), b[0].driver.as_deref(), b[0].nodes), ("error", None, 0));
        assert!(b[1].current && b[1].error.as_deref().is_some_and(|e| e.contains("dockerDesktopLinuxEngine")));
        assert!(parse_builders("").is_empty());
    }

    #[test]
    fn buildkit_commands_go_where_the_engine_runs_them() {
        let backend = |kind, prefix: &[&str]| Backend { kind, exe: "x".into(), prefix: prefix.iter().map(|s| s.to_string()).collect() };
        let wslc = backend(EngineKind::Wslc, &[]);
        assert_eq!(wslc.args_prune_build_cache(false).unwrap(), ["system", "session", "run", "docker", "builder", "prune", "--force"]);
        let docker = backend(EngineKind::Docker, &["-d", "Ubuntu", "--exec", "docker"]);
        assert_eq!(docker.argv(docker.args_prune_build_cache(true).unwrap()), ["-d", "Ubuntu", "--exec", "docker", "builder", "prune", "--all", "--force"]);
        assert!(matches!(backend(EngineKind::Podman, &[]).args_prune_build_cache(false), Err(EngineError::Unsupported(r)) if r.contains("Buildah")));
        assert!(!clears_cache(EngineKind::Apple));
    }
}
