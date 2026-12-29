//! Rules on Kubernetes apps (`k8s/<namespace>/<name>`), in the context the Apps page shows. Each
//! app with enabled rules gets one watch of its pods (`kubectl get pods --watch`, narrowed to the
//! label the app is grouped by when every one of its pods carries it) and one `kubectl logs -f`,
//! the Logs tab's follow, per container while it runs. Each follow reads from when the rule started
//! following, so lines from before aren't counted, and a line read twice (a follow started again)
//! counts once. Which pods are the app's is worked out as the Apps page groups them (`kube::map`),
//! from one listing of the namespace, made again only when a pod of a workload Quayside hasn't seen
//! turns up. A cluster that can't be reached says so in the rule's status and is tried again after
//! a pause that grows to a minute; nothing of the app's is followed meanwhile, so a quiet rule
//! can't fire.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    time::{Duration, Instant},
};

use serde_json::Value;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::runner::{self, Reader};
use crate::{
    appmodel::AppModel,
    engine::{
        QUERY_TIMEOUT,
        cli::operand,
        error::{EngineError, EngineResult},
    },
    kube::{
        Kubectl,
        actions::follow_args_since,
        kube_error,
        map::{self, INSTANCE, PART_OF},
        object_name,
        objects::{ContainerStatus, Kind, Objects, Pod, Terminated},
        parse_app_id,
    },
    streams::{Signal, stream_lines},
};

/// What the listing reads: the workloads that own pods, and the pods.
const KINDS: &str = "deployments.apps,statefulsets.apps,daemonsets.apps,replicasets.apps,jobs.batch,pods";
const RETRY_FIRST: Duration = Duration::from_secs(5);
const RETRY_MAX: Duration = Duration::from_secs(60);
/// A watch that ran this long ended because the API server closes watches now and then; one that
/// ends sooner failed.
const WATCH_SETTLED: Duration = Duration::from_secs(30);
/// Pods of new workloads that turn up together share one listing.
const RELIST_SETTLE: Duration = Duration::from_secs(2);
/// The longest JSON document read from a watch.
const MAX_DOCUMENT: usize = 4 << 20;

// ───────────── Which pods are the app's ─────────────

/// Which pods are the app's: those of its workloads, as the Apps page groups them, from one listing
/// of the namespace.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct Members {
    ours: BTreeSet<(Kind, String)>,
    others: BTreeSet<(Kind, String)>,
    /// The Deployment each ReplicaSet in the listing belongs to.
    replica_sets: HashMap<String, String>,
    /// A label every pod of the app carries, so the watch reads only those:
    /// `app.kubernetes.io/part-of=shop`.
    pub selector: Option<String>,
}

impl Members {
    pub(crate) fn of(objects: &Objects, namespace: &str, app: &str) -> Members {
        let mut m = Members::default();
        for rs in objects.replica_sets.iter().filter(|rs| rs.metadata.namespace == namespace) {
            if let Some(o) = rs.metadata.controller().filter(|o| o.kind == "Deployment") {
                m.replica_sets.insert(rs.metadata.name.clone(), o.name.clone());
            }
        }
        let apps = map::apps(objects, &[], "", &[], false);
        for a in apps.iter().filter(|a| a.kube.as_ref().is_some_and(|k| k.namespace == namespace)) {
            let ours = a.name == app;
            for w in &a.workloads {
                let Some(kind) = w.kind.as_deref().and_then(Kind::parse) else { continue };
                let key = (kind, object_name(&w.name).to_string());
                if ours {
                    m.ours.insert(key);
                } else {
                    m.others.insert(key);
                }
            }
            if ours {
                m.selector = selector(objects, a);
            }
        }
        m
    }

    /// The workload a pod belongs to, as the Apps page reads it: a Deployment through its
    /// ReplicaSet (named `<deployment>-<pod-template-hash>`, so a rollout's new one is known
    /// before it's listed), the StatefulSet, DaemonSet or Job that made it, or the pod itself.
    fn owner(&self, pod: &Pod) -> (Kind, String) {
        let own = || (Kind::Pod, pod.metadata.name.clone());
        let Some(o) = pod.metadata.controller() else { return own() };
        if o.kind == "ReplicaSet" {
            let by_hash = || {
                let hash = pod.metadata.labels.get("pod-template-hash")?;
                o.name.strip_suffix(hash.as_str())?.strip_suffix('-').map(str::to_string)
            };
            return self.replica_sets.get(&o.name).cloned().or_else(by_hash).map_or_else(own, |d| (Kind::Deployment, d));
        }
        match Kind::parse(&o.kind) {
            Some(k) if k != Kind::Pod => (k, o.name.clone()),
            _ => own(),
        }
    }

