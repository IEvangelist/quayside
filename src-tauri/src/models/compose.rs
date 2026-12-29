//! Compose's `models:` on any engine. A compose file declares the models its app needs at the top
//! level, and each service names the ones it uses (docs/specs/w3-local-models.md). Docker Compose
//! has Docker Model Runner pull and serve them and gives each service two variables:
//! `<KEY>_URL`, where Model Runner answers, and `<KEY>_MODEL`, the model's name (or the names the
//! long syntax gives).
//!
//! Quayside does the same through Model Runner when the engine has it running. Every other engine
//! gets Ollama in a container of the app's own (`ollama`, or `ollama-models` when the app has a
//! service called that): it joins the networks of the services that use models, keeps what it
//! pulls in one volume every app shares (`quayside-ollama`), and gets the GPUs when the engine
//! gives containers CUDA. Each model is pulled into Ollama under the name Ollama's library uses:
//! `ai/smollm2:360M-Q4_K_M` becomes `smollm2:360m`, a Hugging Face reference stays as it is, and
//! `x-ollama-model` names it when nothing else can.
//!
//! `plan` decides all of that without touching the engine, so golden tests hold what the runner
//! does for the apps in `samples/models`; `prepare` and `Provision::ensure` carry it out.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Mutex,
    time::{Duration, Instant},
};

use serde::Serialize;
use tokio_util::sync::CancellationToken;

use super::{ollama::CliPull, runner};
use crate::{
    engine::{
        Backend,
        compose::{Dependency, Healthcheck, ModelDef, Mount, MountKind, Project, Service, ServiceExtras, ServiceNetwork, ServiceOptions, VolumeDef},
        error::{EngineError, EngineResult},
        gpus::{GpuDriver, Gpus},
        model::EngineKind,
    },
    features::FeatureId,
    locks::LockExt,
    streams::{Signal, stream_lines},
};

/// The image Quayside runs Ollama from, pinned to its index (amd64 and arm64). Tests may run a
/// smaller one (`set_image`).
pub const OLLAMA_IMAGE: &str = "docker.io/ollama/ollama:0.40.26@sha256:668c3d617fb5909328accbb74eb435e2fde5573a6b8227636c6d90fa0abf52b5";
/// The volume Ollama keeps its models in, shared by every app so each model is pulled once.
pub const OLLAMA_VOLUME: &str = "quayside-ollama";
/// Where Ollama keeps them in its container.
const OLLAMA_HOME: &str = "/root/.ollama";
/// Marks the service Quayside adds to an app.
pub const LABEL: &str = "dev.quayside.models";
/// How long Ollama may take to answer in its new container.
const READY: Duration = Duration::from_secs(90);

type Log<'a> = &'a mut (dyn FnMut(String) + Send);

static IMAGE: Mutex<Option<String>> = Mutex::new(None);

/// Runs Ollama from another image, for live tests that can't pull Ollama's own.
#[cfg(test)]
pub fn set_image(image: Option<&str>) {
    *IMAGE.lock_safe() = image.map(str::to_string);
}

fn image() -> String {
    IMAGE.lock_safe().clone().unwrap_or_else(|| OLLAMA_IMAGE.to_string())
}

#[cfg(test)]
static ON: Mutex<Option<bool>> = Mutex::new(None);

/// Has `prepare` take Local models as on or off whatever Labs says, for live tests. `None` asks Labs again.
#[cfg(test)]
pub fn set_on(on: Option<bool>) {
    *ON.lock_safe() = on;
}

fn on() -> bool {
    #[cfg(test)]
    if let Some(on) = *ON.lock_safe() {
        return on;
    }
    crate::features::enabled(FeatureId::LocalModels)
}

/// Who serves an app's models.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Provider {
    /// Docker Model Runner, which the app's containers reach at `endpoint`.
    ModelRunner { endpoint: String },
    /// Ollama in a service Quayside adds to the app.
    Ollama { service: String, image: String, gpus: bool },
}

/// One model, as the app gets it.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Planned {
    pub key: String,
    /// What the file asks for.
    pub model: String,
    /// The name requests use, and Ollama pulls.
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context_size: Option<u64>,
    /// The flags that reach Model Runner's inference engine.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub runtime_flags: Vec<String>,
    pub used_by: Vec<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Plan {
    pub provider: Provider,
    pub models: Vec<Planned>,
    /// The variables each service gets, by service, as Compose names them.
    pub variables: BTreeMap<String, Vec<(String, String)>>,
    /// What's worth saying before the app starts, a sentence each.
    pub notes: Vec<String>,
}

/// The service that runs Ollama: `ollama`, unless the app has one by that name.
pub fn ollama_service_name(project: &Project) -> String {
    let taken = |name: &str| project.services.iter().any(|s| s.name == name) || project.skipped.iter().any(|s| s == name);
    if !taken("ollama") {
        return "ollama".into();
    }
    (1..).map(|n| if n == 1 { "ollama-models".to_string() } else { format!("ollama-models-{n}") }).find(|n| !taken(n)).unwrap_or_default()
}

