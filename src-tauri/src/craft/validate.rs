//! BuildKit's own checks on the editor's text, through the engine's `build --call=check`
//! (docs/specs/dockerfile-editor.md, "Validate with BuildKit"). Docker Engine runs them: Buildx
//! reads the text on stdin (`--file -`), BuildKit reads only the build folder's `.dockerignore`
//! from it, and it looks up each base image's metadata in its registry. Nothing is built.
//!
//! `--call=check,format=json` prints BuildKit's lint result on stdout whether it found something
//! or not, and exits 1 when it did (tests/fixtures/buildkit-check holds real runs). An error that
//! stops the build comes back in the same JSON, as `buildError`, with its line.

use std::{
    path::{Path, PathBuf},
    process::Stdio,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use tauri::State;
use tokio_util::sync::CancellationToken;

use crate::{
    engine::{
        Backend, cli,
        error::{EngineError, EngineResult},
        model::{EngineKind, Support},
    },
    state::AppState,
};

/// Buildx may start its builder, and BuildKit reads each base image's metadata from its registry.
const TIMEOUT: Duration = Duration::from_secs(120);
/// The editor's text is capped as files are.
const MAX_TEXT: usize = 1 << 20;

const OLD_BUILDX: &str =
    "This Docker's Buildx can't run BuildKit's checks: they need Buildx 0.15 or later. Update Docker to run them. Quayside's own checks still run as you type.";
const OLD_FRONTEND: &str = "This builder's BuildKit is too old for its checks, which came with Dockerfile syntax 1.8. Put # syntax=docker/dockerfile:1 on the first line to use the current Dockerfile syntax, or update Docker.";
const NO_BUILDX: &str = "This Docker has no Buildx, which BuildKit's checks need. Install Buildx 0.15 or later. Quayside's own checks still run as you type.";

/// Whether the engine can run BuildKit's checks, and why not.
pub fn check_support(kind: EngineKind) -> Support {
    match kind {
        EngineKind::Docker => Support::Available,
        EngineKind::Wslc => Support::Unsupported {
            reason: "The Buildx in WSL Containers' session has no --call option, which BuildKit's checks need. Quayside's own checks still run as you type."
                .into(),
        },
        EngineKind::Podman => {
            Support::Unsupported { reason: "Podman builds with Buildah, which has no BuildKit checks. Quayside's own checks still run as you type.".into() }
        }
        EngineKind::Apple => Support::Unsupported { reason: "Apple's builder has no BuildKit checks. Quayside's own checks still run as you type.".into() },
        EngineKind::WindowsContainers => Support::Unsupported { reason: crate::engine::windows::CLASSIC_BUILDER.into() },
    }
}

/// One warning from BuildKit's checks.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildCheck {
    /// BuildKit's name for the check: `JSONArgsRecommended`.
    pub rule: String,
    /// What the check looks for.
    pub description: String,
    /// What it found here.
    pub detail: String,
    /// Docker's page about the check.
    pub url: Option<String>,
    /// The lines it's about, from 1; none for a warning about the build as a whole.
    pub line: Option<usize>,
    pub end_line: Option<usize>,
}

/// What stops the build: a Dockerfile BuildKit can't read.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildStop {
    pub message: String,
    pub line: Option<usize>,
    pub end_line: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Validation {
    pub warnings: Vec<BuildCheck>,
    pub error: Option<BuildStop>,
    pub took_ms: u64,
}

// BuildKit's lint result (`frontend/subrequests/lint`), as Buildx prints it. `warnings` is null
// when there are none, and `sources`, which holds the Dockerfile itself, is never read.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LintResults {
    warnings: Option<Vec<LintWarning>>,
    build_error: Option<LintError>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LintWarning {
    rule_name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    url: String,
    #[serde(default)]
    detail: String,
    location: Option<Location>,
}

