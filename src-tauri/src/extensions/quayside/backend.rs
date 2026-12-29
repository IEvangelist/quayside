//! A Quayside extension's backend: its compose file, run with Docker Compose against Quayside's
//! Docker API as a Docker extension's is, as the project `quayside-qx-<id>`. Quayside's override
//! (the guest-services volume and the bridge container) is written beside the registry rather than
//! into the extension's folder, which may be the author's own source tree.

use std::path::Path;

use serde_json::Value;
use tokio_util::sync::CancellationToken;

use super::registry::{self, Installed, Source};
use crate::{
    engine::error::{EngineError, EngineResult},
    extensions::{DockerCli, calls::ServiceRequest},
};

type Log<'a> = &'a mut (dyn FnMut(String) + Send);

pub fn project(id: &str) -> String {
    format!("quayside-qx-{id}")
}

/// The container that can reach the backend's socket.
pub fn bridge_container(id: &str) -> String {
    format!("{}-quayside-bridge-1", project(id))
}

/// The image `${DESKTOP_PLUGIN_IMAGE}` stands for: the extension's own, when it came from one.
fn image(ext: &Installed) -> String {
    match &ext.source {
        Source::Image { image, .. } => image.clone(),
        Source::Folder { .. } => String::new(),
    }
}

fn override_file(data_dir: &Path, id: &str) -> std::path::PathBuf {
    registry::backend_dir(data_dir, id).join("quayside.override.yaml")
}

fn compose_args(data_dir: &Path, ext: &Installed) -> EngineResult<Vec<String>> {
    let spec = ext.manifest.backend.as_ref().ok_or_else(|| EngineError::InvalidInput(format!("{} has no backend.", ext.manifest.name)))?;
    let mut args = vec!["compose".into(), "-p".into(), project(ext.id()), "-f".into(), ext.root(data_dir).join(&spec.compose).display().to_string()];
    let overrides = override_file(data_dir, ext.id());
    if overrides.exists() {
        args.extend(["-f".into(), overrides.display().to_string()]);
    }
    Ok(args)
}

/// Starts (or updates) the backend: its compose file plus Quayside's override.
pub async fn start(docker: &DockerCli, data_dir: &Path, ext: &Installed, token: &CancellationToken, log: Log<'_>) -> EngineResult<()> {
    let Some(spec) = &ext.manifest.backend else { return Ok(()) };
    let text = std::fs::read_to_string(ext.root(data_dir).join(&spec.compose))?;
    let image = image(ext);
    crate::extensions::check_compose(&text, &image)?;
    let (services, _) = crate::extensions::permissions(&text, &image);
    let overrides = crate::extensions::override_compose(&services, spec.socket.as_deref())?;
    let file = override_file(data_dir, ext.id());
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(&file, overrides)?;
    log(format!("Starting {}'s backend…", ext.manifest.name));
    let mut args = compose_args(data_dir, ext)?;
    args.extend(["up".into(), "-d".into(), "--remove-orphans".into()]);
    docker.stream(args, &[("DESKTOP_PLUGIN_IMAGE", &image)], token, log).await
}

/// Stops the backend, and deletes its volumes when it's being removed.
pub async fn stop(docker: &DockerCli, data_dir: &Path, ext: &Installed, remove_volumes: bool, log: Log<'_>) -> EngineResult<()> {
    if ext.manifest.backend.is_none() {
        return Ok(());
    }
    let mut args = compose_args(data_dir, ext)?;
    args.extend(["down".into(), "--remove-orphans".into()]);
    if remove_volumes {
        args.push("-v".into());
    }
    docker.stream(args, &[("DESKTOP_PLUGIN_IMAGE", &image(ext))], &CancellationToken::new(), log).await
}

/// An HTTP request to the socket the backend listens on, through its bridge container.
pub async fn request(docker: &DockerCli, ext: &Installed, req: &ServiceRequest) -> EngineResult<Value> {
    let socket = ext
        .manifest
        .backend
        .as_ref()
        .and_then(|b| b.socket.as_deref())
        .ok_or_else(|| EngineError::InvalidInput(format!("{} has no backend socket to call.", ext.manifest.name)))?;
    crate::extensions::calls::service_at(docker, &ext.manifest.name, socket, &bridge_container(ext.id()), req).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backends_are_projects_of_their_own() {
        assert_eq!(project("hello"), "quayside-qx-hello");
        assert_eq!(bridge_container("hello"), "quayside-qx-hello-quayside-bridge-1");
        assert_ne!(project("hello"), crate::extensions::project("hello"), "never a Docker extension's project");
    }
}