    /// Whether a pod is the app's; none when its workload is new to Quayside, which takes another
    /// listing to place.
    pub(crate) fn has(&self, pod: &Pod) -> Option<bool> {
        let owner = self.owner(pod);
        if self.ours.contains(&owner) {
            Some(true)
        } else if self.others.contains(&owner) {
            Some(false)
        } else {
            None
        }
    }

    /// After a listing, a workload it didn't place belongs to no app (a CronJob's Jobs), so its
    /// pods are passed over rather than listed for again.
    fn settle<'p>(&mut self, pods: impl Iterator<Item = &'p Pod>) {
        for p in pods {
            let owner = self.owner(p);
            if !self.ours.contains(&owner) {
                self.others.insert(owner);
            }
        }
    }
}

/// A label value a selector can hold as it is.
fn plain_label(value: &str) -> bool {
    !value.is_empty() && value.len() <= 63 && value.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// The label an app is grouped by, when every one of its workloads' pods carries it.
fn selector(objects: &Objects, app: &AppModel) -> Option<String> {
    let k = app.kube.as_ref()?;
    let key = k.grouped_by.as_str();
    if (key != PART_OF && key != INSTANCE) || !plain_label(&app.name) || app.workloads.is_empty() {
        return None;
    }
    let carries = |labels: &BTreeMap<String, String>| labels.get(key) == Some(&app.name);
    let all = app.workloads.iter().all(|w| {
        let name = object_name(&w.name);
        match w.kind.as_deref().and_then(Kind::parse) {
            Some(Kind::Pod) => objects.pods.iter().any(|p| p.metadata.namespace == k.namespace && p.metadata.name == name && carries(&p.metadata.labels)),
            Some(kind) => objects
                .controllers
                .iter()
                .any(|(ck, c)| *ck == kind && c.metadata.namespace == k.namespace && c.metadata.name == name && carries(&c.spec.template.metadata.labels)),
            None => false,
        }
    });
    all.then(|| format!("{key}={}", app.name))
}

// ───────────── What to read ─────────────

/// The container instance kubelet serves logs of without `--previous`: the running one, else the
/// one that last ended.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Instance {
    pub id: String,
    pub running: bool,
    /// When it ended.
    pub ended_ns: Option<i128>,
}

pub(crate) fn instance(s: &ContainerStatus) -> Option<Instance> {
    let id = |v: Option<&String>| v.filter(|v| !v.is_empty()).cloned();
    let ended = |t: &Terminated, id: String| Instance { id, running: false, ended_ns: t.finished_at.as_deref().and_then(time_ns) };
    if s.state.running.is_some() {
        // A running container has an ID; a status without one counts its restarts instead.
        let id = id(s.container_id.as_ref()).unwrap_or_else(|| format!("restart {}", s.restart_count));
        return Some(Instance { id, running: true, ended_ns: None });
    }
    if let Some(t) = &s.state.terminated
        && let Some(i) = id(t.container_id.as_ref())
    {
        return Some(ended(t, i));
    }
    s.last_state.terminated.as_ref().and_then(|t| id(t.container_id.as_ref()).map(|i| ended(t, i)))
}

/// What's been read of one container of a pod.
#[derive(Debug, Clone, Default, PartialEq)]
struct Read {
    /// The instance last read, or passed over.
    instance: String,
    /// The newest line counted, in nanoseconds since the epoch.
    seen_ns: i128,
    /// The follow reading it now, by serial.
    following: Option<u64>,
    /// When to read the instance again: its follow ended while it still ran.
    again_at: Option<Instant>,
    /// Follows of it that failed in a row.
    failures: u32,
}

/// A container to start reading.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Start {
    /// `<pod>/<container>`.
    pub key: String,
    pub pod: String,
    pub container: String,
    /// Lines written before this aren't counted.
    pub floor_ns: i128,
}

