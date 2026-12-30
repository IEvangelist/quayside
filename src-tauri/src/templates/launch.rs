//! Launching a template: download its images with progress, start it, and wait until it says it's
//! ready. A launch is a job that can be cancelled. One that fails or is cancelled takes away what it
//! made (the container or app, its new volumes and its secrets) and keeps only the images.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_util::sync::CancellationToken;

use super::{
    catalog::{self, Template},
    newer,
    plan::{self, Taken},
    records::{self, Launch, LaunchKind, LaunchPort, Secrets},
};
use crate::{
    apps,
    engine::{
        ACTION_TIMEOUT, Backend, ObjectType, compose,
        error::{EngineError, EngineResult},
        model::{PullProgress, Support},
        parse::{apply_pull_line, strip_ansi},
    },
    streams::{Signal, stream_lines},
};

/// How often progress goes to the window while an image downloads.
const PROGRESS_EVERY: Duration = Duration::from_millis(100);
/// The most log lines a failure carries.
const LOG_LINES: usize = 30;

/// What someone asked to launch. Everything in it is checked before anything runs.
#[derive(Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Request {
    pub template: String,
    pub name: String,
    /// Host ports by port id; any left out are picked.
    #[serde(default)]
    pub ports: BTreeMap<String, u16>,
    #[serde(default = "yes")]
    pub keep_data: bool,
    /// Publish on every interface instead of 127.0.0.1 only.
    #[serde(default)]
    pub expose: bool,
    /// The person accepted the template's licenses. Agents never set this; see `mcp::tools::templates`.
    #[serde(default)]
    pub accept_licenses: bool,
    /// Values typed in, such as an auth token.
    #[serde(default)]
    pub inputs: BTreeMap<String, String>,
    /// A newer tag of the same kind than the one Quayside tested, for a single-image template.
    #[serde(default)]
    pub tag: Option<String>,
}

fn yes() -> bool {
    true
}

impl Request {
    pub fn new(template: &str, name: &str) -> Request {
        Request {
            template: template.into(),
            name: name.into(),
            ports: BTreeMap::new(),
            keep_data: true,
            expose: false,
            accept_licenses: false,
            inputs: BTreeMap::new(),
            tag: None,
        }
    }
}

/// What a launch reports as it goes.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Event {
    /// Every step it will take, in order, before the first starts.
    Steps {
        steps: Vec<StepInfo>,
    },
    Step {
        id: String,
        status: StepStatus,
        summary: Option<String>,
        elapsed_ms: Option<u64>,
    },
    /// An image's per-layer progress, for the step downloading it.
    Pull {
        step: String,
        progress: PullProgress,
    },
    /// A line from starting a stack.
    Log {
        line: String,
    },
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct StepInfo {
    pub id: String,
    pub title: String,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum StepStatus {
    Running,
    Done,
    /// Finished, with something to say: it's running but didn't report ready in time.
    Warn,
    Failed,
    Skipped,
}

/// Where a launch runs, and what it may use.
pub struct Context<'a> {
    pub backend: &'a Backend,
    pub data_dir: &'a Path,
    pub secrets: &'a dyn Secrets,
    pub token: &'a CancellationToken,
    /// Whether nothing on this computer listens on a port; tests stand in for the real check.
    pub port_free: &'a (dyn Fn(u16, &str) -> bool + Send + Sync),
}

pub struct Outcome {
    pub launch: Launch,
    /// False when it runs but didn't say it was ready within the template's time.
    pub ready: bool,
}

/// What a launch made so far, to take away if it fails.
#[derive(Default)]
struct Made {
    secrets: bool,
    container: Option<String>,
    volumes: Vec<String>,
    app: Option<(PathBuf, compose::Project)>,
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or_default()
}

fn new_id() -> EngineResult<String> {
    let mut bytes = [0u8; 8];
    getrandom::fill(&mut bytes).map_err(|e| EngineError::Io(format!("This computer didn't provide random numbers: {e}")))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// Reports one step's start and end. A step dropped before it ends (an error, or Cancel) reports
/// itself failed.
struct Stepper<'e> {
    events: &'e mut (dyn FnMut(Event) + Send),
    started: Instant,
    id: String,
    ended: bool,
}

