//! What Quayside does with a Kubernetes app: rollout restart, scale, delete and apply as Activity
//! jobs; per-container logs, terminals and port-forwards; and `kubectl auth can-i` checks that
//! say up front which of those the account may do.

use std::{
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, State, ipc::Channel};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

use super::{Kubectl, kube_error, objects::Kind};
use crate::{
    engine::{
        ACTION_TIMEOUT, QUERY_TIMEOUT,
        cli::operand,
        error::{EngineError, EngineResult},
        logs::{LogLine, LogStream},
        parse::{split_log_timestamp, strip_ansi},
    },
    locks::LockExt,
    state::AppState,
    streams::{Signal, stream_lines},
    terminal::{SHELL_PICKER, TerminalEvent, Terminals},
};

type Log<'a> = &'a mut (dyn FnMut(String) + Send);

/// An object in a namespace, as the UI names it: `{ kind: "Deployment", name: "web" }`.
#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Target {
    pub kind: String,
    pub name: String,
}

impl Target {
    /// `deployment/web`, checked so neither half can become a flag.
    fn arg(&self) -> EngineResult<String> {
        let resource = match Kind::parse(&self.kind) {
            Some(k) => k.resource(),
            None if self.kind.eq_ignore_ascii_case("Service") => "service",
            None if self.kind.eq_ignore_ascii_case("PersistentVolumeClaim") => "persistentvolumeclaim",
            None => return Err(EngineError::InvalidInput(format!("Quayside doesn't act on {} objects.", self.kind))),
        };
        Ok(format!("{resource}/{}", operand(&self.name, "name")?))
    }
}

#[derive(Deserialize, Debug, Clone)]
#[serde(tag = "action", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum KubeOp {
    /// `kubectl rollout restart`: new pods replace the old ones gradually.
    Restart {
        namespace: String,
        workloads: Vec<Target>,
    },
    Scale {
        namespace: String,
        workload: Target,
        replicas: u32,
    },
    Delete {
        namespace: String,
        objects: Vec<Target>,
    },
    /// `kubectl apply -f` a manifest file, or every manifest in a folder.
    Apply {
        path: String,
        namespace: Option<String>,
    },
}

const MAX_REPLICAS: u32 = 1000;

/// Runs one kubectl command, its output into `log`; its error, if any, as kubectl said it.
async fn stream(k: &Kubectl, rest: Vec<String>, token: &CancellationToken, log: Log<'_>) -> EngineResult<()> {
    let mut stderr = Vec::new();
    let result = stream_lines(&k.exe, &k.argv(rest), token.clone(), |signal| {
        if let Signal::Line { stderr: is_err, text } = signal {
            if is_err {
                stderr.push(text.clone());
            }
            log(text);
        }
    })
    .await;
    match result {
        Err(EngineError::Command { .. }) => Err(kube_error(&stderr.join("\n"), "")),
        other => other,
    }
}

fn namespaced(namespace: &str, rest: &[String]) -> EngineResult<Vec<String>> {
    // First, so it can't land after an `exec … --`, where it would go to the shell instead.
    let mut out = vec!["-n".into(), operand(namespace, "namespace")?];
    out.extend_from_slice(rest);
    Ok(out)
}