/// One Kubernetes app's pods, and what's read of each of their containers.
#[derive(Debug, Default)]
pub(crate) struct AppPods {
    pub members: Members,
    /// Every pod in the namespace Quayside knows of, by name.
    pods: HashMap<String, Pod>,
    reads: HashMap<String, Read>,
    /// Lines from before this aren't counted: when following began, or began again after the
    /// cluster came back.
    pub since_ns: i128,
    /// A pod of a workload the listing didn't have turned up.
    pub unplaced: bool,
}

impl AppPods {
    pub(crate) fn new(since_ns: i128) -> AppPods {
        AppPods { since_ns, ..Default::default() }
    }

    /// A listing: its workloads say which pods are the app's, and its pods replace what was known.
    pub(crate) fn listed(&mut self, objects: &Objects, namespace: &str, app: &str) {
        let mut members = Members::of(objects, namespace, app);
        let pods: Vec<&Pod> = objects.pods.iter().filter(|p| p.metadata.namespace == namespace).collect();
        members.settle(pods.iter().copied());
        self.members = members;
        self.pods = pods.into_iter().map(|p| (p.metadata.name.clone(), p.clone())).collect();
        self.unplaced = false;
    }

    /// A pod the watch says was added, changed or deleted.
    pub(crate) fn update(&mut self, deleted: bool, pod: Pod) {
        if deleted {
            self.pods.remove(&pod.metadata.name);
        } else {
            self.pods.insert(pod.metadata.name.clone(), pod);
        }
    }

    /// A follow ended, having counted lines up to `seen_ns`. When its instance still runs, it's
    /// read again from there after a pause that grows while follows of it keep failing.
    pub(crate) fn ended(&mut self, key: &str, serial: u64, seen_ns: i128, failed: bool, now: Instant) {
        let Some(read) = self.reads.get_mut(key).filter(|r| r.following == Some(serial)) else { return };
        read.following = None;
        read.seen_ns = read.seen_ns.max(seen_ns);
        read.failures = if failed { read.failures.saturating_add(1) } else { 0 };
        let pause = RETRY_FIRST.saturating_mul(1 << read.failures.min(4)).min(RETRY_MAX);
        read.again_at = Some(now + if failed { pause } else { Duration::from_secs(1) });
    }

    /// When a container's read is due again, if one is.
    pub(crate) fn next_due(&self) -> Option<Instant> {
        self.reads.values().filter(|r| r.following.is_none()).filter_map(|r| r.again_at).min()
    }

    /// What to stop and what to start now. Stops: reads of pods that went or left the app. Starts:
    /// each container of the app's pods with an instance Quayside hasn't read, unless it ended
    /// before following began, and a running one whose follow ended, once it's due.
    pub(crate) fn plan(&mut self, now: Instant) -> (Vec<Start>, Vec<String>) {
        let members = &self.members;
        let mut ours: HashMap<&str, &Pod> = HashMap::new();
        for (name, pod) in &self.pods {
            match members.has(pod) {
                Some(true) => {
                    ours.insert(name.as_str(), pod);
                }
                Some(false) => {}
                None => self.unplaced = true,
            }
        }
        let mut stops = Vec::new();
        self.reads.retain(|key, read| {
            let pod = key.rsplit_once('/').map_or(key.as_str(), |(p, _)| p);
            let keep = ours.contains_key(pod);
            if !keep && read.following.is_some() {
                stops.push(key.clone());
            }
            keep
        });
        let mut starts = Vec::new();
        for (name, pod) in ours {
            for s in pod.status.init_container_statuses.iter().chain(&pod.status.container_statuses) {
                let Some(inst) = instance(s) else { continue };
                let key = format!("{name}/{}", s.name);
                let read = self.reads.entry(key.clone()).or_default();
                if read.following.is_some() {
                    continue;
                }
                if read.instance != inst.id {
                    *read = Read { instance: inst.id.clone(), seen_ns: read.seen_ns, ..Default::default() };
                    // Done before following began: nothing in it counts.
                    if !inst.running && inst.ended_ns.is_some_and(|ended| ended < self.since_ns) {
                        continue;
                    }
                } else if !(inst.running && read.again_at.is_some_and(|at| at <= now)) {
                    continue;
                }
                read.again_at = None;
                // Starting: `started` puts the follow's serial here.
                read.following = Some(u64::MAX);
                starts.push(Start { key, pod: name.to_string(), container: s.name.clone(), floor_ns: self.since_ns.max(read.seen_ns + 1) });
            }
        }
        starts.sort_by(|a, b| a.key.cmp(&b.key));
        (starts, stops)
    }

