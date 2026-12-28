//! Making a builder as a list of steps the Builds page shows as they run, as Trace a Request
//! does: check SSH (for a builder over SSH), make it, start BuildKit, read what it builds, and
//! make it the default when asked. Each step keeps the command it ran and what that printed.

use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

use serde::Serialize;
use tokio_util::sync::CancellationToken;

use crate::{
    engine::{
        ACTION_TIMEOUT, Backend,
        builders::{self, Builder, Endpoint, NewBuilder, NewDriver},
        cli,
        error::{EngineError, EngineResult},
    },
    netdiag::trace::{Evidence, StepStatus, Verdict},
    streams::{Signal, stream_lines},
};

/// Starting BuildKit pulls its image the first time, which takes a while on a slow connection.
const START_TIMEOUT: Duration = Duration::from_secs(15 * 60);
const SSH_TIMEOUT: Duration = Duration::from_secs(30);
const EVIDENCE_LINES: usize = 40;

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SetupStep {
    pub id: &'static str,
    pub title: String,
    pub status: StepStatus,
    pub summary: String,
    pub explanation: Option<String>,
    pub evidence: Vec<Evidence>,
    pub elapsed_ms: Option<u64>,
}

/// Where making a builder is up to, and how it ended.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SetupReport {
    pub name: String,
    pub steps: Vec<SetupStep>,
    pub verdict: Option<Verdict>,
    /// Whether the builder exists now, so a failure can offer to remove it.
    pub created: bool,
    /// The builder as `docker buildx ls` lists it, once it's running.
    pub builder: Option<Builder>,
}

/// A command as someone would type it: `docker buildx create --name multiarch …`.
pub fn shown(args: &[String]) -> String {
    std::iter::once("docker".to_string())
        .chain(args.iter().map(|a| if a.is_empty() || a.contains([' ', '"']) { format!("\"{}\"", a.replace('"', "\\\"")) } else { a.clone() }))
        .collect::<Vec<_>>()
        .join(" ")
}

/// A command Quayside will run to make a builder, and what it does.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Planned {
    pub command: String,
    pub does: String,
}

/// Every command making `spec` runs, in order, for the dialog to show before anything changes.
pub fn plan(backend: &Backend, spec: &NewBuilder) -> EngineResult<Vec<Planned>> {
    let create = backend.args_create_builder(spec)?;
    let name = builders::checked_name(&spec.name)?;
    let mut steps = Vec::new();
    if let Some(endpoint @ Endpoint::Ssh { .. }) = spec.endpoint()? {
        let (_, args) = backend.ssh_check(&endpoint)?;
        let ssh: Vec<String> = args.iter().skip_while(|a| *a != "-o").cloned().collect();
        steps.push(Planned {
            command: format!("ssh {}", ssh.join(" ")),
            does: "Checks that SSH connects without a password prompt and that the host has buildctl.".into(),
        });
    }
    steps.push(Planned { command: shown(&create), does: format!("Makes {name}. Nothing starts yet.") });
    let starts = match &spec.driver {
        NewDriver::DockerContainer { .. } => "Starts BuildKit in a container on this engine, pulling its image the first time.",
        NewDriver::Remote { .. } => "Connects to BuildKit and waits until it answers.",
        NewDriver::Kubernetes { .. } => "Creates BuildKit's deployment in the cluster and waits for its pods.",
    };
    steps.push(Planned { command: shown(&backend.args_start_builder(&name)?), does: starts.into() });
    if spec.make_default {
        steps.push(Planned { command: shown(&backend.args_use_builder(&name)?), does: "Makes it the builder docker build and Quayside's builds use.".into() });
    }
    Ok(steps)
}