/// Names Docker Hub's `ai/` namespace and Ollama's library spell differently.
const RENAMED: &[(&str, &str)] = &[
    ("deepseek-r1-distill-llama", "deepseek-r1"),
    ("nomic-embed-text-v1.5", "nomic-embed-text"),
    ("granite-4.0-h-micro", "granite4"),
    ("granite-4.0-h-tiny", "granite4"),
    ("granite-4.0-h-small", "granite4"),
];

/// The name Ollama's library gives a model the file asks for, or why there isn't one.
pub fn ollama_name(def: &ModelDef) -> Result<String, String> {
    if let Some(name) = def.ollama.as_deref() {
        return Ok(name.trim().to_string());
    }
    let model = def.model.trim();
    if let Some(rest) = model.strip_prefix("hf.co/").or_else(|| model.strip_prefix("huggingface.co/")) {
        return Ok(format!("hf.co/{rest}"));
    }
    let bare = model.strip_prefix("docker.io/").or_else(|| model.strip_prefix("index.docker.io/")).unwrap_or(model);
    if let Some(rest) = bare.strip_prefix("ai/") {
        let (name, tag) = match rest.split_once(':') {
            Some((name, tag)) => (name, Some(tag)),
            None => (rest, None),
        };
        let name = RENAMED.iter().find(|(from, _)| *from == name).map_or(name, |(_, to)| to);
        return Ok(match tag.and_then(size_tag) {
            Some(size) => format!("{name}:{size}"),
            None => name.to_string(),
        });
    }
    Err(format!(
        "Ollama's library doesn't have {model}, and without Docker Model Runner Quayside serves the {} model with Ollama. Add x-ollama-model to it with the name Ollama gives the same model.",
        def.key
    ))
}

/// Docker Hub's tag as Ollama's: `360M-Q4_K_M` is `360m` and `1B-Q8_0` is `1b`. Ollama picks its
/// own quantization for the size. Tags without a size (`latest`) leave Ollama's default.
fn size_tag(tag: &str) -> Option<String> {
    let size = tag.split('-').next()?.to_ascii_lowercase();
    let (number, unit) = size.split_at(size.len().checked_sub(1)?);
    let numeric = !number.is_empty() && number.chars().all(|c| c.is_ascii_digit() || c == '.');
    (numeric && matches!(unit, "m" | "b")).then_some(size)
}

/// Who serves the app's models and what each service gets: Model Runner when `runner` says it's
/// running, Ollama in the app otherwise. `cuda` gives Ollama's container the GPUs.
pub fn plan(project: &Project, runner: Option<&runner::Status>, cuda: Option<Option<GpuDriver>>) -> Result<Plan, String> {
    let used_by =
        |key: &str| -> Vec<String> { project.services.iter().filter(|s| s.extras.models.iter().any(|b| b.key == key)).map(|s| s.name.clone()).collect() };
    let mut notes = Vec::new();
    let (provider, endpoint) = match runner.filter(|r| r.running && !r.endpoint.is_empty()) {
        Some(r) => (Provider::ModelRunner { endpoint: r.endpoint.clone() }, r.endpoint.clone()),
        None => {
            let service = ollama_service_name(project);
            let endpoint = format!("http://{service}:11434/v1/");
            (Provider::Ollama { service, image: image(), gpus: cuda.is_some() }, endpoint)
        }
    };
    let mut models = Vec::new();
    let mut problems = Vec::new();
    let mut flagged = Vec::new();
    for def in &project.models {
        let ollama = matches!(provider, Provider::Ollama { .. });
        let name = if ollama {
            match ollama_name(def) {
                Ok(name) => name,
                Err(why) => {
                    problems.push(why);
                    continue;
                }
            }
        } else {
            def.model.clone()
        };
        if ollama && !def.runtime_flags.is_empty() {
            flagged.push(def.key.clone());
        }
        // Worth saying when Ollama's name says more than the reference without its namespace.
        let bare = def.model.trim_start_matches("docker.io/").trim_start_matches("ai/");
        if ollama && def.ollama.is_none() && name != bare && !name.starts_with("hf.co/") {
            notes.push(format!("{} runs as {name} in Ollama.", def.model));
        }
        models.push(Planned {
            key: def.key.clone(),
            model: def.model.clone(),
            name,
            context_size: def.context_size,
            runtime_flags: if ollama { Vec::new() } else { def.runtime_flags.clone() },
            used_by: used_by(&def.key),
        });
    }
    if !problems.is_empty() {
        return Err(problems.join(" "));
    }
    if !flagged.is_empty() {
        let which = match flagged.as_slice() {
            [one] => format!("the {one} model's are"),
            [rest @ .., last] => format!("the {} and {last} models' are", rest.join(", ")),
            [] => String::new(),
        };
        notes.push(format!("Ollama doesn't take Model Runner's runtime_flags, so {which} left out."));
    }
    let mut variables: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
    for service in &project.services {
        for binding in &service.extras.models {
            let Some(model) = models.iter().find(|m| m.key == binding.key) else { continue };
            let (url, name) = binding.variables();
            let vars = variables.entry(service.name.clone()).or_default();
            vars.push((url, endpoint.clone()));
            vars.push((name, model.name.clone()));
            if let Some(mode) = service.extras.network_mode.as_deref().filter(|m| !m.starts_with("service:"))
                && matches!(provider, Provider::Ollama { .. })
            {
                notes.push(format!("{} uses network_mode: {mode}, so it can't reach the app's Ollama by name.", service.name));
            }
        }
    }
    if let Provider::Ollama { service, image, gpus } = &provider {
        let largest = models.iter().filter_map(|m| m.context_size).max();
        if models.iter().filter_map(|m| m.context_size).collect::<BTreeSet<_>>().len() > 1 {
            notes.push(format!("Ollama gives every model the largest context_size, {}.", largest.unwrap_or_default()));
        }
        notes.insert(
            0,
            format!(
                "Docker Model Runner isn't running on this engine, so the {service} service runs Ollama ({}){} and keeps its models in the {OLLAMA_VOLUME} volume.",
                image.split_once('@').map_or(image.as_str(), |(named, _)| named),
                if *gpus { " with the GPUs" } else { "" }
            ),
        );
    }
    Ok(Plan { provider, models, variables, notes })
}

