//! Network Doctor (docs/specs/w2-network-doctor.md), Trace a Request's Through the Host mode: the
//! way out from a container, through where its engine runs and this computer, past the proxy, to
//! a host on the internet. Each hop is a few steps with evidence, independent steps run side by
//! side, and none waits longer than five seconds for an answer.
//!
//! The container's side runs in a probe: the pinned BusyBox (`engine::debug::Toolbox`) in the
//! container's network namespace, or a new container on the engine's default network. TLS from
//! there goes through `exec -i <probe> nc`, with Quayside doing the handshake (`tls`), so both
//! sides' certificate chains can be compared. The probe and any one-shot helper are removed
//! before a run returns, cancelled or not.

pub mod checks;
pub mod host;
#[cfg(test)]
mod live;
pub mod tls;

use std::{
    process::Stdio,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use reqwest::Url;
use serde::Serialize;
use tauri::{State, ipc::Channel};
use tokio::{io::AsyncReadExt, sync::watch};
use tokio_util::sync::CancellationToken;

use crate::{
    engine::{
        ACTION_TIMEOUT, Backend, ObjectType, cli,
        debug::{Toolbox, ensure_toolbox},
        error::{EngineError, EngineResult},
        model::{Container, ContainerState, EngineKind, Support},
        networks::NetworkSubnet,
        proxy::{containers, engines},
        volumes::is_helper,
    },
    http::{self, Config, Purpose, certs, route::Route, settings::Mode},
    locks::LockExt,
    netdiag::{
        facts::{self, ContainerFacts},
        trace::{Connection, Evidence, ProbeOutput, StepStatus, excerpt, parse_connect, parse_probe, probe_args as exec_script, remove_args},
    },
    state::AppState,
    subnets::cidr::{Family, parse_lenient},
};
use checks::*;

const STEP: Duration = Duration::from_secs(STEP_LIMIT_SECS);

/// What the routes step read: this computer's routes, the engine's subnets, and how long it took.
struct RoutesRead {
    routes: Result<Vec<crate::subnets::routes::Route>, String>,
    subnets: Result<Vec<NetworkSubnet>, String>,
    ms: u64,
}

/// Certificates a run found at the top of a chain that isn't public, so Trust can add the one the
/// network really sent. Kept for half an hour.
static OFFERED: Mutex<Vec<(String, Vec<u8>, Instant)>> = Mutex::new(Vec::new());

fn offer(der: &[u8]) {
    let fingerprint = certs::fingerprint(der);
    let mut offered = OFFERED.lock_safe();
    offered.retain(|(f, _, at)| *f != fingerprint && at.elapsed() < Duration::from_secs(1800));
    offered.push((fingerprint, der.to_vec(), Instant::now()));
}

fn offered(fingerprint: &str) -> Option<Vec<u8>> {
    OFFERED
        .lock_safe()
        .iter()
        .find(|(f, _, at)| f.eq_ignore_ascii_case(fingerprint.trim()) && at.elapsed() < Duration::from_secs(1800))
        .map(|(_, der, _)| der.clone())
}

fn suffix() -> String {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    format!("{:x}", nanos & 0xffff_ffff_ffff)
}

fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// How Quayside finds its proxy, for sentences.
fn proxy_source(config: &Config) -> String {
    match config.settings.mode {
        Mode::Off => "no proxy".into(),
        Mode::Manual => "Manual".into(),
        Mode::Pac => "an auto-config script".into(),
        Mode::System if config.env.is_some() => "HTTPS_PROXY and the other proxy variables".into(),
        Mode::System => http::system::describe().into(),
    }
}

struct Doctor<'a> {
    backend: &'a Backend,
    plan: Plan,
    image: &'static str,
    helper: String,
    vm_helper: String,
    helper_started: AtomicBool,
    vm_started: AtomicBool,
    /// Whether the pinned BusyBox is on the engine: `None` until known.
    image_ready: watch::Sender<Option<bool>>,
    cancel: CancellationToken,
    report: Mutex<DoctorReport>,
    facts: Mutex<Facts>,
    emit: &'a (dyn Fn(&DoctorReport) + Send + Sync),
    last: Mutex<Instant>,
    dirty: AtomicBool,
}