impl<'e> Stepper<'e> {
    fn start(events: &'e mut (dyn FnMut(Event) + Send), id: &str) -> Stepper<'e> {
        events(Event::Step { id: id.into(), status: StepStatus::Running, summary: None, elapsed_ms: None });
        Stepper { events, started: Instant::now(), id: id.into(), ended: false }
    }

    fn report(&mut self, status: StepStatus, summary: Option<String>) {
        self.ended = true;
        let elapsed = self.started.elapsed().as_millis() as u64;
        (self.events)(Event::Step { id: self.id.clone(), status, summary, elapsed_ms: Some(elapsed) });
    }

    fn end(mut self, status: StepStatus, summary: Option<String>) {
        self.report(status, summary);
    }
}

impl Drop for Stepper<'_> {
    fn drop(&mut self) {
        if !self.ended {
            self.report(StepStatus::Failed, None);
        }
    }
}

fn skipped(events: &mut (dyn FnMut(Event) + Send), id: &str, summary: String) {
    events(Event::Step { id: id.into(), status: StepStatus::Skipped, summary: Some(summary), elapsed_ms: None });
}

fn check(token: &CancellationToken) -> EngineResult<()> {
    if token.is_cancelled() { Err(EngineError::Cancelled) } else { Ok(()) }
}

/// Launches `request` on `cx.backend`. On success the launch is saved in `templates.json`.
pub async fn launch(cx: &Context<'_>, request: &Request, events: &mut (dyn FnMut(Event) + Send)) -> EngineResult<Outcome> {
    let t = catalog::find(&request.template)?;
    let engine = cx.backend.kind;
    if let Support::Unsupported { reason } = catalog::support(t, engine, catalog::host_arch()) {
        return Err(EngineError::Unsupported(reason));
    }
    if t.accept.is_some() && !request.accept_licenses {
        return Err(EngineError::InvalidInput(format!("Accept {}'s licenses to launch it.", t.name)));
    }
    let image = newer::launch_image(t, request.tag.as_deref())?;
    let taken = Taken::read(cx.backend, cx.data_dir).await?;
    if let Some(problem) = taken.name_problem(t, &request.name) {
        return Err(EngineError::InvalidInput(problem));
    }
    let ports = plan::pick_ports(t, &request.ports, &taken, cx.port_free).map_err(EngineError::InvalidInput)?;
    let values = plan::values(t, &request.inputs)?;
    let secret_ids: Vec<String> = t.values.iter().filter(|v| v.secret).map(|v| v.id.clone()).collect();
    let keep_data = t.is_stack() || (request.keep_data && !t.volumes.is_empty());
    let mut launch = Launch {
        id: new_id()?,
        template: t.id.clone(),
        name: request.name.clone(),
        engine,
        kind: if t.is_stack() { LaunchKind::App } else { LaunchKind::Container },
        container_id: None,
        bind: if request.expose { plan::EVERY_INTERFACE } else { plan::LOOPBACK }.into(),
        ports,
        volumes: if keep_data { plan::volume_names(t, &request.name) } else { Vec::new() },
        values: values.iter().filter(|(k, _)| !secret_ids.contains(k)).map(|(k, v)| (k.clone(), v.clone())).collect(),
        secrets: secret_ids.clone(),
        created_ms: now_ms(),
        file: None,
    };
    let secret_values: BTreeMap<String, String> = values.iter().filter(|(k, _)| secret_ids.contains(k)).map(|(k, v)| (k.clone(), v.clone())).collect();

    let mut made = Made::default();
    let ran = if t.is_stack() {
        run_stack(cx, t, &values, &secret_values, &mut launch, &mut made, events).await
    } else {
        run_container(cx, t, image.unwrap_or_default(), &values, &secret_values, keep_data, &mut launch, &mut made, events).await
    };
    let saved = ran.and_then(|ready| {
        records::update(cx.data_dir, |saved| {
            saved.launches.retain(|l| l.id != launch.id);
            saved.launches.push(launch.clone());
            if t.accept.is_some() {
                saved.accepted.entry(t.id.clone()).or_insert(launch.created_ms);
            }
        })?;
        Ok(ready)
    });
    match saved {
        Ok(ready) => {
            crate::telemetry::event(
                crate::telemetry::Level::Info,
                "template.launched",
                format_args!("Launched {} as {}", t.id, launch.name),
                &[("template.id", t.id.clone()), ("quayside.engine", engine.display_name().into())],
            );
            Ok(Outcome { launch, ready })
        }
        Err(e) => {
            undo(cx, &made, &launch).await;
            Err(scrub(e, &secret_values))
        }
    }
}

