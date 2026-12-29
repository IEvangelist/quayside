//! Image builds: argument building and a parser that turns WSLc, BuildKit (`--progress plain`)
//! and Podman output into the same step-by-step progress.

use serde::{Deserialize, Serialize};

use super::{
    Backend,
    cli::operand,
    error::{EngineError, EngineResult},
    model::{EngineKind, Support},
};

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildSpec {
    pub context: String,
    pub dockerfile: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub build_args: Vec<super::EnvVar>,
    pub target: Option<String>,
    #[serde(default)]
    pub no_cache: bool,
    #[serde(default)]
    pub pull: bool,
    /// Files the build reads as secrets (`RUN --mount=type=secret,id=…`). Only their paths are
    /// kept, never what's in them.
    #[serde(default)]
    pub secrets: Vec<BuildSecret>,
    /// The platform to build for, like `linux/arm64`; the engine's own when empty.
    #[serde(default)]
    pub platform: Option<String>,
    /// The BuildKit builder to build with (`--builder`); the one `docker buildx` uses when empty.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub builder: Option<String>,
    /// Where to read cached steps from before building.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cache_from: Vec<CacheOption>,
    /// Where to save the build's cache afterwards.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_to: Option<CacheOption>,
}

/// Where a build cache lives.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum CacheKind {
    /// A folder on this PC.
    Local,
    /// An image reference in a registry.
    Registry,
    /// Inside the image the build makes, for later builds to read through its reference.
    Inline,
}

/// A build cache to read from or save to.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CacheOption {
    pub kind: CacheKind,
    /// The folder for a local cache, the image reference for a registry one; empty for inline.
    #[serde(default)]
    pub location: String,
    /// For a cache Quayside saves: every stage's steps (`mode=max`), not only the final image's.
    #[serde(default)]
    pub all_stages: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct BuildSecret {
    pub id: String,
    /// The file holding the secret, on this PC.
    pub file: String,
}

/// Whether builds can read secrets on this engine.
pub fn secrets_support(kind: EngineKind) -> Support {
    match kind {
        EngineKind::Wslc | EngineKind::Docker => Support::Available,
        // Podman's Windows client writes the secret to a temp path it joins with the wrong
        // separator, so every `--secret` fails (podman-container-tools/podman#29223).
        EngineKind::Podman => Support::Unsupported {
            reason: "Podman on Windows can't pass build secrets yet; its client fails on any --secret (podman-container-tools/podman#29223). Use Docker Engine or WSL Containers for builds that need one.".into(),
        },
        EngineKind::Apple => Support::Unsupported { reason: "Docker's build API has no secrets, so Quayside can't pass them to Apple's builder yet.".into() },
        EngineKind::WindowsContainers => Support::Unsupported { reason: super::windows::CLASSIC_BUILDER.into() },
    }
}

/// Whether builds can target another platform on this engine.
pub fn platforms_support(kind: EngineKind) -> Support {
    match kind {
        EngineKind::Docker | EngineKind::Podman | EngineKind::Apple => Support::Available,
        EngineKind::Wslc => Support::Unsupported { reason: "WSL Containers builds for this PC's platform only; its build has no --platform.".into() },
        EngineKind::WindowsContainers => Support::Unsupported { reason: super::windows::CLASSIC_BUILDER.into() },
    }
}

/// Whether builds on this engine can read or save a cache of this kind.
pub fn cache_kind_support(kind: EngineKind, cache: CacheKind) -> Support {
    match (kind, cache) {
        (EngineKind::Docker, _) | (EngineKind::Podman, CacheKind::Registry) => Support::Available,
        (EngineKind::Podman, CacheKind::Local) => {
            Support::Unsupported { reason: "Podman keeps a build cache in a registry repository, not in a folder.".into() }
        }
        (EngineKind::Podman, CacheKind::Inline) => {
            Support::Unsupported { reason: "Podman can't write a cache into the image; it pushes cached steps to a registry repository instead.".into() }
        }
        (EngineKind::Wslc, _) => {
            Support::Unsupported { reason: "WSL Containers' build has no cache options. Use Docker Engine to read or save a build cache.".into() }
        }
        (EngineKind::Apple, _) => Support::Unsupported { reason: "Apple's builder takes no cache options from Quayside yet.".into() },
        (EngineKind::WindowsContainers, _) => Support::Unsupported { reason: super::windows::CLASSIC_BUILDER.into() },
    }
}

/// An image reference for a registry cache: no spaces, and nothing BuildKit's comma-separated
/// options would split.
fn cache_reference(reference: &str) -> EngineResult<String> {
    let r = operand(reference, "cache reference")?;
    if r.len() > 255 || !r.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '/' | ':' | '@')) {
        return Err(EngineError::InvalidInput(format!("“{r}” isn't an image reference. Use the form registry.example.com/team/app-cache:latest.")));
    }
    Ok(r)
}