impl Doctor<'_> {
    fn update(&self, change: impl FnOnce(&mut DoctorReport)) {
        {
            let mut report = self.report.lock_safe();
            change(&mut report);
            report.hops = hops(&self.plan, &report.steps);
        }
        self.dirty.store(true, Ordering::SeqCst);
        if self.last.lock_safe().elapsed() >= Duration::from_millis(100) {
            self.flush();
        }
    }

    /// Sends the report if it changed since it was last sent. Changes are sent at most every
    /// 100 ms; a flusher running beside the steps sends the rest.
    fn flush(&self) {
        if self.dirty.swap(false, Ordering::SeqCst) {
            let report = self.report.lock_safe().clone();
            *self.last.lock_safe() = Instant::now();
            (self.emit)(&report);
        }
    }

    fn has(&self, id: &str) -> bool {
        self.report.lock_safe().steps.iter().any(|s| s.id == id)
    }

    fn start(&self, id: &str) {
        self.update(|r| {
            if let Some(s) = r.steps.iter_mut().find(|s| s.id == id) {
                s.status = StepStatus::Running;
            }
        });
    }

    fn title(&self, id: &str, title: String) {
        self.update(|r| {
            if let Some(s) = r.steps.iter_mut().find(|s| s.id == id) {
                s.title = title;
            }
        });
    }

    fn finish(&self, id: &str, outcome: Outcome, evidence: Vec<Evidence>, elapsed_ms: Option<u64>) {
        self.update(|r| {
            if let Some(s) = r.steps.iter_mut().find(|s| s.id == id) {
                s.status = outcome.status;
                s.summary = outcome.summary;
                s.explanation = outcome.explanation;
                s.evidence = evidence;
                s.elapsed_ms = elapsed_ms;
            }
        });
    }

    fn skip(&self, id: &str, why: impl Into<String>) {
        let why = why.into();
        self.update(|r| {
            if let Some(s) = r.steps.iter_mut().find(|s| s.id == id) {
                s.status = StepStatus::Skipped;
                s.summary = why;
            }
        });
    }

    fn fail(&self, id: &str, summary: impl Into<String>, error: &EngineError, started: Instant) {
        let outcome = Outcome { status: StepStatus::Fail, summary: summary.into(), explanation: Some(error.to_string()) };
        self.finish(id, outcome, Vec::new(), Some(started.elapsed().as_millis() as u64));
    }

    fn facts<T>(&self, read: impl FnOnce(&mut Facts) -> T) -> T {
        read(&mut self.facts.lock_safe())
    }

    fn cli(&self) -> &'static str {
        crate::netdiag::findings::cli_name(self.plan.kind)
    }

    fn shown(&self, args: &[String]) -> String {
        shown(self.plan.kind, args, self.image)
    }

    async fn exec(&self, args: Vec<String>, limit: Duration) -> EngineResult<cli::Captured> {
        cli::capture(&self.backend.exe, &self.backend.argv(args), limit).await
    }

    /// Runs `script` in the probe with `args` as `$1…`.
    async fn script(&self, script: &str, args: &[&str], limit: Duration) -> EngineResult<ProbeOutput> {
        let out = self.exec(exec_script(&self.helper, script, args)?, limit).await?;
        if !out.success && !out.stdout.contains("@@ rc=") && !out.stdout.contains("@@ base=") && !out.stdout.contains("@@ iface=") {
            return Err(cli::command_error(&out.stderr, &out.stdout));
        }
        Ok(parse_probe(&out.stdout))
    }

    fn reproduce(&self, command: &str) -> String {
        reproduce(self.plan.kind, self.plan.source.as_deref(), command)
    }

    // ───────────── The container ─────────────

    async fn container_side(&self, source: Option<&ContainerFacts>, pull: bool) {
        let proxy = self.container_proxy(source).await;
        if !self.start_probe(source, pull).await {
            for id in [id::CONTAINER_DNS, id::CONTAINER_TCP, id::CONTAINER_TLS, id::CONTAINER_MTU] {
                self.skip(id, "Needs the probe container.");
            }
            return;
        }
        tokio::join!(self.container_dns(&proxy), self.container_connect(&proxy), self.container_mtu());
        self.finish_mtu();
    }

    async fn container_proxy(&self, source: Option<&ContainerFacts>) -> ContainerProxy {
        self.start(id::CONTAINER_PROXY);
        let target = &self.plan.target;
        let found = match source {
            Some(c) => checks::container_proxy(&c.env, &target.host, target.tls, true),
            None => {
                let additions = containers::current().await;
                let host = containers::host_name(self.plan.kind, self.backend.in_wsl());
                let vars: Vec<(String, String)> = containers::variables(&additions, &[], false, host, &|_| false);
                checks::container_proxy(&vars, &target.host, target.tls, false)
            }
        };
        let evidence = match source {
            Some(c) => vec![Evidence {
                command: format!("{} inspect --format \"{{{{json .Config.Env}}}}\" {}", self.cli(), c.name),
                output: if found.vars.is_empty() {
                    "(no HTTP_PROXY, HTTPS_PROXY, ALL_PROXY or NO_PROXY)".into()
                } else {
                    found.vars.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("\n")
                },
            }],
            None => Vec::new(),
        };
        if let Some((h, p)) = &found.used {
            self.title(id::CONTAINER_TCP, format!("Connect to the proxy at {} from {}", tls::authority(h, *p), self.plan.source_label));
        }
        self.finish(id::CONTAINER_PROXY, proxy_vars_outcome(&self.plan, &found), evidence, None);
        self.facts(|f| f.container_proxy = Some(found.clone()));
        found
    }

    /// Pulls the pinned BusyBox when needed, then starts the probe. False when it couldn't.
    async fn start_probe(&self, source: Option<&ContainerFacts>, pull: bool) -> bool {
        self.start(id::PROBE);
        let started = Instant::now();
        let mut evidence = Vec::new();
        if pull {
            let mut status = |line: String| {
                self.update(|r| {
                    if let Some(s) = r.steps.iter_mut().find(|s| s.id == id::PROBE) {
                        s.summary = line;
                    }
                });
            };
            match ensure_toolbox(self.backend, Toolbox::Busybox, &self.cancel, &mut status).await {
                Ok(_) => evidence.push(Evidence { command: format!("{} pull {BUSYBOX_SHOWN}", self.cli()), output: "Pulled, pinned by its digest.".into() }),
                Err(e) => {
                    let _ = self.image_ready.send(Some(false));
                    let why = e.to_string();
                    self.finish(
                        id::PROBE,
                        Outcome {
                            status: StepStatus::Fail,
                            summary: format!("Couldn't pull {}", Toolbox::Busybox.name()),
                            explanation: Some(format!(
                                "{why} The engine pulls it over the same network the doctor checks, so the steps from {} may say why.",
                                self.plan.here
                            )),
                        },
                        evidence,
                        Some(started.elapsed().as_millis() as u64),
                    );
                    self.facts(|f| f.helper = Some(Err(why)));
                    return false;
                }
            }
        }
        let _ = self.image_ready.send(Some(true));
        let args = match probe_args(&self.helper, source.map(|s| s.id.as_str()), self.image) {
            Ok(args) => args,
            Err(e) => {
                self.fail(id::PROBE, "Couldn't start the probe", &e, started);
                self.facts(|f| f.helper = Some(Err(e.to_string())));
                return false;
            }
        };
        self.helper_started.store(true, Ordering::SeqCst);
        let out = self.exec(args.clone(), ACTION_TIMEOUT).await;
        let mut display = args.clone();
        if let (Some(ns), Some(s)) = (display.iter_mut().find(|a| a.starts_with("container:")), source) {
            *ns = format!("container:{}", s.name);
        }
        match out {
            Ok(out) if out.success => {
                evidence.push(Evidence { command: self.shown(&display), output: out.stdout.trim().chars().take(12).collect() });
                let summary = match source {
                    Some(s) => format!("Started {} in {} network", Toolbox::Busybox.name(), possessive(&s.name)),
                    None => format!("Started {} in a new container on {} default network", Toolbox::Busybox.name(), possessive(&self.plan.engine)),
                };
                let explanation = match source {
                    Some(s) => format!(
                        "The probe shares {} network namespace, so it sees what {} sees: the same addresses, DNS server and routes. It's removed when the run ends.",
                        possessive(&s.name),
                        s.name
                    ),
                    None => {
                        "A new container gets what any container you run gets: the default network, its DNS server and routes. It's removed when the run ends."
                            .into()
                    }
                };
                self.finish(
                    id::PROBE,
                    Outcome { status: StepStatus::Pass, summary, explanation: Some(explanation) },
                    evidence,
                    Some(started.elapsed().as_millis() as u64),
                );
                self.facts(|f| f.helper = Some(Ok(())));
                true
            }
            Ok(out) => {
                let e = cli::command_error(&out.stderr, &out.stdout);
                self.fail(id::PROBE, "Couldn't start the probe", &e, started);
                self.facts(|f| f.helper = Some(Err(e.to_string())));
                false
            }
            Err(e) => {
                self.fail(id::PROBE, "Couldn't start the probe", &e, started);
                self.facts(|f| f.helper = Some(Err(e.to_string())));
                false
            }
        }
    }

    async fn container_dns(&self, proxy: &ContainerProxy) {
        let host = self.plan.target.host.clone();
        if self.plan.target.literal {
            return self.skip(id::CONTAINER_DNS, format!("No lookup needed: {host} is an IP address."));
        }
        self.start(id::CONTAINER_DNS);
        let started = Instant::now();
        match self.script(&dns_script(), &[&host], STEP + Duration::from_secs(1)).await {
            Ok(probe) => {
                let answer = Answer::from_probe(&probe);
                let outcome = dns_outcome(self.plan.kind, &self.plan.source_label, &host, &answer, proxy.used.is_some());
                let mut output = probe.text.clone();
                if let Some(server) = &answer.server {
                    output = format!("nameserver {server}\n\n{output}");
                }
                let evidence = vec![Evidence { command: self.reproduce(&format!("nslookup {host}.")), output }];
                self.finish(id::CONTAINER_DNS, outcome, evidence, probe.elapsed_ms.or(Some(started.elapsed().as_millis() as u64)));
                self.facts(|f| f.container_dns = Some(answer));
            }
            Err(e) => self.fail(id::CONTAINER_DNS, "Quayside couldn't run the lookup", &e, started),
        }
    }

    /// The name a container reaches a proxy on this computer's loopback by, if any.
    fn proxy_for_containers(&self, proxy: &Url) -> Option<(String, u16)> {
        let host = proxy.host_str()?.trim_matches(['[', ']']).to_string();
        let port = proxy.port_or_known_default().unwrap_or(80);
        if http::bypass::is_loopback(&host) {
            containers::host_name(self.plan.kind, self.backend.in_wsl()).map(|h| (h.to_string(), port))
        } else {
            Some((host, port))
        }
    }

    async fn container_connect(&self, proxy: &ContainerProxy) {
        let target = self.plan.target.clone();
        let (to_host, to_port) = proxy.used.clone().unwrap_or((target.host.clone(), target.port));
        let via_proxy = proxy.used.is_some();
        self.start(id::CONTAINER_TCP);
        let started = Instant::now();
        let wait = CONNECT_WAIT_SECS.to_string();
        let port = to_port.to_string();
        let connection = match self.script(&connect_script(), &[&to_host, &port, &wait], STEP + Duration::from_secs(1)).await {
            Ok(probe) => {
                let connection = parse_connect(&probe, CONNECT_WAIT_SECS);
                let to = tls::authority(&to_host, to_port);
                let outcome = connect_outcome(&self.plan.source_label, &to, &connection, probe.elapsed_ms, !via_proxy && self.plan.proxy.is_some());
                let evidence = vec![Evidence {
                    command: self.reproduce(&format!("nc -z -w {CONNECT_WAIT_SECS} {to_host} {to_port}")),
                    output: if probe.text.is_empty() { format!("(no output; exit code {})", probe.rc.unwrap_or(-1)) } else { probe.text.clone() },
                }];
                self.finish(id::CONTAINER_TCP, outcome, evidence, probe.elapsed_ms);
                connection
            }
            Err(e) => {
                self.fail(id::CONTAINER_TCP, "Quayside couldn't run the connection test", &e, started);
                Connection::Error(e.to_string())
            }
        };
        self.facts(|f| {
            f.container_tcp = Some(connection.clone());
            if via_proxy {
                f.proxy_there = Some(connection.clone());
            }
        });
        if self.has(id::CONTAINER_TLS) {
            if connection == Connection::Open {
                self.container_tls(&to_host, to_port, via_proxy).await;
            } else {
                self.skip(id::CONTAINER_TLS, "Needs a connection.");
            }
        }
        // Whether a container could use Quayside's proxy, for Pass the Proxy's sake.
        if !via_proxy
            && connection != Connection::Open
            && let Some(p) = &self.plan.proxy
        {
            let reach = match self.proxy_for_containers(p) {
                Some((h, port)) => match self.script(&connect_script(), &[&h, &port.to_string(), &wait], STEP + Duration::from_secs(1)).await {
                    Ok(probe) => parse_connect(&probe, CONNECT_WAIT_SECS),
                    Err(e) => Connection::Error(e.to_string()),
                },
                None => Connection::Error(format!("Containers on {} have no name for this computer's loopback, where the proxy listens.", self.plan.engine)),
            };
            self.facts(|f| f.proxy_there = Some(reach));
        }
    }

    async fn container_tls(&self, connect_host: &str, connect_port: u16, via_proxy: bool) {
        self.start(id::CONTAINER_TLS);
        let started = Instant::now();
        let target = self.plan.target.clone();
        let args = match pipe_args(&self.helper, connect_host, connect_port) {
            Ok(args) => args,
            Err(e) => return self.fail(id::CONTAINER_TLS, "Quayside couldn't open a connection from the probe", &e, started),
        };
        let argv = self.backend.argv(args.clone());
        let mut command = cli::command(&self.backend.exe, &argv);
        command.stdin(Stdio::piped());
        let begun = crate::telemetry::start();
        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(e) => return self.fail(id::CONTAINER_TLS, "Quayside couldn't open a connection from the probe", &EngineError::Io(e.to_string()), started),
        };
        let (Some(stdin), Some(stdout), stderr) = (child.stdin.take(), child.stdout.take(), child.stderr.take()) else {
            return self.fail(
                id::CONTAINER_TLS,
                "Quayside couldn't open a connection from the probe",
                &EngineError::Io("The pipe didn't open.".into()),
                started,
            );
        };
        let mut stream = tokio::io::join(stdout, stdin);
        let result = if via_proxy {
            match tokio::time::timeout(STEP, tls::tunnel(&mut stream, &target.host, target.port, None)).await {
                Ok(Ok(())) => {
                    tls::handshake(
                        stream,
                        &target.host,
                        target.port,
                        &target.path,
                        STEP.saturating_sub(started.elapsed()).max(Duration::from_millis(500)),
                        None,
                    )
                    .await
                }
                Ok(Err(failure)) => tls::Tls { failure: Some(failure), ..tls::Tls::default() },
                Err(_) => tls::Tls { failure: Some(tls::Failure::Stalled), ..tls::Tls::default() },
            }
        } else {
            tls::handshake(stream, &target.host, target.port, &target.path, STEP, None).await
        };
        let _ = child.start_kill();
        let mut said = String::new();
        if let Some(mut err) = stderr {
            let mut buf = vec![0u8; 4096];
            if let Ok(Ok(n)) = tokio::time::timeout(Duration::from_millis(300), err.read(&mut buf)).await {
                said = String::from_utf8_lossy(&buf[..n]).trim().to_string();
            }
        }
        let code = tokio::time::timeout(Duration::from_secs(2), child.wait()).await.ok().and_then(Result::ok).and_then(|s| s.code());
        crate::telemetry::process(crate::telemetry::CallKind::Command, &self.backend.exe, &argv, begun, Ok(code));
        let mut result = result;
        result.elapsed_ms = started.elapsed().as_millis() as u64;
        if let Some(tls::Failure::Closed(None)) = &result.failure
            && !said.is_empty()
        {
            result.failure = Some(tls::Failure::Closed(Some(said.clone())));
        }
        if result.anchor == tls::Anchor::Private
            && let Some(der) = &result.top_der
        {
            offer(der);
        }
        let mut outcome = tls_outcome(&self.plan.source_label, &target.host, &result, false);
        if let (Some(tls::Failure::Closed(Some(why))), StepStatus::Fail) = (&result.failure, outcome.status) {
            outcome.explanation = Some(format!("{} {}", outcome.explanation.unwrap_or_default(), excerpt(why)).trim().to_string());
        }
        let evidence = vec![Evidence { command: self.shown(&args), output: if result.chain.is_empty() { said } else { chain_text(&result) } }];
        self.finish(id::CONTAINER_TLS, outcome, evidence, Some(result.elapsed_ms));
        self.facts(|f| f.container_tls = Some(result));
    }

    async fn container_mtu(&self) {
        self.start(id::CONTAINER_MTU);
        let started = Instant::now();
        let host = self.plan.target.host.clone();
        let sizes: Vec<String> = MTU_SIZES.iter().map(u32::to_string).collect();
        let mut args: Vec<&str> = vec![&host];
        args.extend(sizes.iter().map(String::as_str));
        match self.script(&mtu_script(), &args, STEP + Duration::from_secs(1)).await {
            Ok(probe) => {
                let mtu = parse_mtu(&probe);
                let mut lines: Vec<String> = Vec::new();
                if let Some(m) = mtu.iface_mtu {
                    lines.push(format!("{} MTU {m}", mtu.iface.as_deref().unwrap_or("interface")));
                }
                if mtu.answers_ping {
                    let mut all: Vec<(u32, bool)> = mtu.answered.iter().map(|s| (*s, true)).chain(mtu.lost.iter().map(|s| (*s, false))).collect();
                    all.sort_by_key(|(size, _)| std::cmp::Reverse(*size));
                    lines.extend(all.iter().map(|(s, ok)| format!("{s} bytes ({} with headers): {}", s + 28, if *ok { "answered" } else { "no answer" })));
                } else if !probe.text.is_empty() {
                    lines.push(probe.text.clone());
                }
                let evidence = vec![Evidence { command: self.reproduce(&format!("ping -c 1 -W 2 -s 1472 {host}")), output: lines.join("\n") }];
                self.update(|r| {
                    if let Some(s) = r.steps.iter_mut().find(|s| s.id == id::CONTAINER_MTU) {
                        s.evidence = evidence;
                        s.elapsed_ms = Some(started.elapsed().as_millis() as u64);
                    }
                });
                self.facts(|f| f.mtu = Some(mtu));
            }
            Err(e) => self.fail(id::CONTAINER_MTU, "Quayside couldn't run the pings", &e, started),
        }
    }

    /// The MTU step reads the TLS check too: a handshake that brought back several packets shows
    /// large packets get through even when the target doesn't answer ping.
    fn finish_mtu(&self) {
        let (mtu, tls) = self.facts(|f| (f.mtu.clone(), f.container_tls.clone()));
        let Some(mtu) = mtu else { return };
        let outcome = mtu_outcome(&self.plan.source_label, &self.plan.target.host, &mtu, tls.as_ref());
        self.update(|r| {
            if let Some(s) = r.steps.iter_mut().find(|s| s.id == id::CONTAINER_MTU) {
                s.status = outcome.status;
                s.summary = outcome.summary;
                s.explanation = outcome.explanation;
            }
        });
    }

    // ───────────── Where the engine runs ─────────────

    async fn engine_side(&self) {
        tokio::join!(
            async {
                // The routes and subnets are read beside the lookup; only the overlap check needs
                // the VM's address from it.
                let (_, read) = tokio::join!(self.engine_dns(), self.read_routes());
                self.routes(read);
            },
            self.engine_proxy(),
        );
    }

    async fn engine_dns(&self) {
        if !self.has(id::ENGINE_DNS) {
            return;
        }
        let host = self.plan.target.host.clone();
        if self.plan.kind != EngineKind::Wslc {
            // The one-shot helper runs the pinned BusyBox; wait for the probe's pull, if any.
            let mut ready = self.image_ready.subscribe();
            if let Ok(state) = ready.wait_for(Option::is_some).await
                && *state == Some(false)
            {
                return self.skip(id::ENGINE_DNS, format!("Needs {}, which couldn't be pulled.", Toolbox::Busybox.name()));
            }
        }
        self.start(id::ENGINE_DNS);
        let started = Instant::now();
        let args = match vm_args(self.plan.kind, &self.vm_helper, self.image, &host) {
            Ok(args) => args,
            Err(e) => return self.fail(id::ENGINE_DNS, "Quayside couldn't look there", &e, started),
        };
        self.vm_started.store(self.plan.kind != EngineKind::Wslc, Ordering::SeqCst);
        let out = self.exec(args.clone(), STEP + Duration::from_secs(4)).await;
        if out.is_ok() {
            // A one-shot helper that finished has removed itself (`run --rm`).
            self.vm_started.store(false, Ordering::SeqCst);
        }
        match out {
            Ok(out) if out.success || out.stdout.contains("@@ rc=") => {
                let probe = parse_probe(&out.stdout);
                let vm = parse_vm(&probe);
                let place = format!("where {} runs", self.plan.engine);
                let mut outcome = if self.plan.target.literal {
                    Outcome { status: StepStatus::Skipped, summary: format!("No lookup needed: {host} is an IP address."), explanation: None }
                } else {
                    dns_outcome(self.plan.kind, &place, &host, &vm.answer, false)
                };
                let mut notes = Vec::new();
                if vm.mirrored {
                    notes.push(format!("WSL mirrors {}'s network there.", self.plan.here));
                }
                if vm.dns_tunneling() {
                    notes.push("Names go through WSL's DNS tunnel to Windows.".to_string());
                }
                if !notes.is_empty() {
                    outcome.explanation = Some(format!("{} {}", outcome.explanation.unwrap_or_default(), notes.join(" ")).trim().to_string());
                }
                let mut output = String::new();
                if !vm.nameservers.is_empty() {
                    output.push_str(&vm.nameservers.iter().map(|n| format!("nameserver {n}")).collect::<Vec<_>>().join("\n"));
                    output.push_str("\n\n");
                }
                output.push_str(&probe.text);
                let evidence = vec![Evidence { command: self.shown(&vm_args_shown(self.plan.kind, &host)), output }];
                self.finish(id::ENGINE_DNS, outcome, evidence, Some(started.elapsed().as_millis() as u64));
                self.facts(|f| f.vm = Some(vm));
            }
            Ok(out) => self.fail(id::ENGINE_DNS, "Quayside couldn't look there", &cli::command_error(&out.stderr, &out.stdout), started),
            Err(e) => self.fail(id::ENGINE_DNS, "Quayside couldn't look there", &e, started),
        }
    }

    async fn engine_proxy(&self) {
        self.start(id::ENGINE_PROXY);
        let started = Instant::now();
        match tokio::time::timeout(STEP, engines::status(self.backend, false)).await {
            Ok(row) => {
                let outcome = engine_proxy_outcome(&self.plan, &row);
                let evidence = row
                    .proxy
                    .as_ref()
                    .map(|p| vec![Evidence { command: "Settings > Network > Engines".into(), output: format!("{}: {p}", row.name) }])
                    .unwrap_or_default();
                self.finish(id::ENGINE_PROXY, outcome, evidence, Some(started.elapsed().as_millis() as u64));
                self.facts(|f| f.engine_proxy = Some(row));
            }
            Err(_) => self.finish(
                id::ENGINE_PROXY,
                Outcome { status: StepStatus::Warn, summary: format!("{} didn't say within {STEP_LIMIT_SECS} seconds", self.plan.engine), explanation: None },
                Vec::new(),
                Some(started.elapsed().as_millis() as u64),
            ),
        }
    }

    async fn wsl(&self) {
        if !self.has(id::WSL) {
            return;
        }
        self.start(id::WSL);
        let started = Instant::now();
        let (config, firewall) = tokio::join!(host::read_wslconfig(), host::firewall(STEP));
        let mut evidence = vec![Evidence { command: "Get-Content $env:USERPROFILE\\.wslconfig".into(), output: wslconfig_lines(&config) }];
        evidence.push(Evidence {
            command: host::FIREWALL_COMMAND.into(),
            output: match &firewall {
                Some(host::FirewallRead::Read(f)) => format!(
                    "Enabled               : {}\nDefaultInboundAction  : {}\nDefaultOutboundAction : {}\nLoopbackEnabled       : {}\nRules for WSL         : {}{}",
                    f.enabled.map(|e| if e { "True" } else { "False" }).unwrap_or("NotConfigured"),
                    f.inbound,
                    f.outbound,
                    f.loopback.map(|e| if e { "True" } else { "False" }).unwrap_or("NotConfigured"),
                    f.rules,
                    if f.blocked_out.is_empty() { String::new() } else { format!("\nBlocking outbound     : {}", f.blocked_out.join(", ")) }
                ),
                Some(host::FirewallRead::Absent) => "(this Windows has no Hyper-V firewall for WSL)".into(),
                Some(host::FirewallRead::Unreadable(why)) => why.clone(),
                None => format!("(no answer within {STEP_LIMIT_SECS} seconds)"),
            },
        });
        self.facts(|f| {
            f.wsl = Some(config);
            f.firewall = firewall;
        });
        self.finish(id::WSL, self.wsl_outcome(), evidence, Some(started.elapsed().as_millis() as u64));
    }

    /// The WSL step reads what the engine's VM showed too (mirrored, DNS tunneling), which can
    /// arrive after the step itself finished.
    fn wsl_outcome(&self) -> Outcome {
        self.facts(|f| wsl_outcome(f.wsl.as_ref().unwrap_or(&host::WslConfig::default()), f.vm.as_ref(), f.firewall.as_ref()))
    }

    fn finish_wsl(&self) {
        if !self.has(id::WSL) || self.facts(|f| f.wsl.is_none()) {
            return;
        }
        let outcome = self.wsl_outcome();
        self.update(|r| {
            if let Some(s) = r.steps.iter_mut().find(|s| s.id == id::WSL) {
                s.status = outcome.status;
                s.summary = outcome.summary;
                s.explanation = outcome.explanation;
            }
        });
    }

    /// The engine's networks with their subnets, for `overlaps`.
    fn grouped(&self, subnets: &[NetworkSubnet]) -> Vec<(String, Vec<String>, bool)> {
        let mut networks: Vec<(String, Vec<String>, bool)> = Vec::new();
        for s in subnets {
            match networks.iter_mut().find(|(name, _, _)| *name == s.network) {
                Some((_, blocks, _)) => blocks.push(s.block.to_string()),
                None => networks.push((s.network.clone(), vec![s.block.to_string()], !facts::is_default_network(self.plan.kind, &s.network))),
            }
        }
        networks
    }

    /// This computer's routes and the engine's subnets, and how long reading them took.
    async fn read_routes(&self) -> RoutesRead {
        self.start(id::ROUTES);
        let started = Instant::now();
        let (routes, subnets) = match tokio::time::timeout(STEP, async { tokio::join!(crate::subnets::routes::read(), self.backend.network_subnets()) }).await {
            Ok((routes, subnets)) => (routes, subnets.map_err(|e| e.to_string())),
            Err(_) => (Err(format!("{} didn't list its routes within {STEP_LIMIT_SECS} seconds.", capitalize(self.plan.here))), Ok(Vec::new())),
        };
        RoutesRead { routes, subnets, ms: started.elapsed().as_millis() as u64 }
    }

    fn routes(&self, read: RoutesRead) {
        let RoutesRead { routes: read, subnets, ms } = read;
        let networks_problem = subnets.as_ref().err().cloned();
        let subnets = subnets.unwrap_or_default();
        let networks = self.grouped(&subnets);
        let vm = self
            .facts(|f| f.vm.clone())
            .filter(|vm| !vm.mirrored)
            .and_then(|vm| vm.addresses.first().cloned())
            .map(|a| (format!("where {} runs", self.plan.engine), a));
        let routes = read.clone().unwrap_or_default();
        let found = overlaps(&networks, vm, &routes);
        let checked = crate::subnets::routes::avoidable(&routes);
        let mut outcome = routes_outcome(&found, read.as_ref().map(|_| checked.len()).map_err(String::clone));
        if let Some(why) = networks_problem {
            outcome.explanation = Some(
                format!("{} {} networks couldn't be read: {why}", outcome.explanation.unwrap_or_default(), possessive(&self.plan.engine)).trim().to_string(),
            );
        }
        // Suggest a Free Subnet's pick for the network a route overlaps, from what this step read.
        let free = found.iter().find(|o| !o.owner.starts_with("where ")).and_then(|o| {
            let block = parse_lenient(&o.subnet).filter(|b| b.family == Family::Ipv4)?;
            let space = crate::subnets::build(self.plan.kind, Ok(subnets.clone()), Ok(routes.clone()));
            crate::subnets::suggest(&space, Family::Ipv4, Some(block.len.clamp(16, 28)), || 0).ok().map(|b| b.to_string())
        });
        let command = if cfg!(windows) {
            "route print"
        } else if cfg!(target_os = "macos") {
            "netstat -rn"
        } else {
            "ip route show table all"
        };
        let mut output: Vec<String> = found
            .iter()
            .map(|o| {
                format!("{} via {}{} overlaps {} {}", o.route, o.interface, o.vpn.as_deref().map(|v| format!(" ({v})")).unwrap_or_default(), o.owner, o.subnet)
            })
            .collect();
        if output.is_empty() {
            output
                .extend(checked.iter().map(|r| format!("{} via {}{}", r.block, r.interface, r.vpn.as_deref().map(|v| format!(" ({v})")).unwrap_or_default())));
            output.push(format!(
                "Container subnets: {}",
                networks.iter().flat_map(|(n, s, _)| s.iter().map(move |s| format!("{n} {s}"))).collect::<Vec<_>>().join(", ")
            ));
        } else if let Some(free) = &free {
            output.push(format!("Free: {free}"));
        }
        self.finish(id::ROUTES, outcome, vec![Evidence { command: command.into(), output: excerpt(&output.join("\n")) }], Some(ms));
        self.facts(|f| {
            f.overlaps = found;
            f.free_subnet = free;
        });
    }

    // ───────────── This computer ─────────────

    async fn host_side(&self, config: &Arc<Config>, route: &Route, listed: &[Container]) {
        tokio::join!(
            self.host_dns(),
            self.host_tcp(),
            self.host_tls(config, route),
            self.proxy_here(route),
            self.target(),
            self.ports(listed),
            self.adapters(),
            self.wsl()
        );
    }

    async fn adapters(&self) {
        let adapters = tokio::task::spawn_blocking(host::adapters).await.unwrap_or_default();
        let servers = host::dns_servers(&adapters);
        self.facts(|f| {
            f.adapters = adapters;
            f.dns_servers = servers;
        });
    }

    async fn host_dns(&self) {
        let host = self.plan.target.host.clone();
        if self.plan.target.literal {
            self.skip(id::HOST_DNS, format!("No lookup needed: {host} is an IP address."));
            return self.facts(|f| f.host_dns = Some(Answer { addresses: vec![host.clone()], ..Answer::default() }));
        }
        self.start(id::HOST_DNS);
        let answer = host::lookup(&host, STEP - Duration::from_secs(1)).await;
        let outcome = host_dns_outcome(self.plan.here, &host, &answer, self.plan.proxy.is_some());
        let command = if cfg!(windows) {
            format!("Resolve-DnsName {host}")
        } else if cfg!(target_os = "macos") {
            format!("dscacheutil -q host -a name {host}")
        } else {
            format!("getent ahosts {host}")
        };
        let output = if answer.ok() { answer.addresses.join("\n") } else { answer.error.clone().unwrap_or_default() };
        self.finish(id::HOST_DNS, outcome, vec![Evidence { command, output }], answer.elapsed_ms);
        self.facts(|f| f.host_dns = Some(answer));
    }

    async fn host_tcp(&self) {
        self.start(id::HOST_TCP);
        let target = self.plan.target.clone();
        let (connection, ms) = host::connect(&target.host, target.port, STEP - Duration::from_secs(1)).await;
        let to = tls::authority(&target.host, target.port);
        let outcome = connect_outcome(self.plan.here, &to, &connection, Some(ms), self.plan.proxy.is_some());
        let command = if cfg!(windows) {
            format!("Test-NetConnection {} -Port {}", target.host, target.port)
        } else {
            format!("nc -z -w 4 {} {}", target.host, target.port)
        };
        let output = match &connection {
            Connection::Open => format!("Connected in {ms} ms"),
            Connection::Refused => "Refused".into(),
            Connection::TimedOut => format!("No answer within {} seconds", STEP_LIMIT_SECS - 1),
            Connection::Error(e) => e.clone(),
            Connection::NotTried => String::new(),
        };
        self.finish(id::HOST_TCP, outcome, vec![Evidence { command, output }], Some(ms));
        self.facts(|f| f.host_tcp = Some(connection));
    }

    async fn host_tls(&self, config: &Arc<Config>, route: &Route) {
        if !self.has(id::HOST_TLS) {
            return;
        }
        self.start(id::HOST_TLS);
        let target = self.plan.target.clone();
        let sign_in = config.credentials().map(|(u, p)| (u.to_string(), p.to_string()));
        let result = tls::from_here(&target.host, target.port, &target.path, route.proxy(), sign_in, config.roots.clone(), STEP).await;
        if result.anchor == tls::Anchor::Private
            && let Some(der) = &result.top_der
        {
            offer(der);
        }
        let outcome = tls_outcome(self.plan.here, &target.host, &result, true);
        let proxy = route.proxy().map(|p| format!(" -proxy {}", http::route::host_port(p))).unwrap_or_default();
        let evidence = vec![Evidence {
            command: format!("openssl s_client -connect {} -servername {} -showcerts{proxy}", tls::authority(&target.host, target.port), target.host),
            output: if result.chain.is_empty() { result.failure.as_ref().map(|f| f.describe(&target.host)).unwrap_or_default() } else { chain_text(&result) },
        }];
        self.finish(id::HOST_TLS, outcome, evidence, Some(result.elapsed_ms));
        self.facts(|f| f.host_tls = Some(result));
    }

    async fn proxy_here(&self, route: &Route) {
        let Some(proxy) = route.proxy() else { return };
        self.start(id::PROXY);
        let host = proxy.host_str().unwrap_or_default().trim_matches(['[', ']']).to_string();
        let (connection, _) = host::connect(&host, proxy.port_or_known_default().unwrap_or(80), STEP - Duration::from_secs(1)).await;
        self.facts(|f| f.proxy_here = Some(connection));
    }

    async fn target(&self) {
        self.start(id::TARGET);
        let started = Instant::now();
        let url = self.plan.target.url.clone();
        let result = match http::client(Purpose::Api(STEP)) {
            Ok(client) => match client.get(&url).send().await {
                Ok(response) => Ok(response.status().as_u16()),
                Err(e) if e.is_timeout() => Err(format!("{} didn't answer within {STEP_LIMIT_SECS} seconds.", self.plan.target.host)),
                Err(e) => {
                    let route = self.plan.proxy.clone().map(Route::Proxy).unwrap_or(Route::Direct);
                    Err(http::probe::explain(&e, &route, &self.plan.target.host).summary)
                }
            },
            Err(e) => Err(e.to_string()),
        };
        let ms = started.elapsed().as_millis() as u64;
        let proxy = self.plan.proxy_shown().map(|p| format!(" --proxy http://{p}")).unwrap_or_default();
        let command = if cfg!(windows) {
            format!("curl.exe -sS -o NUL -w \"%{{http_code}}\"{proxy} {url}")
        } else {
            format!("curl -sS -o /dev/null -w '%{{http_code}}'{proxy} {url}")
        };
        let output = match &result {
            Ok(code) => format!("{code} in {ms} ms"),
            Err(e) => e.clone(),
        };
        self.update(|r| {
            if let Some(s) = r.steps.iter_mut().find(|s| s.id == id::TARGET) {
                s.evidence = vec![Evidence { command, output }];
                s.elapsed_ms = Some(ms);
            }
        });
        self.facts(|f| f.target = Some(result));
    }

    async fn ports(&self, listed: &[Container]) {
        if !self.has(id::PORTS) {
            return;
        }
        self.start(id::PORTS);
        let started = Instant::now();
        let reserved = match tokio::time::timeout(STEP, crate::endpoints::reserved::excluded(false)).await {
            Ok(reserved) => reserved,
            Err(_) => crate::endpoints::reserved::Reserved {
                supported: true,
                ranges: Vec::new(),
                dynamic: None,
                read_ms: 0,
                problem: Some(format!("Windows didn't list its reserved ports within {STEP_LIMIT_SECS} seconds.")),
            },
        };
        let source = self.plan.source.clone();
        let mut hits: Vec<ReservedPort> = Vec::new();
        for c in listed.iter().filter(|c| source.as_deref().is_none_or(|s| c.name == s)) {
            for port in c.ports.iter().filter(|p| p.protocol.eq_ignore_ascii_case("tcp")).filter_map(|p| p.host_port) {
                if let Some(range) = crate::endpoints::reserved::blocking(&reserved.ranges, port)
                    && !hits.iter().any(|h| h.container == c.name && h.port == port)
                {
                    hits.push(ReservedPort {
                        container: c.name.clone(),
                        port,
                        start: range.start,
                        end: range.end,
                        running: c.state == ContainerState::Running,
                    });
                }
            }
        }
        let outcome = ports_outcome(&hits, reserved.problem.as_deref());
        let ranges: Vec<String> = reserved.ranges.iter().filter(|r| !r.administered).map(|r| format!("{}-{}", r.start, r.end)).collect();
        let output = if hits.is_empty() {
            format!("Reserved by Windows NAT: {}", if ranges.is_empty() { "none".to_string() } else { ranges.join(", ") })
        } else {
            hits.iter().map(|h| format!("{} publishes {}, inside {}-{}", h.container, h.port, h.start, h.end)).collect::<Vec<_>>().join("\n")
        };
        self.finish(
            id::PORTS,
            outcome,
            vec![Evidence { command: "netsh int ipv4 show excludedportrange protocol=tcp".into(), output }],
            Some(started.elapsed().as_millis() as u64),
        );
        self.facts(|f| f.reserved = hits);
    }

    // ───────────── Pulling it together ─────────────

    fn finish_proxy(&self) {
        let (here, there, container) = self.facts(|f| (f.proxy_here.clone(), f.proxy_there.clone(), f.container_proxy.clone()));
        let src = &self.plan.source_label;
        let used = container.as_ref().and_then(|c| c.used.clone());
        let outcome = match (self.plan.proxy_shown(), &used) {
            (None, None) => {
                return self.skip(id::PROXY, format!("No proxy: {} connects to {} directly", self.plan.here, self.plan.target.host));
            }
            (None, Some((h, p))) => match &there {
                Some(Connection::Open) => Outcome {
                    status: StepStatus::Pass,
                    summary: format!("{src} reaches its proxy at {}", tls::authority(h, *p)),
                    explanation: Some(format!("Quayside's settings ({}) use no proxy for it.", self.plan.proxy_source)),
                },
                _ => Outcome { status: StepStatus::Fail, summary: format!("{src} can't reach its proxy at {}", tls::authority(h, *p)), explanation: None },
            },
            (Some(q), _) => match (&here, &there) {
                (Some(Connection::Open), Some(Connection::Open)) => Outcome {
                    status: StepStatus::Pass,
                    summary: format!("{} and {src} both reach {q}", capitalize(self.plan.here)),
                    explanation: Some(format!("From Quayside's network settings ({}).", self.plan.proxy_source)),
                },
                (Some(Connection::Open), None) => Outcome {
                    status: StepStatus::Pass,
                    summary: format!("{} reaches {q}", capitalize(self.plan.here)),
                    explanation: Some(format!("From Quayside's network settings ({}).", self.plan.proxy_source)),
                },
                (Some(Connection::Open), Some(other)) => Outcome {
                    status: StepStatus::Warn,
                    summary: format!("{} reaches {q}, but {src} can't", capitalize(self.plan.here)),
                    explanation: Some(match other {
                        Connection::Error(e) => e.clone(),
                        _ => format!("{src} can't connect to the proxy where containers find it."),
                    }),
                },
                _ => Outcome {
                    status: StepStatus::Fail,
                    summary: format!("{} can't reach the proxy at {q}", capitalize(self.plan.here)),
                    explanation: Some("Check its address in Settings > Network, and that you're on the network or VPN it serves.".into()),
                },
            },
        };
        self.finish(id::PROXY, outcome, Vec::new(), None);
    }

    fn finish_target(&self) {
        let (result, container) = self.facts(|f| (f.target.clone(), f.container_tls.clone()));
        let host = &self.plan.target.host;
        let there = container.as_ref().and_then(tls::Tls::http_status).map(|c| format!(", and {c} to {}", self.plan.source_label)).unwrap_or_default();
        let outcome = match result {
            Some(Ok(code)) if code >= 500 => Outcome {
                status: StepStatus::Warn,
                summary: format!("{host} answered {code}{there}"),
                explanation: Some("The way there works; the server failed the request.".into()),
            },
            Some(Ok(code)) => Outcome {
                status: StepStatus::Pass,
                summary: format!("{host} answered {code} to Quayside{there}"),
                explanation: Some("Any answer, even a refusal like 401 or 404, shows the server is reachable and its certificate checks out.".into()),
            },
            Some(Err(why)) => Outcome { status: StepStatus::Fail, summary: why, explanation: None },
            None => return self.skip(id::TARGET, "Not run."),
        };
        self.update(|r| {
            if let Some(s) = r.steps.iter_mut().find(|s| s.id == id::TARGET) {
                s.status = outcome.status;
                s.summary = outcome.summary;
                s.explanation = outcome.explanation;
            }
        });
    }

    fn conclude(&self, started: Instant) {
        self.finish_proxy();
        self.finish_target();
        self.finish_wsl();
        let verdict = {
            let facts = self.facts.lock_safe();
            verdict(&self.plan, &facts)
        };
        self.update(|r| {
            for s in r.steps.iter_mut().filter(|s| matches!(s.status, StepStatus::Pending | StepStatus::Running)) {
                s.status = StepStatus::Skipped;
                s.summary = "Not run.".into();
            }
            r.verdict = Some(verdict);
            r.elapsed_ms = Some(started.elapsed().as_millis() as u64);
        });
        self.flush();
    }

    /// Removes a helper this run started. A removal cut short by a cancel leaves it marked, so
    /// `clean_up` tries again.
    async fn remove(&self, name: &str, started: &AtomicBool) {
        if !started.load(Ordering::SeqCst) {
            return;
        }
        let Ok(args) = remove_args(self.plan.kind, name) else { return };
        if cli::capture(&self.backend.exe, &self.backend.argv(args), ACTION_TIMEOUT).await.is_ok_and(|out| out.success) {
            started.store(false, Ordering::SeqCst);
        }
    }

    /// Removes the probe and the one-shot helper, whatever happened.
    async fn clean_up(&self) {
        tokio::join!(self.remove(&self.helper, &self.helper_started), self.remove(&self.vm_helper, &self.vm_started));
    }
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