pub async fn run(k: &Kubectl, op: &KubeOp, token: &CancellationToken, log: Log<'_>) -> EngineResult<()> {
    match op {
        KubeOp::Restart { namespace, workloads } => {
            for w in workloads {
                if Kind::parse(&w.kind).is_none_or(|k| !k.restartable()) {
                    log(format!("{} {} can't be restarted; delete its pods to replace them.", w.kind, w.name));
                    continue;
                }
                stream(k, namespaced(namespace, &["rollout".into(), "restart".into(), w.arg()?])?, token, log).await?;
            }
            Ok(())
        }
        KubeOp::Scale { namespace, workload, replicas } => {
            if Kind::parse(&workload.kind).is_none_or(|k| !k.scalable()) {
                return Err(EngineError::InvalidInput(format!("A {} can't be scaled.", workload.kind)));
            }
            if *replicas > MAX_REPLICAS {
                return Err(EngineError::InvalidInput(format!("Choose at most {MAX_REPLICAS} replicas.")));
            }
            stream(k, namespaced(namespace, &["scale".into(), workload.arg()?, format!("--replicas={replicas}")])?, token, log).await
        }
        KubeOp::Delete { namespace, objects } => {
            if objects.is_empty() {
                return Ok(());
            }
            let mut rest = vec!["delete".to_string()];
            for o in objects {
                rest.push(o.arg()?);
            }
            stream(k, namespaced(namespace, &rest)?, token, log).await
        }
        KubeOp::Apply { path, namespace } => {
            let path = operand(path, "manifest path")?;
            let at = Path::new(&path);
            if !at.exists() {
                return Err(EngineError::InvalidInput(format!("{path} doesn't exist.")));
            }
            let mut rest = vec!["apply".to_string(), "-f".into(), path.clone()];
            if at.is_dir() {
                rest.push("--recursive".into());
            }
            match namespace {
                Some(ns) => stream(k, namespaced(ns, &rest)?, token, log).await,
                None => stream(k, rest, token, log).await,
            }
        }
    }
}

// ───────────── Permissions ─────────────

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CanI {
    pub verb: String,
    /// `deployments.apps`, `pods/exec`, `deployments.apps/scale`…
    pub resource: String,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CanIAnswer {
    pub verb: String,
    pub resource: String,
    pub allowed: bool,
    /// Why not, in a sentence, when it isn't.
    pub reason: Option<String>,
}

const VERBS: &[&str] = &["get", "list", "watch", "create", "patch", "update", "delete"];

/// `kubectl auth can-i` prints `yes` (exit 0) or `no` (exit 1), sometimes with why.
pub fn read_can_i(check: &CanI, namespace: &str, success: bool, stdout: &str, stderr: &str) -> CanIAnswer {
    let answer = stdout.trim();
    let allowed = success && answer.starts_with("yes");
    let reason = (!allowed).then(|| {
        if answer.starts_with("no") || (stderr.trim().is_empty() && !success) {
            let why = answer.strip_prefix("no").map(|r| r.trim_start_matches([' ', '-']).trim()).filter(|r| !r.is_empty());
            format!(
                "This account isn't allowed to {} {} in {namespace}{}",
                check.verb,
                check.resource,
                why.map(|w| format!(": {w}")).unwrap_or_else(|| ".".into())
            )
        } else {
            kube_error(stderr, stdout).to_string()
        }
    });
    CanIAnswer { verb: check.verb.clone(), resource: check.resource.clone(), allowed, reason }
}

pub async fn can_i(k: &Kubectl, namespace: &str, checks: &[CanI]) -> EngineResult<Vec<CanIAnswer>> {
    let ns = operand(namespace, "namespace")?;
    let mut set = tokio::task::JoinSet::new();
    for (i, check) in checks.iter().enumerate() {
        if !VERBS.contains(&check.verb.as_str()) {
            return Err(EngineError::InvalidInput(format!("Quayside doesn't check the verb {}.", check.verb)));
        }
        let resource = operand(&check.resource, "resource")?;
        let (k, ns, check) = (k.clone(), ns.clone(), check.clone());
        set.spawn(async move {
            let out = k.capture(vec!["auth".into(), "can-i".into(), check.verb.clone(), resource, "-n".into(), ns.clone()], QUERY_TIMEOUT).await;
            let answer = match out {
                Ok(o) => read_can_i(&check, &ns, o.success, &o.stdout, &o.stderr),
                Err(e) => CanIAnswer { verb: check.verb.clone(), resource: check.resource.clone(), allowed: false, reason: Some(e.to_string()) },
            };
            (i, answer)
        });
    }
    let mut answers: Vec<(usize, CanIAnswer)> = set.join_all().await;
    answers.sort_by_key(|(i, _)| *i);
    Ok(answers.into_iter().map(|(_, a)| a).collect())
}

// ───────────── Logs ─────────────

fn log_args(namespace: &str, pod: &str, container: &str, tail: u32, follow: bool) -> EngineResult<Vec<String>> {
    let mut rest = vec!["logs".to_string()];
    if follow {
        rest.push("-f".into());
    }
    rest.extend(["--timestamps".into(), "--tail".into(), tail.to_string(), "-c".into(), operand(container, "container")?, operand(pod, "pod")?]);
    namespaced(namespace, &rest)
}

/// The Logs tab's follow from a time on (RFC 3339), as an alert rule reads a pod's container: lines
/// written before it aren't read.
pub(crate) fn follow_args_since(namespace: &str, pod: &str, container: &str, since: &str) -> EngineResult<Vec<String>> {
    let rest = [
        "logs".into(),
        "-f".into(),
        "--timestamps".into(),
        format!("--since-time={since}"),
        "-c".into(),
        operand(container, "container")?,
        operand(pod, "pod")?,
    ];
    namespaced(namespace, &rest)
}

/// The last `tail` lines a pod's container wrote, oldest first, without escape codes.
pub async fn recent_logs(k: &Kubectl, namespace: &str, pod: &str, container: &str, tail: u32) -> EngineResult<Vec<(String, String)>> {
    let out = k.run(log_args(namespace, pod, container, tail, false)?, QUERY_TIMEOUT).await?;
    Ok(out
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|raw| {
            let (stamp, rest) = split_log_timestamp(&strip_ansi(raw));
            (stamp.unwrap_or_default(), rest)
        })
        .collect())
}

