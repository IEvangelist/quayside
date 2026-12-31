//! Rebuild through the Dev Container CLI (`devcontainer up --remove-existing-container`), the same
//! tool VS Code uses. Quayside finds the CLI, points it at the active engine, reads its JSON log
//! (`--log-format json`) into steps, and stops the whole process tree on Cancel.
//!
//! The CLI drives a Docker-compatible CLI: the engine's own `docker` or `podman` where Quayside
//! reaches the engine with one (with the context or host Quayside uses), and otherwise (WSL
//! Containers, Docker Engine in a WSL distro) the docker CLI through Quayside's Docker API.

use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    time::Duration,
};

use serde::Serialize;
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use super::config::{DevConfig, Source};
use crate::engine::{
    Backend,
    error::{EngineError, EngineResult},
    model::EngineKind,
};

/// How to install the CLI, for the page and the docs.
pub const INSTALL: &str = "npm install -g @devcontainers/cli";
/// The longest log line kept.
const MAX_LINE: usize = 2_000;
/// Log lines sent together, at most this often.
const BATCH: Duration = Duration::from_millis(100);

/// The Dev Container CLI: its program and what goes before its own arguments.
#[derive(Clone, Debug, PartialEq)]
pub struct Cli {
    pub program: PathBuf,
    /// `devcontainer.js` when Quayside runs npm's install with Node.js directly.
    pub prefix: Vec<String>,
}

impl Cli {
    pub fn args(&self, rest: Vec<String>) -> Vec<String> {
        self.prefix.iter().cloned().chain(rest).collect()
    }

    /// What it's shown as: the script npm installed, or the program.
    pub fn shown(&self) -> String {
        self.prefix.first().cloned().unwrap_or_else(|| self.program.display().to_string())
    }
}

fn on_path(names: &[&str]) -> Option<PathBuf> {
    let dirs: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    names.iter().flat_map(|n| dirs.iter().map(move |d| d.join(n))).find(|p| p.is_file())
}

pub fn node() -> Option<PathBuf> {
    on_path(if cfg!(windows) { &["node.exe"] } else { &["node"] })
}

/// The CLI npm installs as `devcontainer` (a batch file on Windows, which Quayside runs as the
/// Node.js script behind it, so no console starts and paths need no escaping for `cmd.exe`).
pub fn find() -> Option<Cli> {
    if let Some(over) = std::env::var_os("QUAYSIDE_DEVCONTAINER_CLI").map(PathBuf::from).filter(|p| p.is_file()) {
        return Some(Cli { program: over, prefix: Vec::new() });
    }
    if cfg!(windows) {
        let shim = on_path(&["devcontainer.cmd", "devcontainer.exe"])
            .or_else(|| std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("npm").join("devcontainer.cmd")).filter(|p| p.is_file()))?;
        let script = shim.parent().map(|d| d.join("node_modules").join("@devcontainers").join("cli").join("devcontainer.js"));
        let node = shim.parent().map(|d| d.join("node.exe")).filter(|p| p.is_file()).or_else(node);
        return Some(match (script.filter(|s| s.is_file()), node) {
            (Some(script), Some(node)) => Cli { program: node, prefix: vec![script.display().to_string()] },
            _ => Cli { program: shim, prefix: Vec::new() },
        });
    }
    let fallbacks = ["/opt/homebrew/bin/devcontainer", "/usr/local/bin/devcontainer"].map(PathBuf::from);
    on_path(&["devcontainer"]).or_else(|| fallbacks.into_iter().find(|p| p.is_file())).map(|program| Cli { program, prefix: Vec::new() })
}

/// The version a program prints for `--version`.
pub async fn version(program: &Path, prefix: &[String]) -> Option<String> {
    let mut args = prefix.to_vec();
    args.push("--version".into());
    let out = crate::engine::cli::run(program, &args, Duration::from_secs(20)).await.ok()?;
    out.lines().map(str::trim).find(|l| !l.is_empty()).map(|l| l.trim_start_matches('v').to_string())
}

/// How the CLI reaches the engine: the Docker-compatible program it runs and its environment.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Route {
    pub docker: PathBuf,
    pub env: Vec<(String, String)>,
    /// In a few words: "Docker Engine's docker CLI", "Quayside's Docker API".
    pub via: String,
}

/// What [`route`] needs to know beyond the engine.
pub struct Reach {
    /// Quayside's Docker API's `DOCKER_HOST`, while it listens.
    pub api: Option<String>,
    /// A docker CLI on this computer for the API: Quayside's own copy, or one on PATH.
    pub docker_cli: Option<PathBuf>,
}