/// The engine-side lookup as people would run it.
fn vm_args_shown(kind: EngineKind, host: &str) -> Vec<String> {
    match kind {
        EngineKind::Wslc => vec!["system".into(), "session".into(), "run".into(), "nslookup".into(), format!("{host}.")],
        _ => vec!["run".into(), "--rm".into(), "--network".into(), "host".into(), BUSYBOX_SHOWN.into(), "nslookup".into(), format!("{host}.")],
    }
}

/// The `.wslconfig` lines the doctor read, or a note that there's none.
fn wslconfig_lines(config: &host::WslConfig) -> String {
    if !config.found {
        return "(no .wslconfig: WSL uses NAT networking, DNS tunneling and its firewall by default)".into();
    }
    let mut lines = vec!["[wsl2]".to_string()];
    if let Some(m) = &config.networking_mode {
        lines.push(format!("networkingMode={m}"));
    }
    for (key, value) in [("dnsTunneling", config.dns_tunneling), ("firewall", config.firewall), ("autoProxy", config.auto_proxy)] {
        if let Some(v) = value {
            lines.push(format!("{key}={v}"));
        }
    }
    if lines.len() == 1 {
        lines.push("(no network settings)".into());
    }
    lines.join("\n")
}

/// A listed container by ID, ID prefix or name, as the UI and users refer to them.
fn find<'a>(listed: &'a [Container], needle: &str) -> Option<&'a Container> {
    let needle = needle.trim().trim_start_matches('/');
    if needle.is_empty() {
        return None;
    }
    listed
        .iter()
        .find(|c| c.id == needle || c.name == needle)
        .or_else(|| listed.iter().find(|c| needle.len() >= 4 && needle.chars().all(|ch| ch.is_ascii_hexdigit()) && c.id.starts_with(needle)))
}