/// Follows a pod container's logs into the structured log viewer, as `logs_follow` does for engines.
#[crate::telemetry::command]
#[allow(clippy::too_many_arguments)]
pub async fn kube_logs_follow(
    state: State<'_, AppState>,
    context: String,
    namespace: String,
    pod: String,
    container: String,
    tail: u32,
    job_id: String,
    on_lines: Channel<Vec<LogLine>>,
    view: Option<crate::logquery::FeedSpec>,
) -> EngineResult<()> {
    let k = Kubectl::new(&context)?;
    let rest = log_args(&namespace, &pod, &container, tail, true)?;
    let feed = view.as_ref().map(crate::logquery::views::attach).transpose()?;
    let token = state.start_job(&job_id)?;
    let mut batch: Vec<LogLine> = Vec::new();
    let mut outbox = crate::logquery::Outbox::new(feed.as_ref(), &on_lines);
    let mut streams = [LogStream::default(), LogStream::default()];
    let mut stderr = Vec::new();
    let result = stream_lines(&k.exe, &k.argv(rest), token, |signal| match signal {
        Signal::Line { stderr: is_err, text } => {
            if is_err {
                stderr.push(text.clone());
            }
            streams[usize::from(is_err)].push(if is_err { "stderr" } else { "stdout" }, &text, &mut batch);
            if batch.len() >= crate::logquery::outbox::BATCH {
                outbox.read(&mut batch, std::time::Instant::now());
            }
        }
        Signal::Tick => {
            streams.iter_mut().for_each(|s| s.tick(&mut batch));
            let now = std::time::Instant::now();
            outbox.read(&mut batch, now);
            outbox.tick(now);
        }
        Signal::Started => {}
    })
    .await;
    streams.iter_mut().for_each(|s| s.finish(&mut batch));
    outbox.read(&mut batch, std::time::Instant::now());
    outbox.finish();
    state.finish_job(&job_id);
    match result {
        Err(EngineError::Cancelled) => Ok(()),
        Err(EngineError::Command { .. }) => Err(kube_error(&stderr.join("\n"), "")),
        other => other,
    }
}

// ───────────── Terminals ─────────────