/// Buildah takes a repository for its cache and tags each cached step in it itself.
fn podman_cache_repository(reference: &str) -> EngineResult<String> {
    let r = cache_reference(reference)?;
    let last = r.rsplit('/').next().unwrap_or(&r);
    if r.contains('@') || (r.contains('/') && last.contains(':')) {
        return Err(EngineError::InvalidInput("Podman takes a repository without a tag, such as quay.io/you/app-cache.".into()));
    }
    Ok(r)
}

/// A folder for a local cache: absolute, without the commas and quotes that would split
/// BuildKit's options. Reading needs a folder a cache was saved to; saving needs somewhere to put it.
fn cache_folder(location: &str, saving: bool) -> EngineResult<String> {
    let folder = operand(location, "cache folder")?;
    let path = std::path::Path::new(&folder);
    if !path.is_absolute() || folder.contains([',', '"']) {
        return Err(EngineError::InvalidInput("Choose a cache folder by its full path, without commas or quotes.".into()));
    }
    if !saving && !path.is_dir() {
        return Err(EngineError::InvalidInput(format!("There's no cache in {folder} yet. Save one there first, or choose another folder.")));
    }
    if saving && !path.is_dir() && !path.parent().is_some_and(std::path::Path::is_dir) {
        return Err(EngineError::InvalidInput(format!("Quayside can't make {folder}: the folder it goes in doesn't exist.")));
    }
    Ok(folder)
}