impl Plan {
    /// The project as the runner starts it: each service with its model variables (which win over
    /// the file's, as in Docker Compose), and for Ollama, the service that runs it, which each
    /// service that uses a model starts after.
    pub fn apply(&self, project: &Project, cuda: Option<Option<GpuDriver>>) -> Project {
        let mut p = project.clone();
        for s in &mut p.services {
            for (key, value) in self.variables.get(&s.name).into_iter().flatten() {
                s.environment.retain(|(k, _)| k != key);
                s.environment.push((key.clone(), value.clone()));
            }
        }
        let Provider::Ollama { service, image, .. } = &self.provider else { return p };
        let users: Vec<&Service> = p.services.iter().filter(|s| !s.extras.models.is_empty()).collect();
        let mut networks: Vec<ServiceNetwork> = Vec::new();
        for s in &users {
            let own = s.network_service().and_then(|main| p.service(main)).unwrap_or(s);
            for n in &own.networks {
                if !networks.iter().any(|x| x.key == n.key) {
                    networks.push(ServiceNetwork { key: n.key.clone(), aliases: Vec::new() });
                }
            }
        }
        let mut environment = vec![("OLLAMA_HOST".to_string(), "0.0.0.0:11434".to_string())];
        if let Some(context) = self.models.iter().filter_map(|m| m.context_size).max() {
            environment.push(("OLLAMA_CONTEXT_LENGTH".into(), context.to_string()));
        }
        let ollama = Service {
            name: service.clone(),
            image: Some(image.clone()),
            build: None,
            command: None,
            entrypoint: None,
            environment,
            ports: Vec::new(),
            mounts: vec![Mount { kind: MountKind::Volume, source: Some(OLLAMA_VOLUME.into()), target: OLLAMA_HOME.into(), read_only: false }],
            networks,
            depends_on: Vec::new(),
            restart: None,
            container_name: None,
            hostname: None,
            user: None,
            working_dir: None,
            labels: vec![(LABEL.to_string(), "ollama".to_string())],
            healthcheck: Some(Healthcheck {
                disable: false,
                test: Some("ollama list".into()),
                interval: Some("10s".into()),
                timeout: Some("10s".into()),
                retries: Some(12),
                start_period: Some("10s".into()),
            }),
            cpus: None,
            memory: None,
            extras: ServiceExtras::default(),
            options: ServiceOptions { gpus: if cuda.is_some() { Gpus::All } else { Gpus::None }, gpu_driver: cuda.flatten(), ..Default::default() },
        };
        let users: Vec<String> = users.iter().map(|s| s.name.clone()).collect();
        for s in p.services.iter_mut().filter(|s| users.contains(&s.name)) {
            if !s.depends_on.iter().any(|d| &d.service == service) {
                s.depends_on.push(Dependency { service: service.clone(), condition: "service_started".into() });
            }
        }
        p.services.push(ollama);
        if !p.volumes.iter().any(|v| v.key == OLLAMA_VOLUME) {
            p.volumes.push(VolumeDef { key: OLLAMA_VOLUME.into(), name: OLLAMA_VOLUME.into(), external: true, driver: None, driver_opts: Vec::new() });
        }
        p
    }
}

/// What the runner says while Local models is off and the app declares models anyway.
pub fn off_note(project: &Project) -> String {
    let keys: Vec<&str> = project.models.iter().map(|m| m.key.as_str()).collect();
    format!("Local models is off in Labs, so Quayside doesn't provide this app's models ({}).", keys.join(", "))
}