/// `kubectl exec -it` into a pod's container, starting the best shell it has.
pub(crate) fn terminal_args(namespace: &str, pod: &str, container: &str) -> EngineResult<Vec<String>> {
    namespaced(
        namespace,
        &[
            "exec".into(),
            "-it".into(),
            operand(pod, "pod")?,
            "-c".into(),
            operand(container, "container")?,
            "--".into(),
            "sh".into(),
            "-c".into(),
            SHELL_PICKER.into(),
        ],
    )
}

/// A shell in a pod's container (`kubectl exec -it`), in the same terminal as engine containers.
#[crate::telemetry::command]
#[allow(clippy::too_many_arguments)]
pub fn kube_terminal_open(
    app: AppHandle,
    terminals: State<'_, Terminals>,
    context: String,
    namespace: String,
    pod: String,
    container: String,
    session_id: String,
    cols: u16,
    rows: u16,
    on_event: Channel<TerminalEvent>,
) -> EngineResult<()> {
    let k = Kubectl::new(&context)?;
    let rest = terminal_args(&namespace, &pod, &container)?;
    crate::terminal::open_session(app.clone(), &terminals, &k.exe, &k.argv(rest), session_id, cols, rows, on_event, || {})
}

// ───────────── Port-forwards ─────────────

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ForwardState {
    Starting,
    Running,
}

/// A `kubectl port-forward` Quayside keeps running until you stop it or quit.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Forward {
    pub id: String,
    pub context: String,
    pub namespace: String,
    /// `service/web` or `pod/web-7d9f8c6b5-x2k4q`.
    pub target: String,
    pub remote_port: u16,
    /// The port on 127.0.0.1, once kubectl is listening.
    pub local_port: Option<u16>,
    pub state: ForwardState,
}

#[derive(Clone, Default)]
pub struct Forwards(Arc<Mutex<Vec<(Forward, CancellationToken)>>>);

/// `Forwarding from 127.0.0.1:53817 -> 80` → 53817.
pub fn forwarding_port(line: &str) -> Option<u16> {
    let rest = line.trim().strip_prefix("Forwarding from 127.0.0.1:")?;
    rest.split_whitespace().next()?.parse().ok()
}

const FORWARD_READY: Duration = Duration::from_secs(20);

impl Forwards {
    pub fn list(&self) -> Vec<Forward> {
        self.0.lock_safe().iter().map(|(f, _)| f.clone()).collect()
    }

    pub fn stop(&self, id: &str) -> bool {
        let mut list = self.0.lock_safe();
        let Some(at) = list.iter().position(|(f, _)| f.id == id) else { return false };
        list.remove(at).1.cancel();
        true
    }

    /// Ends every port-forward; on exit, so none outlives Quayside.
    pub fn stop_all(&self) {
        for (_, token) in self.0.lock_safe().drain(..) {
            token.cancel();
        }
    }