/// Runs the doctor from `request.source` (or a new container) to `request.target`, sending the
/// report as it fills in. The probe and helpers are removed before this returns.
pub async fn run(
    backend: &Backend,
    request: DoctorRequest,
    cancel: CancellationToken,
    emit: &(dyn Fn(&DoctorReport) + Send + Sync),
) -> EngineResult<DoctorReport> {
    let started = Instant::now();
    let target = checks::target(request.target.as_deref())?;
    let kind = backend.kind;
    let wanted = request.source.as_deref().map(str::trim).filter(|s| !s.is_empty());
    if wanted.is_some()
        && let Support::Unsupported { reason } = source_support(kind)
    {
        return Err(EngineError::Unsupported(reason));
    }
    // PowerShell takes seconds to read the Hyper-V firewall the first time, so that starts first.
    if cfg!(windows) {
        host::start_firewall_read();
    }
    let image = Toolbox::Busybox.image();
    let config = http::config();
    let url = Url::parse(&target.url).map_err(|e| EngineError::InvalidInput(e.to_string()))?;
    // The container list, not a full inspect of everything: the doctor needs only the source's
    // details, and the networks' subnets come later, inside the routes step.
    let (listed, present, route) = tokio::join!(backend.containers(), backend.inspect(ObjectType::Image, image), http::route::route_async(config.clone(), url));
    let listed: Vec<Container> = listed?.into_iter().filter(|c| !is_helper(&c.name)).collect();
    let present = present.is_ok();
    if listed.iter().any(|c| c.name.eq_ignore_ascii_case(&target.host) || c.compose_service.as_deref().is_some_and(|s| s.eq_ignore_ascii_case(&target.host))) {
        return Err(EngineError::InvalidInput(format!(
            "{} is a container here. Trace a Request checks the way between containers; Network Doctor checks the way out to the internet.",
            target.host
        )));
    }
    let source = match wanted {
        Some(s) => {
            let gone = || EngineError::InvalidInput("That container no longer exists.".into());
            let id = find(&listed, s).ok_or_else(gone)?.id.clone();
            let json = crate::netdiag::inspect_json(backend, crate::netdiag::inspect_args(kind, "container", vec![id])).await;
            let c = facts::containers_from_inspect(&json).into_iter().next().ok_or_else(gone)?;
            if !c.running {
                return Err(EngineError::InvalidInput(format!("Start {} first: a stopped container has no network to check from.", c.name)));
            }
            if c.network_mode.as_deref() == Some("none") {
                return Err(EngineError::InvalidInput(format!("{} has networking turned off (network mode none), so it can't reach anything.", c.name)));
            }
            Some(c)
        }
        None => None,
    };
    if !present && !request.allow_pull {
        return Err(EngineError::InvalidInput(format!("Quayside needs to pull {} (about 2 MB) to run the doctor.", Toolbox::Busybox.name())));
    }
    let windows = cfg!(windows);
    let plan = Plan {
        kind,
        engine: kind.display_name().to_string(),
        source: source.as_ref().map(|s| s.name.clone()),
        source_label: source.as_ref().map(|s| s.name.clone()).unwrap_or_else(|| "a new container".into()),
        target: target.clone(),
        proxy: route.proxy().cloned(),
        proxy_source: proxy_source(&config),
        windows,
        vm: kind != EngineKind::Apple && !(kind == EngineKind::Podman && cfg!(target_os = "linux")),
        wsl_vm: windows && (matches!(kind, EngineKind::Podman | EngineKind::Wslc) || (kind == EngineKind::Docker && backend.in_wsl())),
        here: here(),
    };
    let steps = plan_steps(&plan);
    let tag = suffix();
    let (image_ready, _) = watch::channel(if present { Some(true) } else { None });
    let doctor = Doctor {
        backend,
        image,
        helper: format!("{}doctor-{tag}", crate::engine::volumes::HELPER_PREFIX),
        vm_helper: format!("{}doctor-vm-{tag}", crate::engine::volumes::HELPER_PREFIX),
        helper_started: AtomicBool::new(false),
        vm_started: AtomicBool::new(false),
        image_ready,
        cancel: cancel.clone(),
        report: Mutex::new(DoctorReport {
            engine: kind,
            source: plan.source.clone(),
            source_label: plan.source_label.clone(),
            target: target.shown.clone(),
            host: target.host.clone(),
            port: target.port,
            tls: target.tls,
            url: target.url.clone(),
            helper_image: BUSYBOX_SHOWN.into(),
            proxy: plan.proxy_shown(),
            hops: hops(&plan, &steps),
            started_ms: now_ms(),
            elapsed_ms: None,
            steps,
            verdict: None,
        }),
        facts: Mutex::new(Facts {
            added: config.roots.iter().map(|der| certs::fingerprint(der)).collect(),
            containers_trust: config.settings.container_certificates,
            containers_proxy: config.settings.container_proxy,
            ..Facts::default()
        }),
        plan,
        emit,
        last: Mutex::new(Instant::now() - Duration::from_secs(1)),
        dirty: AtomicBool::new(true),
    };
    doctor.flush();

    let container_done = tokio::sync::Notify::new();
    let steps = async {
        tokio::join!(
            async {
                crate::telemetry::step("netdiag.doctor.container", &doctor.plan.source_label, doctor.container_side(source.as_ref(), !present)).await;
                container_done.notify_one();
            },
            crate::telemetry::step("netdiag.doctor.engine", kind.display_name(), doctor.engine_side()),
            crate::telemetry::step("netdiag.doctor.host", doctor.plan.here, doctor.host_side(&config, &route, &listed)),
        );
        doctor.conclude(started);
    };
    // Nothing runs in the probe after the container's steps, so it goes then, beside the steps
    // still running, and the verdict doesn't wait for it.
    let early_removal = async {
        container_done.notified().await;
        doctor.remove(&doctor.helper, &doctor.helper_started).await;
    };
    let work = async {
        tokio::join!(steps, early_removal);
    };
    let flusher = async {
        loop {
            tokio::time::sleep(Duration::from_millis(100)).await;
            doctor.flush();
        }
    };
    let finished = tokio::select! {
        () = work => true,
        () = flusher => false,
        () = cancel.cancelled() => false,
    };
    doctor.clean_up().await;
    if !finished {
        doctor.update(|r| {
            for s in r.steps.iter_mut().filter(|s| matches!(s.status, StepStatus::Running | StepStatus::Pending)) {
                s.status = StepStatus::Skipped;
                s.summary = "Cancelled.".into();
            }
        });
        doctor.flush();
        return Err(EngineError::Cancelled);
    }
    let report = doctor.report.lock_safe().clone();
    crate::telemetry::event(
        crate::telemetry::Level::Info,
        "netdiag.doctor",
        format_args!("Network Doctor: {}", report.verdict.as_ref().map(|v| v.summary.as_str()).unwrap_or_default()),
        &[("quayside.engine", kind.display_name().into()), ("quayside.doctor.ms", report.elapsed_ms.unwrap_or(0).to_string())],
    );
    Ok(report)
}