/// How Rebuild reaches `backend`'s engine, or why it can't.
pub fn route(backend: &Backend, reach: &Reach) -> Result<Route, String> {
    // The Dev Container CLI builds Linux containers only.
    if backend.kind == EngineKind::WindowsContainers {
        return Err("Dev containers are Linux containers, which Windows containers can't run. Switch to a Linux engine to rebuild it.".into());
    }
    // Until it's set up, Apple's backend is its own `container` CLI, which isn't Docker's.
    if backend.kind == EngineKind::Apple && backend.prefix.is_empty() {
        return Err("Rebuild drives Apple's containers with Quayside's docker CLI, which isn't set up yet. Set it up in Settings > Engines.".into());
    }
    // The CLI mounts the folder from this computer into the container.
    if !crate::engine::proxy::containers::folders_reach(backend) {
        return Err(match backend.remote() {
            Some(place) => format!(
                "Rebuild mounts the dev container's folder from this computer, which {} on {} can't reach. Rebuild it with an engine on this computer.",
                place.name, place.host
            ),
            None => "Rebuild mounts the dev container's folder from this computer, and the engine Quayside uses runs on another one. Rebuild it with an engine on this computer.".into(),
        });
    }
    let direct = match backend.kind {
        EngineKind::Docker | EngineKind::Podman | EngineKind::Apple if crate::engine::wsl::distro_of(&backend.prefix).is_none() => {
            match backend.prefix.as_slice() {
                [] => Some(Vec::new()),
                [flag, context] if flag == "--context" => Some(vec![("DOCKER_CONTEXT".to_string(), context.clone())]),
                [flag, host] if flag == "--host" || flag == "-H" => Some(vec![("DOCKER_HOST".to_string(), host.clone())]),
                _ => None,
            }
        }
        _ => None,
    };
    if let Some(env) = direct {
        let via = match backend.kind {
            EngineKind::Podman => "Podman's podman CLI".to_string(),
            EngineKind::Apple => "Quayside's docker CLI for Apple's containers".to_string(),
            _ => "Docker Engine's docker CLI".to_string(),
        };
        return Ok(Route { docker: backend.exe.clone(), env, via });
    }
    let name = backend.kind.display_name();
    let Some(api) = &reach.api else {
        return Err(format!("Rebuild reaches {name} through Quayside's Docker API, which is off. Turn it on in Settings > Docker API."));
    };
    let Some(docker) = &reach.docker_cli else {
        return Err(format!(
            "Rebuild reaches {name} through Quayside's Docker API with the docker CLI, which isn't on this computer. Get it in Settings > Docker API."
        ));
    };
    Ok(Route { docker: docker.clone(), env: vec![("DOCKER_HOST".into(), api.clone())], via: "Quayside's Docker API".into() })
}

// ───────────── Steps ─────────────

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum StepStatus {
    Running,
    Done,
    Failed,
    Skipped,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StepInfo {
    pub id: String,
    pub title: String,
}

/// What a dev container job reports as it goes. Lines come in batches.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum JobEvent {
    Steps { steps: Vec<StepInfo> },
    Step { id: String, status: StepStatus, summary: Option<String>, elapsed_ms: Option<u64> },
    Log { lines: Vec<String> },
}

fn step(id: &str, title: impl Into<String>) -> StepInfo {
    StepInfo { id: id.into(), title: title.into() }
}

/// What a rebuild will do, from its devcontainer.json, in the order the CLI does it.
pub fn plan(config: Option<&DevConfig>, has_container: bool) -> Vec<StepInfo> {
    let mut steps = Vec::new();
    if has_container {
        steps.push(step("remove", "Remove the old container"));
    }
    let hook = |name: &str| config.is_some_and(|c| c.lifecycle.iter().any(|l| l.hook == name));
    if hook("initializeCommand") {
        steps.push(step("initialize", "Run initializeCommand on this computer"));
    }
    let features = config.map_or(0, |c| c.features.len());
    steps.push(match config.map(|c| &c.source) {
        Some(Source::Dockerfile { .. }) => step("image", "Build the image"),
        Some(Source::Image { image }) if features == 0 => step("image", format!("Pull {image}")),
        Some(Source::Image { .. }) => step("image", "Build the image with its features"),
        Some(Source::Compose { .. }) => step("image", "Build and pull the services' images"),
        _ => step("image", "Get the image"),
    });
    steps.push(if config.is_some_and(|c| c.source.is_compose()) {
        step("create", "Start the services")
    } else {
        step("create", "Create and start the container")
    });
    for name in ["onCreateCommand", "updateContentCommand", "postCreateCommand", "postStartCommand"] {
        if hook(name) {
            steps.push(step(&format!("hook:{name}"), format!("Run {name}")));
        }
    }
    steps
}

/// How a rebuild ended, from the CLI's last line.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Success { container_id: Option<String> },
    Error { message: String, description: Option<String> },
}

struct Track {
    info: StepInfo,
    status: Option<StepStatus>,
    started_ms: Option<u64>,
}