    /// The follow that reads a start, by serial; or that nothing could start it, to try later.
    pub(crate) fn started(&mut self, key: &str, serial: Option<u64>, now: Instant) {
        if let Some(read) = self.reads.get_mut(key) {
            read.following = serial;
            if serial.is_none() {
                read.again_at = Some(now + RETRY_FIRST);
                read.instance.clear();
            }
        }
    }

    /// Whether a container is being read, for tests.
    #[cfg(test)]
    pub(crate) fn reading(&self, key: &str) -> bool {
        self.reads.get(key).is_some_and(|r| r.following.is_some())
    }
}

// ───────────── Reading kubectl ─────────────

/// Nanoseconds since the epoch in an RFC 3339 time, as `--timestamps` and a pod's status write it.
pub(crate) fn time_ns(text: &str) -> Option<i128> {
    time::OffsetDateTime::parse(text.trim(), &time::format_description::well_known::Rfc3339).ok().map(time::OffsetDateTime::unix_timestamp_nanos)
}

/// When `kubectl logs --timestamps` says a line was written.
pub(crate) fn stamp_ns(line: &str) -> Option<i128> {
    time_ns(line.split(' ').next()?)
}

/// A time as `--since-time` takes it: RFC 3339 in whole seconds, rounded down.
pub(crate) fn since_text(ns: i128) -> String {
    let seconds = i64::try_from(ns.div_euclid(1_000_000_000)).unwrap_or_default();
    time::OffsetDateTime::from_unix_timestamp(seconds).ok().and_then(|t| t.format(&time::format_description::well_known::Rfc3339).ok()).unwrap_or_default()
}

fn now_ns() -> i128 {
    time::OffsetDateTime::now_utc().unix_timestamp_nanos()
}

/// JSON documents from `kubectl get --watch -o json`, which prints each one indented, one after
/// another: a document ends at a `}` that starts its line.
#[derive(Default)]
pub(crate) struct Documents {
    text: String,
}

impl Documents {
    pub(crate) fn push(&mut self, line: &str) -> Option<Value> {
        if self.text.is_empty() && !line.starts_with('{') {
            return None;
        }
        let first = self.text.is_empty();
        self.text.push_str(line);
        self.text.push('\n');
        let end = line.trim_end();
        if end == "}" || (first && end.ends_with('}')) {
            match serde_json::from_str::<Value>(&self.text) {
                Ok(v) => {
                    self.text.clear();
                    return Some(v);
                }
                Err(e) if e.is_eof() => {}
                Err(_) => self.text.clear(),
            }
        }
        if self.text.len() > MAX_DOCUMENT {
            self.text.clear();
        }
        None
    }
}

/// What the watch, the follows and the timers tell an app's loop. A watch's messages carry its
/// generation, so one that was stopped can't speak for the next.
enum Msg {
    Pod {
        deleted: bool,
        pod: Box<Pod>,
    },
    /// The API server ended the watch with an error, such as a version that's too old.
    WatchError(u64, String),
    WatchEnded(u64, EngineResult<()>),
    Ended {
        key: String,
        serial: u64,
        seen_ns: i128,
        failed: bool,
    },
}

/// A watch event as a message.
fn event(v: &Value, generation: u64) -> Option<Msg> {
    if v.get("type").and_then(Value::as_str) == Some("ERROR") {
        let why = v.pointer("/object/message").and_then(Value::as_str).unwrap_or("The watch ended with an error.");
        return Some(Msg::WatchError(generation, why.to_string()));
    }
    pod_event(v).map(|(deleted, pod)| Msg::Pod { deleted, pod: Box::new(pod) })
}

/// A pod the watch says was added or changed, or deleted when the flag says so.
pub(crate) fn pod_event(v: &Value) -> Option<(bool, Pod)> {
    let kind = v.get("type")?.as_str()?;
    if !matches!(kind, "ADDED" | "MODIFIED" | "DELETED") {
        return None;
    }
    serde_json::from_value::<Pod>(v.get("object")?.clone()).ok().map(|pod| (kind == "DELETED", pod))
}

