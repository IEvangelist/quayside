//! Putting an engine back to a clean state, at the two levels Container Desktop offers:
//!
//! - `System`: the engine's session, machine or WSL distro stops and starts again, so nothing it
//!   was running carries over. Images, containers, volumes and settings stay.
//! - `Everything`: deletes every container, image, volume, network and the build cache first, then
//!   resets the system.
//!
//! Each engine's system reset is one arm of `system_reset` and `reset_system`. When an engine keeps
//! its data on a disk of its own, replacing its system disk belongs there; `delete_everything`
//! works through the engine's CLI and doesn't care where the data lives.

use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use super::{
    ACTION_TIMEOUT, Backend, cli,
    disk::UsageCategory,
    docker,
    error::{EngineError, EngineResult},
    model::EngineKind,
    podman, strings, wsl,
};

/// Deleting thousands of images or a large build cache takes a while.
const DELETE_TIMEOUT: Duration = Duration::from_secs(20 * 60);

#[derive(Deserialize, Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ResetLevel {
    System,
    Everything,
}

/// What a reset would do, counted when it's asked for, so the confirmation can say exactly what goes.
#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ResetPreview {
    pub engine: EngineKind,
    /// What a system reset does here, or `None` when Quayside can't do one (`reason` says why).
    pub restart: Option<String>,
    pub reason: Option<String>,
    /// Images, containers, volumes and build cache, as disk usage counts them.
    pub usage: Vec<UsageCategory>,
    /// Networks someone created. The engine's own (bridge, host, none, podman) are kept.
    pub networks: usize,
}

/// Networks every engine has from the start, which deleting everything leaves in place.
pub fn built_in_network(name: &str) -> bool {
    matches!(name, "bridge" | "host" | "none" | "podman" | "nat" | "default")
}

/// The steps that delete everything once the containers are gone, each with what it says it's
/// doing. `docker system prune --volumes` keeps named volumes since Docker 23, so they're pruned on
/// their own with `--all`.
pub fn delete_steps(kind: EngineKind) -> Vec<(&'static str, Vec<String>)> {
    let steps: &[(&str, &[&str])] = match kind {
        EngineKind::Podman => &[
            ("Removing pods…", &["pod", "rm", "--all", "--force"]),
            ("Removing containers…", &["rm", "--all", "--force", "--volumes"]),
            ("Deleting images, volumes, networks and the build cache…", &["system", "prune", "--all", "--volumes", "--force"]),
        ],
        // The classic builder keeps no BuildKit cache to clear.
        EngineKind::WindowsContainers => &[
            ("Deleting images and networks…", &["system", "prune", "--all", "--volumes", "--force"]),
            ("Deleting volumes…", &["volume", "prune", "--all", "--force"]),
        ],
        _ => &[
            ("Deleting images, networks and the build cache…", &["system", "prune", "--all", "--volumes", "--force"]),
            ("Deleting volumes…", &["volume", "prune", "--all", "--force"]),
            ("Clearing what's left of the build cache…", &["builder", "prune", "--all", "--force"]),
        ],
    };
    steps.iter().map(|(say, args)| (*say, strings(args))).collect()
}

impl Backend {
    /// What a system reset does on this engine, or why Quayside can't do one.
    pub fn system_reset(&self) -> Result<String, String> {
        if let Some(refused) = super::remote::refusal(self, "engine.restart") {
            return Err(refused.to_string());
        }
        match self.kind {
            EngineKind::Wslc => Ok("WSL Containers' session stops and starts again.".into()),
            EngineKind::Docker => match wsl::distro_of(&self.prefix) {
                Some(distro) => Ok(format!("The {distro} WSL distro stops and starts again with Docker Engine. Anything else running in {distro} stops too.")),
                None => Err("This Docker Engine runs outside Quayside's reach, so restart it where it's hosted.".into()),
            },
            EngineKind::Podman if podman::NATIVE => Err("Podman runs containers itself here, without a machine to restart.".into()),
            EngineKind::Podman => Ok("The Podman machine stops and starts again.".into()),
            EngineKind::Apple => Err("Quayside can't reset Apple's containers yet.".into()),
            EngineKind::WindowsContainers => Ok("The Windows engine's service stops and starts again.".into()),
        }
    }

    fn resettable(&self) -> EngineResult<()> {
        if self.kind == EngineKind::Apple {
            return Err(EngineError::Unsupported(
                "Quayside can't reset Apple's containers yet. Use `container system stop` and remove its data folder.".into(),
            ));
        }
        Ok(())
    }

    pub async fn reset_preview(&self) -> EngineResult<ResetPreview> {
        self.resettable()?;
        let (usage, networks) = tokio::try_join!(self.disk_usage(), self.networks())?;
        let (restart, reason) = match self.system_reset() {
            Ok(r) => (Some(r), None),
            Err(r) => (None, Some(r)),
        };
        Ok(ResetPreview {
            engine: self.kind,
            restart,
            reason,
            usage: usage.categories,
            networks: networks.iter().filter(|n| !built_in_network(&n.name)).count(),
        })
    }