impl SetupReport {
    fn new(spec: &NewBuilder, ssh: bool) -> Self {
        let mut steps = Vec::new();
        let mut step = |id: &'static str, title: &str| {
            steps.push(SetupStep {
                id,
                title: title.into(),
                status: StepStatus::Pending,
                summary: String::new(),
                explanation: None,
                evidence: Vec::new(),
                elapsed_ms: None,
            })
        };
        if ssh {
            step("ssh", "Check SSH");
        }
        step("create", "Make the builder");
        step("start", "Start BuildKit");
        step("platforms", "Read what it builds");
        if spec.make_default {
            step("default", "Use it for builds");
        }
        SetupReport { name: spec.name.trim().to_string(), steps, verdict: None, created: false, builder: None }
    }

    fn step(&mut self, id: &str) -> &mut SetupStep {
        let i = self.steps.iter().position(|s| s.id == id).unwrap_or(0);
        &mut self.steps[i]
    }

    fn begin(&mut self, id: &str) -> Instant {
        self.step(id).status = StepStatus::Running;
        Instant::now()
    }

    fn end(&mut self, id: &str, started: Instant, status: StepStatus, summary: impl Into<String>, evidence: Option<Evidence>) {
        let step = self.step(id);
        step.status = status;
        step.summary = summary.into();
        step.elapsed_ms = Some(started.elapsed().as_millis() as u64);
        step.evidence.extend(evidence);
    }

    /// The rest of the steps can't run.
    fn skip_rest(&mut self) {
        for step in self.steps.iter_mut().filter(|s| s.status == StepStatus::Pending) {
            step.status = StepStatus::Skipped;
            step.summary = "Not run.".into();
        }
    }

    fn fail(&mut self, summary: String, fix: Option<String>) {
        self.skip_rest();
        self.verdict = Some(Verdict { status: StepStatus::Fail, summary, fix, snippet: None });
    }
}

fn evidence(command: String, output: &str) -> Evidence {
    Evidence { command, output: output.trim().to_string() }
}