/// Why `kind` can't serve the app's models, if it can't: without Docker Model Runner they come from
/// Ollama, a Linux image, which Windows containers can't run.
pub fn refusal(kind: EngineKind, project: &Project) -> Option<String> {
    (kind == EngineKind::WindowsContainers).then(|| {
        let keys: Vec<&str> = project.models.iter().map(|m| m.key.as_str()).collect();
        format!(
            "Windows containers can't serve this app's models ({}): Quayside serves them with Ollama, a Linux image. Start the app on a Linux engine.",
            keys.join(", ")
        )
    })
}

// ───────────── Carrying it out ─────────────

static RUNNERS: Mutex<Vec<(String, Instant, Option<runner::Status>)>> = Mutex::new(Vec::new());
/// How long the answer to `docker model status` holds, so Watch's rebuilds don't ask each time.
const RUNNER_KEEP: Duration = Duration::from_secs(60);

/// Docker Model Runner's status through the engine's CLI, as Docker Compose asks it, when it's
/// running. Only Docker Engine has it.
pub async fn runner_status(backend: &Backend) -> Option<runner::Status> {
    if backend.kind != EngineKind::Docker {
        return None;
    }
    let key = backend.remote().map(|r| r.id).unwrap_or_default();
    if let Some((_, _, status)) = RUNNERS.lock_safe().iter().find(|(k, at, _)| *k == key && at.elapsed() < RUNNER_KEEP) {
        return status.clone();
    }
    let out = backend.run(crate::engine::strings(&["model", "status", "--json"]), Duration::from_secs(20)).await.ok();
    let status = out.as_deref().and_then(runner::status).filter(|s| s.running && !s.endpoint.is_empty());
    let mut runners = RUNNERS.lock_safe();
    runners.retain(|(k, _, _)| *k != key);
    runners.push((key, Instant::now(), status.clone()));
    status
}

/// How Ollama's container gets the GPUs, when the engine gives containers CUDA.
async fn cuda(backend: &Backend) -> Option<Option<GpuDriver>> {
    let row = crate::host::gpu::engines::for_backend(backend).await;
    (row.all && row.apis.contains(&crate::host::gpu::engines::GpuApi::Cuda)).then_some(row.driver)
}

/// What `apps::converge` needs to start an app's models: who serves them, and whether what's
/// missing was pulled yet.
pub struct Provision {
    pub plan: Plan,
    ensured: bool,
}

/// Decides who serves the app's models and returns the project with what that takes. Nothing
/// when the app declares no models, or while the Labs flag is off, which the log says.
pub async fn prepare(backend: &Backend, project: &Project, log: Log<'_>) -> EngineResult<Option<(Project, Provision)>> {
    if project.models.is_empty() {
        return Ok(None);
    }
    if !on() {
        log(format!("Note | {}", off_note(project)));
        return Ok(None);
    }
    if let Some(why) = refusal(backend.kind, project) {
        return Err(EngineError::Unsupported(why));
    }
    let runner = runner_status(backend).await;
    let cuda = if runner.is_none() { cuda(backend).await } else { None };
    let plan = plan(project, runner.as_ref(), cuda).map_err(EngineError::InvalidInput)?;
    for note in &plan.notes {
        log(format!("Models | {note}"));
    }
    if matches!(plan.provider, Provider::Ollama { .. }) && !backend.volumes().await?.iter().any(|v| v.name == OLLAMA_VOLUME) {
        let args = crate::engine::strings(&["volume", "create", "--label", &format!("{LABEL}=ollama"), OLLAMA_VOLUME]);
        backend.run(args, crate::engine::ACTION_TIMEOUT).await?;
        log(format!("Volume {OLLAMA_VOLUME} | created"));
    }
    let provided = plan.apply(project, cuda);
    Ok(Some((provided, Provision { plan, ensured: false })))
}

impl Provision {
    /// Pulls the models the provider doesn't have yet, once, before the first service that uses
    /// one starts. With Ollama, that waits for its container to answer.
    pub async fn ensure(&mut self, backend: &Backend, project: &Project, token: &CancellationToken, log: Log<'_>) -> EngineResult<()> {
        if self.ensured {
            return Ok(());
        }
        match &self.plan.provider {
            Provider::ModelRunner { .. } => self.ensure_runner(backend, token, log).await?,
            Provider::Ollama { service, .. } => {
                let container = project
                    .service(service)
                    .map(|s| project.container_name(s))
                    .ok_or_else(|| EngineError::InvalidInput(format!("The {service} service is missing.")))?;
                self.ensure_ollama(backend, &container, token, log).await?;
            }
        }
        self.ensured = true;
        Ok(())
    }