    pub async fn reset(&self, level: ResetLevel, token: &CancellationToken, log: &mut (dyn FnMut(String) + Send)) -> EngineResult<()> {
        self.resettable()?;
        if level == ResetLevel::Everything {
            self.delete_everything(token, log).await?;
        }
        if token.is_cancelled() {
            return Err(EngineError::Cancelled);
        }
        match (self.system_reset(), level) {
            (Ok(_), _) => self.reset_system(log).await,
            (Err(reason), ResetLevel::System) => Err(EngineError::Unsupported(reason)),
            (Err(_), ResetLevel::Everything) => Ok(()),
        }
    }

    /// A `docker` or `podman` command against the engine's daemon; WSL Containers' own CLI has no prune.
    fn daemon_args(&self, args: Vec<String>) -> Vec<String> {
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        self.docker_args(&refs).unwrap_or(args)
    }

    async fn delete_everything(&self, token: &CancellationToken, log: &mut (dyn FnMut(String) + Send)) -> EngineResult<()> {
        if self.kind != EngineKind::Podman {
            let ids = self.run(self.daemon_args(strings(&["ps", "--all", "--quiet"])), ACTION_TIMEOUT).await?;
            let ids: Vec<String> = ids.split_whitespace().map(str::to_string).collect();
            if !ids.is_empty() {
                log(if ids.len() == 1 { "Removing 1 container…".into() } else { format!("Removing {} containers…", ids.len()) });
                let mut args = strings(&["rm", "--force", "--volumes"]);
                args.extend(ids);
                self.run(self.daemon_args(args), DELETE_TIMEOUT).await?;
            }
        }
        for (say, command) in delete_steps(self.kind) {
            if token.is_cancelled() {
                return Err(EngineError::Cancelled);
            }
            log(say.to_string());
            let out = self.run(self.daemon_args(command), DELETE_TIMEOUT).await?;
            if let Some(freed) = out.lines().rev().find(|l| l.to_lowercase().contains("reclaimed")) {
                log(freed.trim().to_string());
            }
        }
        Ok(())
    }

    async fn reset_system(&self, log: &mut (dyn FnMut(String) + Send)) -> EngineResult<()> {
        match (self.kind, wsl::distro_of(&self.prefix)) {
            (EngineKind::Docker, Some(distro)) => {
                log(format!("Stopping the {distro} WSL distro…"));
                cli::run(&self.exe, &strings(&["--terminate", distro]), ACTION_TIMEOUT).await?;
                log("Starting Docker Engine…".into());
                self.before_start().await?;
                cli::run(&self.exe, &docker::start_args(distro), ACTION_TIMEOUT).await?;
                self.keep_alive();
                self.answers_within(Duration::from_secs(60)).await?;
            }
            _ => {
                log(format!("Restarting {}…", self.kind.display_name()));
                self.restart_engine().await?;
            }
        }
        log(format!("{} is running", self.kind.display_name()));
        Ok(())
    }

    async fn answers_within(&self, wait: Duration) -> EngineResult<()> {
        let deadline = Instant::now() + wait;
        loop {
            match self.containers().await {
                Ok(_) => return Ok(()),
                Err(e) if Instant::now() >= deadline => return Err(e),
                Err(_) => tokio::time::sleep(Duration::from_millis(750)).await,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn backend(kind: EngineKind, prefix: &[&str]) -> Backend {
        Backend { kind, exe: "x".into(), prefix: strings(prefix) }
    }

    #[test]
    fn everything_means_named_volumes_and_the_whole_build_cache_too() {
        let docker: Vec<Vec<String>> = delete_steps(EngineKind::Docker).into_iter().map(|(_, c)| c).collect();
        assert!(docker.contains(&strings(&["volume", "prune", "--all", "--force"])), "named volumes, which system prune keeps");
        assert!(docker.contains(&strings(&["builder", "prune", "--all", "--force"])));
        let wslc = backend(EngineKind::Wslc, &[]);
        assert_eq!(
            wslc.daemon_args(docker[0].clone()),
            ["system", "session", "run", "docker", "system", "prune", "--all", "--volumes", "--force"],
            "WSL Containers prunes through its session"
        );
        let podman: Vec<Vec<String>> = delete_steps(EngineKind::Podman).into_iter().map(|(_, c)| c).collect();
        assert_eq!(podman[0], ["pod", "rm", "--all", "--force"], "pods go before their containers");
        assert!(!podman.iter().flatten().any(|a| a == "reset"), "podman system reset would remove the machine itself");
        assert_eq!(backend(EngineKind::Podman, &[]).daemon_args(podman[1].clone()), podman[1], "Podman's own CLI");
    }

    #[test]
    fn a_system_reset_says_what_stops_and_where_quayside_cant_do_one() {
        let distro = backend(EngineKind::Docker, &["-d", "Ubuntu-24.04", "--exec", "docker"]);
        assert!(distro.system_reset().unwrap().contains("Anything else running in Ubuntu-24.04 stops too"));
        assert!(backend(EngineKind::Docker, &["--context", "colima"]).system_reset().is_err(), "a Docker Engine Quayside doesn't host");
        assert!(backend(EngineKind::Wslc, &[]).system_reset().is_ok());
        assert_eq!(backend(EngineKind::Podman, &[]).system_reset().is_ok(), !podman::NATIVE);
        assert!(matches!(backend(EngineKind::Apple, &[]).resettable(), Err(EngineError::Unsupported(_))));
    }

    #[test]
    fn the_engines_own_networks_stay() {
        assert!(["bridge", "host", "none", "podman"].iter().all(|n| built_in_network(n)));
        assert!(!built_in_network("shop_default"));
    }
}