/// Reads the CLI's output into steps and log lines. Pure: the caller passes each line and the time.
pub struct Tracker {
    steps: Vec<Track>,
    outcome: Option<Outcome>,
    tail: VecDeque<String>,
}

/// The docker subcommand a CLI log line runs: `Run: docker build …` -> `build`. The program can be a
/// full path with spaces in it, so it's found by name.
fn subcommand(text: &str) -> Option<(String, Vec<String>)> {
    let rest = text.strip_prefix("Run: ")?;
    let words: Vec<&str> = rest.split_whitespace().collect();
    let at = words.iter().position(|w| {
        let name = w.rsplit(['/', '\\']).next().unwrap_or(w).trim_matches('"').to_ascii_lowercase();
        let name = name.trim_end_matches(".exe");
        name == "docker" || name == "podman" || name == "docker-compose"
    })?;
    let program = words[at].rsplit(['/', '\\']).next().unwrap_or(words[at]).trim_matches('"').to_ascii_lowercase();
    let mut args: Vec<String> = words[at + 1..].iter().map(|w| w.to_string()).collect();
    if program.starts_with("docker-compose") {
        args.insert(0, "compose".into());
    }
    let first = args.iter().position(|a| !a.starts_with('-'))?;
    Some((args[first].clone(), args[first + 1..].to_vec()))
}

/// Which step a `Run:` line starts.
fn step_of(text: &str) -> Option<&'static str> {
    let (sub, rest) = subcommand(text)?;
    let has = |w: &str| rest.iter().any(|a| a == w);
    match sub.as_str() {
        "rm" => Some("remove"),
        "pull" => Some("image"),
        "build" => Some("image"),
        "buildx" if has("build") => Some("image"),
        "run" => Some("create"),
        "compose" if has("up") => Some("create"),
        "compose" if has("build") || has("pull") => Some("image"),
        _ => None,
    }
}

fn clip(line: &str) -> String {
    let line = crate::engine::parse::strip_ansi(line);
    let line = line.trim_end();
    if line.chars().count() <= MAX_LINE { line.to_string() } else { line.chars().take(MAX_LINE).collect::<String>() + "…" }
}

impl Tracker {
    pub fn new(plan: Vec<StepInfo>) -> Tracker {
        Tracker { steps: plan.into_iter().map(|info| Track { info, status: None, started_ms: None }).collect(), outcome: None, tail: VecDeque::new() }
    }

    pub fn steps(&self) -> JobEvent {
        JobEvent::Steps { steps: self.steps.iter().map(|t| t.info.clone()).collect() }
    }

    fn set(&mut self, id: &str, status: StepStatus, summary: Option<String>, now_ms: u64, out: &mut Vec<JobEvent>) {
        let Some(track) = self.steps.iter_mut().find(|t| t.info.id == id) else { return };
        if track.status == Some(status) && status != StepStatus::Running {
            return;
        }
        if status == StepStatus::Running {
            track.started_ms.get_or_insert(now_ms);
        }
        let elapsed_ms = (status != StepStatus::Running).then(|| track.started_ms.map(|s| now_ms.saturating_sub(s))).flatten();
        track.status = Some(status);
        out.push(JobEvent::Step { id: id.into(), status, summary, elapsed_ms });
    }

    /// Starts `id`, ending any step before it still running: the CLI works through them in order.
    fn start(&mut self, id: &str, summary: Option<String>, now_ms: u64, out: &mut Vec<JobEvent>) {
        let Some(at) = self.steps.iter().position(|t| t.info.id == id) else { return };
        let earlier: Vec<String> = self.steps[..at].iter().filter(|t| t.status == Some(StepStatus::Running)).map(|t| t.info.id.clone()).collect();
        for done in earlier {
            self.set(&done, StepStatus::Done, None, now_ms, out);
        }
        if self.steps[at].status != Some(StepStatus::Running) || summary.is_some() {
            self.set(id, StepStatus::Running, summary, now_ms, out);
        }
    }

    fn keep(&mut self, line: String, out: &mut Vec<String>) {
        if line.trim().is_empty() {
            return;
        }
        if self.tail.len() == 12 {
            self.tail.pop_front();
        }
        self.tail.push_back(line.clone());
        out.push(line);
    }