    async fn ensure_runner(&self, backend: &Backend, token: &CancellationToken, log: Log<'_>) -> EngineResult<()> {
        let listed = backend.run(crate::engine::strings(&["model", "ls", "--json"]), Duration::from_secs(60)).await.unwrap_or_default();
        let have: BTreeSet<String> = runner::tags(&listed).into_iter().collect();
        for m in &self.plan.models {
            check(token)?;
            if !have.contains(&runner::normalize(&m.model)) {
                log(format!("{} | pulling {} with Docker Model Runner", m.key, m.model));
                follow(backend, crate::engine::strings(&["model", "pull", &m.model]), token, &m.key, log, &mut |line| vec![line.to_string()])
                    .await
                    .map_err(|e| failed(&m.key, e))?;
            }
            if m.context_size.is_some() || !m.runtime_flags.is_empty() {
                let mut args = crate::engine::strings(&["model", "configure"]);
                if let Some(context) = m.context_size {
                    args.extend(["--context-size".into(), context.to_string()]);
                }
                args.push(m.model.clone());
                if !m.runtime_flags.is_empty() {
                    args.push("--".into());
                    args.extend(m.runtime_flags.iter().cloned());
                }
                backend.run(args, Duration::from_secs(60)).await.map_err(|e| failed(&m.key, e))?;
                log(format!("{} | configured", m.key));
            }
        }
        Ok(())
    }

    async fn ensure_ollama(&self, backend: &Backend, container: &str, token: &CancellationToken, log: Log<'_>) -> EngineResult<()> {
        let list = crate::engine::strings(&["exec", container, "ollama", "list"]);
        let started = Instant::now();
        let listed = loop {
            check(token)?;
            match backend.run(list.clone(), Duration::from_secs(15)).await {
                Ok(out) => break out,
                Err(e) if started.elapsed() > READY => {
                    return Err(EngineError::Command {
                        message: format!("Ollama didn't start answering in {container} within {} seconds.", READY.as_secs()),
                        detail: Some(e.to_string()),
                    });
                }
                Err(_) => tokio::time::sleep(Duration::from_secs(1)).await,
            }
        };
        let have = ollama_list(&listed);
        for m in &self.plan.models {
            check(token)?;
            if have.contains(&with_tag(&m.name)) {
                continue;
            }
            log(format!("{} | pulling {} into Ollama", m.key, m.name));
            let mut cli = CliPull::new();
            let args = crate::engine::strings(&["exec", container, "ollama", "pull", &m.name]);
            follow(backend, args, token, &m.key, log, &mut |line| cli.lines(line)).await.map_err(|e| failed(&m.key, e))?;
        }
        Ok(())
    }
}

fn check(token: &CancellationToken) -> EngineResult<()> {
    if token.is_cancelled() { Err(EngineError::Cancelled) } else { Ok(()) }
}

fn failed(key: &str, e: EngineError) -> EngineError {
    match e {
        EngineError::Command { message, detail } => EngineError::Command { message: format!("The {key} model couldn't be pulled: {message}"), detail },
        other => other,
    }
}

/// Runs an engine command and logs what `keep` makes of each line of its output, the last error
/// line becoming the failure's message.
async fn follow(
    backend: &Backend,
    args: Vec<String>,
    token: &CancellationToken,
    prefix: &str,
    log: Log<'_>,
    keep: &mut (dyn FnMut(&str) -> Vec<String> + Send),
) -> EngineResult<()> {
    let mut last_error = String::new();
    let mut last_progress: Option<Instant> = None;
    let result = stream_lines(&backend.exe, &backend.argv(args), token.clone(), |signal| {
        if let Signal::Line { text, .. } = signal {
            for line in keep(&text) {
                let line = crate::engine::parse::strip_ansi(&line).trim().to_string();
                if line.is_empty() {
                    continue;
                }
                if line.to_ascii_lowercase().contains("error") {
                    last_error = line.clone();
                }
                // Model Runner's CLI redraws its progress many times a second; a line every two is plenty.
                let progress = line.contains('%') || line.contains("MB") || line.contains("GB");
                if progress && last_progress.is_some_and(|at| at.elapsed() < Duration::from_secs(2)) {
                    continue;
                }
                if progress {
                    last_progress = Some(Instant::now());
                }
                log(format!("{prefix} | {line}"));
            }
        }
    })
    .await;
    result.map_err(|e| match e {
        EngineError::Command { message, .. } if !last_error.is_empty() => EngineError::Command { message: last_error.clone(), detail: Some(message) },
        other => other,
    })
}

/// The names `ollama list` prints, each with its tag.
pub(crate) fn ollama_list(out: &str) -> BTreeSet<String> {
    out.lines().skip_while(|l| !l.trim_start().starts_with("NAME")).skip(1).filter_map(|l| l.split_whitespace().next()).map(with_tag).collect()
}

/// A name as Ollama lists it: `llama3.2` is `llama3.2:latest`.
fn with_tag(name: &str) -> String {
    let last = name.rsplit('/').next().unwrap_or(name);
    if last.contains(':') { name.to_string() } else { format!("{name}:latest") }
}

// ───────────── The app model ─────────────

/// Who serves an app's model, as its graph shows it.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum ServedBy {
    ModelRunner,
    /// Ollama, in the app's own service, under `name`.
    Ollama {
        service: String,
        name: Option<String>,
    },
}