/// What a rule's status says while an app can't be followed.
pub(crate) fn problem(e: &EngineError) -> String {
    let why = match e {
        EngineError::Timeout(seconds) => format!("kubectl didn't answer within {seconds} seconds."),
        e => e.to_string(),
    };
    if why.to_ascii_lowercase().contains("forbidden") {
        format!("This account can't watch the app's pods: {why}")
    } else {
        format!("Can't reach the cluster: {why}")
    }
}

/// One listing of the namespace: its workloads and pods. A partly denied one keeps what it could list.
async fn list(k: &Kubectl, namespace: &str) -> EngineResult<Objects> {
    let rest = vec!["-n".into(), operand(namespace, "namespace")?, "get".into(), KINDS.into(), "-o".into(), "json".into()];
    let out = k.capture(rest, QUERY_TIMEOUT).await?;
    match serde_json::from_str::<Value>(&out.stdout) {
        Ok(v) if v.get("items").is_some() => Ok(Objects::from_list(&v)),
        _ if !out.success => Err(kube_error(&out.stderr, &out.stdout)),
        _ => Err(EngineError::Io("kubectl's output wasn't the JSON Quayside expected.".into())),
    }
}

pub(crate) fn watch_args(namespace: &str, selector: Option<&str>) -> EngineResult<Vec<String>> {
    let mut rest = vec!["-n".into(), operand(namespace, "namespace")?, "get".into(), "pods".into()];
    if let Some(s) = selector {
        rest.extend(["-l".into(), operand(s, "label selector")?]);
    }
    rest.extend(["--watch".into(), "--output-watch-events".into(), "-o".into(), "json".into()]);
    Ok(rest)
}

/// Runs the pod watch, passing each event on, until it ends.
async fn run_watch(k: Kubectl, args: Vec<String>, generation: u64, tx: mpsc::UnboundedSender<Msg>, token: CancellationToken) {
    let mut docs = Documents::default();
    let mut errors: Vec<String> = Vec::new();
    let result = stream_lines(&k.exe, &k.argv(args), token, |signal| {
        let Signal::Line { stderr, text } = signal else { return };
        if stderr {
            if errors.len() < 20 {
                errors.push(text);
            }
            return;
        }
        if let Some(msg) = docs.push(&text).and_then(|v| event(&v, generation)) {
            let _ = tx.send(msg);
        }
    })
    .await;
    let result = match result {
        Err(EngineError::Command { .. }) if !errors.is_empty() => Err(kube_error(&errors.join("\n"), "")),
        other => other,
    };
    let _ = tx.send(Msg::WatchEnded(generation, result));
}

/// One container's follow: `<pod>/<container>` in its app, the runtime's key for it, its serial,
/// and the time its lines count from.
struct Follow {
    key: String,
    follower: String,
    serial: u64,
    floor_ns: i128,
}

/// Reads one container's lines from its floor on into the runtime until its instance ends or the
/// follow is stopped, then says how far it read.
async fn read(k: Kubectl, args: Vec<String>, f: Follow, token: CancellationToken, tx: mpsc::UnboundedSender<Msg>) {
    let mut reader = Reader::default();
    let mut seen = f.floor_ns - 1;
    let mut errors: Vec<String> = Vec::new();
    let result = stream_lines(&k.exe, &k.argv(args), token, |signal| match signal {
        Signal::Line { stderr: false, text } => {
            if let Some(at) = stamp_ns(&text) {
                // Read already by an earlier follow, or written before following began.
                if at <= seen {
                    return;
                }
                seen = at;
            }
            reader.push(false, &text);
        }
        // kubectl's own errors, not the container's lines.
        Signal::Line { stderr: true, text } => {
            if errors.len() < 8 {
                errors.push(text);
            }
        }
        Signal::Tick => runner::on_entries(&f.follower, f.serial, reader.tick()),
        Signal::Started => {}
    })
    .await;
    runner::on_entries(&f.follower, f.serial, reader.finish());
    runner::end_follow(&f.follower, f.serial);
    let failed = matches!(result, Err(ref e) if !matches!(e, EngineError::Cancelled));
    if failed && !errors.is_empty() {
        let why = kube_error(&errors.join("\n"), "");
        crate::telemetry::event(crate::telemetry::Level::Warn, "log_alerts.kube_follow", format!("Following {} stopped: {why}", f.key), &[]);
    }
    let _ = tx.send(Msg::Ended { key: f.key, serial: f.serial, seen_ns: seen, failed });
}

