//! The connection test behind Add Remote Engine and each engine's Test: a step timeline like
//! Trace a Request's. SSH client, SSH connects, engine found, version, API reachable, round-trip
//! time; each step resolves with a lamp, a one-line result, its time and the command that
//! reproduces it, then a verdict says what to do. A host key nothing trusts stops it at the second
//! step with the key's fingerprint, and trusting it there (`commands::remote_engine_trust`) lets the
//! test go on. The version step also reads the host's `info` once (`info`), which the engine keeps
//! for the portability check.

use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use super::{
    Identity, RemoteKind,
    forward::Upstream,
    heartbeat::{self, Echo},
    info::{self, HostFacts},
    ssh::{self, Agent, Failure, HostKey, Mode, Probe, Target},
    uri,
};
use crate::engine::{
    docker,
    error::{EngineError, EngineResult},
    model::EngineState,
    parse::{parse_version, version_at_least},
    podman,
};

/// A word with the characters shells read differently. Signing in prints it back, so a login shell
/// that doesn't read `uri::quote`'s quoting is found before Quayside sends it any command.
const QUOTING_PROBE: &str = r#"q'u\o"t e$d*;#!"#;

/// What someone typed in Add Remote Engine, before it's checked.
#[derive(Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Draft {
    pub name: String,
    pub kind: RemoteKind,
    pub host: String,
    #[serde(default)]
    pub user: Option<String>,
    #[serde(default)]
    pub port: Option<u32>,
    pub identity: Identity,
}

/// A draft with every field checked.
#[derive(Clone, Debug, PartialEq)]
pub struct Checked {
    pub name: String,
    pub kind: RemoteKind,
    pub host: String,
    pub user: Option<String>,
    pub port: Option<u16>,
    pub identity: Identity,
}

impl Draft {
    pub fn check(&self) -> EngineResult<Checked> {
        let identity = match &self.identity {
            Identity::Agent => Identity::Agent,
            Identity::Key { path } => {
                let path = path.trim();
                if path.is_empty() || !Path::new(path).is_absolute() {
                    return Err(EngineError::InvalidInput("Choose the key file, or use the SSH agent.".into()));
                }
                if !Path::new(path).is_file() {
                    return Err(EngineError::InvalidInput(format!("There's no key file at {path}.")));
                }
                Identity::Key { path: path.to_string() }
            }
        };
        Ok(Checked {
            name: uri::name(&self.name)?,
            kind: self.kind,
            host: uri::host(&self.host)?,
            user: uri::user(self.user.as_deref())?,
            port: uri::port(self.port)?,
            identity,
        })
    }
}