    /// One line of the CLI's output: its step events, and the lines worth showing.
    pub fn line(&mut self, raw: &str, now_ms: u64) -> (Vec<JobEvent>, Vec<String>) {
        let (mut events, mut lines) = (Vec::new(), Vec::new());
        let Ok(Value::Object(e)) = serde_json::from_str::<Value>(raw.trim()) else {
            self.keep(clip(raw), &mut lines);
            return (events, lines);
        };
        let text = e.get("text").and_then(Value::as_str).unwrap_or_default();
        let at = e.get("timestamp").and_then(Value::as_u64).unwrap_or(now_ms);
        // 1 is trace and 2 debug: the CLI's own checks, too many to show.
        let shown = e.get("level").and_then(Value::as_u64).is_none_or(|level| level >= 3);
        if let Some(outcome) = e.get("outcome").and_then(Value::as_str) {
            let field = |k: &str| e.get(k).and_then(Value::as_str).map(str::to_string);
            self.outcome = Some(if outcome == "success" {
                Outcome::Success { container_id: field("containerId") }
            } else {
                Outcome::Error {
                    message: field("message").unwrap_or_else(|| "The Dev Container CLI couldn't set up the container.".into()),
                    description: field("description"),
                }
            });
            return (events, lines);
        }
        match e.get("type").and_then(Value::as_str) {
            Some("start") => {
                if let Some(id) = step_of(text) {
                    self.start(id, None, at, &mut events);
                } else if text.contains("initializeCommand") {
                    self.start("initialize", None, at, &mut events);
                }
                if shown {
                    self.keep(clip(text), &mut lines);
                }
            }
            Some("stop") => {
                if let Some(id) = step_of(text).filter(|id| *id == "remove") {
                    self.set(id, StepStatus::Done, None, at, &mut events);
                }
            }
            Some("progress") => {
                let name = e.get("name").and_then(Value::as_str).unwrap_or_default();
                let hook = name.trim_start_matches("Running ").trim_end_matches("...").trim_end_matches('…');
                let id = format!("hook:{hook}");
                let detail = e.get("stepDetail").and_then(Value::as_str).map(str::trim).filter(|d| !d.is_empty()).map(clip);
                match e.get("status").and_then(Value::as_str) {
                    Some("running") => self.start(&id, detail, now_ms, &mut events),
                    Some("succeeded") => self.set(&id, StepStatus::Done, None, now_ms, &mut events),
                    Some("failed") => self.set(&id, StepStatus::Failed, None, now_ms, &mut events),
                    _ => {}
                }
            }
            _ => {
                if text.contains("Running the initializeCommand") {
                    self.start("initialize", None, at, &mut events);
                }
                if shown {
                    for l in text.split('\n') {
                        self.keep(clip(l.trim_end_matches('\r')), &mut lines);
                    }
                }
            }
        }
        (events, lines)
    }

    /// How it ended: steps still running finish, and those that never ran were not needed. A
    /// failure fails the step it was in (or, when none was, the first that hadn't run), and the
    /// steps after it didn't run.
    pub fn finish(&mut self, failed: Option<&str>, now_ms: u64) -> Vec<JobEvent> {
        let mut events = Vec::new();
        let running: Vec<String> = self.steps.iter().filter(|t| t.status == Some(StepStatus::Running)).map(|t| t.info.id.clone()).collect();
        let already = self.steps.iter().any(|t| t.status == Some(StepStatus::Failed));
        let at = match failed {
            Some(_) if !already => running.last().cloned().or_else(|| self.steps.iter().find(|t| t.status.is_none()).map(|t| t.info.id.clone())),
            _ => None,
        };
        for id in &running {
            if Some(id) != at.as_ref() {
                self.set(id, StepStatus::Done, None, now_ms, &mut events);
            }
        }
        if let (Some(at), Some(why)) = (&at, failed) {
            self.set(at, StepStatus::Failed, Some(why.to_string()), now_ms, &mut events);
        }
        let failed_at = self.steps.iter().position(|t| t.status == Some(StepStatus::Failed));
        let waiting: Vec<(usize, String)> = self.steps.iter().enumerate().filter(|(_, t)| t.status.is_none()).map(|(i, t)| (i, t.info.id.clone())).collect();
        for (i, id) in waiting {
            let why = match (failed_at, id.as_str()) {
                (Some(f), _) if i > f => "Didn't run",
                (_, "image") => "Already on the engine",
                _ => "Not needed",
            };
            self.set(&id, StepStatus::Skipped, Some(why.into()), now_ms, &mut events);
        }
        events
    }

    pub fn outcome(&self) -> Option<&Outcome> {
        self.outcome.as_ref()
    }

    /// The last lines it printed, for an error's detail.
    pub fn tail(&self) -> String {
        self.tail.iter().cloned().collect::<Vec<_>>().join("\n")
    }
}

// ───────────── Running it ─────────────

/// What a rebuild is of.
pub struct Target<'a> {
    pub folder: &'a str,
    pub config: &'a str,
    pub has_container: bool,
}

/// `devcontainer up` for a dev container, from scratch: its container replaced, the image built
/// again (without the cache when asked), its lifecycle commands run.
pub fn up_args(cli: &Cli, route: &Route, target: &Target<'_>, no_cache: bool) -> Vec<String> {
    let mut args: Vec<String> =
        ["up", "--workspace-folder", target.folder, "--config", target.config, "--log-format", "json"].iter().map(|s| s.to_string()).collect();
    args.extend(["--docker-path".into(), route.docker.display().to_string()]);
    if target.has_container {
        args.push("--remove-existing-container".into());
    }
    if no_cache {
        args.push("--build-no-cache".into());
    }
    cli.args(args)
}