/// Waits `pause`, or less when cancelled; says whether it was cancelled.
async fn pause_or_cancel(token: &CancellationToken, pause: Duration) -> bool {
    tokio::select! {
        _ = token.cancelled() => true,
        _ = tokio::time::sleep(pause) => false,
    }
}

/// Follows one Kubernetes app for its rules until `token` is cancelled: the rules changed, the
/// context did, or the flag went off.
pub(super) async fn watch(app: String, serial: u64, context: String, token: CancellationToken) {
    let Some((namespace, name)) = parse_app_id(&app).map(|(n, a)| (n.to_string(), a.to_string())) else { return };
    let (tx, mut rx) = mpsc::unbounded_channel::<Msg>();
    let mut pods: Option<AppPods> = None;
    let mut retry = RETRY_FIRST;
    let mut generation = 0u64;
    loop {
        // kubectl is looked for each time, so one Quayside downloads meanwhile is found.
        let listed = match Kubectl::new(&context) {
            Ok(k) => tokio::select! {
                _ = token.cancelled() => return,
                listed = list(&k, &namespace) => listed.map(|objects| (k, objects)),
            },
            Err(e) => Err(e),
        };
        let (k, objects) = match listed {
            Ok(found) => found,
            Err(e) => {
                let why = if matches!(e, EngineError::Unsupported(_)) { e.to_string() } else { problem(&e) };
                runner::kube_problem(&app, serial, Some(why));
                pods = None;
                if pause_or_cancel(&token, retry).await {
                    return;
                }
                retry = (retry * 2).min(RETRY_MAX);
                continue;
            }
        };
        retry = RETRY_FIRST;
        // The cluster answers: following starts, or starts again from now.
        runner::kube_problem(&app, serial, None);
        let state = pods.get_or_insert_with(|| AppPods::new(now_ns()));
        state.listed(&objects, &namespace, &name);
        let args = match watch_args(&namespace, state.members.selector.as_deref()) {
            Ok(args) => args,
            Err(e) => return runner::kube_problem(&app, serial, Some(e.to_string())),
        };
        generation += 1;
        let watching = token.child_token();
        let started = Instant::now();
        tokio::spawn(run_watch(k.clone(), args, generation, tx.clone(), watching.clone()));
        let mut relist_at: Option<Instant> = None;
        let ended = loop {
            act(state, &k, &app, serial, &namespace, &tx);
            if state.unplaced && relist_at.is_none() {
                relist_at = Some(Instant::now() + RELIST_SETTLE);
            }
            let wake = [state.next_due(), relist_at].into_iter().flatten().min();
            tokio::select! {
                _ = token.cancelled() => {
                    watching.cancel();
                    return;
                }
                _ = tokio::time::sleep_until(wake.unwrap_or_else(Instant::now).into()), if wake.is_some() => {
                    if relist_at.is_some_and(|at| at <= Instant::now()) {
                        break None;
                    }
                }
                msg = rx.recv() => match msg {
                    Some(Msg::Pod { deleted, pod }) => state.update(deleted, *pod),
                    Some(Msg::Ended { key, serial: s, seen_ns, failed }) => state.ended(&key, s, seen_ns, failed, Instant::now()),
                    Some(Msg::WatchError(g, why)) if g == generation => break Some(EngineError::Command { message: why, detail: None }),
                    Some(Msg::WatchEnded(g, result)) if g == generation => break Some(result.err().unwrap_or_else(|| EngineError::Io("The watch of the app's pods ended.".into()))),
                    Some(_) => {}
                    None => return,
                },
            }
        };
        watching.cancel();
        // Listed again for a new workload, or after the API server closed a long watch: what's
        // followed carries on.
        let Some(e) = ended.filter(|_| started.elapsed() < WATCH_SETTLED) else { continue };
        runner::kube_problem(&app, serial, Some(problem(&e)));
        pods = None;
        if pause_or_cancel(&token, retry).await {
            return;
        }
        retry = (retry * 2).min(RETRY_MAX);
    }
}