/// `linux/arm64` or `linux/arm/v7`: lowercase letters, digits and underscores in two or three parts.
fn valid_platform(platform: &str) -> bool {
    let parts: Vec<&str> = platform.split('/').collect();
    (2..=3).contains(&parts.len()) && parts.iter().all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'))
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum StepStatus {
    Running,
    Done,
    Cached,
    Failed,
    /// Stopped before it finished: the build was cancelled, or Bake stopped it when another target failed.
    Cancelled,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct BuildStep {
    /// The Dockerfile stage, in a multi-stage build: its name, or `stage-N` (from 0) when it has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<String>,
    pub index: u32,
    pub total: u32,
    pub instruction: String,
    pub status: StepStatus,
    /// The most recent lines this step printed.
    pub output: Vec<String>,
    /// Wall-clock times (Unix ms) the step started and settled.
    #[serde(default)]
    pub started_ms: Option<u64>,
    #[serde(default)]
    pub finished_ms: Option<u64>,
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

impl BuildStep {
    /// Moves a step to its final status, stamping when it got there.
    fn settle(&mut self, status: StepStatus) {
        if self.status == StepStatus::Running && status != StepStatus::Running {
            self.finished_ms = Some(now_ms());
        }
        self.status = status;
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct BuildProgress {
    pub steps: Vec<BuildStep>,
    pub exporting: bool,
    pub error: Option<String>,
    /// Stages in the order they first appeared, which orders the steps.
    #[serde(skip)]
    stages: Vec<Option<String>>,
    /// Podman's numbered stages, named by their `FROM … AS name`.
    #[serde(skip)]
    stage_names: Vec<(u32, String)>,
}

const STEP_OUTPUT_LINES: usize = 6;

/// `process "/bin/sh -c make" did not complete successfully: exit code: 2` → a sentence.
pub(crate) fn plain_failure(message: &str) -> String {
    let message = message.trim_start_matches("failed to solve:").trim();
    if let Some(rest) = message.split("process \"").nth(1) && let Some((command, tail)) = rest.split_once("\" did not complete successfully") {
        let command = command.trim_start_matches("/bin/sh -c ").trim().replace("\\\"", "\"");
        let code = tail.rsplit(':').next().map(str::trim).filter(|c| c.chars().all(|ch| ch.is_ascii_digit()) && !c.is_empty());
        return match code {
            Some(code) => format!("The command \"{command}\" failed with exit code {code}."),
            None => format!("The command \"{command}\" failed."),
        };
    }
    message.to_string()
}

/// `[2/3] RUN echo`, `[base 2/3] RUN echo` or `2/3: RUN echo` → (stage, 2, 3, "RUN echo").
pub(crate) fn step_header(s: &str) -> Option<(Option<String>, u32, u32, String)> {
    let s = s.trim_start();
    let (counter, rest) = if let Some(r) = s.strip_prefix('[') { r.split_once(']')? } else { s.split_once(':')? };
    let counter = counter.trim();
    let (stage, counter) = match counter.rsplit_once(' ') {
        Some((stage, counter)) => (Some(stage.trim().to_string()), counter),
        None => (None, counter),
    };
    let (i, n) = counter.split_once('/')?;
    Some((stage, i.trim().parse().ok()?, n.trim().parse().ok()?, rest.trim().to_string()))
}

/// Podman's stage counter on a multi-stage build's lines: `[2/3] STEP 1/2: …` → (2, "STEP 1/2: …").
fn podman_stage(line: &str) -> Option<(u32, &str)> {
    let (counter, rest) = line.strip_prefix('[')?.split_once("] ")?;
    let (k, n) = counter.split_once('/')?;
    n.parse::<u32>().ok()?;
    (rest.starts_with("STEP ") || rest.starts_with("COMMIT")).then_some((k.parse().ok()?, rest))
}

impl BuildProgress {
    fn current(&mut self) -> Option<&mut BuildStep> {
        self.steps.iter_mut().rev().find(|s| s.status == StepStatus::Running)
    }

    pub(crate) fn start(&mut self, stage: Option<String>, index: u32, total: u32, instruction: String) {
        for step in self.steps.iter_mut().filter(|s| s.status == StepStatus::Running && (s.stage != stage || s.index != index)) {
            step.settle(StepStatus::Done);
        }
        self.begin(stage, index, total, instruction);
    }

    /// Starts a step, or names it again, leaving other running steps alone: in BuildKit's plain
    /// output every step reports its own end, and stages run side by side.
    pub(crate) fn begin(&mut self, stage: Option<String>, index: u32, total: u32, instruction: String) {
        if !self.stages.contains(&stage) {
            self.stages.push(stage.clone());
        }
        match self.steps.iter_mut().find(|s| s.stage == stage && s.index == index) {
            Some(step) => {
                if !instruction.is_empty() && !instruction.eq_ignore_ascii_case("CACHED") {
                    step.instruction = instruction;
                }
            }
            None => self.steps.push(BuildStep {
                stage,
                index,
                total,
                instruction,
                status: StepStatus::Running,
                output: Vec::new(),
                started_ms: Some(now_ms()),
                finished_ms: None,
            }),
        }
        let stages = &self.stages;
        self.steps.sort_by_key(|s| (stages.iter().position(|x| *x == s.stage), s.index));
    }

    pub(crate) fn set(&mut self, stage: &Option<String>, index: u32, status: StepStatus) {
        if let Some(step) = self.steps.iter_mut().find(|s| s.stage == *stage && s.index == index) {
            step.settle(status);
        }
    }

    /// Adds a line of output to one step, for output that says which step it belongs to.
    pub(crate) fn step_output(&mut self, stage: &Option<String>, index: u32, text: &str) {
        let text = text.trim_end();
        if text.is_empty() {
            return;
        }
        if let Some(step) = self.steps.iter_mut().find(|s| s.stage == *stage && s.index == index) {
            step.output.push(text.to_string());
            let excess = step.output.len().saturating_sub(STEP_OUTPUT_LINES);
            step.output.drain(..excess);
        }
    }

    /// One step failed; the build's error is the first failure's.
    pub(crate) fn fail_step(&mut self, stage: &Option<String>, index: u32, message: &str) {
        self.set(stage, index, StepStatus::Failed);
        if self.error.is_none() {
            self.error = Some(plain_failure(message.trim()));
        }
    }

    /// The build failed. A step that failed already is the one at fault, so the steps still
    /// running stopped with it; otherwise they're what failed.
    pub(crate) fn fail_build(&mut self, message: &str) {
        let blamed = self.steps.iter().any(|s| s.status == StepStatus::Failed);
        self.finish_running(if blamed { StepStatus::Cancelled } else { StepStatus::Failed });
        if self.error.is_none() {
            self.error = Some(plain_failure(message.trim()));
        }
    }

    /// The build is saving its result: every running step is done.
    pub(crate) fn start_exporting(&mut self) {
        self.finish_running(StepStatus::Done);
        self.exporting = true;
    }

    /// The build stopped before it finished: steps still running never will.
    pub(crate) fn cancel_running(&mut self) {
        self.finish_running(StepStatus::Cancelled);
        self.exporting = false;
    }

    fn output(&mut self, text: &str) {
        let text = text.trim_end();
        if text.is_empty() {
            return;
        }
        if let Some(step) = self.current() {
            step.output.push(text.to_string());
            let excess = step.output.len().saturating_sub(STEP_OUTPUT_LINES);
            step.output.drain(..excess);
        }
    }

    fn finish_running(&mut self, status: StepStatus) {
        for step in self.steps.iter_mut().filter(|s| s.status == StepStatus::Running) {
            step.settle(status);
        }
    }

    pub(crate) fn fail(&mut self, message: &str) {
        self.finish_running(StepStatus::Failed);
        if self.error.is_none() {
            self.error = Some(plain_failure(message.trim()));
        }
    }

    /// Applies one line of build output; returns whether the visible progress changed.
    pub fn apply(&mut self, raw: &str) -> bool {
        let line = super::parse::strip_ansi(raw);
        let line = line.trim_end();
        let trimmed = line.trim();
        if trimmed.is_empty() {
            return false;
        }

        // BuildKit plain progress: `#7 [2/3] RUN …`, `#7 0.215 output`, `#7 DONE 1.2s`, `#7 CACHED`.
        if let Some(rest) = trimmed.strip_prefix('#') {
            let (id, body) = rest.split_once(' ').unwrap_or((rest, ""));
            if id.chars().all(|c| c.is_ascii_digit()) {
                let body = body.trim();
                if let Some((stage, i, n, instruction)) = step_header(body).filter(|_| body.starts_with('[')) {
                    self.start(stage, i, n, instruction);
                    return true;
                }
                if body.starts_with("exporting to image") || body.starts_with("naming to") {
                    self.finish_running(StepStatus::Done);
                    self.exporting = true;
                    return true;
                }
                if body == "CACHED" {
                    self.finish_running(StepStatus::Cached);
                    return true;
                }
                if body == "CANCELED" {
                    self.finish_running(StepStatus::Cancelled);
                    return true;
                }
                if body.starts_with("DONE") {
                    self.finish_running(StepStatus::Done);
                    return true;
                }
                if let Some(err) = body.strip_prefix("ERROR:") {
                    self.fail(err);
                    return true;
                }
                // `#7 0.215 output line`
                let text = body.split_once(' ').filter(|(t, _)| t.parse::<f64>().is_ok()).map(|(_, rest)| rest).unwrap_or(body);
                self.output(text);
                return true;
            }
        }

        // Podman: `STEP 2/3: RUN …`, `--> Using cache …`, `--> 1a2b3c`, `COMMIT name`; in a
        // multi-stage build each line starts with the stage's counter, `[1/2] STEP 2/3: …`.
        let (stage_number, podman) = podman_stage(trimmed).map_or((None, trimmed), |(k, rest)| (Some(k), rest));
        if let Some(rest) = podman.strip_prefix("STEP ") && let Some((_, i, n, instruction)) = step_header(rest) {
            let stage = stage_number.map(|k| {
                if let Some((_, name)) = instruction.split_once(" AS ").or_else(|| instruction.split_once(" as ")).filter(|_| i == 1) {
                    self.stage_names.retain(|(n, _)| *n != k);
                    self.stage_names.push((k, name.trim().to_string()));
                }
                self.stage_names.iter().find(|(n, _)| *n == k).map_or_else(|| format!("stage-{}", k.saturating_sub(1)), |(_, name)| name.clone())
            });
            self.start(stage, i, n, instruction);
            return true;
        }
        if let Some(rest) = trimmed.strip_prefix("--> ") {
            self.finish_running(if rest.starts_with("Using cache") { StepStatus::Cached } else { StepStatus::Done });
            return true;
        }
        if podman.starts_with("COMMIT") || trimmed.starts_with("exporting to image") {
            self.finish_running(StepStatus::Done);
            self.exporting = true;
            return true;
        }

        // WSL Containers: `[2/3] RUN …`, `[1/3] CACHED`, then indented `  | output`.
        if let Some((stage, i, n, instruction)) = step_header(trimmed).filter(|_| trimmed.starts_with('[')) {
            if instruction.eq_ignore_ascii_case("CACHED") {
                self.set(&stage, i, StepStatus::Cached);
            } else {
                self.start(stage, i, n, instruction);
            }
            return true;
        }
        if let Some(text) = trimmed.strip_prefix("| ").or_else(|| (trimmed == "|").then_some("")) {
            if !self.exporting {
                self.output(text);
            }
            return true;
        }

        let lower = trimmed.to_lowercase();
        if let Some(err) = trimmed.strip_prefix("ERROR: ").or_else(|| trimmed.strip_prefix("Error: ")) {
            self.fail(err);
            return true;
        }
        if lower.contains("did not complete successfully") && self.error.is_none() {
            self.fail(trimmed);
            return true;
        }
        self.output(trimmed);
        true
    }

    /// Marks remaining steps done once the engine reports success.
    pub fn complete(&mut self) {
        self.finish_running(StepStatus::Done);
        self.exporting = false;
    }
}

impl Backend {
    fn context_path(&self, path: &str) -> EngineResult<String> {
        self.engine_path(operand(path, "folder")?)
    }

    /// `--cache-from` or `--cache-to` with its value, for this engine.
    fn cache_args(&self, option: &CacheOption, saving: bool) -> EngineResult<[String; 2]> {
        if let Support::Unsupported { reason } = cache_kind_support(self.kind, option.kind) {
            return Err(EngineError::Unsupported(reason));
        }
        let flag = if saving { "--cache-to" } else { "--cache-from" };
        let mode = if saving && option.all_stages { ",mode=max" } else { "" };
        let value = match option.kind {
            CacheKind::Inline if !saving => {
                return Err(EngineError::InvalidInput(
                    "An inline cache is read from the image that holds it. Add that image's reference as a registry cache instead.".into(),
                ));
            }
            CacheKind::Inline => "type=inline".to_string(),
            // Buildah's cache flags take the repository itself.
            CacheKind::Registry if self.kind == EngineKind::Podman => podman_cache_repository(&option.location)?,
            CacheKind::Registry => format!("type=registry,ref={}{mode}", cache_reference(&option.location)?),
            CacheKind::Local => {
                let folder = self.engine_path(cache_folder(&option.location, saving)?)?;
                if saving { format!("type=local,dest={folder}{mode}") } else { format!("type=local,src={folder}") }
            }
        };
        Ok([flag.to_string(), value])
    }

    /// The build's arguments. A build on a chosen builder loads its image into the engine, which
    /// only the `docker` driver does by itself.
    pub fn args_build(&self, spec: &BuildSpec) -> EngineResult<Vec<String>> {
        let chosen = spec.builder.as_deref().is_some_and(|b| !b.trim().is_empty());
        self.args_build_loading(spec, chosen)
    }

    /// The build's arguments, with `--load` when `load` is set.
    pub fn args_build_loading(&self, spec: &BuildSpec, load: bool) -> EngineResult<Vec<String>> {
        // Refused before anything runs when its base images come from a registry the policy leaves out.
        crate::org::allow::check_build(self.kind, spec)?;
        let mut args: Vec<String> = vec!["build".into()];
        if self.kind != EngineKind::Podman {
            args.extend(["--progress".into(), "plain".into()]);
        }
        if let Some(builder) = spec.builder.as_deref().map(str::trim).filter(|b| !b.is_empty()) {
            if let Support::Unsupported { reason } = super::builders::manage_support(self.kind) {
                return Err(EngineError::Unsupported(reason));
            }
            args.extend(["--builder".into(), super::builders::checked_name(builder)?]);
        }
        if load && self.kind == EngineKind::Docker {
            args.push("--load".into());
        }
        if let Some(file) = spec.dockerfile.as_deref().map(str::trim).filter(|f| !f.is_empty()) {
            args.extend(["--file".into(), self.context_path(file)?]);
        }
        for tag in &spec.tags {
            let tag = tag.trim();
            if tag.is_empty() {
                continue;
            }
            if tag.chars().any(char::is_whitespace) {
                return Err(EngineError::InvalidInput(format!("“{tag}” isn't a valid image name.")));
            }
            args.extend(["--tag".into(), operand(tag, "image name")?]);
        }
        for arg in &spec.build_args {
            let key = arg.key.trim();
            if key.is_empty() || !key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                return Err(EngineError::InvalidInput(format!("“{key}” isn't a valid build argument name.")));
            }
            args.extend(["--build-arg".into(), format!("{key}={}", arg.value)]);
        }
        if let Some(target) = spec.target.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
            args.extend(["--target".into(), operand(target, "build stage")?]);
        }
        if spec.no_cache {
            args.push("--no-cache".into());
        }
        if spec.pull {
            args.push("--pull".into());
        }
        if !spec.secrets.is_empty()
            && let Support::Unsupported { reason } = secrets_support(self.kind)
        {
            return Err(EngineError::Unsupported(reason));
        }
        for secret in &spec.secrets {
            let id = secret.id.trim();
            if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')) {
                return Err(EngineError::InvalidInput(format!("“{id}” isn't a valid secret id. Use letters, digits, dots, dashes and underscores.")));
            }
            let file = operand(secret.file.trim(), "secret file")?;
            // `--secret` is comma-separated, so a comma in the path would split it.
            if file.contains(',') || !std::path::Path::new(&file).is_file() {
                return Err(EngineError::InvalidInput(format!("The secret {id} needs an existing file whose path has no commas.")));
            }
            args.extend(["--secret".into(), format!("id={id},type=file,src={}", self.context_path(&file)?)]);
        }
        if let Some(platform) = spec.platform.as_deref().map(str::trim).filter(|p| !p.is_empty()) {
            if let Support::Unsupported { reason } = platforms_support(self.kind) {
                return Err(EngineError::Unsupported(reason));
            }
            if !valid_platform(platform) {
                return Err(EngineError::InvalidInput(format!("“{platform}” isn't a platform. Use the form linux/arm64.")));
            }
            args.extend(["--platform".into(), platform.to_string()]);
        }
        for from in &spec.cache_from {
            args.extend(self.cache_args(from, false)?);
        }
        if let Some(to) = &spec.cache_to {
            args.extend(self.cache_args(to, true)?);
        }
        args.push(self.context_path(&spec.context)?);
        Ok(self.argv(args))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(lines: &str) -> BuildProgress {
        let mut p = BuildProgress::default();
        for l in lines.lines() {
            p.apply(l);
        }
        p
    }

    #[test]
    fn wslc_output() {
        let p = run(
            "[1/3] FROM docker.io/library/alpine:3.20\n[1/3] CACHED\n[2/3] RUN echo first && echo second\n  | first\n  | second\n[3/3] RUN exit 3\nprocess \"/bin/sh -c exit 3\" did not complete successfully: exit code: 3\nERROR: failed to solve: process failed\nError code: E_FAIL",
        );
        assert_eq!(p.steps.len(), 3);
        assert_eq!(p.steps[0].status, StepStatus::Cached);
        assert_eq!(p.steps[1].status, StepStatus::Done);
        assert_eq!(p.steps[1].output, ["first", "second"]);
        assert_eq!(p.steps[2].status, StepStatus::Failed);
        assert_eq!(p.error.as_deref(), Some("The command \"exit 3\" failed with exit code 3."));
        let quoted = run("[1/1] RUN echo \"hi\" && exit 3\nprocess \"/bin/sh -c echo \\\"hi\\\" && exit 3\" did not complete successfully: exit code: 3");
        assert_eq!(quoted.error.as_deref(), Some("The command \"echo \"hi\" && exit 3\" failed with exit code 3."));
    }

    #[test]
    fn buildkit_plain_output() {
        let p = run(
            "#1 [internal] load build definition\n#1 DONE 0.0s\n#5 [1/2] FROM docker.io/library/alpine\n#5 CACHED\n#6 [2/2] RUN apk add curl\n#6 0.512 fetch https://x\n#6 DONE 2.1s\n#7 exporting to image\n#7 DONE 0.1s",
        );
        assert_eq!(p.steps.len(), 2);
        assert_eq!(p.steps[0].status, StepStatus::Cached);
        assert_eq!(p.steps[1].output, ["fetch https://x"]);
        assert_eq!(p.steps[1].status, StepStatus::Done);
        assert!(p.exporting);
    }

    #[test]
    fn multi_stage_steps_keep_their_stage() {
        let buildkit = run(
            "#4 [base 1/2] FROM docker.io/library/alpine:3.21@sha256:bc21\n#4 DONE 0.0s\n#5 [base 2/2] RUN echo \"hello\" > /greeting\n#5 CACHED\n#6 [final 1/1] RUN echo final > /final\n#6 DONE 0.3s\n#7 exporting to image\n#7 DONE 0.1s",
        );
        let steps: Vec<_> = buildkit.steps.iter().map(|s| (s.stage.as_deref(), s.index, s.status)).collect();
        assert_eq!(steps, [(Some("base"), 1, StepStatus::Done), (Some("base"), 2, StepStatus::Cached), (Some("final"), 1, StepStatus::Done)]);

        let podman = run(
            "[1/2] STEP 1/2: FROM alpine:3.21 AS base\n[1/2] STEP 2/2: RUN echo hi > /greeting\n--> Using cache e296\n--> e296\n[2/2] STEP 1/2: FROM e296 AS final\n[2/2] STEP 2/2: RUN echo final > /final\n[2/2] COMMIT app\n--> fdf2\nSuccessfully tagged localhost/app:latest",
        );
        let steps: Vec<_> = podman.steps.iter().map(|s| (s.stage.as_deref(), s.index, s.status)).collect();
        assert_eq!(steps, [(Some("base"), 1, StepStatus::Done), (Some("base"), 2, StepStatus::Cached), (Some("final"), 1, StepStatus::Done), (Some("final"), 2, StepStatus::Done)]);
        assert!(podman.exporting, "the stage-prefixed COMMIT is the commit, not a step");
        let unnamed = run("[1/2] STEP 1/1: FROM alpine\n[2/2] STEP 1/1: FROM alpine");
        assert_eq!(unnamed.steps.iter().map(|s| s.stage.as_deref()).collect::<Vec<_>>(), [Some("stage-0"), Some("stage-1")]);
    }

    #[test]
    fn podman_output() {
        let p = run("STEP 1/2: FROM alpine\nSTEP 2/2: RUN echo hi\n--> Using cache 1a2b\nCOMMIT app\nSuccessfully tagged localhost/app:latest");
        assert_eq!(p.steps[0].status, StepStatus::Done);
        assert_eq!(p.steps[1].status, StepStatus::Cached);
        let failed = run("STEP 1/1: RUN exit 2\nError: building at STEP \"RUN exit 2\": exit status 2");
        assert_eq!(failed.steps[0].status, StepStatus::Failed);
    }

    #[test]
    fn build_arguments() {
        let wslc = Backend { kind: EngineKind::Wslc, exe: "wslc.exe".into(), prefix: Vec::new() };
        let spec = BuildSpec {
            context: r"C:\src\app".into(),
            dockerfile: Some(r"C:\src\app\Dockerfile.dev".into()),
            tags: vec!["app:dev".into()],
            build_args: vec![super::super::EnvVar { key: "MODE".into(), value: "debug".into() }],
            target: Some("runtime".into()),
            no_cache: true,
            pull: false,
            ..Default::default()
        };
        assert_eq!(
            wslc.args_build(&spec).unwrap(),
            [
                "build",
                "--progress",
                "plain",
                "--file",
                r"C:\src\app\Dockerfile.dev",
                "--tag",
                "app:dev",
                "--build-arg",
                "MODE=debug",
                "--target",
                "runtime",
                "--no-cache",
                r"C:\src\app"
            ]
        );
        assert!(wslc.args_build(&BuildSpec { context: "--x".into(), ..Default::default() }).is_err());
        assert!(wslc.args_build(&BuildSpec { context: "c".into(), tags: vec!["bad tag".into()], ..Default::default() }).is_err());
    }

    #[test]
    fn secrets_and_platforms() {
        let dir = std::env::temp_dir().join(format!("quayside-build-secret-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("token.txt");
        std::fs::write(&file, "s3cret").unwrap();
        let secret = |id: &str, file: &str| BuildSpec { context: r"C:\src\app".into(), secrets: vec![BuildSecret { id: id.into(), file: file.into() }], ..Default::default() };
        let docker = Backend { kind: EngineKind::Docker, exe: "wsl.exe".into(), prefix: ["-d", "Ubuntu", "--exec", "docker"].map(String::from).to_vec() };
        let args = docker.args_build(&secret("token", &file.display().to_string())).unwrap();
        let value = &args[args.iter().position(|a| a == "--secret").unwrap() + 1];
        #[cfg(windows)]
        assert!(value.starts_with("id=token,type=file,src=/mnt/"), "Docker in WSL reads the file from /mnt: {value}");
        #[cfg(not(windows))]
        assert_eq!(value, &format!("id=token,type=file,src={}", file.display()), "elsewhere the engine reads the file where it is");
        assert!(!args.iter().any(|a| a.contains("s3cret")), "the value never goes on the command line");
        assert!(docker.args_build(&secret("bad id", &file.display().to_string())).is_err());
        assert!(docker.args_build(&secret("token", r"C:\missing\token.txt")).is_err());
        let podman = Backend { kind: EngineKind::Podman, exe: "podman.exe".into(), prefix: Vec::new() };
        assert!(matches!(podman.args_build(&secret("token", &file.display().to_string())), Err(EngineError::Unsupported(_))));

        let platform = |p: &str| BuildSpec { context: r"C:\src\app".into(), platform: Some(p.into()), ..Default::default() };
        assert!(podman.args_build(&platform("linux/arm64")).unwrap().windows(2).any(|w| w == ["--platform", "linux/arm64"]));
        assert!(podman.args_build(&platform("linux/arm/v7")).is_ok());
        for bad in ["arm64", "linux/arm64 --push", "Linux/ARM64", "linux//arm64"] {
            assert!(podman.args_build(&platform(bad)).is_err(), "{bad}");
        }
        let wslc = Backend { kind: EngineKind::Wslc, exe: "wslc.exe".into(), prefix: Vec::new() };
        assert!(matches!(wslc.args_build(&platform("linux/arm64")), Err(EngineError::Unsupported(_))));
        #[cfg(windows)]
        assert!(wslc.args_build(&secret("token", &file.display().to_string())).unwrap().iter().any(|a| a.starts_with("id=token,type=file,src=C:")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn value_of<'a>(args: &'a [String], flag: &str) -> Vec<&'a str> {
        args.windows(2).filter(|w| w[0] == flag).map(|w| w[1].as_str()).collect()
    }

    #[test]
    fn a_chosen_builder_loads_its_image() {
        let docker = Backend { kind: EngineKind::Docker, exe: "docker.exe".into(), prefix: Vec::new() };
        let spec = BuildSpec { context: "app".into(), builder: Some("multiarch".into()), ..Default::default() };
        let args = docker.args_build(&spec).unwrap();
        assert_eq!(value_of(&args, "--builder"), ["multiarch"]);
        assert!(args.contains(&"--load".to_string()), "a docker-container builder keeps its result otherwise: {args:?}");
        let plain = docker.args_build(&BuildSpec { context: "app".into(), ..Default::default() }).unwrap();
        assert!(!plain.iter().any(|a| a == "--load" || a == "--builder"), "{plain:?}");
        assert!(docker.args_build_loading(&BuildSpec { context: "app".into(), ..Default::default() }, true).unwrap().contains(&"--load".to_string()));
        assert!(docker.args_build(&BuildSpec { context: "app".into(), builder: Some("--rm".into()), ..Default::default() }).is_err());
        assert!(docker.args_build(&BuildSpec { context: "app".into(), builder: Some("bad name".into()), ..Default::default() }).is_err());
        let podman = Backend { kind: EngineKind::Podman, exe: "podman.exe".into(), prefix: Vec::new() };
        assert!(matches!(podman.args_build(&spec), Err(EngineError::Unsupported(r)) if r.contains("Buildah")));
        assert!(!podman.args_build_loading(&BuildSpec { context: "app".into(), ..Default::default() }, true).unwrap().contains(&"--load".to_string()));
    }

    #[test]
    fn cache_options_follow_each_engine() {
        let dir = std::env::temp_dir().join(format!("quayside-build-cache-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let folder = dir.display().to_string();
        let cache = |kind, location: &str, all_stages| CacheOption { kind, location: location.into(), all_stages };
        let spec = |from: Vec<CacheOption>, to: Option<CacheOption>| BuildSpec { context: "app".into(), cache_from: from, cache_to: to, ..Default::default() };

        let docker = Backend { kind: EngineKind::Docker, exe: "docker.exe".into(), prefix: Vec::new() };
        let args = docker
            .args_build(&spec(
                vec![cache(CacheKind::Local, &folder, false), cache(CacheKind::Registry, "ghcr.io/team/app:cache", false)],
                Some(cache(CacheKind::Registry, "ghcr.io/team/app:cache", true)),
            ))
            .unwrap();
        assert_eq!(value_of(&args, "--cache-from"), [format!("type=local,src={folder}").as_str(), "type=registry,ref=ghcr.io/team/app:cache"]);
        assert_eq!(value_of(&args, "--cache-to"), ["type=registry,ref=ghcr.io/team/app:cache,mode=max"]);
        let local = docker.args_build(&spec(vec![], Some(cache(CacheKind::Local, &dir.join("new").display().to_string(), false)))).unwrap();
        assert_eq!(value_of(&local, "--cache-to"), [format!("type=local,dest={}", dir.join("new").display()).as_str()], "a folder to save to can be new");
        assert_eq!(value_of(&docker.args_build(&spec(vec![], Some(cache(CacheKind::Inline, "", true)))).unwrap(), "--cache-to"), ["type=inline"]);
        assert!(docker.args_build(&spec(vec![cache(CacheKind::Inline, "", false)], None)).is_err(), "inline is read through the image's reference");
        for bad in ["missing", "relative/folder", &format!("{folder},x"), &dir.join("no").join("such").display().to_string()] {
            assert!(docker.args_build(&spec(vec![], Some(cache(CacheKind::Local, bad, false)))).is_err(), "{bad}");
        }
        assert!(docker.args_build(&spec(vec![cache(CacheKind::Local, &dir.join("never-saved").display().to_string(), false)], None)).is_err());
        assert!(docker.args_build(&spec(vec![cache(CacheKind::Registry, "app cache", false)], None)).is_err());
        assert!(docker.args_build(&spec(vec![cache(CacheKind::Registry, "app,mode=max", false)], None)).is_err());

        let podman = Backend { kind: EngineKind::Podman, exe: "podman.exe".into(), prefix: Vec::new() };
        let args = podman.args_build(&spec(vec![cache(CacheKind::Registry, "quay.io/team/app-cache", false)], Some(cache(CacheKind::Registry, "localhost:5000/cache", true)))).unwrap();
        assert_eq!(value_of(&args, "--cache-from"), ["quay.io/team/app-cache"]);
        assert_eq!(value_of(&args, "--cache-to"), ["localhost:5000/cache"], "Buildah takes the repository itself");
        assert!(matches!(podman.args_build(&spec(vec![cache(CacheKind::Registry, "quay.io/team/app-cache:v1", false)], None)), Err(EngineError::InvalidInput(m)) if m.contains("without a tag")));
        assert!(matches!(podman.args_build(&spec(vec![cache(CacheKind::Local, &folder, false)], None)), Err(EngineError::Unsupported(_))));
        assert!(matches!(podman.args_build(&spec(vec![], Some(cache(CacheKind::Inline, "", false)))), Err(EngineError::Unsupported(_))));

        let wslc = Backend { kind: EngineKind::Wslc, exe: "wslc.exe".into(), prefix: Vec::new() };
        assert!(matches!(wslc.args_build(&spec(vec![cache(CacheKind::Registry, "ghcr.io/team/app:cache", false)], None)), Err(EngineError::Unsupported(r)) if r.contains("Docker Engine")));

        let in_wsl = Backend { kind: EngineKind::Docker, exe: "wsl.exe".into(), prefix: ["-d", "Ubuntu", "--exec", "docker"].map(String::from).to_vec() };
        let args = in_wsl.args_build(&spec(vec![cache(CacheKind::Local, &folder, false)], None)).unwrap();
        #[cfg(windows)]
        assert!(value_of(&args, "--cache-from")[0].starts_with("type=local,src=/mnt/"), "Docker in WSL reads the folder through /mnt: {args:?}");
        #[cfg(not(windows))]
        assert_eq!(value_of(&args, "--cache-from"), [format!("type=local,src={folder}").as_str()]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cancelled_steps_say_so() {
        let p = run("#5 [1/2] FROM docker.io/library/alpine\n#5 DONE 0.1s\n#6 [2/2] RUN sleep 60\n#6 CANCELED");
        assert_eq!(p.steps.iter().map(|s| s.status).collect::<Vec<_>>(), [StepStatus::Done, StepStatus::Cancelled]);
        let mut stopped = run("#6 [2/2] RUN sleep 60");
        stopped.cancel_running();
        assert_eq!(stopped.steps[0].status, StepStatus::Cancelled);
        assert!(stopped.steps[0].finished_ms.is_some());
        assert_eq!(serde_json::to_value(StepStatus::Cancelled).unwrap(), "cancelled");
    }
}
