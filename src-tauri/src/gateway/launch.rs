//! How the app starts a server: one on this computer in its sandbox, attached to its standard input
//! and output with `<engine> start --attach --interactive`, and a remote one over Streamable HTTP
//! with its headers or your sign-in.

use std::{path::Path, process::Stdio};

use tauri::{AppHandle, Manager};
use tokio::io::AsyncBufReadExt;
use tokio_util::sync::CancellationToken;

use super::{
    Server, oauth,
    plan::{self, Source, Target},
    remote,
    runtime::{Boxed, Launch, Link, Tail},
    secrets,
};
use crate::{
    engine::{
        Backend, ContainerAction, cli,
        error::{EngineError, EngineResult},
        model::ContainerState,
    },
    sandbox::{self, flight::Masker},
    state::AppState,
};

pub struct AppLaunch {
    pub app: AppHandle,
}

/// The headers a remote server gets: fixed ones, yours, and templates filled in. Secret values
/// come from the credential store here and go nowhere but the request.
pub fn headers(server: &Server) -> Vec<(String, String)> {
    server
        .settings
        .iter()
        .filter_map(|s| {
            let Target::Header { name, template } = &s.target else { return None };
            let value = match (template, s.secret) {
                (_, true) => secrets::value(&server.id, &s.key)?,
                (Some(t), false) => plan::fill(t, &s.key, &server.settings, &server.values, &|_| None),
                (None, false) => plan::value_of(s, &server.values)?.to_string(),
            };
            (!value.is_empty() && !value.contains(['\r', '\n'])).then(|| (name.clone(), value))
        })
        .collect()
}

/// Every secret value a server holds, to mask in what it writes and returns.
pub fn secret_values(server: &Server) -> Vec<String> {
    let mut values: Vec<String> = server.settings.iter().filter(|s| s.secret).filter_map(|s| secrets::value(&server.id, &s.key)).collect();
    if let Some(saved) = secrets::get(&secrets::oauth_name(&server.id)).and_then(|t| serde_json::from_str::<oauth::Saved>(&t).ok()) {
        values.push(saved.access);
        values.extend(saved.refresh);
    }
    values
}

/// A local server's sandbox, as saved.
pub fn sandbox_of(dir: &Path, server: &Server) -> EngineResult<sandbox::Sandbox> {
    let id = server.sandbox.as_deref().ok_or_else(|| EngineError::InvalidInput(format!("{} has no sandbox.", server.shown())))?;
    sandbox::find(&sandbox::load(dir), id)
        .cloned()
        .map_err(|_| EngineError::InvalidInput(format!("{}'s sandbox was deleted. Remove the server and add it again.", server.shown())))
}

/// Starts a local server in its sandbox, attached: its output and input are the connection.
pub async fn start_local(backend: &Backend, dir: &Path, server: &Server) -> EngineResult<Link> {
    let s = sandbox_of(dir, server)?;
    let name = sandbox::container_name(&s.id);
    // A server left running without the gateway attached (Quayside closed while it ran) starts over.
    if backend.containers().await?.iter().any(|c| c.name == name && c.state == ContainerState::Running) {
        backend.container_action(&name, ContainerAction::Stop).await?;
    }
    sandbox::prepare_server(backend, &s, &|_| {}, &CancellationToken::new()).await?;
    let argv = backend.argv(vec!["start".into(), "--attach".into(), "--interactive".into(), name]);
    let mut command = cli::command(&backend.exe, &argv);
    command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = command.spawn().map_err(|e| EngineError::Io(format!("Quayside couldn't start {}: {e}", server.shown())))?;
    cli::contain(&child);
    let (Some(stdin), Some(stdout), Some(stderr)) = (child.stdin.take(), child.stdout.take(), child.stderr.take()) else {
        let _ = child.start_kill();
        return Err(EngineError::Io("The engine's process has no pipes.".into()));
    };
    let errors = Tail::new(Masker::new(secret_values(server)));
    let heard = errors.clone();
    tauri::async_runtime::spawn(async move {
        let mut lines = tokio::io::BufReader::new(stderr).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            heard.push(&line);
        }
    });
    Ok(Link::Stdio { read: Box::new(stdout), write: Box::new(stdin), keep: Box::new(std::sync::Mutex::new(child)), errors })
}