/// Stops and starts what an app's pods call for now.
fn act(state: &mut AppPods, k: &Kubectl, app: &str, watch: u64, namespace: &str, tx: &mpsc::UnboundedSender<Msg>) {
    let now = Instant::now();
    let (starts, stops) = state.plan(now);
    for key in stops {
        runner::stop_follow(&format!("{app}/{key}"));
    }
    for s in starts {
        let follower = format!("{app}/{}", s.key);
        let begun = follow_args_since(namespace, &s.pod, &s.container, &since_text(s.floor_ns))
            .ok()
            .and_then(|args| runner::kube_follower(app, watch, &follower, &s.pod, &s.container).map(|(serial, token)| (args, serial, token)));
        match begun {
            Some((args, serial, token)) => {
                state.started(&s.key, Some(serial), now);
                let f = Follow { key: s.key, follower, serial, floor_ns: s.floor_ns };
                tokio::spawn(read(k.clone(), args, f, token, tx.clone()));
            }
            None => state.started(&s.key, None, now),
        }
    }
}

/// Live, against a throwaway cluster that runs containers: the one live.yml makes with
/// `-f cluster=kind`, whose `kube::tests::live` filter picks this up, or one made for it with the
/// variables `kube::tests` lists (never a cluster you use):
///
/// ```text
/// cargo test --lib logalerts::kube::tests::live -- --ignored --test-threads=1
/// ```
///
/// It works in a namespace of its own and deletes it at the end.
#[cfg(test)]
mod tests {
    use std::{ffi::OsString, path::PathBuf};

    use super::*;
    use crate::{
        logalerts::{Firing, FiringKind, Rule, When},
        logquery::{now_ms, saved::Scope},
    };

    /// The `alerts` app: a Deployment whose worker writes three payment errors once `/tmp/go` is
    /// there, then a heartbeat.
    fn manifest(ns: &str) -> String {
        format!(
            "apiVersion: v1\nkind: Namespace\nmetadata:\n  name: {ns}\n---\napiVersion: apps/v1\nkind: Deployment\nmetadata:\n  name: alerts-worker\n  namespace: {ns}\n  labels:\n    app.kubernetes.io/part-of: alerts\nspec:\n  replicas: 1\n  selector:\n    matchLabels:\n      app: alerts-worker\n  template:\n    metadata:\n      labels:\n        app: alerts-worker\n        app.kubernetes.io/part-of: alerts\n    spec:\n      terminationGracePeriodSeconds: 1\n      containers:\n        - name: worker\n          image: busybox:1.37\n          command: [\"sh\", \"-c\", \"echo started; while [ ! -f /tmp/go ]; do sleep 1; done; for i in 1 2 3; do echo \\\"ERROR payment failed for order $i\\\"; done; while true; do echo heartbeat; sleep 1; done\"]\n"
        )
    }

    /// Sets an environment variable for the test and puts it back when dropped.
    struct Env(&'static str, Option<OsString>);

    impl Env {
        fn set(name: &'static str, value: impl Into<OsString>) -> Env {
            let previous = std::env::var_os(name);
            // SAFETY: live tests run one at a time (`--test-threads=1`).
            unsafe { std::env::set_var(name, value.into()) };
            Env(name, previous)
        }
    }

    impl Drop for Env {
        fn drop(&mut self) {
            // SAFETY: as in `set`.
            unsafe {
                match &self.1 {
                    Some(previous) => std::env::set_var(self.0, previous),
                    None => std::env::remove_var(self.0),
                }
            }
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "needs a throwaway cluster that runs containers: QUAYSIDE_TEST_KUBECTL, QUAYSIDE_TEST_KUBECONFIG and QUAYSIDE_TEST_CONTEXT"]
    async fn live_a_rule_follows_an_apps_pods_through_a_rollout() {
        let var = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("set {name}; see kube::tests"));
        let (exe, kubeconfig, context) = (PathBuf::from(var("QUAYSIDE_TEST_KUBECTL")), var("QUAYSIDE_TEST_KUBECONFIG"), var("QUAYSIDE_TEST_CONTEXT"));
        // The runner finds kubectl and the cluster as the app does: on PATH, and through KUBECONFIG.
        let dirs = exe
            .parent()
            .map(PathBuf::from)
            .into_iter()
            .chain(std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect::<Vec<_>>()).unwrap_or_default());
        let _path = Env::set("PATH", std::env::join_paths(dirs).unwrap());
        let _config = Env::set("KUBECONFIG", &kubeconfig);
        let k = Kubectl { exe, context: context.clone(), global: vec!["--kubeconfig".into(), kubeconfig] };
        let ns = format!("qs-live-alerts-{}", now_ms() % 1_000_000);
        crate::engine::cli::run_with_input(&k.exe, &k.argv(["apply".to_string(), "-f".into(), "-".into()]), manifest(&ns).as_bytes(), QUERY_TIMEOUT)
            .await
            .unwrap();
        let result = tokio::spawn(scenario(k.clone(), ns.clone(), context)).await;
        runner::stop_all();
        let _ = k.run(["delete".into(), "namespace".into(), ns, "--wait=false".into()], QUERY_TIMEOUT).await;
        if let Err(e) = result {
            std::panic::resume_unwind(e.into_panic());
        }
    }