/// Ends a process and everything it started: the CLI runs docker, which runs builds.
async fn kill_tree(pid: Option<u32>) {
    let Some(pid) = pid else { return };
    let _ = tokio::task::spawn_blocking(move || {
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            let mut kill = std::process::Command::new("taskkill");
            kill.args(["/T", "/F", "/PID", &pid.to_string()])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null());
            kill.creation_flags(0x0800_0000);
            let _ = kill.status();
        }
        #[cfg(unix)]
        {
            // The CLI leads a process group of its own (see `run`), so the whole group goes.
            let _ = std::process::Command::new("kill").args(["-s", "TERM", "--", &format!("-{pid}")]).status();
        }
    })
    .await;
}

/// Runs the CLI for a rebuild, reporting steps and lines through `on_event` in batches. Returns the
/// new container's ID when the CLI says it.
pub async fn run(
    engine: &Backend,
    cli: &Cli,
    route: &Route,
    args: Vec<String>,
    tracker: &mut Tracker,
    token: &CancellationToken,
    on_event: &mut (dyn FnMut(JobEvent) + Send),
) -> EngineResult<Option<String>> {
    use tokio::io::BufReader;

    let _live = crate::streams::live();
    // The CLI makes and removes `engine`'s containers with docker commands of its own.
    let _changing = crate::engine::shared::Changing::of(engine);
    let now = crate::engine::build::now_ms;
    let mut command = crate::engine::cli::command(&cli.program, &args);
    command.envs(route.env.iter().map(|(k, v)| (k.as_str(), v.as_str())));
    command.env("DOCKER_CLI_HINTS", "false");
    #[cfg(unix)]
    command.process_group(0);
    let mut child = command.spawn().map_err(|e| EngineError::Io(format!("Quayside couldn't start the Dev Container CLI: {e}")))?;
    crate::engine::cli::contain(&child);
    let pid = child.id();
    let (Some(stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else {
        kill_tree(pid).await;
        return Err(EngineError::Io("Quayside couldn't read the Dev Container CLI's output.".into()));
    };
    on_event(tracker.steps());
    let mut out = crate::streams::LossyLines::new(BufReader::new(stdout));
    let mut err = crate::streams::LossyLines::new(BufReader::new(stderr));
    let (mut out_done, mut err_done) = (false, false);
    let mut pending: Vec<String> = Vec::new();
    let mut ticker = tokio::time::interval(BATCH);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let feed = |tracker: &mut Tracker, line: &str, pending: &mut Vec<String>, on_event: &mut (dyn FnMut(JobEvent) + Send)| {
        let (events, lines) = tracker.line(line, now());
        if !events.is_empty() && !pending.is_empty() {
            on_event(JobEvent::Log { lines: std::mem::take(pending) });
        }
        for e in events {
            on_event(e);
        }
        pending.extend(lines);
    };
    while !(out_done && err_done) {
        tokio::select! {
            _ = token.cancelled() => {
                kill_tree(pid).await;
                let _ = child.kill().await;
                if !pending.is_empty() {
                    on_event(JobEvent::Log { lines: std::mem::take(&mut pending) });
                }
                for e in tracker.finish(Some("Cancelled"), now()) {
                    on_event(e);
                }
                return Err(EngineError::Cancelled);
            }
            line = out.next_line(), if !out_done => match line {
                Ok(Some(text)) => feed(tracker, &text, &mut pending, on_event),
                _ => out_done = true,
            },
            line = err.next_line(), if !err_done => match line {
                Ok(Some(text)) => feed(tracker, &text, &mut pending, on_event),
                _ => err_done = true,
            },
            _ = ticker.tick() => {
                if !pending.is_empty() {
                    on_event(JobEvent::Log { lines: std::mem::take(&mut pending) });
                }
            }
        }
    }
    if !pending.is_empty() {
        on_event(JobEvent::Log { lines: std::mem::take(&mut pending) });
    }
    let status = tokio::select! {
        _ = token.cancelled() => {
            kill_tree(pid).await;
            let _ = child.kill().await;
            return Err(EngineError::Cancelled);
        }
        status = child.wait() => status?,
    };
    let result = match tracker.outcome().cloned() {
        Some(Outcome::Success { container_id }) if status.success() => Ok(container_id),
        Some(Outcome::Error { message, description }) => {
            let detail = [description.unwrap_or_default(), tracker.tail()].into_iter().filter(|s| !s.trim().is_empty()).collect::<Vec<_>>().join("\n\n");
            Err(EngineError::Command { message, detail: Some(detail).filter(|d| !d.is_empty()) })
        }
        _ => Err(EngineError::Command {
            message: match status.code() {
                Some(code) => format!("The Dev Container CLI exited with code {code}."),
                None => "The Dev Container CLI stopped before it finished.".into(),
            },
            detail: Some(tracker.tail()).filter(|t| !t.is_empty()),
        }),
    };
    let failed = result.as_ref().err().map(|e| match e {
        EngineError::Command { message, .. } => message.clone(),
        other => other.to_string(),
    });
    for e in tracker.finish(failed.as_deref(), now()) {
        on_event(e);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::devcontainers::config::{Lifecycle, LifecycleCommand};

    fn backend(kind: EngineKind, exe: &str, prefix: &[&str]) -> Backend {
        Backend { kind, exe: exe.into(), prefix: prefix.iter().map(|s| s.to_string()).collect() }
    }

    #[test]
    fn the_engines_own_cli_with_the_context_quayside_uses() {
        let none = Reach { api: None, docker_cli: None };
        let r = route(&backend(EngineKind::Docker, r"C:\Program Files\Docker\Docker\resources\bin\docker.exe", &[]), &none).unwrap();
        assert_eq!(
            (r.docker, r.env, r.via.as_str()),
            (PathBuf::from(r"C:\Program Files\Docker\Docker\resources\bin\docker.exe"), vec![], "Docker Engine's docker CLI")
        );
        let r = route(&backend(EngineKind::Docker, "/usr/bin/docker", &["--context", "colima"]), &none).unwrap();
        assert_eq!(r.env, [("DOCKER_CONTEXT".to_string(), "colima".to_string())]);
        let r = route(&backend(EngineKind::Docker, "/usr/bin/docker", &["--host", "unix:///run/user/1000/docker.sock"]), &none).unwrap();
        assert_eq!(r.env, [("DOCKER_HOST".to_string(), "unix:///run/user/1000/docker.sock".to_string())]);
        let r = route(&backend(EngineKind::Podman, "/usr/bin/podman", &[]), &none).unwrap();
        assert_eq!((r.docker, r.via.as_str()), (PathBuf::from("/usr/bin/podman"), "Podman's podman CLI"));
        // Apple's containers go through Quayside's docker CLI once it's set up, and not before.
        let apple =
            route(&backend(EngineKind::Apple, "/Users/dev/Library/Application Support/quayside/tools/docker", &["--host", "unix:///tmp/q/apple.sock"]), &none)
                .unwrap();
        assert_eq!(apple.env, [("DOCKER_HOST".to_string(), "unix:///tmp/q/apple.sock".to_string())]);
        let not_yet = route(&backend(EngineKind::Apple, "/usr/local/bin/container", &[]), &none).unwrap_err();
        assert!(not_yet.contains("isn't set up yet"), "{not_yet}");
        // The Dev Container CLI builds Linux containers, whatever reaches the engine.
        let api = Reach { api: Some("npipe:////./pipe/quayside-docker".into()), docker_cli: Some(r"C:\tools\docker.exe".into()) };
        let windows = route(&backend(EngineKind::WindowsContainers, "docker.exe", &["--host", "npipe:////./pipe/quayside_windows_engine"]), &api).unwrap_err();
        assert!(windows.contains("Linux containers, which Windows containers can't run"), "{windows}");
    }

    #[test]
    fn a_remote_engine_cant_mount_the_folder_from_this_computer() {
        let prefix = ["--host", "npipe:////./pipe/quayside-remote-d3vc0a7a"];
        crate::engine::remote::place(
            &prefix.map(str::to_string),
            crate::engine::remote::RemoteRef { id: "d3vc0a7a".into(), name: "build-box".into(), host: "10.0.0.7".into() },
        );
        let refused = route(&backend(EngineKind::Docker, "docker", &prefix), &Reach { api: None, docker_cli: None });
        crate::engine::remote::unplace("d3vc0a7a");
        let why = refused.unwrap_err();
        assert!(why.contains("folder from this computer") && why.contains("build-box on 10.0.0.7"), "{why}");
    }

    #[test]
    fn wsl_containers_and_docker_in_a_distro_go_through_quaysides_docker_api() {
        let wslc = backend(EngineKind::Wslc, r"C:\Program Files\WSL\wslc.exe", &[]);
        let in_wsl = backend(EngineKind::Docker, r"C:\Windows\System32\wsl.exe", &["-d", "Ubuntu-24.04", "--exec", "docker"]);
        for b in [&wslc, &in_wsl] {
            let off = route(b, &Reach { api: None, docker_cli: Some("docker.exe".into()) }).unwrap_err();
            assert!(off.contains("Docker API, which is off") && off.contains("Settings > Docker API"), "{off}");
            let no_cli = route(b, &Reach { api: Some("npipe:////./pipe/quayside-docker".into()), docker_cli: None }).unwrap_err();
            assert!(no_cli.contains("docker CLI, which isn't on this computer"), "{no_cli}");
            let r = route(b, &Reach { api: Some("npipe:////./pipe/quayside-docker".into()), docker_cli: Some(r"C:\tools\docker.exe".into()) }).unwrap();
            assert_eq!(
                (r.docker, r.env, r.via.as_str()),
                (
                    PathBuf::from(r"C:\tools\docker.exe"),
                    vec![("DOCKER_HOST".to_string(), "npipe:////./pipe/quayside-docker".to_string())],
                    "Quayside's Docker API"
                )
            );
        }
    }

    #[test]
    fn the_up_command() {
        let cli = Cli {
            program: r"C:\Program Files\nodejs\node.exe".into(),
            prefix: vec![r"C:\Users\dev\AppData\Roaming\npm\node_modules\@devcontainers\cli\devcontainer.js".into()],
        };
        let route = Route { docker: r"C:\Program Files\Docker\Docker\resources\bin\docker.exe".into(), env: vec![], via: String::new() };
        let target = Target { folder: r"c:\src\shop", config: r"c:\src\shop\.devcontainer\devcontainer.json", has_container: true };
        assert_eq!(
            up_args(&cli, &route, &target, true),
            [
                r"C:\Users\dev\AppData\Roaming\npm\node_modules\@devcontainers\cli\devcontainer.js",
                "up",
                "--workspace-folder",
                r"c:\src\shop",
                "--config",
                r"c:\src\shop\.devcontainer\devcontainer.json",
                "--log-format",
                "json",
                "--docker-path",
                r"C:\Program Files\Docker\Docker\resources\bin\docker.exe",
                "--remove-existing-container",
                "--build-no-cache"
            ]
        );
        let fresh = Target { has_container: false, ..target };
        assert!(!up_args(&cli, &route, &fresh, false).iter().any(|a| a == "--remove-existing-container" || a == "--build-no-cache"));
    }

    fn config(source: Source, features: usize, hooks: &[&str]) -> DevConfig {
        DevConfig {
            source,
            features: (0..features)
                .map(|i| crate::devcontainers::config::Feature { id: format!("ghcr.io/devcontainers/features/f{i}:1"), options: vec![] })
                .collect(),
            lifecycle: hooks
                .iter()
                .map(|h| Lifecycle {
                    hook: h.to_string(),
                    on_host: *h == "initializeCommand",
                    commands: vec![LifecycleCommand { name: None, command: "true".into() }],
                })
                .collect(),
            ..DevConfig::default()
        }
    }

    #[test]
    fn the_plan_follows_the_config() {
        let ids = |steps: Vec<StepInfo>| steps.into_iter().map(|s| s.id).collect::<Vec<_>>();
        let image = config(
            Source::Image { image: "mcr.microsoft.com/devcontainers/base:bookworm".into() },
            0,
            &["initializeCommand", "postCreateCommand", "postAttachCommand"],
        );
        let steps = plan(Some(&image), true);
        assert_eq!(steps[2].title, "Pull mcr.microsoft.com/devcontainers/base:bookworm");
        assert_eq!(
            ids(steps),
            ["remove", "initialize", "image", "create", "hook:postCreateCommand"],
            "postAttachCommand runs when VS Code attaches, not on up"
        );
        let featured = config(Source::Image { image: "x".into() }, 2, &[]);
        assert_eq!(plan(Some(&featured), false)[0].title, "Build the image with its features");
        let compose = config(Source::Compose { files: vec![], service: Some("app".into()), run_services: vec![] }, 0, &[]);
        assert_eq!(
            plan(Some(&compose), false).iter().map(|s| s.title.as_str()).collect::<Vec<_>>(),
            ["Build and pull the services' images", "Start the services"]
        );
        assert_eq!(ids(plan(None, false)), ["image", "create"]);
    }

    #[test]
    fn docker_commands_by_name_even_from_a_path_with_spaces() {
        assert_eq!(step_of(r#"Run: C:\Program Files\Docker\Docker\resources\bin\docker.exe rm -f 5d2a"#), Some("remove"));
        assert_eq!(step_of("Run: docker buildx build --load --build-context dev_containers_feature_content_source=/tmp -f /tmp/Dockerfile ."), Some("image"));
        assert_eq!(step_of("Run: docker pull mcr.microsoft.com/devcontainers/base:bookworm"), Some("image"));
        assert_eq!(
            step_of(
                "Run: docker run --sig-proxy=false -a STDOUT -a STDERR --mount type=bind,source=/x,target=/workspaces/x -l devcontainer.local_folder=/x alpine"
            ),
            Some("create")
        );
        assert_eq!(step_of("Run: docker compose --project-name shop_devcontainer -f /x/compose.yaml up -d"), Some("create"));
        assert_eq!(step_of("Run: docker-compose -f /x/compose.yaml build"), Some("image"));
        assert_eq!(step_of("Run: podman inspect --type container 5d2a"), None);
        assert_eq!(step_of("Resolving Feature dependencies..."), None);
    }

    /// The CLI's own log, as `devcontainer up --log-format json` writes it on Docker Desktop.
    const RECORDED: &str = include_str!("../../tests/fixtures/devcontainers/up-success.jsonl");

    #[test]
    fn a_recorded_rebuild_reads_as_steps() {
        let image = config(Source::Image { image: "docker.io/library/alpine:3.21".into() }, 0, &["onCreateCommand", "postCreateCommand", "postStartCommand"]);
        let mut tracker = Tracker::new(plan(Some(&image), true));
        let (mut events, mut lines) = (Vec::new(), Vec::new());
        for (i, line) in RECORDED.lines().enumerate() {
            let (e, l) = tracker.line(line, 1_000 + i as u64);
            events.extend(e);
            lines.extend(l);
        }
        events.extend(tracker.finish(None, 99_999));
        let last = |id: &str| {
            events.iter().rev().find_map(|e| match e {
                JobEvent::Step { id: i, status, summary, .. } if i == id => Some((*status, summary.clone())),
                _ => None,
            })
        };
        for id in ["remove", "create", "hook:onCreateCommand", "hook:postCreateCommand", "hook:postStartCommand"] {
            assert_eq!(last(id).map(|l| l.0), Some(StepStatus::Done), "{id}: {events:#?}");
        }
        assert_eq!(last("image"), Some((StepStatus::Skipped, Some("Already on the engine".into()))), "the image was already pulled");
        assert!(matches!(tracker.outcome(), Some(Outcome::Success { container_id: Some(id) }) if id.starts_with("3841572b")));
        assert!(lines.iter().any(|l| l.contains("Running the postCreateCommand")), "{lines:#?}");
        assert!(lines.iter().any(|l| l == "hello from 3841572b9095"), "what the hooks print is kept");
        assert!(!lines.iter().any(|l| l.contains("Run in container")), "the CLI's debug lines are left out");
        assert!(lines.iter().all(|l| !l.contains('\u{1b}')), "no escape codes reach the page");
    }

    #[test]
    fn a_failing_hook_fails_its_step() {
        let image = config(Source::Image { image: "alpine".into() }, 0, &["postCreateCommand", "postStartCommand"]);
        let mut tracker = Tracker::new(plan(Some(&image), false));
        let mut events = Vec::new();
        for line in [
            r#"{"type":"start","level":2,"timestamp":100,"text":"Run: docker run --sig-proxy=false alpine"}"#,
            r#"{"type":"progress","name":"Running postCreateCommand...","status":"running","stepDetail":"npm ci"}"#,
            r#"{"type":"text","level":3,"timestamp":300,"text":"npm ERR! code ENOENT"}"#,
            r#"{"type":"progress","name":"Running postCreateCommand...","status":"failed"}"#,
            r#"{"outcome":"error","message":"postCreateCommand from devcontainer.json failed.","description":"The postCreateCommand in the devcontainer.json failed."}"#,
        ] {
            events.extend(tracker.line(line, 400).0);
        }
        assert!(events.contains(&JobEvent::Step {
            id: "hook:postCreateCommand".into(),
            status: StepStatus::Running,
            summary: Some("npm ci".into()),
            elapsed_ms: None
        }));
        assert!(events.iter().any(|e| matches!(e, JobEvent::Step { id, status: StepStatus::Failed, .. } if id == "hook:postCreateCommand")));
        assert_eq!(
            tracker.outcome(),
            Some(&Outcome::Error {
                message: "postCreateCommand from devcontainer.json failed.".into(),
                description: Some("The postCreateCommand in the devcontainer.json failed.".into())
            })
        );
        assert!(tracker.tail().contains("npm ERR! code ENOENT"));
        let finished = tracker.finish(Some("postCreateCommand from devcontainer.json failed."), 500);
        let said = |id: &str| {
            finished.iter().find_map(|e| match e {
                JobEvent::Step { id: i, status, summary, .. } if i == id => Some((*status, summary.clone())),
                _ => None,
            })
        };
        assert_eq!(said("image"), Some((StepStatus::Skipped, Some("Already on the engine".into()))), "{finished:#?}");
        assert_eq!(said("hook:postStartCommand"), Some((StepStatus::Skipped, Some("Didn't run".into()))));
        assert_eq!(said("hook:postCreateCommand"), None, "it already failed, once");
        let early = Tracker::new(plan(Some(&image), true)).finish(Some("Cannot connect to the Docker daemon."), 1);
        assert!(
            matches!(&early[0], JobEvent::Step { id, status: StepStatus::Failed, .. } if id == "remove"),
            "a failure before any step fails the first: {early:#?}"
        );
    }
}