/// One model of an app, for its graph and Services.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AppModelInfo {
    pub key: String,
    pub model: String,
    pub used_by: Vec<String>,
    /// None until the app starts with Local models on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub served_by: Option<ServedBy>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context_size: Option<u64>,
}

/// An app's models, with who serves them now: its Ollama service when it has a container, Model
/// Runner when the app runs without one while Local models (`on`) is on.
pub fn app_models(project: &Project, live_services: &[&str], running: bool, on: bool) -> Vec<AppModelInfo> {
    let service = ollama_service_name(project);
    project
        .models
        .iter()
        .map(|def| AppModelInfo {
            key: def.key.clone(),
            model: def.model.clone(),
            used_by: project.services.iter().filter(|s| s.extras.models.iter().any(|b| b.key == def.key)).map(|s| s.name.clone()).collect(),
            served_by: if live_services.contains(&service.as_str()) {
                Some(ServedBy::Ollama { service: service.clone(), name: ollama_name(def).ok() })
            } else if running && on {
                Some(ServedBy::ModelRunner)
            } else {
                None
            },
            context_size: def.context_size,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use serde_json::{Value, json};

    use super::*;
    use crate::engine::compose::{self, Issue};

    fn parse(yaml: &str) -> Project {
        let dir = crate::engine::native(r"C:\src\chat");
        compose::parse(yaml, &Path::new(&dir).join("compose.yaml"), Path::new(&dir), &Default::default()).unwrap()
    }

    fn engine_status() -> runner::Status {
        runner::status(r#"{"running":true,"kind":"Docker Engine","endpoint":"http://172.17.0.1:12434/v1/","endpointHost":"http://127.0.0.1:12434/v1/"}"#)
            .unwrap()
    }

    const BOTH: &str = "
services:
  web:
    image: web
    models:
      - llm
      - embedding-model
  worker:
    image: worker
    environment:
      AI_MODEL_URL: http://localhost:9999/
    models:
      llm:
        endpoint_var: AI_MODEL_URL
        model_var: AI_MODEL_NAME
  plain:
    image: plain
models:
  llm:
    model: ai/smollm2:360M-Q4_K_M
    context_size: 4096
    runtime_flags: [\"--no-prefill-assistant\"]
  embedding-model:
    model: ai/all-minilm
    x-ollama-model: all-minilm:22m
";

    #[test]
    fn windows_containers_refuse_an_apps_models_and_say_why() {
        let p = parse(BOTH);
        let why = refusal(EngineKind::WindowsContainers, &p).unwrap();
        assert!(why.contains("(llm, embedding-model)") && why.contains("Ollama, a Linux image"), "{why}");
        for kind in [EngineKind::Wslc, EngineKind::Docker, EngineKind::Podman, EngineKind::Apple] {
            assert_eq!(refusal(kind, &p), None, "{kind:?}");
        }
    }

    #[test]
    fn models_are_read_in_the_short_and_long_syntax() {
        let p = parse(BOTH);
        assert!(p.warnings.is_empty(), "models is applied now: {:?}", p.warnings);
        let web = p.service("web").unwrap();
        assert_eq!(
            web.extras.models.iter().map(|b| b.variables()).collect::<Vec<_>>(),
            [("LLM_URL".to_string(), "LLM_MODEL".to_string()), ("EMBEDDING_MODEL_URL".to_string(), "EMBEDDING_MODEL_MODEL".to_string())]
        );
        let worker = p.service("worker").unwrap();
        assert_eq!(worker.extras.models[0].variables(), ("AI_MODEL_URL".to_string(), "AI_MODEL_NAME".to_string()));
        let llm = &p.models[0];
        assert_eq!(
            (llm.key.as_str(), llm.model.as_str(), llm.context_size, llm.runtime_flags.clone()),
            ("llm", "ai/smollm2:360M-Q4_K_M", Some(4096), vec!["--no-prefill-assistant".to_string()])
        );
        assert_eq!(p.models[1].ollama.as_deref(), Some("all-minilm:22m"));
    }

    #[test]
    fn an_undefined_model_or_one_without_a_reference_is_explained() {
        let yaml = "services:\n  web:\n    image: web\n    models: [llm, ghost]\nmodels:\n  llm:\n    context_size: 2048\n";
        let dir = crate::engine::native(r"C:\src\chat");
        let (_, issues) = compose::parse_lenient(yaml, &Path::new(&dir).join("compose.yaml"), Path::new(&dir), &Default::default()).unwrap();
        let said: Vec<String> = issues
            .iter()
            .map(|i| match i {
                Issue::Invalid { message, .. } => message.clone(),
                other => format!("{other:?}"),
            })
            .collect();
        assert_eq!(said, ["The llm model doesn't say which model to pull.", "web uses the ghost model, which isn't defined under models:."]);
        assert!(compose::parse(yaml, &Path::new(&dir).join("compose.yaml"), Path::new(&dir), &Default::default()).is_err(), "starting it is refused");
    }

    #[test]
    fn ollama_names_follow_its_library() {
        let def = |model: &str, ollama: Option<&str>| ModelDef {
            key: "llm".into(),
            model: model.into(),
            context_size: None,
            runtime_flags: Vec::new(),
            ollama: ollama.map(str::to_string),
        };
        for (model, name) in [
            ("ai/smollm2:360M-Q4_K_M", "smollm2:360m"),
            ("ai/smollm2", "smollm2"),
            ("docker.io/ai/llama3.2:1B-Q8_0", "llama3.2:1b"),
            ("ai/qwen3:0.6B-Q4_K_M", "qwen3:0.6b"),
            ("ai/all-minilm:latest", "all-minilm"),
            ("ai/deepseek-r1-distill-llama:8B-Q4_K_M", "deepseek-r1:8b"),
            ("ai/gemma3:4B-F16", "gemma3:4b"),
            ("hf.co/bartowski/Llama-3.2-1B-Instruct-GGUF:Q4_K_M", "hf.co/bartowski/Llama-3.2-1B-Instruct-GGUF:Q4_K_M"),
            ("huggingface.co/unsloth/gemma-3-1b-it-GGUF", "hf.co/unsloth/gemma-3-1b-it-GGUF"),
        ] {
            assert_eq!(ollama_name(&def(model, None)).unwrap(), name, "{model}");
        }
        assert_eq!(ollama_name(&def("myorg/custom-model:v2", Some("llama3.2:3b"))).unwrap(), "llama3.2:3b", "x-ollama-model wins");
        let why = ollama_name(&def("myorg/custom-model:v2", None)).unwrap_err();
        assert!(why.contains("x-ollama-model"), "{why}");
    }

    #[test]
    fn model_runner_serves_them_at_its_own_address() {
        let p = parse(BOTH);
        let plan = plan(&p, Some(&engine_status()), None).unwrap();
        assert_eq!(plan.provider, Provider::ModelRunner { endpoint: "http://172.17.0.1:12434/v1/".into() });
        assert_eq!(
            plan.variables["web"],
            [
                ("LLM_URL".to_string(), "http://172.17.0.1:12434/v1/".to_string()),
                ("LLM_MODEL".to_string(), "ai/smollm2:360M-Q4_K_M".to_string()),
                ("EMBEDDING_MODEL_URL".to_string(), "http://172.17.0.1:12434/v1/".to_string()),
                ("EMBEDDING_MODEL_MODEL".to_string(), "ai/all-minilm".to_string()),
            ]
        );
        assert!(!plan.variables.contains_key("plain"));
        assert_eq!(plan.models[0].runtime_flags, ["--no-prefill-assistant"]);
        let applied = plan.apply(&p, None);
        let worker = applied.service("worker").unwrap();
        assert_eq!(
            worker.environment.iter().filter(|(k, _)| k == "AI_MODEL_URL").map(|(_, v)| v.as_str()).collect::<Vec<_>>(),
            ["http://172.17.0.1:12434/v1/"],
            "the model's address wins over the file's, as in Docker Compose"
        );
        assert_eq!(applied.services.len(), 3, "nothing added for Model Runner");
        assert!(plan.notes.is_empty());
    }

    #[test]
    fn without_model_runner_the_app_gets_ollama() {
        let p = parse(BOTH);
        let plan = plan(&p, None, None).unwrap();
        assert_eq!(plan.provider, Provider::Ollama { service: "ollama".into(), image: OLLAMA_IMAGE.into(), gpus: false });
        assert_eq!(
            plan.variables["worker"],
            [("AI_MODEL_URL".to_string(), "http://ollama:11434/v1/".to_string()), ("AI_MODEL_NAME".to_string(), "smollm2:360m".to_string())]
        );
        assert!(plan.notes.iter().any(|n| n.contains("runtime_flags")), "{:?}", plan.notes);
        assert!(plan.notes.iter().any(|n| n == "ai/smollm2:360M-Q4_K_M runs as smollm2:360m in Ollama."), "{:?}", plan.notes);
        let applied = plan.apply(&p, Some(Some(GpuDriver::Nvidia)));
        let ollama = applied.service("ollama").unwrap();
        assert_eq!((ollama.options.gpus.clone(), ollama.options.gpu_driver), (Gpus::All, Some(GpuDriver::Nvidia)));
        assert_eq!(ollama.mounts[0].source.as_deref(), Some(OLLAMA_VOLUME));
        assert!(ollama.environment.contains(&("OLLAMA_CONTEXT_LENGTH".to_string(), "4096".to_string())));
        assert_eq!(ollama.networks.iter().map(|n| n.key.as_str()).collect::<Vec<_>>(), ["default"]);
        for user in ["web", "worker"] {
            assert!(applied.service(user).unwrap().depends_on.iter().any(|d| d.service == "ollama" && d.condition == "service_started"), "{user}");
        }
        assert!(applied.service("plain").unwrap().depends_on.is_empty());
        assert_eq!(applied.volume(OLLAMA_VOLUME).map(|v| v.external), Some(true), "one volume every app shares, never removed with an app");
        assert_eq!(compose::order(&applied).unwrap()[0].name, "ollama");

        let taken = parse("services:\n  ollama:\n    image: mine\n  web:\n    image: web\n    models: [llm]\nmodels:\n  llm:\n    model: ai/smollm2\n");
        assert_eq!(ollama_service_name(&taken), "ollama-models");
        let custom = parse("services:\n  web:\n    image: web\n    models: [llm]\nmodels:\n  llm:\n    model: myorg/model\n");
        assert!(super::plan(&custom, None, None).unwrap_err().contains("x-ollama-model"));
        assert!(super::plan(&custom, Some(&engine_status()), None).is_ok(), "Model Runner pulls any OCI model");
    }

    #[test]
    fn the_graph_says_who_serves_each_model() {
        let p = parse(BOTH);
        let before = app_models(&p, &[], false, true);
        assert_eq!(
            (before[0].key.as_str(), before[0].used_by.clone(), before[0].served_by.clone()),
            ("llm", vec!["web".to_string(), "worker".to_string()], None)
        );
        let ollama = app_models(&p, &["web", "ollama"], true, true);
        assert_eq!(ollama[0].served_by, Some(ServedBy::Ollama { service: "ollama".into(), name: Some("smollm2:360m".into()) }));
        assert_eq!(app_models(&p, &["web"], true, true)[1].served_by, Some(ServedBy::ModelRunner));
        assert_eq!(app_models(&p, &["web"], true, false)[1].served_by, None, "with Local models off, nothing serves them");
    }

    fn samples() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../samples/models")
    }

    fn golden() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden/models")
    }

    /// What the runner starts for each service, without the parts that name this computer's folders.
    fn started(project: &Project) -> Value {
        let mut services = serde_json::Map::new();
        for s in compose::order(project).unwrap() {
            let spec = crate::apps::run_spec(project, s).unwrap();
            let env: serde_json::Map<String, Value> = spec.env.iter().map(|e| (e.key.clone(), json!(e.value))).collect();
            let labels: serde_json::Map<String, Value> =
                spec.labels.iter().filter(|l| !l.key.starts_with("com.docker.compose.")).map(|l| (l.key.clone(), json!(l.value))).collect();
            services.insert(
                s.name.clone(),
                json!({
                    "image": spec.image,
                    "name": spec.name,
                    "env": env,
                    "volumes": spec.volumes.iter().map(|v| format!("{}:{}", v.source, v.target)).collect::<Vec<_>>(),
                    "network": spec.network,
                    "aliases": spec.network_aliases,
                    "labels": labels,
                    "health": spec.health.as_ref().and_then(|h| h.command.clone()),
                    "gpus": format!("{:?}", spec.gpus),
                    "dependsOn": s.depends_on.iter().map(|d| format!("{} ({})", d.service, d.condition)).collect::<Vec<_>>(),
                }),
            );
        }
        Value::Object(services)
    }

    /// `QUAYSIDE_GOLDEN=update` writes the golden files again from what the runner plans now.
    #[test]
    fn the_samples_plans_match_the_golden_files() {
        let update = std::env::var("QUAYSIDE_GOLDEN").is_ok_and(|v| v == "update");
        let mut stale = Vec::new();
        let mut checked = 0;
        for entry in std::fs::read_dir(samples()).unwrap() {
            let dir = entry.unwrap().path();
            let file = dir.join("compose.yaml");
            if !file.exists() {
                continue;
            }
            let name = dir.file_name().unwrap().to_string_lossy().into_owned();
            let source = std::fs::read_to_string(&file).unwrap();
            let project = compose::parse(&source, &file, &dir, &Default::default()).unwrap();
            for (label, runner, cuda) in
                [("model-runner", Some(engine_status()), None), ("ollama", None, None), ("ollama-gpu", None, Some(Some(GpuDriver::Nvidia)))]
            {
                let plan = plan(&project, runner.as_ref(), cuda).unwrap();
                let applied = plan.apply(&project, cuda);
                let now = serde_json::to_string_pretty(&json!({ "plan": plan, "services": started(&applied) })).unwrap() + "\n";
                let path = golden().join(&name).join(format!("{label}.json"));
                if update {
                    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                    std::fs::write(&path, &now).unwrap();
                } else if std::fs::read_to_string(&path).map(|s| s.replace("\r\n", "\n")).ok().as_deref() != Some(now.as_str()) {
                    stale.push(format!("{name}/{label}.json:\n{now}"));
                }
                checked += 1;
            }
        }
        assert!(checked >= 6, "every sample, three ways");
        assert!(stale.is_empty(), "plans differ from tests/golden/models (QUAYSIDE_GOLDEN=update writes them):\n\n{}", stale.join("\n\n"));
    }
}