    /// Waits up to `secs` for `found` to find something, or panics saying what didn't happen.
    async fn until<T>(secs: u64, what: &str, mut found: impl FnMut() -> Option<T>) -> T {
        let waited = Instant::now();
        loop {
            if let Some(it) = found() {
                eprintln!("{what} after {:?}", waited.elapsed());
                return it;
            }
            assert!(waited.elapsed() < Duration::from_secs(secs), "{what} didn't happen within {secs} s; the rules say {:?}", runner::statuses());
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    /// The pods a rule follows a container in.
    fn pods_of(rule: &str) -> Vec<String> {
        runner::statuses().get(rule).map(|s| s.following.iter().filter_map(|f| f.split_once('/')).map(|(pod, _)| pod.to_string()).collect()).unwrap_or_default()
    }

    fn fired(rule: &str) -> Option<Firing> {
        runner::statuses().get(rule).and_then(|s| s.fired.first().cloned())
    }

    /// Has the worker in `pod` write its three errors, and says when.
    async fn go(k: &Kubectl, ns: &str, pod: &str) -> i64 {
        let at = now_ms();
        k.run(["-n".into(), ns.into(), "exec".into(), pod.into(), "-c".into(), "worker".into(), "--".into(), "touch".into(), "/tmp/go".into()], QUERY_TIMEOUT)
            .await
            .unwrap();
        at
    }

    async fn scenario(k: Kubectl, ns: String, context: String) {
        let rollout = |verb: &str| ["-n".to_string(), ns.clone(), "rollout".into(), verb.into(), "deployment/alerts-worker".into()];
        k.run(rollout("status").into_iter().chain(["--timeout=180s".into()]), Duration::from_secs(200)).await.unwrap();
        let app = format!("k8s/{ns}/alerts");
        let rule = |id: &str, count| Rule {
            id: id.into(),
            name: id.into(),
            scope: Scope::App { name: app.clone() },
            query: "\"payment failed\"".into(),
            when: When::AtLeast { count, minutes: 10 },
            webhook: None,
            enabled: true,
            created_ms: 0,
        };
        // `first` fires on the first pod's lines; `both` only once the pod a rollout brings writes its own.
        runner::follow_kube(vec![rule("first", 3), rule("both", 6)], &context);

        let first = until(120, "the rules follow the worker", || pods_of("first").first().cloned()).await;
        assert_eq!(runner::statuses()["first"].following, [format!("{first}/worker")], "one follow, of the app's only container");
        assert_eq!(runner::statuses()["first"].context.as_deref(), Some(context.as_str()));
        let wrote = go(&k, &ns, &first).await;
        let f = until(60, "the rule fired", || fired("first")).await;
        eprintln!("fired {} ms after the worker was told to write its errors", f.at - wrote);
        assert_eq!((f.kind, f.matches, f.container.as_deref(), f.pod.as_deref()), (FiringKind::AtLeast, 3, Some("worker"), Some(first.as_str())));
        assert_eq!((f.engine, f.context.as_deref()), (None, Some(context.as_str())));
        assert_eq!(f.lines.len(), 3, "{:?}", f.lines);
        assert!(fired("both").is_none(), "three of six");

        // A rollout replaces the pod: the new one is followed and the old one isn't.
        k.run(rollout("restart"), QUERY_TIMEOUT).await.unwrap();
        let second = until(180, "the rules follow the new pod", || {
            let pods = pods_of("both");
            (pods.len() == 1 && pods[0] != first).then(|| pods[0].clone())
        })
        .await;
        let wrote = go(&k, &ns, &second).await;
        let f = until(60, "the rule fired on the new pod", || fired("both")).await;
        eprintln!("fired {} ms after the new pod's worker was told to write its errors", f.at - wrote);
        assert_eq!((f.matches, f.container.as_deref(), f.pod.as_deref()), (6, Some("worker"), Some(second.as_str())));
    }
}