/// Stops a local server's sandbox: its container, its egress gateway and its ports.
pub async fn stop_local(backend: &Backend, dir: &Path, server: &Server) -> EngineResult<()> {
    sandbox::stop(backend, &sandbox_of(dir, server)?).await
}

/// A remote server's connection.
pub fn remote_link(server: &Server, url: &str) -> EngineResult<Link> {
    let url = plan::remote_url(url, &server.settings, &server.values)?;
    let transport = remote::Transport::new(url, headers(server), oauth::Tokens::load(&server.id), super::runtime::CALL_TIMEOUT).map_err(EngineError::Io)?;
    Ok(Link::Http(transport))
}

/// Refuses to start a server that still needs a setting you haven't given, saying which.
pub fn check_ready(server: &Server) -> EngineResult<()> {
    let missing = plan::missing(&server.settings, &server.values, &|key| secrets::saved(&server.id, key));
    if missing.is_empty() {
        return Ok(());
    }
    Err(EngineError::InvalidInput(format!(
        "{} needs {} before it can start. The user can set it in MCP servers on Quayside's AI page.",
        server.shown(),
        missing.join(", ")
    )))
}

/// Starts a server the way its source says, once it has everything it needs.
async fn launch_with(backend: EngineResult<Backend>, dir: &Path, server: &Server) -> EngineResult<Link> {
    check_ready(server)?;
    match &server.source {
        Source::Remote { url } => remote_link(server, url),
        Source::Npm { .. } | Source::Pypi { .. } | Source::Oci { .. } => start_local(&backend?, dir, server).await,
        Source::Other { what } => Err(EngineError::Unsupported(format!("Quayside can't run {what}."))),
    }
}

impl AppLaunch {
    fn backend(&self, server: &Server) -> EngineResult<Backend> {
        let engine = server.engine.ok_or_else(|| EngineError::InvalidInput(format!("{} has no sandbox.", server.shown())))?;
        self.app.state::<AppState>().backend_for(engine)
    }
}

impl Launch for AppLaunch {
    fn launch<'a>(&'a self, server: &'a Server) -> Boxed<'a, EngineResult<Link>> {
        Box::pin(async move {
            let backend = if server.is_remote() { Err(EngineError::NoEngine) } else { self.backend(server) };
            launch_with(backend, &self.app.state::<AppState>().data_dir(), server).await
        })
    }

    fn stop<'a>(&'a self, server: &'a Server) -> Boxed<'a, EngineResult<()>> {
        Box::pin(async move {
            if server.is_remote() {
                return Ok(());
            }
            stop_local(&self.backend(server)?, &self.app.state::<AppState>().data_dir(), server).await
        })
    }

    fn secret_values(&self, server: &Server) -> Vec<String> {
        secret_values(server)
    }
}

/// Runs servers on one engine, for the live tests: what `AppLaunch` does, without the app.
#[cfg(test)]
pub struct EngineLaunch {
    pub backend: Backend,
    pub dir: std::path::PathBuf,
}

#[cfg(test)]
impl Launch for EngineLaunch {
    fn launch<'a>(&'a self, server: &'a Server) -> Boxed<'a, EngineResult<Link>> {
        Box::pin(async move { launch_with(Ok(self.backend.clone()), &self.dir, server).await })
    }

    fn stop<'a>(&'a self, server: &'a Server) -> Boxed<'a, EngineResult<()>> {
        Box::pin(async move { if server.is_remote() { Ok(()) } else { stop_local(&self.backend, &self.dir, server).await } })
    }

    fn secret_values(&self, server: &Server) -> Vec<String> {
        secret_values(server)
    }
}