/// An error with the launch's secrets taken out of it, should a container have printed one.
fn scrub(e: EngineError, secrets: &BTreeMap<String, String>) -> EngineError {
    let clean = |text: &str| {
        let mut out = crate::ai::redact::redact(text).text;
        for value in secrets.values().filter(|v| v.len() >= 6) {
            out = out.replace(value.as_str(), "[redacted]");
        }
        out
    };
    match e {
        EngineError::Command { message, detail } => EngineError::Command { message: clean(&message), detail: detail.map(|d| clean(&d)) },
        other => other,
    }
}

/// Takes away what a failed or cancelled launch made. Images stay, so trying again is quicker.
async fn undo(cx: &Context<'_>, made: &Made, launch: &Launch) {
    if let Some(id) = &made.container {
        let _ = cx.backend.remove(ObjectType::Container, id, true).await;
    }
    for volume in &made.volumes {
        let _ = cx.backend.remove(ObjectType::Volume, volume, false).await;
    }
    if let Some((dir, project)) = &made.app {
        let mut quiet = |_: String| {};
        let _ = apps::down(cx.backend, &launch.name, Some(project), true, &CancellationToken::new(), &mut quiet).await;
        apps::forget(cx.data_dir, launch.engine, &launch.name);
        let _ = std::fs::remove_dir_all(dir);
    }
    if made.secrets {
        let _ = cx.secrets.forget(&launch.id);
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_container(
    cx: &Context<'_>,
    t: &Template,
    image: String,
    values: &BTreeMap<String, String>,
    secret_values: &BTreeMap<String, String>,
    keep_data: bool,
    launch: &mut Launch,
    made: &mut Made,
    events: &mut (dyn FnMut(Event) + Send),
) -> EngineResult<bool> {
    let present = cx.backend.inspect(ObjectType::Image, &image).await.is_ok();
    let mut steps = vec![StepInfo { id: "pull".into(), title: format!("Download {}", catalog::display_image(&image)) }];
    if keep_data {
        let title = match launch.volumes.as_slice() {
            [one] => format!("Create the volume {one}"),
            many => format!("Create the volumes {}", many.join(", ")),
        };
        steps.push(StepInfo { id: "volumes".into(), title });
    }
    steps.push(StepInfo { id: "start".into(), title: format!("Start {}", launch.name) });
    steps.push(StepInfo { id: "ready".into(), title: format!("Wait until {} is ready", launch.name) });
    events(Event::Steps { steps });

    if !secret_values.is_empty() {
        cx.secrets.write(&launch.id, secret_values)?;
        made.secrets = true;
    }
    if present {
        skipped(events, "pull", format!("Already on {}", cx.backend.kind.display_name()));
    } else {
        let step = Stepper::start(events, "pull");
        pull(cx, &image, "pull", step.events).await?;
        step.end(StepStatus::Done, None);
    }
    check(cx.token)?;

    if keep_data {
        let step = Stepper::start(events, "volumes");
        for volume in &launch.volumes {
            create_volume(cx.backend, t, &launch.id, volume).await?;
            made.volumes.push(volume.clone());
        }
        step.end(StepStatus::Done, None);
    }
    check(cx.token)?;

    let step = Stepper::start(events, "start");
    let mut spec = plan::run_spec(t, &launch.name, &launch.id, values, &launch.ports, &launch.bind, keep_data)?;
    spec.image = image;
    // The proxy and certificates Settings > Network gives new containers.
    crate::engine::proxy::containers::add_to_spec(&mut spec, cx.backend, &[]).await;
    let id = cx.backend.run_container(&spec).await?;
    made.container = Some(id.clone());
    launch.container_id = Some(id.clone());
    let published = launch.ports.iter().map(|p| format!("{}:{}", launch.bind, p.host)).collect::<Vec<_>>().join(", ");
    step.end(StepStatus::Done, Some(format!("Published on {published}")));

    let step = Stepper::start(events, "ready");
    let probe = probe_for(t, launch);
    let ready = wait_ready(cx, &[id], probe.as_ref(), false, Duration::from_secs(t.ready_timeout())).await?;
    finish_ready(step, ready, t);
    Ok(ready)
}

async fn run_stack(
    cx: &Context<'_>,
    t: &Template,
    values: &BTreeMap<String, String>,
    secret_values: &BTreeMap<String, String>,
    launch: &mut Launch,
    made: &mut Made,
    events: &mut (dyn FnMut(Event) + Send),
) -> EngineResult<bool> {
    let images = t.images();
    let mut present = Vec::new();
    for image in &images {
        present.push(cx.backend.inspect(ObjectType::Image, image).await.is_ok());
    }
    let mut steps: Vec<StepInfo> = images
        .iter()
        .enumerate()
        .map(|(i, image)| StepInfo { id: format!("pull-{i}"), title: format!("Download {}", catalog::display_image(image)) })
        .collect();
    steps.push(StepInfo { id: "files".into(), title: format!("Write {}'s Compose file", launch.name) });
    steps.push(StepInfo { id: "start".into(), title: format!("Start the app {}", launch.name) });
    steps.push(StepInfo { id: "ready".into(), title: format!("Wait until {} is ready", launch.name) });
    events(Event::Steps { steps });

    if !secret_values.is_empty() {
        cx.secrets.write(&launch.id, secret_values)?;
        made.secrets = true;
    }
    for (i, image) in images.iter().enumerate() {
        let id = format!("pull-{i}");
        if present[i] {
            skipped(events, &id, format!("Already on {}", cx.backend.kind.display_name()));
            continue;
        }
        let step = Stepper::start(events, &id);
        pull(cx, image, &id, step.events).await?;
        step.end(StepStatus::Done, None);
        check(cx.token)?;
    }

    let step = Stepper::start(events, "files");
    let files = plan::stack_files(t, &launch.name, values, &launch.ports, &launch.bind)?;
    let dir = records::launch_dir(cx.data_dir, &launch.id);
    let file = dir.join("compose.yaml");
    let written = (|| {
        std::fs::create_dir_all(&dir)?;
        crate::persist::write_atomic(&file, files.compose.as_bytes())?;
        crate::persist::write_atomic(&dir.join(".env"), files.env.as_bytes())
    })();
    if let Err(e) = written {
        let _ = std::fs::remove_dir_all(&dir);
        return Err(EngineError::Io(format!("Quayside couldn't write the app's Compose file: {e}")));
    }
    // Read with the secrets in hand: they reach later reads through the credential store.
    let project = match compose::parse(&files.compose, &file, &dir, &files.variables) {
        Ok(project) => project,
        Err(e) => {
            let _ = std::fs::remove_dir_all(&dir);
            return Err(e);
        }
    };
    made.app = Some((dir, project.clone()));
    launch.file = Some(file.to_string_lossy().into_owned());
    apps::remember(cx.data_dir, cx.backend.kind, &project);
    step.end(StepStatus::Done, Some(file.display().to_string()));

    let step = Stepper::start(events, "start");
    {
        let sink = &mut *step.events;
        let mut log = |line: String| sink(Event::Log { line });
        apps::up(cx.backend, &project, false, cx.token, &mut log).await?;
    }
    step.end(StepStatus::Done, Some(format!("{} services", project.services.len())));

    let step = Stepper::start(events, "ready");
    let containers: Vec<String> = project.services.iter().map(|s| project.container_name(s)).collect();
    let probe = probe_for(t, launch);
    let ready = wait_ready(cx, &containers, probe.as_ref(), true, Duration::from_secs(t.ready_timeout())).await?;
    finish_ready(step, ready, t);
    Ok(ready)
}

fn finish_ready(step: Stepper<'_>, ready: bool, t: &Template) {
    if ready {
        step.end(StepStatus::Done, None);
    } else {
        let minutes = t.ready_timeout().div_ceil(60);
        step.end(StepStatus::Warn, Some(format!("It's running, but didn't say it was ready within {minutes} minutes. Its logs say how it's getting on.")));
    }
}

async fn create_volume(backend: &Backend, t: &Template, launch: &str, name: &str) -> EngineResult<()> {
    let mut args = vec!["volume".to_string(), "create".to_string()];
    for label in plan::labels(t, launch) {
        args.extend(["--label".to_string(), format!("{}={}", label.key, label.value)]);
    }
    args.push(crate::engine::cli::operand(name, "volume name")?);
    backend.run(args, ACTION_TIMEOUT).await.map(drop)
}

/// Downloads `image` with per-layer progress, at most every 100 ms.
async fn pull(cx: &Context<'_>, image: &str, step: &str, events: &mut (dyn FnMut(Event) + Send)) -> EngineResult<()> {
    let args = cx.backend.args_pull(image)?;
    let mut progress = PullProgress::default();
    let mut received = false;
    let mut sent = Instant::now() - PROGRESS_EVERY;
    let mut report = |progress: &PullProgress, force: bool, events: &mut (dyn FnMut(Event) + Send)| {
        if force || sent.elapsed() >= PROGRESS_EVERY {
            sent = Instant::now();
            events(Event::Pull { step: step.into(), progress: progress.clone() });
        }
    };
    // A pseudo-console first: piped engine CLIs hold transfer output until they exit.
    let pty = crate::pty::stream_pty(&cx.backend.exe, &args, cx.token.clone(), |line| {
        received = true;
        if apply_pull_line(&mut progress, &line) {
            report(&progress, false, events);
        }
    })
    .await;
    let result = match pty {
        Err(EngineError::Io(_)) if !received => {
            stream_lines(&cx.backend.exe, &args, cx.token.clone(), |signal| {
                if let Signal::Line { text, .. } = signal
                    && apply_pull_line(&mut progress, &text)
                {
                    report(&progress, false, events);
                }
            })
            .await
        }
        other => other,
    };
    report(&progress, true, events);
    crate::insights::record_pull(cx.backend.kind, image, &result);
    result?;
    // An image pulled by digest has no tag; give it its own when the engine has none, so the
    // Images page names it. A tag that's already here stays where it points.
    let tagged = image.split('@').next().unwrap_or(image);
    if tagged != image && cx.backend.inspect(ObjectType::Image, tagged).await.is_err() {
        let _ = cx.backend.tag_image(image, tagged).await;
    }
    Ok(())
}

// ───────────── Ready ─────────────

/// How Quayside tells from this computer that a launch answers.
#[derive(Debug, Clone, PartialEq)]
pub enum Probe {
    Tcp(u16),
    Http { port: u16, path: String, any_status: bool },
}

fn probe_for(t: &Template, launch: &Launch) -> Option<Probe> {
    let port = launch.ports.iter().find(|p| p.id == t.ready.port)?.host;
    Some(match &t.ready.path {
        Some(path) => Probe::Http { port, path: path.clone(), any_status: t.ready.any_status },
        None => Probe::Tcp(port),
    })
}

/// Whether `probe` answers on 127.0.0.1. Raw HTTP/1.0, so no proxy setting can get in the way.
pub async fn probe_ok(probe: &Probe) -> bool {
    let (port, request) = match probe {
        Probe::Tcp(port) => (*port, None),
        Probe::Http { port, path, .. } => (*port, Some(format!("GET {path} HTTP/1.0\r\nHost: localhost\r\nConnection: close\r\n\r\n"))),
    };
    let connect = tokio::time::timeout(Duration::from_secs(2), tokio::net::TcpStream::connect((plan::LOOPBACK, port)));
    let Ok(Ok(mut stream)) = connect.await else { return false };
    let Some(request) = request else { return true };
    let exchange = async {
        stream.write_all(request.as_bytes()).await.ok()?;
        let mut head = [0u8; 64];
        let n = stream.read(&mut head).await.ok()?;
        let line = String::from_utf8_lossy(&head[..n]);
        line.split_whitespace().nth(1)?.parse::<u16>().ok()
    };
    match tokio::time::timeout(Duration::from_secs(3), exchange).await {
        Ok(Some(status)) => match probe {
            Probe::Http { any_status: true, .. } => true,
            _ => (200..400).contains(&status),
        },
        _ => false,
    }
}

fn health_status(info: &Json) -> Option<&str> {
    info.pointer("/State/Health/Status").or_else(|| info.pointer("/State/Healthcheck/Status")).and_then(Json::as_str).filter(|s| !s.is_empty())
}

/// Waits until every container in `containers` is ready: healthy when it has a health check, and
/// answering `probe` when it has none (or always, for a stack, whose probe is the part people open).
/// True when ready, false when the time ran out while they were still running. A container that
/// stops or reports unhealthy is an error, with its last log lines.
async fn wait_ready(cx: &Context<'_>, containers: &[String], probe: Option<&Probe>, always_probe: bool, timeout: Duration) -> EngineResult<bool> {
    let deadline = Instant::now() + timeout;
    loop {
        check(cx.token)?;
        let mut waiting = false;
        let mut unchecked = false;
        for c in containers {
            let info = cx.backend.inspect(ObjectType::Container, c).await?;
            let name = info.pointer("/Name").and_then(Json::as_str).map(|n| n.trim_start_matches('/').to_string()).unwrap_or_else(|| c.clone());
            let status = info.pointer("/State/Status").and_then(Json::as_str).unwrap_or_default().to_ascii_lowercase();
            if matches!(status.as_str(), "exited" | "dead" | "stopped") {
                let code = info.pointer("/State/ExitCode").and_then(Json::as_i64).unwrap_or_default();
                return Err(EngineError::Command {
                    message: format!("{name} stopped before it was ready (exit code {code})."),
                    detail: logs(cx.backend, c).await,
                });
            }
            match health_status(&info) {
                Some("healthy") => {}
                Some("unhealthy") => {
                    let said = info
                        .pointer("/State/Health/Log")
                        .and_then(Json::as_array)
                        .and_then(|l| l.last())
                        .and_then(|e| e.get("Output"))
                        .and_then(Json::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty());
                    let detail =
                        [said.map(|s| format!("Its health check said: {s}")), logs(cx.backend, c).await].into_iter().flatten().collect::<Vec<_>>().join("\n\n");
                    return Err(EngineError::Command { message: format!("{name} reported unhealthy."), detail: (!detail.is_empty()).then_some(detail) });
                }
                Some(_) => waiting = true,
                None => unchecked = true,
            }
        }
        if !waiting
            && (unchecked || always_probe)
            && let Some(probe) = probe
            && !probe_ok(probe).await
        {
            waiting = true;
        }
        if !waiting {
            return Ok(true);
        }
        if Instant::now() >= deadline {
            return Ok(false);
        }
        tokio::select! {
            _ = cx.token.cancelled() => return Err(EngineError::Cancelled),
            _ = tokio::time::sleep(Duration::from_secs(1)) => {}
        }
    }
}

/// The last lines a container printed, on either stream.
async fn logs(backend: &Backend, container: &str) -> Option<String> {
    let id = crate::engine::cli::operand(container, "container").ok()?;
    let args = backend.argv(vec!["logs".into(), "--tail".into(), LOG_LINES.to_string(), id]);
    let mut lines = Vec::new();
    let read = stream_lines(&backend.exe, &args, CancellationToken::new(), |signal| {
        if let Signal::Line { text, .. } = signal {
            lines.push(strip_ansi(&text).trim_end().to_string());
        }
    });
    let _ = tokio::time::timeout(Duration::from_secs(10), read).await;
    let tail: Vec<String> = lines.into_iter().filter(|l| !l.is_empty()).rev().take(LOG_LINES).collect::<Vec<_>>().into_iter().rev().collect();
    (!tail.is_empty()).then(|| format!("Its last lines:\n{}", tail.join("\n")))
}

// ───────────── Remove ─────────────

/// Removes a launch: its container or app, and its volumes when `delete_data`. Then it forgets the
/// launch and its secrets. Whatever is already gone is skipped.
pub async fn remove(backend: &Backend, data_dir: &Path, secrets: &dyn Secrets, id: &str, delete_data: bool, token: &CancellationToken) -> EngineResult<Launch> {
    let launch = records::load(data_dir)
        .launches
        .into_iter()
        .find(|l| l.id == id)
        .ok_or_else(|| EngineError::InvalidInput("Quayside doesn't know that launch any more. Refresh the Templates page.".into()))?;
    if launch.engine != backend.kind {
        return Err(EngineError::InvalidInput(format!("{} is on {}. Switch to it to remove it.", launch.name, launch.engine.display_name())));
    }
    let missing = |e: &EngineError| {
        let text = format!("{e} {}", e.detail().unwrap_or_default()).to_ascii_lowercase();
        text.contains("no such") || text.contains("not found") || text.contains("does not exist") || text.contains("doesn't exist")
    };
    match launch.kind {
        LaunchKind::Container => {
            let target = launch.container_id.clone().unwrap_or_else(|| launch.name.clone());
            if let Err(e) = backend.remove(ObjectType::Container, &target, true).await
                && !missing(&e)
            {
                return Err(e);
            }
            if delete_data {
                for volume in &launch.volumes {
                    if let Err(e) = backend.remove(ObjectType::Volume, volume, false).await
                        && !missing(&e)
                    {
                        return Err(e);
                    }
                }
            }
        }
        LaunchKind::App => {
            let project = launch.file.as_deref().and_then(|f| compose::load(Path::new(f)).ok());
            let mut quiet = |_: String| {};
            apps::down(backend, &launch.name, project.as_ref(), delete_data, token, &mut quiet).await?;
            apps::forget(data_dir, launch.engine, &launch.name);
            let _ = std::fs::remove_dir_all(records::launch_dir(data_dir, &launch.id));
        }
    }
    let _ = secrets.forget(&launch.id);
    records::update(data_dir, |saved| saved.launches.retain(|l| l.id != launch.id))?;
    Ok(launch)
}

/// The ports a launch publishes, as `127.0.0.1:5432 -> 5432` lines.
pub fn ports_text(ports: &[LaunchPort], bind: &str) -> String {
    ports.iter().map(|p| format!("{bind}:{} -> {}/{}", p.host, p.container, p.protocol)).collect::<Vec<_>>().join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn probes_answer_only_when_something_listens() {
        let listener = tokio::net::TcpListener::bind((plan::LOOPBACK, 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let serve = tokio::spawn(async move {
            for status in ["200 OK", "503 Service Unavailable", "404 Not Found"] {
                let (mut s, _) = listener.accept().await.unwrap();
                let mut buf = [0u8; 256];
                let _ = s.read(&mut buf).await;
                let _ = s.write_all(format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\n\r\n").as_bytes()).await;
            }
        });
        assert!(probe_ok(&Probe::Http { port, path: "/health".into(), any_status: false }).await);
        assert!(!probe_ok(&Probe::Http { port, path: "/health".into(), any_status: false }).await, "503 isn't ready");
        assert!(probe_ok(&Probe::Http { port, path: "/".into(), any_status: true }).await, "any answer will do");
        serve.await.unwrap();
        let closed = std::net::TcpListener::bind((plan::LOOPBACK, 0)).unwrap();
        let free = closed.local_addr().unwrap().port();
        drop(closed);
        assert!(!probe_ok(&Probe::Tcp(free)).await);
    }

    #[test]
    fn errors_lose_the_launchs_secrets() {
        let secrets = BTreeMap::from([("password".to_string(), "Hunter2Hunter2".to_string())]);
        let e = scrub(EngineError::Command { message: "db stopped".into(), detail: Some("FATAL: password Hunter2Hunter2 rejected".into()) }, &secrets);
        assert!(!e.detail().unwrap().contains("Hunter2Hunter2"), "{:?}", e.detail());
    }

    #[test]
    fn requests_from_the_window_are_strict() {
        let ok: Request = serde_json::from_value(serde_json::json!({ "template": "postgres", "name": "pg" })).unwrap();
        assert!(ok.keep_data && !ok.expose && !ok.accept_licenses && ok.tag.is_none());
        let newer: Request = serde_json::from_value(serde_json::json!({ "template": "postgres", "name": "pg", "tag": "19.0-alpine" })).unwrap();
        assert_eq!(newer.tag.as_deref(), Some("19.0-alpine"));
        assert!(serde_json::from_value::<Request>(serde_json::json!({ "template": "postgres", "name": "pg", "image": "evil" })).is_err());
    }

    #[test]
    fn says_where_ports_publish() {
        let ports = [LaunchPort { id: "pg".into(), host: 5433, container: 5432, protocol: "tcp".into() }];
        assert_eq!(ports_text(&ports, "127.0.0.1"), "127.0.0.1:5433 -> 5432/tcp");
    }

    #[test]
    fn a_step_that_stops_early_reports_failed() {
        let mut seen = Vec::new();
        {
            let mut sink = |e: Event| seen.push(e);
            let done = Stepper::start(&mut sink, "pull");
            done.end(StepStatus::Done, None);
            let broken = Stepper::start(&mut sink, "start");
            drop(broken);
        }
        let statuses: Vec<(String, StepStatus)> = seen
            .into_iter()
            .filter_map(|e| match e {
                Event::Step { id, status, .. } => Some((id, status)),
                _ => None,
            })
            .collect();
        assert_eq!(
            statuses,
            [
                ("pull".to_string(), StepStatus::Running),
                ("pull".to_string(), StepStatus::Done),
                ("start".to_string(), StepStatus::Running),
                ("start".to_string(), StepStatus::Failed)
            ]
        );
    }
}