impl Checked {
    pub fn target(&self, ssh: PathBuf, data_dir: &Path) -> Target {
        Target {
            ssh,
            host: self.host.clone(),
            user: self.user.clone(),
            port: self.port,
            key: match &self.identity {
                Identity::Key { path } => Some(PathBuf::from(path)),
                Identity::Agent => None,
            },
            known_hosts: vec![super::known_hosts(data_dir), PathBuf::from("~/.ssh/known_hosts")],
            control: ssh::control_dir(),
        }
    }
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum StepStatus {
    Pending,
    Running,
    Pass,
    Warn,
    Fail,
    Skipped,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct Evidence {
    pub command: String,
    pub output: String,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Step {
    pub id: &'static str,
    pub title: &'static str,
    pub status: StepStatus,
    pub summary: String,
    pub explanation: Option<String>,
    pub evidence: Vec<Evidence>,
    pub elapsed_ms: Option<u64>,
}

/// What the verdict's button does.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum NextStep {
    /// Trust the host key the report shows, then test again.
    Trust,
    /// Add the engine (or use it, when it's added already).
    Add,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Verdict {
    pub status: StepStatus,
    pub summary: String,
    pub fix: Option<String>,
    pub snippet: Option<String>,
    pub next: Option<NextStep>,
}

/// A host key the host offered that nothing here trusts yet.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Offered {
    #[serde(flatten)]
    pub key: HostKey,
    /// The host as ssh named it.
    pub host: String,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub target: String,
    pub kind: RemoteKind,
    pub started_ms: u64,
    pub steps: Vec<Step>,
    pub verdict: Option<Verdict>,
    pub host_key: Option<Offered>,
    /// The engine's version, once read.
    pub version: Option<String>,
    pub latency_ms: Option<u32>,
    /// Podman's API socket on the host.
    pub socket: Option<String>,
    /// What the host name resolves to in `~/.ssh/config`, for port links.
    pub host_name: Option<String>,
    /// What the host's `info` said about it, for the portability check.
    pub facts: Option<HostFacts>,
    /// A command that fixes a step's warning, by the step's id, for the verdict to offer.
    #[serde(skip)]
    pub snippets: Vec<(&'static str, String)>,
}

const STEPS: [(&str, &str); 6] = [
    ("client", "SSH client"),
    ("connect", "SSH connects"),
    ("engine", "Engine found"),
    ("version", "Version"),
    ("api", "API reachable"),
    ("latency", "Round-trip time"),
];

impl Report {
    pub fn new(target: String, kind: RemoteKind) -> Self {
        let steps = STEPS
            .iter()
            .map(|(id, title)| Step {
                id,
                title,
                status: StepStatus::Pending,
                summary: String::new(),
                explanation: None,
                evidence: Vec::new(),
                elapsed_ms: None,
            })
            .collect();
        Report {
            target,
            kind,
            started_ms: crate::engine::build::now_ms(),
            steps,
            verdict: None,
            host_key: None,
            version: None,
            latency_ms: None,
            socket: None,
            host_name: None,
            facts: None,
            snippets: Vec::new(),
        }
    }

    fn step(&mut self, id: &str) -> &mut Step {
        let at = self.steps.iter().position(|s| s.id == id).unwrap_or(0);
        &mut self.steps[at]
    }

    /// The verdict from the first failed step, else a warning, else a pass.
    fn conclude(&mut self, host: &str, kind: RemoteKind) {
        for step in &mut self.steps {
            if step.status == StepStatus::Pending {
                step.status = StepStatus::Skipped;
            }
        }
        if self.verdict.is_some() {
            return;
        }
        let version = self.version.clone().unwrap_or_default();
        let away = self.latency_ms.map(|ms| format!(", {ms} ms away")).unwrap_or_default();
        let warned = self.steps.iter().find(|s| s.status == StepStatus::Warn);
        self.verdict = Some(match warned {
            Some(first) => {
                // A slow round trip is already in "N ms away"; say what it means instead.
                let why = match first.id {
                    "latency" if self.latency_ms.is_some() => "Lists refresh more slowly at that distance.".to_string(),
                    _ => first.summary.trim_end_matches('.').to_string() + ".",
                };
                Verdict {
                    status: StepStatus::Warn,
                    summary: format!("{} {version} on {host} works{away}. {why}", kind.display_name()),
                    fix: first.explanation.clone(),
                    snippet: self.snippets.iter().find(|(id, _)| *id == first.id).map(|(_, s)| s.clone()),
                    next: Some(NextStep::Add),
                }
            }
            None => Verdict {
                status: StepStatus::Pass,
                summary: format!("{} {version} on {host} is ready{away}.", kind.display_name()),
                fix: None,
                snippet: None,
                next: Some(NextStep::Add),
            },
        });
    }
}

/// How a step's command reads for someone to run themselves: `ssh -p 2222 dev@build-box docker ps`.
pub fn shown(target: &Target, words: &[&str]) -> String {
    let mut parts = vec!["ssh".to_string()];
    if let Some(port) = target.port {
        parts.push(format!("-p {port}"));
    }
    if let Some(key) = &target.key {
        let key = key.display().to_string();
        parts.push(format!("-i {}", if key.contains(' ') { format!("\"{key}\"") } else { key }));
    }
    parts.push(target.destination());
    parts.extend(words.iter().map(|w| uri::quote(w)));
    parts.join(" ")
}

fn ms(started: Instant) -> Option<u64> {
    Some(started.elapsed().as_millis() as u64)
}

fn tail(text: &str) -> String {
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    lines[lines.len().saturating_sub(12)..].join("\n")
}

/// The Docker group fix, for a daemon socket the user may not open.
fn socket_fix(user: Option<&str>) -> String {
    let user = user.unwrap_or("$USER");
    format!("sudo usermod -aG docker {user}")
}

/// `ssh -G`'s answer for the host: what it connects to after `~/.ssh/config`.
pub fn resolved_host(ssh_g: &str) -> Option<String> {
    ssh_g.lines().find_map(|l| {
        let (key, value) = l.trim().split_once(' ')?;
        key.eq_ignore_ascii_case("hostname").then(|| value.trim().to_string()).filter(|v| !v.is_empty())
    })
}

/// What the target's host name resolves to through `~/.ssh/config` (`ssh -G`), without connecting.
pub async fn resolve_host(target: &Target) -> Option<String> {
    let mut args = vec!["-G".to_string()];
    if let Some(port) = target.port {
        args.extend(["-p".into(), port.to_string()]);
    }
    args.extend(["--".into(), target.destination()]);
    let out = crate::engine::cli::capture(&target.ssh, &args, Duration::from_secs(10)).await.ok()?;
    resolved_host(&out.stdout)
}

/// Runs the test, sending the report after each change. Stops early on a failed step.
pub async fn run(checked: &Checked, data_dir: &Path, cancel: &CancellationToken, send: &mut (dyn FnMut(&Report) + Send)) -> Report {
    let label = uri::destination(checked.user.as_deref(), &uri::url_host(&checked.host)) + &checked.port.map(|p| format!(":{p}")).unwrap_or_default();
    let mut report = Report::new(label, checked.kind);
    send(&report);
    let host = checked.name.clone();
    let result = steps(checked, data_dir, cancel, &mut report, send).await;
    if let Err(verdict) = result {
        report.verdict = Some(verdict);
    }
    report.conclude(&host, checked.kind);
    send(&report);
    report
}

fn fail(step: &mut Step, started: Instant, failure: &Failure, host: &str, key: Option<&Path>) -> Verdict {
    step.status = StepStatus::Fail;
    step.summary = failure.message(host);
    step.explanation = failure.fix(key);
    step.elapsed_ms = ms(started);
    Verdict { status: StepStatus::Fail, summary: failure.message(host), fix: failure.fix(key), snippet: None, next: None }
}

fn cancelled() -> Verdict {
    Verdict { status: StepStatus::Skipped, summary: "The test was stopped.".into(), fix: None, snippet: None, next: None }
}

async fn steps(
    checked: &Checked,
    data_dir: &Path,
    cancel: &CancellationToken,
    report: &mut Report,
    send: &mut (dyn FnMut(&Report) + Send),
) -> Result<(), Verdict> {
    let host = checked.name.as_str();
    let kind = checked.kind;
    let program = kind.program();

    // ── SSH client ──
    let started = Instant::now();
    report.step("client").status = StepStatus::Running;
    send(report);
    let Some(client) = ssh::client() else {
        let step = report.step("client");
        step.status = StepStatus::Fail;
        let (summary, fix, snippet) = if cfg!(windows) {
            (
                "Windows' OpenSSH Client isn't installed.".to_string(),
                "Turn it on in Settings > System > Optional features > OpenSSH Client, then test again. An administrator can also run this:".to_string(),
                Some("Add-WindowsCapability -Online -Name OpenSSH.Client~~~~0.0.1.0".to_string()),
            )
        } else {
            ("There's no ssh command on this computer.".to_string(), "Install the OpenSSH client from your package manager, then test again.".to_string(), None)
        };
        step.summary = summary.clone();
        step.explanation = Some(fix.clone());
        step.elapsed_ms = ms(started);
        return Err(Verdict { status: StepStatus::Fail, summary, fix: Some(fix), snippet, next: None });
    };
    let version = ssh::version(&client).await.unwrap_or_else(|| "OpenSSH".into());
    let target = checked.target(client.clone(), data_dir);
    let mut warning: Option<(String, String, Option<String>)> = None;
    let mut summary = version.clone();
    match &checked.identity {
        Identity::Key { path } => {
            let key = ssh::inspect_key(Path::new(path));
            if let Some(problem) = &key.problem {
                let step = report.step("client");
                step.status = StepStatus::Fail;
                step.summary = problem.clone();
                step.elapsed_ms = ms(started);
                return Err(Verdict { status: StepStatus::Fail, summary: problem.clone(), fix: None, snippet: None, next: None });
            }
            if key.encrypted && !agent_holds(&client, key.key.as_ref()).await {
                let message = format!("The key at {path} needs its passphrase, and Quayside never asks for one.");
                let fix = "Add it to the SSH agent with ssh-add (it asks for the passphrase once), then test again.".to_string();
                let step = report.step("client");
                step.status = StepStatus::Fail;
                step.summary = message.clone();
                step.explanation = Some(fix.clone());
                step.elapsed_ms = ms(started);
                return Err(Verdict { status: StepStatus::Fail, summary: message, fix: Some(fix), snippet: Some(format!("ssh-add \"{path}\"")), next: None });
            }
            if let Some(k) = &key.key {
                summary.push_str(&format!(", key {} {}", k.key_type, k.fingerprint));
            }
        }
        Identity::Agent => match ssh::agent(&client).await {
            Agent::Ready { keys } => summary.push_str(&format!(", the agent holds {keys} {}", if keys == 1 { "key" } else { "keys" })),
            Agent::Empty => {
                warning = Some(("The SSH agent holds no keys.".into(), "Add one with ssh-add, or choose a key file.".into(), Some("ssh-add".into())))
            }
            Agent::Disabled => {
                warning = Some((
                    "Windows' OpenSSH Authentication Agent service is disabled.".into(),
                    "Keys without a passphrase still work. To use the agent, an administrator can start the service; Quayside doesn't change services.".into(),
                    Some(ssh::START_AGENT.into()),
                ))
            }
            Agent::Stopped if cfg!(windows) => {
                warning = Some((
                    "Windows' OpenSSH Authentication Agent service isn't running.".into(),
                    "Keys without a passphrase still work. To use the agent, an administrator can start the service; Quayside doesn't change services.".into(),
                    Some(ssh::START_AGENT.into()),
                ))
            }
            Agent::Stopped => {
                warning = Some((
                    "No SSH agent is running.".into(),
                    "Keys without a passphrase still work. Start an agent and add your key with ssh-add to use one with a passphrase.".into(),
                    None,
                ))
            }
            Agent::Unknown => {}
        },
    }
    let step = report.step("client");
    step.elapsed_ms = ms(started);
    step.evidence = vec![Evidence { command: "ssh -V".into(), output: version.clone() }];
    match &warning {
        Some((message, fix, snippet)) => {
            step.status = StepStatus::Warn;
            step.summary = message.clone();
            step.explanation = Some(fix.clone());
            if let Some(snippet) = snippet {
                step.evidence.push(Evidence { command: snippet.clone(), output: String::new() });
                report.snippets.push(("client", snippet.clone()));
            }
        }
        None => {
            step.status = StepStatus::Pass;
            step.summary = summary;
        }
    }
    send(report);
    if cancel.is_cancelled() {
        return Err(cancelled());
    }

    // ── SSH connects ──
    let started = Instant::now();
    report.step("connect").status = StepStatus::Running;
    send(report);
    report.host_name = resolve_host(&target).await;
    let scratch = super::scratch_dir(data_dir);
    let probe = tokio::select! {
        _ = cancel.cancelled() => return Err(cancelled()),
        probe = ssh::probe(&target, &scratch) => probe,
    };
    let key = target.key.clone();
    match probe {
        Err(failure) => return Err(fail(report.step("connect"), started, &failure, host, key.as_deref())),
        Ok(Probe::New(lines)) => {
            let offered = lines.iter().find_map(|l| ssh::known_hosts_key(l));
            let file = ssh::host_key_file(offered.as_ref().map(|k| k.key_type.as_str()).unwrap_or_default());
            let step = report.step("connect");
            step.status = StepStatus::Fail;
            step.elapsed_ms = ms(started);
            step.summary = format!("{host} offered a host key nothing on this computer trusts yet.");
            step.explanation = Some(format!("Compare the fingerprint with {host}'s own (on {host}, run: ssh-keygen -lf {file}). Trust it only if they match."));
            step.evidence = vec![Evidence { command: shown(&target, &["true"]), output: lines.join("\n") }];
            let fingerprint = offered.as_ref().map(|k| format!("{} {}", k.key_type, k.fingerprint)).unwrap_or_default();
            report.host_key = offered.map(|key| Offered { key, host: target.label() });
            return Err(Verdict {
                status: StepStatus::Fail,
                summary: format!("Check {host}'s host key, {fingerprint}, before you trust it."),
                fix: Some("Trusting it records it in Quayside's own known_hosts; your ~/.ssh is left as it is.".into()),
                snippet: None,
                next: Some(NextStep::Trust),
            });
        }
        Ok(Probe::Known) => {}
    }
    let echo = ["printf", "%s", QUOTING_PROBE];
    let args = target.command(Mode::Verbose, &echo.map(String::from), false);
    let signed_in = tokio::select! {
        _ = cancel.cancelled() => return Err(cancelled()),
        out = crate::engine::cli::capture(&target.ssh, &args, ssh::QUICK) => out,
    };
    let out = signed_in.map_err(|e| fail(report.step("connect"), started, &Failure::Other(e.to_string()), host, key.as_deref()))?;
    if !out.success {
        let failure = ssh::explain(&out.stderr).unwrap_or_else(|| {
            Failure::Other(
                crate::engine::cli::meaningful_lines(&out.stderr).last().map(|l| l.to_string()).unwrap_or_else(|| "ssh stopped without saying why.".into()),
            )
        });
        let verdict = fail(report.step("connect"), started, &failure, host, key.as_deref());
        report.step("connect").evidence = vec![Evidence { command: shown(&target, &echo), output: tail(&out.stderr) }];
        return Err(verdict);
    }
    if !out.stdout.ends_with(QUOTING_PROBE) {
        let step = report.step("connect");
        step.status = StepStatus::Fail;
        step.elapsed_ms = ms(started);
        step.summary = format!("The login shell on {host} changed a word Quayside sent, so commands wouldn't reach the engine as written.");
        let fix = "Make the account's login shell sh, bash, zsh, dash or fish (for example, chsh -s /bin/bash), then test again.".to_string();
        step.explanation = Some(fix.clone());
        step.evidence = vec![Evidence { command: shown(&target, &echo), output: tail(&out.stdout) }];
        return Err(Verdict { status: StepStatus::Fail, summary: step.summary.clone(), fix: Some(fix), snippet: None, next: None });
    }
    let (host_key, method) = ssh::verbose_facts(&out.stderr);
    let step = report.step("connect");
    step.status = StepStatus::Pass;
    step.elapsed_ms = ms(started);
    let who = target.user.clone().map(|u| format!(" as {u}")).unwrap_or_default();
    let how = method.map(|m| format!(" with {m}")).unwrap_or_default();
    let which = host_key.map(|k| format!("; host key {} {}", k.key_type, k.fingerprint)).unwrap_or_default();
    step.summary = format!("Signed in{who}{how}{which}");
    step.evidence = vec![Evidence { command: shown(&target, &echo), output: String::new() }];
    send(report);

    // ── Engine found ──
    let started = Instant::now();
    report.step("engine").status = StepStatus::Running;
    send(report);
    let lookup = ["command", "-v", program];
    let found = tokio::select! {
        _ = cancel.cancelled() => return Err(cancelled()),
        found = target.run(&lookup, ssh::QUICK) => found,
    };
    let found = found.map_err(|f| fail(report.step("engine"), started, &f, host, key.as_deref()))?;
    let path = found.stdout.lines().map(str::trim).find(|l| !l.is_empty()).map(str::to_string);
    let step = report.step("engine");
    step.elapsed_ms = ms(started);
    step.evidence = vec![Evidence { command: shown(&target, &["command", "-v", program]), output: found.stdout.trim().to_string() }];
    let Some(path) = path.filter(|_| found.success) else {
        step.status = StepStatus::Fail;
        step.summary = format!("There's no {program} command on {host}, at least not on the PATH SSH sessions get.");
        let fix = match kind {
            RemoteKind::Docker => format!("Install Docker Engine on {host} (docs.docker.com/engine/install), then test again."),
            RemoteKind::Podman => format!("Install Podman 5 or later on {host} (podman.io/docs/installation), then test again."),
        };
        step.explanation = Some(fix.clone());
        return Err(Verdict { status: StepStatus::Fail, summary: step.summary.clone(), fix: Some(fix), snippet: None, next: None });
    };
    step.status = StepStatus::Pass;
    step.summary = path;
    send(report);

    // ── Version ──
    let started = Instant::now();
    report.step("version").status = StepStatus::Running;
    send(report);
    let words: Vec<&str> = match kind {
        RemoteKind::Docker => vec!["docker", "version", "--format", "{{json .}}"],
        RemoteKind::Podman => vec!["podman", "version", "--format", "json"],
    };
    let out = tokio::select! {
        _ = cancel.cancelled() => return Err(cancelled()),
        out = target.run(&words, ssh::QUICK) => out,
    };
    let out = out.map_err(|f| fail(report.step("version"), started, &f, host, key.as_deref()))?;
    let read = read_version(kind, &out.stdout, &out.stderr, checked.user.as_deref());
    let mut evidence = vec![Evidence { command: shown(&target, &words), output: tail(&format!("{}\n{}", out.stdout, out.stderr)) }];
    let version = match read {
        Ok(version) => version,
        Err((message, fix)) => {
            let step = report.step("version");
            step.elapsed_ms = ms(started);
            step.evidence = evidence;
            step.status = StepStatus::Fail;
            step.summary = message.clone();
            step.explanation = fix.clone();
            return Err(Verdict { status: StepStatus::Fail, summary: message, fix, snippet: None, next: None });
        }
    };
    // One `info` for what the host is (its processor, rootless or not, cgroups, runtimes and GPUs),
    // kept with the engine for the portability check, which then never asks the host itself.
    // Podman's also names its API socket.
    let words = info::command(kind);
    let read = tokio::select! {
        _ = cancel.cancelled() => return Err(cancelled()),
        out = target.run(&words, ssh::QUICK) => out,
    };
    if let Ok(out) = &read
        && out.success
    {
        report.facts = info::read(kind, &out.stdout).map(|facts| HostFacts { read_ms: crate::engine::build::now_ms(), ..facts });
        if kind == RemoteKind::Podman {
            report.socket = info::podman_socket(&out.stdout).and_then(|s| crate::dockerapi::upstream::podman_socket(&s)).filter(|s| s.starts_with('/'));
        }
    }
    evidence.push(Evidence { command: shown(&target, &words), output: report.facts.as_ref().map(HostFacts::summary).unwrap_or_default() });
    let summary = match &report.facts {
        Some(facts) => format!("{} {version} on {}", kind.display_name(), facts.summary()),
        None => format!("{} {version}", kind.display_name()),
    };
    let step = report.step("version");
    step.elapsed_ms = ms(started);
    step.evidence = evidence;
    step.status = StepStatus::Pass;
    step.summary = summary;
    report.version = Some(version);
    send(report);

    // ── API reachable ──
    let started = Instant::now();
    report.step("api").status = StepStatus::Running;
    send(report);
    if kind == RemoteKind::Podman && report.socket.is_none() && report.facts.is_none() {
        let socket = target.run(&["podman", "info", "--format", "{{.Host.RemoteSocket.Path}}"], ssh::QUICK).await.ok().map(|o| o.stdout.trim().to_string());
        report.socket = socket.and_then(|s| crate::dockerapi::upstream::podman_socket(&s)).filter(|s| s.starts_with('/'));
    }
    let dial = [program, "system", "dial-stdio"];
    let upstream = Upstream::new(target.ssh.clone(), target.command(Mode::Normal, &dial.iter().map(|w| w.to_string()).collect::<Vec<_>>(), false));
    let pinged = tokio::select! {
        _ = cancel.cancelled() => return Err(cancelled()),
        pinged = tokio::time::timeout(ssh::QUICK, upstream.warm()) => pinged.unwrap_or_else(|_| Err("It didn't answer within 30 seconds.".into())),
    };
    upstream.drain();
    let step = report.step("api");
    step.elapsed_ms = ms(started);
    step.evidence = vec![Evidence { command: format!("{} (then GET /_ping)", shown(&target, &dial)), output: String::new() }];
    match pinged {
        Ok((took, api)) => {
            step.status = StepStatus::Pass;
            let api = api.map(|v| format!(", API {v}")).unwrap_or_default();
            step.summary = format!("Answered in {} ms through {program} system dial-stdio{api}", took.as_millis());
        }
        Err(e) if kind == RemoteKind::Podman => {
            step.status = StepStatus::Warn;
            step.summary = "Podman's API socket isn't on, so Docker clients can't reach this engine through Quayside.".into();
            let command = match checked.user.as_deref() {
                Some("root") => "systemctl enable --now podman.socket",
                _ => "systemctl --user enable --now podman.socket",
            };
            step.explanation = Some(format!("Quayside's own calls still work. To turn the socket on, run this on {host}:"));
            step.evidence[0].output = e;
            step.evidence.push(Evidence { command: command.into(), output: String::new() });
            report.snippets.push(("api", command.into()));
        }
        Err(e) => {
            step.status = StepStatus::Fail;
            step.summary = format!("docker system dial-stdio didn't reach the daemon: {e}");
            step.evidence[0].output = e.clone();
            return Err(Verdict {
                status: StepStatus::Fail,
                summary: step.summary.clone(),
                fix: Some("Check that dockerd is running on the host: sudo systemctl status docker".into()),
                snippet: None,
                next: None,
            });
        }
    }
    send(report);

    // ── Round-trip time ──
    let started = Instant::now();
    report.step("latency").status = StepStatus::Running;
    send(report);
    let sampled = tokio::select! {
        _ = cancel.cancelled() => return Err(cancelled()),
        sampled = async {
            let (mut echo, _) = Echo::open(&target).await?;
            echo.sample(5).await
        } => sampled,
    };
    let step = report.step("latency");
    step.elapsed_ms = ms(started);
    step.evidence = vec![Evidence { command: shown(&target, &["cat"]), output: String::new() }];
    match sampled.ok().and_then(|s| heartbeat::median(&s)) {
        Some(median) => {
            report.latency_ms = Some(median);
            let step = report.step("latency");
            if median >= heartbeat::SLOW_MS {
                step.status = StepStatus::Warn;
                step.summary = format!("{median} ms (median of 5), so lists refresh more slowly.");
                step.explanation = Some("Each refresh makes a few round trips. A host closer to you, or a faster link, shortens them.".into());
            } else {
                step.status = StepStatus::Pass;
                step.summary = format!("{median} ms (median of 5)");
            }
        }
        None => {
            let step = report.step("latency");
            step.status = StepStatus::Warn;
            step.summary = "Quayside couldn't time an echo, so the engine shows no latency.".into();
        }
    }
    Ok(())
}

/// Whether the agent holds the key with this public half, so a key with a passphrase still signs.
async fn agent_holds(client: &Path, key: Option<&HostKey>) -> bool {
    let (Some(key), Some(ssh_add)) = (key, ssh::tool(client, "ssh-add")) else { return false };
    match crate::engine::cli::capture(&ssh_add, &["-l".to_string()], Duration::from_secs(10)).await {
        Ok(out) => out.stdout.contains(&key.fingerprint),
        Err(_) => false,
    }
}

/// The engine's version from `docker version` or `podman version`, or what's wrong.
pub fn read_version(kind: RemoteKind, stdout: &str, stderr: &str, user: Option<&str>) -> Result<String, (String, Option<String>)> {
    match kind {
        RemoteKind::Docker => match docker::version_state(stdout, stderr) {
            Some(EngineState::Ready { version }) => Ok(version),
            Some(EngineState::Outdated { version, minimum }) => Err((
                format!("Docker Engine {version} is older than {minimum}, the oldest Quayside supports."),
                Some("Update Docker Engine on the host.".into()),
            )),
            Some(EngineState::Unreachable { reason, .. }) if reason.to_lowercase().contains("permission denied") => Err((
                "The docker CLI there can't open the daemon's socket.".into(),
                Some(format!("Let the user you connect as use Docker: on the host, run {}, then sign in again.", socket_fix(user))),
            )),
            Some(EngineState::Unreachable { reason, .. }) => Err((reason, Some("Start Docker on the host: sudo systemctl start docker".into()))),
            _ => Err(("docker version didn't print its version.".into(), None)),
        },
        RemoteKind::Podman => {
            let value: Option<Value> = stdout.lines().find_map(|l| serde_json::from_str(l.trim()).ok()).or_else(|| serde_json::from_str(stdout.trim()).ok());
            let version =
                value.as_ref().and_then(|v| v.pointer("/Client/Version").or_else(|| v.pointer("/Version"))).and_then(Value::as_str).and_then(parse_version);
            match version {
                Some(v) if version_at_least(&v, podman::MINIMUM_VERSION) => Ok(v),
                Some(v) => Err((
                    format!("Podman {v} is older than {}, the oldest Quayside supports.", podman::MINIMUM_VERSION),
                    Some("Update Podman on the host.".into()),
                )),
                None => Err((
                    crate::engine::cli::meaningful_lines(stderr)
                        .first()
                        .map(|l| l.to_string())
                        .unwrap_or_else(|| "podman version didn't print its version.".into()),
                    None,
                )),
            }
        }
    }
}