/// Makes the builder `spec` describes, reporting each step as it changes.
pub async fn create(backend: &Backend, spec: &NewBuilder, token: CancellationToken, mut on_report: impl FnMut(&SetupReport)) -> EngineResult<SetupReport> {
    let create_args = backend.args_create_builder(spec)?;
    let endpoint = spec.endpoint()?;
    let name = builders::checked_name(&spec.name)?;
    if backend.builders().await.is_ok_and(|list| list.iter().any(|b| b.name == name)) {
        return Err(EngineError::InvalidInput(format!("There's already a builder called {name}. Choose another name.")));
    }
    let mut report = SetupReport::new(spec, matches!(endpoint, Some(Endpoint::Ssh { .. })));
    on_report(&report);

    if let Some(ssh @ Endpoint::Ssh { host, .. }) = &endpoint {
        let started = report.begin("ssh");
        on_report(&report);
        let (exe, args) = backend.ssh_check(ssh)?;
        let command = format!("ssh {}", args.iter().skip_while(|a| *a != "-o").cloned().collect::<Vec<_>>().join(" "));
        let out = tokio::select! {
            _ = token.cancelled() => return Err(EngineError::Cancelled),
            out = cli::capture(&exe, &args, SSH_TIMEOUT) => out,
        };
        match out {
            Ok(c) if c.success => {
                let version = c.stdout.lines().next().unwrap_or_default().trim().to_string();
                report.end(
                    "ssh",
                    started,
                    StepStatus::Pass,
                    format!("{host} answers, without asking for a password, and has {}.", if version.is_empty() { "buildctl".into() } else { version.clone() }),
                    Some(evidence(command, &version)),
                );
            }
            Ok(c) => {
                let said = format!("{}\n{}", c.stderr, c.stdout);
                let why = builders::explain_ssh(&said, ssh);
                report.end("ssh", started, StepStatus::Fail, why.clone(), Some(evidence(command, &said)));
                report.fail(format!("Quayside didn't make {name}"), Some(why));
                on_report(&report);
                return Ok(report);
            }
            Err(e) => {
                let why = builders::explain_ssh(&e.to_string(), ssh);
                report.end("ssh", started, StepStatus::Fail, why.clone(), Some(evidence(command, &e.to_string())));
                report.fail(format!("Quayside didn't make {name}"), Some(why));
                on_report(&report);
                return Ok(report);
            }
        }
    }

    let started = report.begin("create");
    on_report(&report);
    let made = backend.run(create_args.clone(), ACTION_TIMEOUT).await;
    builders::forget_builders(backend);
    match made {
        Ok(out) => {
            report.created = true;
            report.end(
                "create",
                started,
                StepStatus::Pass,
                format!("Made {name} with the {} driver.", spec.driver.name()),
                Some(evidence(shown(&create_args), &out)),
            );
        }
        Err(e) => {
            let why = builders::explain_failure(&e.to_string(), None);
            report.end(
                "create",
                started,
                StepStatus::Fail,
                why.clone(),
                Some(evidence(shown(&create_args), &format!("{e}\n{}", e.detail().unwrap_or_default()))),
            );
            report.fail(format!("Quayside didn't make {name}"), None);
            on_report(&report);
            return Ok(report);
        }
    }
    on_report(&report);

    let started = report.begin("start");
    on_report(&report);
    let start_args = backend.args_start_builder(&name)?;
    let mut tail: VecDeque<String> = VecDeque::new();
    let mut latest = String::new();
    let mut changed = false;
    let streamed = tokio::time::timeout(
        START_TIMEOUT,
        stream_lines(&backend.exe, &backend.argv(start_args.clone()), token.clone(), |signal| match signal {
            Signal::Line { text, .. } => {
                let line = crate::engine::parse::strip_ansi(&text).trim().to_string();
                if line.is_empty() {
                    return;
                }
                // `#1 pulling image moby/buildkit:buildx-stable-1 32.1s done` → what it's doing.
                if let Some(body) = line.strip_prefix('#').and_then(|r| r.split_once(' ')).map(|(_, b)| b.trim())
                    && !body.starts_with("DONE")
                    && !body.starts_with('[')
                {
                    latest = body.to_string();
                    changed = true;
                }
                if tail.len() == EVIDENCE_LINES {
                    tail.pop_front();
                }
                tail.push_back(line);
            }
            Signal::Tick if changed => {
                changed = false;
                report.step("start").summary = format!("{}…", latest.trim_end_matches(" done"));
                on_report(&report);
            }
            _ => {}
        }),
    )
    .await
    .unwrap_or(Err(EngineError::Timeout(START_TIMEOUT.as_secs())));
    let output = tail.iter().cloned().collect::<Vec<_>>().join("\n");
    let endpoint_url = endpoint.as_ref().map(Endpoint::url);
    match streamed {
        Ok(()) => report.end("start", started, StepStatus::Pass, "BuildKit is running.", Some(evidence(shown(&start_args), &output))),
        Err(EngineError::Cancelled) => {
            report.end("start", started, StepStatus::Skipped, "Stopped before BuildKit answered.", Some(evidence(shown(&start_args), &output)));
            report.skip_rest();
            on_report(&report);
            return Err(EngineError::Cancelled);
        }
        Err(e) => {
            let why = builders::explain_failure(&e.to_string(), endpoint_url.as_deref());
            report.end("start", started, StepStatus::Fail, why.clone(), Some(evidence(shown(&start_args), &output)));
            report.fail(
                format!("{name} was made, but BuildKit didn't start"),
                Some(format!("{why} Remove {name}, or fix what's wrong and start it again from its menu.")),
            );
            on_report(&report);
            return Ok(report);
        }
    }
    on_report(&report);

    let started = report.begin("platforms");
    on_report(&report);
    builders::forget_builders(backend);
    let listed = backend.builders().await.ok().and_then(|list| list.into_iter().find(|b| b.name == name));
    match &listed {
        Some(b) => {
            let shown_platforms = match b.platforms.len() {
                0 => "BuildKit didn't say which platforms it builds.".to_string(),
                1..=3 => format!("Builds {}.", crate::engine::bake::list_words(&b.platforms)),
                n => format!("Builds {} and {} more.", b.platforms[..3].join(", "), n - 3),
            };
            let version = b.buildkit.as_deref().map(|v| format!("BuildKit {v}. ")).unwrap_or_default();
            report.end("platforms", started, StepStatus::Pass, format!("{version}{shown_platforms}"), None);
        }
        None => report.end("platforms", started, StepStatus::Warn, "docker buildx ls doesn't list it yet.".to_string(), None),
    }
    report.builder = listed;
    on_report(&report);

    if spec.make_default {
        let started = report.begin("default");
        on_report(&report);
        let use_args = backend.args_use_builder(&name)?;
        let used = backend.run(use_args.clone(), ACTION_TIMEOUT).await;
        builders::forget_builders(backend);
        match used {
            Ok(out) => report.end(
                "default",
                started,
                StepStatus::Pass,
                format!("docker build and Quayside's builds use {name} now."),
                Some(evidence(shown(&use_args), &out)),
            ),
            Err(e) => report.end(
                "default",
                started,
                StepStatus::Warn,
                format!("{name} works, but it isn't the default: {e}"),
                Some(evidence(shown(&use_args), &e.to_string())),
            ),
        }
    }
    let warned = report.steps.iter().any(|s| s.status == StepStatus::Warn);
    report.verdict =
        Some(Verdict { status: if warned { StepStatus::Warn } else { StepStatus::Pass }, summary: format!("{name} is ready"), fix: None, snippet: None });
    on_report(&report);
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{builders::RemoteTls, model::EngineKind};

    fn docker() -> Backend {
        Backend { kind: EngineKind::Docker, exe: "docker.exe".into(), prefix: Vec::new() }
    }

    #[test]
    fn shows_every_command_before_making_a_builder() {
        let spec = NewBuilder {
            name: "multiarch".into(),
            driver: NewDriver::DockerContainer { image: None },
            platforms: vec!["linux/amd64".into(), "linux/arm64".into()],
            load: true,
            make_default: true,
        };
        let steps = plan(&docker(), &spec).unwrap();
        assert_eq!(
            steps.iter().map(|s| s.command.as_str()).collect::<Vec<_>>(),
            [
                "docker buildx create --name multiarch --driver docker-container --platform linux/amd64,linux/arm64 --driver-opt default-load=true",
                "docker buildx inspect --bootstrap multiarch",
                "docker buildx use multiarch"
            ]
        );
        let in_wsl = Backend { kind: EngineKind::Docker, exe: "wsl.exe".into(), prefix: ["-d", "Ubuntu", "--exec", "docker"].map(String::from).to_vec() };
        let ssh = NewBuilder { driver: NewDriver::Remote { endpoint: "ssh://me@pi:2222".into(), tls: None }, make_default: false, ..spec.clone() };
        let steps = plan(&in_wsl, &ssh).unwrap();
        assert_eq!(steps[0].command, "ssh -o BatchMode=yes -o StrictHostKeyChecking=yes -o ConnectTimeout=10 -p 2222 -l me -- pi buildctl --version");
        assert!(steps[1].command.ends_with("ssh://me@pi:2222") && steps.len() == 3);
        let bad = NewBuilder { driver: NewDriver::Remote { endpoint: "ssh://me@pi".into(), tls: Some(RemoteTls::default()) }, ..spec };
        assert!(plan(&docker(), &bad).is_err(), "a plan checks the settings as creating would");
    }

    #[test]
    fn shows_commands_as_typed() {
        assert_eq!(
            shown(&["buildx".into(), "create".into(), "--driver-opt".into(), "cacert=C:\\My Certs\\ca.pem".into()]),
            "docker buildx create --driver-opt \"cacert=C:\\My Certs\\ca.pem\""
        );
    }
}