/// What the doctor needs before it runs: whether the engine has the pinned BusyBox.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct DoctorContext {
    pub helper_image: &'static str,
    pub helper_installed: bool,
    pub default_target: &'static str,
}

/// The capability to start from an existing container, `network.doctor.source`.
pub const SOURCE_CAPABILITY: &str = "network.doctor.source";

/// Whether the doctor can start from an existing container: it joins the container's network
/// namespace, which Apple's containers, each in a VM of its own, don't share.
pub fn source_support(kind: EngineKind) -> Support {
    match kind {
        EngineKind::Apple => {
            Support::Unsupported { reason: "Each of Apple's containers runs in a VM of its own, so Network Doctor starts a new container instead.".into() }
        }
        EngineKind::WindowsContainers => Support::Unsupported { reason: WINDOWS_PROBES.into() },
        EngineKind::Docker | EngineKind::Podman | EngineKind::Wslc => Support::Available,
    }
}

/// Why Network Doctor doesn't run on Windows containers: its probes are a Linux image.
pub const WINDOWS_PROBES: &str = "Network Doctor's probes are Linux tools in a BusyBox image, which Windows containers can't run. Run it on a Linux engine.";

pub async fn context(backend: &Backend) -> DoctorContext {
    DoctorContext {
        helper_image: BUSYBOX_SHOWN,
        helper_installed: backend.inspect(ObjectType::Image, Toolbox::Busybox.image()).await.is_ok(),
        default_target: DEFAULT_TARGET,
    }
}