    /// Starts forwarding `target`'s `remote` port to 127.0.0.1 (`local`, or a free port kubectl picks)
    /// and returns once kubectl is listening.
    pub async fn start(&self, k: &Kubectl, namespace: &str, target: &str, remote: u16, local: Option<u16>) -> EngineResult<Forward> {
        let namespace = operand(namespace, "namespace")?;
        let (kind, name) = target.split_once('/').ok_or_else(|| EngineError::InvalidInput("Forward to service/<name> or pod/<name>.".into()))?;
        if kind != "service" && kind != "pod" {
            return Err(EngineError::InvalidInput("Forward to service/<name> or pod/<name>.".into()));
        }
        let target = format!("{kind}/{}", operand(name, "name")?);
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = format!("pf-{:x}-{}", crate::engine::build::now_ms(), NEXT.fetch_add(1, Ordering::Relaxed));
        let token = CancellationToken::new();
        let forward = Forward {
            id: id.clone(),
            context: k.context.clone(),
            namespace: namespace.clone(),
            target: target.clone(),
            remote_port: remote,
            local_port: local,
            state: ForwardState::Starting,
        };
        self.0.lock_safe().push((forward, token.clone()));

        let ports = format!("{}:{remote}", local.map(|p| p.to_string()).unwrap_or_default());
        let argv = k.argv(vec!["port-forward".into(), "-n".into(), namespace, target, ports, "--address".into(), "127.0.0.1".into()]);
        let (exe, list, task_id) = (k.exe.clone(), self.0.clone(), id.clone());
        let (ready_tx, ready_rx) = oneshot::channel::<EngineResult<()>>();
        tauri::async_runtime::spawn(crate::telemetry::propagate(async move {
            let mut ready = Some(ready_tx);
            let mut stderr = Vec::new();
            let result = stream_lines(&exe, &argv, token, |signal| {
                let Signal::Line { stderr: is_err, text } = signal else { return };
                if is_err {
                    stderr.push(text.clone());
                }
                if let Some(port) = forwarding_port(&text) {
                    if let Some((f, _)) = list.lock_safe().iter_mut().find(|(f, _)| f.id == task_id) {
                        f.local_port = Some(port);
                        f.state = ForwardState::Running;
                    }
                    if let Some(tx) = ready.take() {
                        let _ = tx.send(Ok(()));
                    }
                }
            })
            .await;
            list.lock_safe().retain(|(f, _)| f.id != task_id);
            if let Some(tx) = ready.take() {
                let error = match result {
                    Err(EngineError::Command { .. }) => kube_error(&stderr.join("\n"), ""),
                    Err(e) => e,
                    Ok(()) => EngineError::Io("kubectl port-forward ended before it forwarded anything.".into()),
                };
                let _ = tx.send(Err(error));
            }
        }));
        match tokio::time::timeout(FORWARD_READY, ready_rx).await {
            Ok(Ok(Ok(()))) => {
                self.list().into_iter().find(|f| f.id == id).ok_or_else(|| EngineError::Io("The port-forward ended right after it started.".into()))
            }
            Ok(Ok(Err(e))) => Err(e),
            Ok(Err(_)) => Err(EngineError::Io("The port-forward ended before it started.".into())),
            Err(_) => {
                self.stop(&id);
                Err(EngineError::Timeout(FORWARD_READY.as_secs()))
            }
        }
    }
}

#[crate::telemetry::command]
pub async fn kube_forward_start(
    forwards: State<'_, Forwards>,
    context: String,
    namespace: String,
    target: String,
    remote_port: u16,
    local_port: Option<u16>,
) -> EngineResult<Forward> {
    let k = Kubectl::new(&context)?;
    forwards.start(&k, &namespace, &target, remote_port, local_port).await
}

#[crate::telemetry::command]
pub fn kube_forward_stop(forwards: State<'_, Forwards>, id: String) -> bool {
    forwards.stop(&id)
}

// ───────────── Jobs ─────────────

/// Runs a Kubernetes action as an Activity job, streaming kubectl's output.
#[crate::telemetry::command]
pub async fn kube_job(state: State<'_, AppState>, context: String, op: KubeOp, job_id: String, on_output: Channel<String>) -> EngineResult<()> {
    let provider = super::KubernetesProvider { kubectl: Kubectl::new(&context)?, namespace: None };
    let token = state.start_job(&job_id)?;
    let mut log = |line: String| {
        let _ = on_output.send(line);
    };
    let result =
        tokio::time::timeout(ACTION_TIMEOUT * 5, provider.act(&op, &token, &mut log)).await.unwrap_or(Err(EngineError::Timeout(ACTION_TIMEOUT.as_secs() * 5)));
    state.finish_job(&job_id);
    result
}

#[crate::telemetry::command]
pub async fn kube_can_i(context: String, namespace: String, checks: Vec<CanI>) -> EngineResult<Vec<CanIAnswer>> {
    can_i(&Kubectl::new(&context)?, &namespace, &checks).await
}