#[derive(Deserialize)]
struct LintError {
    message: String,
    location: Option<Location>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Location {
    #[serde(default)]
    source_index: i32,
    #[serde(default)]
    ranges: Vec<Range>,
}

#[derive(Deserialize)]
struct Range {
    start: Option<Position>,
    end: Option<Position>,
}

#[derive(Deserialize)]
struct Position {
    #[serde(default)]
    line: i64,
}

/// The first and last line a location names, when it names lines of the Dockerfile itself.
fn lines(location: Option<&Location>) -> (Option<usize>, Option<usize>) {
    let Some(l) = location.filter(|l| l.source_index == 0) else { return (None, None) };
    let line = |p: Option<&Position>| p.and_then(|p| usize::try_from(p.line).ok()).filter(|n| *n > 0);
    let first = l.ranges.iter().filter_map(|r| line(r.start.as_ref())).min();
    let last = l.ranges.iter().filter_map(|r| line(r.end.as_ref()).or(line(r.start.as_ref()))).max();
    (first, last.max(first))
}

/// Reads what `--call=check,format=json` printed: `None` when it isn't BuildKit's JSON.
pub fn parse(stdout: &str) -> Option<Validation> {
    let start = stdout.find('{')?;
    let results: LintResults = serde_json::Deserializer::from_str(&stdout[start..]).into_iter().next()?.ok()?;
    let mut warnings: Vec<BuildCheck> = results
        .warnings
        .unwrap_or_default()
        .into_iter()
        .map(|w| {
            let (line, end_line) = lines(w.location.as_ref());
            BuildCheck {
                rule: w.rule_name,
                description: w.description,
                detail: w.detail,
                url: Some(w.url).filter(|u| u.starts_with("https://")),
                line,
                end_line,
            }
        })
        .collect();
    warnings.sort_by_key(|w| (w.line.unwrap_or(0), w.rule.clone()));
    let error = results.build_error.map(|e| {
        let (line, end_line) = lines(e.location.as_ref());
        BuildStop { message: e.message, line, end_line }
    });
    Some(Validation { warnings, error, took_ms: 0 })
}

/// Why a check that printed no result failed, from what Buildx said on stderr. Stdout never goes
/// into the error: it can hold the Dockerfile, secrets and all.
fn failure(stderr: &str) -> EngineError {
    if stderr.contains("unknown flag: --call") || stderr.contains("unknown flag: --check") {
        return EngineError::Unsupported(OLD_BUILDX.into());
    }
    if stderr.contains("unsupported request frontend.lint") || (stderr.contains("frontend.lint") && stderr.contains("not supported")) {
        return EngineError::Unsupported(OLD_FRONTEND.into());
    }
    if stderr.contains("'buildx' is not a docker command") {
        return EngineError::Unsupported(NO_BUILDX.into());
    }
    cli::command_error(stderr, "")
}

/// The build folder: the one asked for, or the Dockerfile's own.
fn folder(path: &str, context: Option<&str>) -> EngineResult<PathBuf> {
    match context.map(str::trim).filter(|c| !c.is_empty()) {
        Some(c) => {
            let dir = PathBuf::from(c);
            if dir.is_absolute() && dir.is_dir() { Ok(dir) } else { Err(EngineError::InvalidInput(format!("There's no folder at {c}."))) }
        }
        None => {
            let file = Path::new(path.trim());
            match file.parent().filter(|d| file.is_absolute() && d.is_dir()) {
                Some(dir) => Ok(dir.to_path_buf()),
                None => Err(EngineError::InvalidInput(format!("There's no folder for {}.", path.trim()))),
            }
        }
    }
}

/// `docker buildx build --call=check,format=json --file - -- <folder>`. An engine that can't
/// reach this computer's files, such as one over SSH, gets the text alone as its build context.
pub fn args(context: Option<String>) -> Vec<String> {
    let mut args: Vec<String> = ["buildx", "build", "--call=check,format=json", "--progress=plain"].map(String::from).to_vec();
    match context {
        Some(dir) => args.extend(["--file".into(), "-".into(), "--".into(), dir]),
        None => args.push("-".into()),
    }
    args
}

/// Runs BuildKit's checks on `text`, built from `folder`, until done, cancelled or out of time.
pub async fn validate(backend: &Backend, text: &str, folder: &Path, token: &CancellationToken) -> EngineResult<Validation> {
    let context = backend.engine_path(folder.to_string_lossy().into_owned()).ok();
    let argv = backend.argv(args(context));
    crate::programs::check(&backend.exe).await?;
    let started = crate::telemetry::start();
    let began = Instant::now();
    let mut cmd = cli::command(&backend.exe, &argv);
    cmd.stdin(Stdio::piped());
    let child = cmd.spawn()?;
    // Dropping the run on cancel kills Buildx (`kill_on_drop`).
    let output = tokio::select! {
        out = cli::finish(child, TIMEOUT, Some(text.as_bytes())) => out,
        () = token.cancelled() => Err(EngineError::Cancelled),
    };
    let kind = crate::telemetry::CallKind::Command;
    let output = match output {
        Ok(output) => output,
        Err(e) => {
            crate::telemetry::process(kind, &backend.exe, &argv, started, Err(&e));
            return Err(e);
        }
    };
    let stderr = String::from_utf8_lossy(&output.stderr);
    match parse(&String::from_utf8_lossy(&output.stdout)) {
        Some(mut v) => {
            crate::telemetry::process(kind, &backend.exe, &argv, started, Ok(output.status.code()));
            v.took_ms = began.elapsed().as_millis() as u64;
            Ok(v)
        }
        None => {
            crate::telemetry::process_failed(kind, &backend.exe, &argv, started, output.status.code(), &stderr, "");
            Err(failure(&stderr))
        }
    }
}

/// Runs BuildKit's checks on the editor's text as a job, so it shows in Activity with Cancel.
#[crate::telemetry::command]
pub async fn craft_dockerfile_validate(
    state: State<'_, AppState>,
    engine: EngineKind,
    text: String,
    path: String,
    context: Option<String>,
    job_id: String,
) -> EngineResult<Validation> {
    if let Support::Unsupported { reason } = check_support(engine) {
        return Err(EngineError::Unsupported(reason));
    }
    if text.trim().is_empty() {
        return Err(EngineError::InvalidInput("There's nothing to check yet: the Dockerfile is empty.".into()));
    }
    if text.len() > MAX_TEXT {
        return Err(EngineError::InvalidInput("This text is too large to be a Dockerfile.".into()));
    }
    let folder = folder(&path, context.as_deref())?;
    let backend = state.backend_for(engine)?;
    let token = state.start_job(&job_id)?;
    let result = validate(&backend, &text, &folder, &token).await;
    state.finish_job(&job_id);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    // Buildx 0.39.0 with BuildKit's moby/buildkit:latest image on 2026-12-31, for the
    // Dockerfiles in each test.
    const WARNINGS: &str = include_str!("../../tests/fixtures/buildkit-check/warnings.json");
    const CLEAN: &str = include_str!("../../tests/fixtures/buildkit-check/clean.json");
    const PARSE_ERROR: &str = include_str!("../../tests/fixtures/buildkit-check/parse-error.json");
    // What the Buildx in WSL Containers' session says, on 2026-12-31.
    const UNKNOWN_FLAG: &str = include_str!("../../tests/fixtures/buildkit-check/unknown-flag.txt");

    /// FROM alpine:3.21 as Build / MAINTAINER Ana <ana@example.com> / WORKDIR app /
    /// ENV API_TOKEN=changeme / COPY . . / CMD echo $PORT
    #[test]
    fn reads_each_warning_with_its_line() {
        let v = parse(WARNINGS).unwrap();
        let found: Vec<(&str, Option<usize>)> = v.warnings.iter().map(|w| (w.rule.as_str(), w.line)).collect();
        assert_eq!(
            found,
            [
                ("FromAsCasing", Some(1)),
                ("StageNameCasing", Some(1)),
                ("MaintainerDeprecated", Some(2)),
                ("WorkdirRelativePath", Some(3)),
                ("SecretsUsedInArgOrEnv", Some(4)),
                ("JSONArgsRecommended", Some(6)),
            ]
        );
        let json = &v.warnings[5];
        assert_eq!(json.url.as_deref(), Some("https://docs.docker.com/go/dockerfile/rule/json-args-recommended/"));
        assert_eq!(json.detail, "JSON arguments recommended for CMD to prevent unintended behavior related to OS signals");
        assert!(json.description.starts_with("JSON arguments recommended for ENTRYPOINT/CMD"));
        assert_eq!(json.end_line, Some(6));
        assert!(v.error.is_none());
    }

    #[test]
    fn nothing_found_is_null_rather_than_empty() {
        let v = parse(CLEAN).unwrap();
        assert!(v.warnings.is_empty() && v.error.is_none());
    }

    #[test]
    fn a_dockerfile_buildkit_cant_read_is_its_error() {
        let v = parse(PARSE_ERROR).unwrap();
        let e = v.error.unwrap();
        assert_eq!(e.message, "dockerfile parse error on line 2: unknown instruction: RUNN (did you mean RUN?)");
        assert_eq!((e.line, e.end_line), (Some(2), Some(2)));
    }

    #[test]
    fn what_isnt_a_result_says_why() {
        assert!(parse("").is_none());
        assert!(parse("ERROR: failed to connect to the docker API").is_none());
        assert!(parse("Check complete, no warnings found.\n").is_none(), "the text format isn't read");
        let old = failure(UNKNOWN_FLAG);
        assert_eq!(old.code(), "unsupported");
        assert!(old.to_string().contains("Buildx 0.15"), "{old}");
        assert!(failure("ERROR: failed to solve: unsupported request frontend.lint").to_string().contains("# syntax=docker/dockerfile:1"));
        assert!(failure("docker: 'buildx' is not a docker command.\nSee 'docker --help'").to_string().contains("no Buildx"));
        let other = failure("#0 building with \"default\" instance using docker driver\nERROR: failed to dial gRPC: cannot connect to the Docker daemon");
        assert_eq!(other.code(), "command", "anything else is Buildx's own error: {other}");
    }

    #[test]
    fn a_warning_about_the_whole_build_has_no_line() {
        let v =
            parse(r#"{"warnings":[{"ruleName":"InvalidDefaultArgInFrom","description":"d","url":"u","detail":"x","location":{"sourceIndex":-1}}]}"#).unwrap();
        assert_eq!((v.warnings[0].line, v.warnings[0].url.as_deref()), (None, None));
    }

    #[test]
    fn the_text_goes_on_stdin_and_the_folder_last() {
        assert_eq!(args(Some("/src/app".into())), ["buildx", "build", "--call=check,format=json", "--progress=plain", "--file", "-", "--", "/src/app"]);
        assert_eq!(args(None).last().map(String::as_str), Some("-"), "without a folder the text is the whole context");
    }

    #[test]
    fn only_docker_engine_runs_them() {
        assert_eq!(check_support(EngineKind::Docker), Support::Available);
        for kind in [EngineKind::Wslc, EngineKind::Podman, EngineKind::Apple, EngineKind::WindowsContainers] {
            assert!(matches!(check_support(kind), Support::Unsupported { .. }), "{kind:?}");
        }
    }

    #[test]
    fn folders_are_checked() {
        let dir = std::env::temp_dir();
        let file = dir.join("Dockerfile");
        assert_eq!(folder(&file.to_string_lossy(), None).unwrap(), dir);
        assert!(folder("Dockerfile", None).is_err(), "a relative path has no folder");
        assert!(folder(&file.to_string_lossy(), Some("relative/dir")).is_err());
        assert_eq!(folder("ignored", Some(&dir.to_string_lossy())).unwrap(), dir);
    }

    crate::live::on_every_engine!(live_buildkit_checks_the_text);

    /// BuildKit's checks on a Dockerfile with two warnings it knows and one it can't read.
    async fn live_buildkit_checks_the_text(backend: Backend) {
        if let Support::Unsupported { reason } = check_support(backend.kind) {
            assert!(!reason.is_empty());
            return;
        }
        let dir = crate::live::temp_dir("validate");
        let v = validate(&backend, "FROM alpine:3.21 as build\nCMD echo hi\n", &dir, &CancellationToken::new()).await.unwrap();
        let found: Vec<(&str, Option<usize>)> = v.warnings.iter().map(|w| (w.rule.as_str(), w.line)).collect();
        assert!(found.contains(&("FromAsCasing", Some(1))) && found.contains(&("JSONArgsRecommended", Some(2))), "{v:#?}");
        let broken = validate(&backend, "FROM alpine:3.21\nRUNN echo hi\n", &dir, &CancellationToken::new()).await.unwrap();
        assert_eq!(broken.error.as_ref().and_then(|e| e.line), Some(2), "{broken:#?}");
        let token = CancellationToken::new();
        token.cancel();
        assert!(matches!(validate(&backend, "FROM alpine:3.21\n", &dir, &token).await, Err(EngineError::Cancelled)));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