#[crate::telemetry::command]
pub async fn netdiag_doctor_context(state: State<'_, AppState>, engine: EngineKind) -> EngineResult<DoctorContext> {
    Ok(context(&state.backend_for(engine)?).await)
}

/// Runs Network Doctor as a cancellable job, streaming the report as steps change.
#[crate::telemetry::command]
pub async fn netdiag_doctor(
    state: State<'_, AppState>,
    engine: EngineKind,
    request: DoctorRequest,
    job_id: String,
    on_progress: Channel<DoctorReport>,
) -> EngineResult<DoctorReport> {
    let backend = state.backend_for(engine)?;
    if engine == EngineKind::WindowsContainers {
        return Err(EngineError::Unsupported(WINDOWS_PROBES.into()));
    }
    let token = state.start_job(&job_id)?;
    let send = move |report: &DoctorReport| {
        let _ = on_progress.send(report.clone());
    };
    let result = run(&backend, request, token, &send).await;
    state.finish_job(&job_id);
    result
}

/// Adds a certificate a recent run found at the top of a chain that isn't public. Applying it to
/// the engine and to new containers are Settings > Network's own commands, which the window runs
/// after this, as the fix's preview says.
#[crate::telemetry::command]
pub async fn netdiag_doctor_trust(state: State<'_, AppState>, fingerprint: String) -> EngineResult<()> {
    let fingerprint = fingerprint.trim().to_ascii_lowercase();
    if !fingerprint.chars().all(|c| c.is_ascii_hexdigit()) || fingerprint.len() != 64 {
        return Err(EngineError::InvalidInput("That isn't a certificate's SHA-256 fingerprint.".into()));
    }
    if http::config().roots.iter().any(|der| certs::fingerprint(der) == fingerprint) {
        return Ok(());
    }
    let der = offered(&fingerprint)
        .ok_or_else(|| EngineError::InvalidInput("Run the doctor again: that certificate isn't the one your network shows now.".into()))?;
    http::commands::add(&state.data_dir(), der, "doctor").await.map(drop)
}
