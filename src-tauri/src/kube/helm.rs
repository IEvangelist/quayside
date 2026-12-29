//! Helm releases: each one's history, values (yours and computed) and manifest, read from the
//! Secrets Helm keeps for every revision, so looking needs no `helm`. Changing needs one: Quayside's
//! pinned copy (`dockertools`), or a Helm 3.13 or later on PATH. Every change is previewed first as
//! a diff of the rendered manifests, object by object, from a server-side dry run; the diff is
//! worked out on the blocking pool, off the async workers the window uses. Secrets in a manifest
//! show as their size and a short fingerprint, never their values.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use super::{Kubectl, browse::decode_release};
use crate::{
    ai::fix::{DiffKind, DiffLine, diff},
    dockertools::{self, Tool},
    engine::{
        QUERY_TIMEOUT, cli,
        error::{EngineError, EngineResult},
        parse::{parse_version, version_at_least},
    },
    locks::LockExt,
    state::AppState,
};

type Log<'a> = &'a mut (dyn FnMut(String) + Send);

/// The oldest Helm on PATH Quayside uses: server-side dry runs came in 3.13.
pub const MIN_VERSION: &str = "3.13.0";
const CHANGE_TIMEOUT: Duration = Duration::from_secs(600);
const CHART_TIMEOUT: Duration = Duration::from_secs(180);
/// A values file larger than this isn't something to edit in a text box.
const MAX_VALUES: usize = 1 << 20;

// ───────────── helm itself ─────────────

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct HelmStatus {
    /// The helm Quayside uses, when there is one.
    pub path: Option<String>,
    pub version: Option<String>,
    /// Whether it's Quayside's pinned copy.
    pub ours: bool,
    pub pinned: &'static str,
    /// Why a helm on PATH isn't used, when it isn't.
    pub problem: Option<String>,
}

/// Quayside's pinned helm, else one on PATH that's new enough.
pub async fn locate(data_dir: &Path) -> HelmStatus {
    let mut status = HelmStatus { path: None, version: None, ours: false, pinned: dockertools::HELM_VERSION, problem: None };
    let ours = dockertools::kube_tool_path(data_dir, Tool::Helm);
    if dockertools::kube_tool_current(data_dir, Tool::Helm) {
        status.path = Some(ours.display().to_string());
        status.version = Some(dockertools::HELM_VERSION.into());
        status.ours = true;
        return status;
    }
    let Some(found) = tokio::task::spawn_blocking(|| cli::find_executable("helm", &[])).await.ok().flatten() else { return status };
    let version = cli::run(&found, &strings(&["version", "--template", "{{.Version}}"]), Duration::from_secs(20)).await.ok().and_then(|v| parse_version(&v));
    match version {
        Some(v) if version_at_least(&v, MIN_VERSION) => {
            status.path = Some(found.display().to_string());
            status.version = Some(v);
        }
        Some(v) => status.problem = Some(format!("The helm on PATH is {v}; Quayside needs {MIN_VERSION} or later for dry runs on the cluster.")),
        None => status.problem = Some(format!("{} didn't say which version it is.", found.display())),
    }
    status
}

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

/// helm against one context, or none for repository work.
#[derive(Clone, Debug)]
pub struct Helm {
    pub exe: PathBuf,
    pub context: Option<String>,
    /// Flags before every command (tests point `--kubeconfig` at their own cluster).
    pub global: Vec<String>,
}

impl Helm {
    pub async fn new(data_dir: &Path, context: Option<&str>) -> EngineResult<Helm> {
        let status = locate(data_dir).await;
        let exe = status.path.map(PathBuf::from).ok_or_else(|| {
            EngineError::Unsupported(
                status.problem.unwrap_or_else(|| "Quayside changes Helm releases with helm, and there isn't one. Get Helm in Settings > Kubernetes.".into()),
            )
        })?;
        let context = context.map(|c| cli::operand(c, "context")).transpose()?;
        Ok(Helm { exe, context, global: Vec::new() })
    }

    pub fn argv(&self, rest: Vec<String>) -> Vec<String> {
        let mut all = Vec::new();
        if let Some(context) = &self.context {
            all.extend(["--kube-context".to_string(), context.clone()]);
        }
        all.extend(self.global.iter().cloned());
        all.extend(rest);
        all
    }

    /// Runs helm, recorded like any call, stopping it when `token` is cancelled.
    pub async fn run(&self, rest: Vec<String>, timeout: Duration, token: &CancellationToken) -> EngineResult<String> {
        let argv = self.argv(rest);
        let started = crate::telemetry::start();
        let kind = crate::telemetry::CallKind::Command;
        let work = async {
            crate::programs::check(&self.exe).await?;
            cli::finish(cli::command(&self.exe, &argv).spawn()?, timeout, None).await
        };
        let result = tokio::select! {
            out = work => out,
            () = token.cancelled() => Err(EngineError::Cancelled),
        };
        match result {
            Ok(out) => {
                let (stdout, stderr) = (String::from_utf8_lossy(&out.stdout).into_owned(), String::from_utf8_lossy(&out.stderr).into_owned());
                if out.status.success() {
                    crate::telemetry::process(kind, &self.exe, &argv, started, Ok(out.status.code()));
                    Ok(stdout)
                } else {
                    crate::telemetry::process_failed(kind, &self.exe, &argv, started, out.status.code(), &stderr, &stdout);
                    Err(helm_error(&stderr, &stdout))
                }
            }
            Err(e) => {
                crate::telemetry::process(kind, &self.exe, &argv, started, Err(&e));
                Err(e)
            }
        }
    }
}

/// helm's error, readable: `Error: UPGRADE FAILED: …` becomes what follows, with the rest as detail.
pub fn helm_error(stderr: &str, stdout: &str) -> EngineError {
    let lines: Vec<&str> = stderr.lines().chain(stdout.lines()).map(str::trim).filter(|l| !l.is_empty()).collect();
    let Some(first) = lines.iter().find(|l| l.starts_with("Error:")).or(lines.first()) else {
        return EngineError::Command { message: "helm stopped with an error and printed no reason.".into(), detail: None };
    };
    let mut message = first.trim_start_matches("Error:").trim();
    for prefix in ["UPGRADE FAILED:", "INSTALLATION FAILED:", "ROLLBACK FAILED:", "uninstall:", "uninstallation completed with 1 error(s):"] {
        message = message.strip_prefix(prefix).map_or(message, str::trim);
    }
    let mut c = message.chars();
    let message = match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => "helm stopped with an error.".into(),
    };
    EngineError::Command { message, detail: (lines.len() > 1).then(|| lines.join("\n")) }
}

// ───────────── Checking what's asked for ─────────────

/// A release's name, as Helm allows them: lowercase DNS labels, 53 characters at most.
pub fn release_name(name: &str) -> EngineResult<String> {
    let n = name.trim();
    let ok = !n.is_empty()
        && n.len() <= 53
        && n.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '.')
        && n.starts_with(|c: char| c.is_ascii_alphanumeric())
        && n.ends_with(|c: char| c.is_ascii_alphanumeric());
    if ok {
        Ok(n.to_string())
    } else {
        Err(EngineError::InvalidInput(format!("{n} can't name a release: use up to 53 lowercase letters, digits, hyphens and dots.")))
    }
}

pub fn namespace(ns: &str) -> EngineResult<String> {
    let n = ns.trim();
    let ok = !n.is_empty()
        && n.len() <= 63
        && n.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && n.starts_with(|c: char| c.is_ascii_alphanumeric())
        && n.ends_with(|c: char| c.is_ascii_alphanumeric());
    if ok { Ok(n.to_string()) } else { Err(EngineError::InvalidInput(format!("{n} isn't a namespace's name."))) }
}

/// A chart version or range, as `--version` takes it.
pub fn chart_version(version: &str) -> EngineResult<String> {
    let v = version.trim();
    let ok = !v.is_empty() && v.len() <= 64 && !v.starts_with('-') && v.chars().all(|c| c.is_ascii_alphanumeric() || ".+-~^<>=*, |".contains(c));
    if ok { Ok(v.to_string()) } else { Err(EngineError::InvalidInput(format!("{v} isn't a chart version."))) }
}

/// Where a chart comes from: `repo/chart`, `oci://registry/path/chart`, an `https://` archive, or a
/// chart folder or `.tgz` on this computer.
#[derive(Clone, Debug, PartialEq)]
pub enum ChartRef {
    Repo { repo: String, chart: String },
    Oci(String),
    Url(String),
    Local(PathBuf),
}

impl ChartRef {
    pub fn arg(&self) -> String {
        match self {
            ChartRef::Repo { repo, chart } => format!("{repo}/{chart}"),
            ChartRef::Oci(s) | ChartRef::Url(s) => s.clone(),
            ChartRef::Local(p) => p.display().to_string(),
        }
    }
}

fn plain_name(s: &str) -> bool {
    s.len() <= 128 && s.starts_with(|c: char| c.is_ascii_alphanumeric()) && s.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

pub fn chart_ref(chart: &str) -> EngineResult<ChartRef> {
    let c = chart.trim();
    let bad = || EngineError::InvalidInput(format!("{c} isn't a chart Quayside can use: give repo/chart, oci://…, an https:// archive or a chart folder."));
    if c.is_empty() || c.starts_with('-') || c.len() > 1024 || c.chars().any(|ch| ch.is_control() || ch == ' ') {
        return Err(bad());
    }
    if let Some(rest) = c.strip_prefix("oci://") {
        let ok = rest.contains('/') && rest.chars().all(|ch| ch.is_ascii_alphanumeric() || "._-/:@".contains(ch));
        return if ok { Ok(ChartRef::Oci(c.to_string())) } else { Err(bad()) };
    }
    if c.starts_with("https://") || c.starts_with("http://") {
        return reqwest::Url::parse(c).map(|_| ChartRef::Url(c.to_string())).map_err(|_| bad());
    }
    let path = Path::new(c);
    if path.is_absolute() {
        let chart_dir = path.is_dir() && path.join("Chart.yaml").is_file();
        let archive = path.is_file() && c.ends_with(".tgz");
        return if chart_dir || archive { Ok(ChartRef::Local(path.to_path_buf())) } else { Err(bad()) };
    }
    match c.split_once('/') {
        Some((repo, chart)) if plain_name(repo) && plain_name(chart) => Ok(ChartRef::Repo { repo: repo.into(), chart: chart.into() }),
        _ => Err(bad()),
    }
}

/// A repository's name for `helm repo add`.
pub fn repo_name(name: &str) -> EngineResult<String> {
    let n = name.trim();
    if plain_name(n) {
        Ok(n.to_string())
    } else {
        Err(EngineError::InvalidInput(format!("{n} can't name a repository: use letters, digits, dots, hyphens and underscores.")))
    }
}

pub fn repo_url(url: &str) -> EngineResult<String> {
    let u = url.trim();
    let parsed = reqwest::Url::parse(u).map_err(|_| EngineError::InvalidInput(format!("{u} isn't a repository's address.")))?;
    if !matches!(parsed.scheme(), "https" | "http") {
        return Err(EngineError::InvalidInput(
            "A chart repository's address starts with https://. OCI registries need no repository: use oci:// as the chart.".into(),
        ));
    }
    Ok(u.to_string())
}

/// A file only this run reads, deleted when it's dropped: the values Quayside hands helm.
struct OwnFile(PathBuf);

impl OwnFile {
    fn write(text: &str) -> EngineResult<OwnFile> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let path = std::env::temp_dir().join(format!("quayside-values-{}-{nanos:x}-{}.yaml", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        crate::persist::write_atomic(&path, text.as_bytes())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
        }
        Ok(OwnFile(path))
    }
}

impl Drop for OwnFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// The values as YAML helm can read: a mapping, or nothing.
pub fn values_file(values: &str) -> EngineResult<String> {
    if values.len() > MAX_VALUES {
        return Err(EngineError::InvalidInput("The values are larger than 1 MB.".into()));
    }
    if values.trim().is_empty() {
        return Ok("{}\n".into());
    }
    match oneyaml::from_str::<Value>(values) {
        Ok(Value::Object(_) | Value::Null) => Ok(values.to_string()),
        Ok(_) => Err(EngineError::InvalidInput("Values are a mapping of keys, like replicaCount: 2.".into())),
        Err(e) => Err(EngineError::InvalidInput(format!("The values aren't valid YAML: {e}"))),
    }
}

// ───────────── Reading releases from their Secrets ─────────────

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Revision {
    pub revision: u32,
    /// deployed, superseded, failed, pending-upgrade…
    pub status: String,
    pub chart: Option<String>,
    pub chart_version: Option<String>,
    pub app_version: Option<String>,
    pub updated: Option<String>,
    /// What Helm said about it: Install complete, Upgrade complete, Rollback to 2…
    pub description: Option<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ManifestObject {
    pub kind: String,
    pub name: String,
    pub namespace: Option<String>,
    /// The template it came from: `redis/templates/master/statefulset.yaml`.
    pub source: Option<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseDetail {
    pub name: String,
    pub namespace: String,
    #[serde(flatten)]
    pub revision: Revision,
    pub notes: Option<String>,
    /// Newest first.
    pub history: Vec<Revision>,
    /// The values given to Helm, as YAML.
    pub values: String,
    /// The chart's defaults with those values over them, as the templates see them.
    pub computed: String,
    pub manifest: String,
    pub objects: Vec<ManifestObject>,
    /// Whether the chart checks its values against a values.schema.json.
    pub has_schema: bool,
}

fn text(v: &Value, pointer: &str) -> Option<String> {
    v.pointer(pointer).and_then(|x| match x {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    })
}

/// Every revision of `name` among Helm's Secrets, decoded, newest first.
pub fn revisions(list: &Value, name: &str) -> Vec<(u32, String, Value)> {
    let mut out: Vec<(u32, String, Value)> = list
        .get("items")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|item| item.pointer("/metadata/labels/name").and_then(Value::as_str) == Some(name))
        .filter_map(|item| {
            let revision = item.pointer("/metadata/labels/version").and_then(Value::as_str)?.parse().ok()?;
            let status = item.pointer("/metadata/labels/status").and_then(Value::as_str).unwrap_or_default().to_string();
            let release = item.pointer("/data/release").and_then(Value::as_str).and_then(decode_release)?;
            Some((revision, status, release))
        })
        .collect();
    out.sort_by_key(|r| std::cmp::Reverse(r.0));
    out
}

fn revision_of(revision: u32, status: &str, release: &Value) -> Revision {
    Revision {
        revision,
        status: if status.is_empty() { text(release, "/info/status").unwrap_or_default() } else { status.to_string() },
        chart: text(release, "/chart/metadata/name"),
        chart_version: text(release, "/chart/metadata/version"),
        app_version: text(release, "/chart/metadata/appVersion"),
        updated: text(release, "/info/last_deployed"),
        description: text(release, "/info/description"),
    }
}

/// Helm's way of putting your values over a chart's defaults: maps merge key by key, anything else
/// replaces, and a null removes the key.
pub fn coalesce(defaults: &Value, values: &Value) -> Value {
    match (defaults, values) {
        (Value::Object(d), Value::Object(v)) => {
            let mut out = d.clone();
            for (key, value) in v {
                if value.is_null() {
                    out.remove(key);
                } else {
                    let merged = match out.get(key) {
                        Some(existing) => coalesce(existing, value),
                        None => value.clone(),
                    };
                    out.insert(key.clone(), merged);
                }
            }
            Value::Object(out)
        }
        (_, Value::Null) => defaults.clone(),
        (_, v) => v.clone(),
    }
}

fn yaml_of(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::Object(m) if m.is_empty() => String::new(),
        _ => oneyaml::to_string(v).unwrap_or_default(),
    }
}

/// One revision of a release (the newest when `revision` is `None`), with its history.
pub fn detail(list: &Value, name: &str, namespace: &str, revision: Option<u32>) -> Option<ReleaseDetail> {
    let all = revisions(list, name);
    let (rev, status, release) = match revision {
        Some(r) => all.iter().find(|(n, ..)| *n == r)?,
        None => all.first()?,
    };
    let config = release.get("config").cloned().unwrap_or(Value::Null);
    let defaults = release.pointer("/chart/values").cloned().unwrap_or(Value::Null);
    let manifest = text(release, "/manifest").unwrap_or_default();
    Some(ReleaseDetail {
        name: name.to_string(),
        namespace: namespace.to_string(),
        revision: revision_of(*rev, status, release),
        notes: text(release, "/info/notes").filter(|n| !n.trim().is_empty()),
        history: all.iter().map(|(n, s, r)| revision_of(*n, s, r)).collect(),
        values: yaml_of(&config),
        computed: yaml_of(&coalesce(&defaults, &config)),
        objects: split_manifest(&manifest).into_iter().map(|d| d.object).collect(),
        manifest,
        has_schema: release.pointer("/chart/schema").is_some_and(|s| !s.is_null()),
    })
}

async fn secrets(k: &Kubectl, ns: &str, name: &str) -> EngineResult<Value> {
    let selector = format!("owner=helm,name={name}");
    let out = k.run(vec!["get".into(), "secrets".into(), "-n".into(), ns.into(), "-l".into(), selector, "-o".into(), "json".into()], QUERY_TIMEOUT).await?;
    serde_json::from_str(&out).map_err(|e| EngineError::Io(format!("kubectl's list of Helm's Secrets wasn't JSON: {e}")))
}

/// A release as its Secrets record it, decoded off the async workers.
pub async fn release(k: &Kubectl, ns: &str, name: &str, revision: Option<u32>) -> EngineResult<ReleaseDetail> {
    let (ns, name) = (namespace(ns)?, release_name(name)?);
    let list = secrets(k, &ns, &name).await?;
    let (n, r) = (name.clone(), ns.clone());
    tokio::task::spawn_blocking(move || detail(&list, &n, &r, revision)).await.map_err(|e| EngineError::Io(e.to_string()))?.ok_or_else(|| {
        EngineError::InvalidInput(format!("There's no Helm release {name}{} in {ns}.", revision.map(|r| format!(" revision {r}")).unwrap_or_default()))
    })
}

// ───────────── Manifests and their diffs ─────────────

pub struct ManifestDoc {
    pub object: ManifestObject,
    pub text: String,
}

/// A rendered manifest, one document per object, each with what it is and where it came from.
pub fn split_manifest(manifest: &str) -> Vec<ManifestDoc> {
    let mut docs = Vec::new();
    let mut current = String::new();
    let mut flush = |text: &mut String| {
        let body = std::mem::take(text);
        if body.lines().all(|l| l.trim().is_empty() || l.trim_start().starts_with('#')) {
            return;
        }
        let source = body.lines().find_map(|l| l.trim().strip_prefix("# Source:")).map(|s| s.trim().to_string());
        let parsed: Value = oneyaml::from_str(&body).unwrap_or(Value::Null);
        let object = ManifestObject {
            kind: text_field(&parsed, "/kind").unwrap_or_else(|| "Object".into()),
            name: text_field(&parsed, "/metadata/name").unwrap_or_else(|| source.clone().unwrap_or_default()),
            namespace: text_field(&parsed, "/metadata/namespace"),
            source,
        };
        docs.push(ManifestDoc { object, text: body.trim_end().to_string() + "\n" });
    };
    for line in manifest.lines() {
        if line.trim_end() == "---" {
            flush(&mut current);
        } else {
            current.push_str(line);
            current.push('\n');
        }
    }
    flush(&mut current);
    docs
}

fn text_field(v: &Value, pointer: &str) -> Option<String> {
    v.pointer(pointer).and_then(Value::as_str).map(str::to_string)
}

/// A Secret's values as their size and the first six hex digits of their SHA-256, so a change
/// shows without what changed.
pub fn mask_secret_doc(doc: &str) -> String {
    let Ok(mut v) = oneyaml::from_str::<Value>(doc) else { return doc.to_string() };
    if v.get("kind").and_then(Value::as_str) != Some("Secret") {
        return doc.to_string();
    }
    for key in ["data", "stringData"] {
        if let Some(map) = v.get_mut(key).and_then(Value::as_object_mut) {
            for value in map.values_mut() {
                let raw = value.as_str().unwrap_or_default();
                let bytes = if key == "data" { crate::layers::remote::decode_base64(raw).unwrap_or_default() } else { raw.as_bytes().to_vec() };
                let fingerprint = crate::security::sha256_hex(&bytes);
                *value = Value::String(format!("<hidden, {} bytes, {}>", bytes.len(), &fingerprint[..6]));
            }
        }
    }
    let comments: String = doc.lines().take_while(|l| l.trim_start().starts_with('#')).map(|l| format!("{l}\n")).collect();
    comments + &oneyaml::to_string(&v).unwrap_or_else(|_| doc.to_string())
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "camelCase")]
pub enum Change {
    Changed,
    Added,
    Removed,
    Unchanged,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ObjectDiff {
    #[serde(flatten)]
    pub object: ManifestObject,
    pub change: Change,
    pub added: usize,
    pub removed: usize,
    /// The diff, without unchanged objects' lines.
    pub lines: Vec<DiffLine>,
}

/// What changes object by object from one rendered manifest to another: changed objects first,
/// then added, removed and unchanged, each in kind and name order.
pub fn diff_manifests(before: &str, after: &str) -> Vec<ObjectDiff> {
    let key = |o: &ManifestObject| (o.kind.clone(), o.namespace.clone().unwrap_or_default(), o.name.clone());
    let index = |m: &str| -> BTreeMap<(String, String, String), ManifestDoc> { split_manifest(m).into_iter().map(|d| (key(&d.object), d)).collect() };
    let (old, new) = (index(before), index(after));
    let mut out = Vec::new();
    for (k, doc) in &new {
        let after_text = mask_secret_doc(&doc.text);
        match old.get(k) {
            Some(prev) => {
                let before_text = mask_secret_doc(&prev.text);
                if strip_source(&before_text) == strip_source(&after_text) {
                    out.push(ObjectDiff { object: doc.object.clone(), change: Change::Unchanged, added: 0, removed: 0, lines: Vec::new() });
                } else {
                    let lines = diff(&before_text, &after_text, 3);
                    let (added, removed) = count(&lines);
                    out.push(ObjectDiff { object: doc.object.clone(), change: Change::Changed, added, removed, lines });
                }
            }
            None => {
                let lines = diff("", &after_text, 3);
                let (added, removed) = count(&lines);
                out.push(ObjectDiff { object: doc.object.clone(), change: Change::Added, added, removed, lines });
            }
        }
    }
    for (k, doc) in &old {
        if !new.contains_key(k) {
            let lines = diff(&mask_secret_doc(&doc.text), "", 3);
            let (added, removed) = count(&lines);
            out.push(ObjectDiff { object: doc.object.clone(), change: Change::Removed, added, removed, lines });
        }
    }
    out.sort_by(|a, b| a.change.cmp(&b.change).then_with(|| a.object.kind.cmp(&b.object.kind)).then_with(|| a.object.name.cmp(&b.object.name)));
    out
}

/// A document without its `# Source:` comment, which moves when a chart reorganizes its templates.
fn strip_source(doc: &str) -> String {
    doc.lines().filter(|l| !l.trim_start().starts_with("# Source:")).collect::<Vec<_>>().join("\n")
}

fn count(lines: &[DiffLine]) -> (usize, usize) {
    (lines.iter().filter(|l| l.kind == DiffKind::Add).count(), lines.iter().filter(|l| l.kind == DiffKind::Remove).count())
}

async fn diff_off_thread(before: String, after: String) -> EngineResult<Vec<ObjectDiff>> {
    tokio::task::spawn_blocking(move || diff_manifests(&before, &after)).await.map_err(|e| EngineError::Io(e.to_string()))
}

/// What a change would do, before it does.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Preview {
    pub objects: Vec<ObjectDiff>,
    pub chart: Option<String>,
    pub chart_version: Option<String>,
    pub app_version: Option<String>,
    /// The revision it would make.
    pub revision: Option<u32>,
    pub notes: Option<String>,
}

/// helm's `-o json` release: its manifest and chart.
fn preview_of(release: &Value) -> (String, Preview) {
    let manifest = text(release, "/manifest").unwrap_or_default();
    let preview = Preview {
        objects: Vec::new(),
        chart: text(release, "/chart/metadata/name"),
        chart_version: text(release, "/chart/metadata/version"),
        app_version: text(release, "/chart/metadata/appVersion"),
        revision: release.get("version").and_then(Value::as_u64).map(|v| v as u32),
        notes: text(release, "/info/notes").filter(|n| !n.trim().is_empty()),
    };
    (manifest, preview)
}

fn parse_release(out: &str) -> EngineResult<Value> {
    // helm can print warnings before the JSON.
    let start = out.find('{').ok_or_else(|| EngineError::Io("helm's answer had no release in it.".into()))?;
    serde_json::from_str(&out[start..]).map_err(|e| EngineError::Io(format!("helm's answer wasn't the JSON Quayside expected: {e}")))
}

// ───────────── Changing releases ─────────────

/// An upgrade or install as the window asks for it.
#[derive(Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ChangeRequest {
    pub namespace: String,
    pub release: String,
    pub chart: String,
    pub version: Option<String>,
    /// Your values, as YAML; they replace the release's last ones.
    #[serde(default)]
    pub values: String,
    /// Install only: create the namespace when it's missing.
    #[serde(default)]
    pub create_namespace: bool,
}

struct Checked {
    namespace: String,
    release: String,
    chart: ChartRef,
    version: Option<String>,
    values: String,
}

fn check_request(r: &ChangeRequest) -> EngineResult<Checked> {
    Ok(Checked {
        namespace: namespace(&r.namespace)?,
        release: release_name(&r.release)?,
        chart: chart_ref(&r.chart)?,
        version: r.version.as_deref().map(str::trim).filter(|v| !v.is_empty()).map(chart_version).transpose()?,
        values: values_file(&r.values)?,
    })
}

/// `helm upgrade` or `helm install`'s arguments, with the values file and, for a preview, a
/// server-side dry run.
fn change_args(verb: &str, c: &Checked, values: &Path, dry_run: bool, create_namespace: bool) -> Vec<String> {
    let mut a = vec![
        verb.to_string(),
        c.release.clone(),
        c.chart.arg(),
        "-n".into(),
        c.namespace.clone(),
        "-f".into(),
        values.display().to_string(),
        "-o".into(),
        "json".into(),
    ];
    if let Some(v) = &c.version {
        a.extend(["--version".into(), v.clone()]);
    }
    if verb == "upgrade" {
        a.push("--reset-values".into());
    }
    if create_namespace && verb == "install" {
        a.push("--create-namespace".into());
    }
    if dry_run {
        a.push("--dry-run=server".into());
    } else {
        a.extend(["--timeout".into(), "5m0s".into()]);
    }
    a
}

/// What upgrading a release as asked would change, from a server-side dry run.
pub async fn preview_upgrade(helm: &Helm, k: &Kubectl, r: &ChangeRequest, token: &CancellationToken) -> EngineResult<Preview> {
    let c = check_request(r)?;
    let current = release(k, &c.namespace, &c.release, None).await?;
    let file = OwnFile::write(&c.values)?;
    let out = helm.run(change_args("upgrade", &c, &file.0, true, false), CHANGE_TIMEOUT, token).await?;
    let (manifest, mut preview) = preview_of(&parse_release(&out)?);
    preview.objects = diff_off_thread(current.manifest, manifest).await?;
    Ok(preview)
}

pub async fn upgrade(helm: &Helm, r: &ChangeRequest, token: &CancellationToken, log: Log<'_>) -> EngineResult<u32> {
    let c = check_request(r)?;
    let file = OwnFile::write(&c.values)?;
    log(format!("helm upgrade {} {} -n {}", c.release, c.chart.arg(), c.namespace));
    let out = helm.run(change_args("upgrade", &c, &file.0, false, false), CHANGE_TIMEOUT, token).await?;
    let revision = parse_release(&out)?.get("version").and_then(Value::as_u64).unwrap_or_default() as u32;
    log(format!("{} is at revision {revision}", c.release));
    Ok(revision)
}

/// What installing a chart as asked would create, from a server-side dry run.
pub async fn preview_install(helm: &Helm, r: &ChangeRequest, token: &CancellationToken) -> EngineResult<Preview> {
    let c = check_request(r)?;
    let file = OwnFile::write(&c.values)?;
    let out = helm.run(change_args("install", &c, &file.0, true, r.create_namespace), CHANGE_TIMEOUT, token).await?;
    let (manifest, mut preview) = preview_of(&parse_release(&out)?);
    preview.objects = diff_off_thread(String::new(), manifest).await?;
    Ok(preview)
}

pub async fn install(helm: &Helm, r: &ChangeRequest, token: &CancellationToken, log: Log<'_>) -> EngineResult<u32> {
    let c = check_request(r)?;
    let file = OwnFile::write(&c.values)?;
    log(format!("helm install {} {} -n {}", c.release, c.chart.arg(), c.namespace));
    let out = helm.run(change_args("install", &c, &file.0, false, r.create_namespace), CHANGE_TIMEOUT, token).await?;
    let revision = parse_release(&out)?.get("version").and_then(Value::as_u64).unwrap_or(1) as u32;
    log(format!("{} is installed in {}", c.release, c.namespace));
    Ok(revision)
}

/// What rolling back to `to` would change: the newest revision's manifest against `to`'s.
pub async fn preview_rollback(k: &Kubectl, ns: &str, name: &str, to: u32) -> EngineResult<Preview> {
    let (ns, name) = (namespace(ns)?, release_name(name)?);
    let list = secrets(k, &ns, &name).await?;
    let (n, r) = (name.clone(), ns.clone());
    let (now, then) = tokio::task::spawn_blocking(move || (detail(&list, &n, &r, None), detail(&list, &n, &r, Some(to))))
        .await
        .map_err(|e| EngineError::Io(e.to_string()))?;
    let now = now.ok_or_else(|| EngineError::InvalidInput(format!("There's no Helm release {name} in {ns}.")))?;
    let then = then.ok_or_else(|| EngineError::InvalidInput(format!("{name} has no revision {to}. Helm keeps the last 10 unless told otherwise.")))?;
    if then.revision.revision == now.revision.revision {
        return Err(EngineError::InvalidInput(format!("{name} is at revision {to} already.")));
    }
    Ok(Preview {
        objects: diff_off_thread(now.manifest, then.manifest).await?,
        chart: then.revision.chart.clone(),
        chart_version: then.revision.chart_version.clone(),
        app_version: then.revision.app_version.clone(),
        revision: Some(now.revision.revision + 1),
        notes: None,
    })
}

pub async fn rollback(helm: &Helm, k: &Kubectl, ns: &str, name: &str, to: u32, token: &CancellationToken, log: Log<'_>) -> EngineResult<u32> {
    let (ns, name) = (namespace(ns)?, release_name(name)?);
    log(format!("helm rollback {name} {to} -n {ns}"));
    let out = helm
        .run(vec!["rollback".into(), name.clone(), to.to_string(), "-n".into(), ns.clone(), "--timeout".into(), "5m0s".into()], CHANGE_TIMEOUT, token)
        .await?;
    for line in out.lines().filter(|l| !l.trim().is_empty()) {
        log(line.trim().to_string());
    }
    let now = release(k, &ns, &name, None).await?;
    Ok(now.revision.revision)
}

pub async fn uninstall(helm: &Helm, ns: &str, name: &str, token: &CancellationToken, log: Log<'_>) -> EngineResult<()> {
    let (ns, name) = (namespace(ns)?, release_name(name)?);
    log(format!("helm uninstall {name} -n {ns}"));
    let out = helm.run(vec!["uninstall".into(), name, "-n".into(), ns, "--timeout".into(), "5m0s".into()], CHANGE_TIMEOUT, token).await?;
    for line in out.lines().filter(|l| !l.trim().is_empty()) {
        log(line.trim().to_string());
    }
    Ok(())
}

// ───────────── Charts ─────────────

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ChartInfo {
    pub name: String,
    pub version: String,
    pub app_version: Option<String>,
    pub description: Option<String>,
    /// The chart's own values.yaml.
    pub defaults: String,
    pub has_schema: bool,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ValuesCheck {
    pub ok: bool,
    /// What's wrong, one line each: the schema's complaints, or why the templates didn't render.
    pub problems: Vec<String>,
}

/// helm's complaints about values, one per line: the schema's list, or its first error.
pub fn values_problems(error: &str) -> Vec<String> {
    let lines: Vec<&str> = error.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let listed: Vec<String> = lines.iter().filter_map(|l| l.strip_prefix("- ")).map(|l| l.trim().to_string()).collect();
    if !listed.is_empty() {
        return listed;
    }
    lines.iter().find(|l| l.starts_with("Error:")).or(lines.first()).map(|l| vec![l.trim_start_matches("Error:").trim().to_string()]).unwrap_or_default()
}

/// Where Quayside keeps charts it pulled, so a check, a preview and the change use one download.
fn chart_cache(data_dir: &Path) -> PathBuf {
    crate::places::under(data_dir, "helm-charts")
}

/// A chart on this computer: itself when it's local, else pulled once per chart and version.
async fn local_chart(data_dir: &Path, helm: &Helm, chart: &ChartRef, version: Option<&str>, token: &CancellationToken) -> EngineResult<PathBuf> {
    if let ChartRef::Local(path) = chart {
        return Ok(path.clone());
    }
    let key = crate::security::sha256_hex(format!("{}@{}", chart.arg(), version.unwrap_or("latest")).as_bytes());
    let dir = chart_cache(data_dir).join(&key[..16]);
    let found = |dir: &Path| std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).find(|p| p.join("Chart.yaml").is_file());
    if version.is_some()
        && let Some(path) = found(&dir)
    {
        return Ok(path);
    }
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;
    let mut a = vec!["pull".to_string(), chart.arg(), "--untar".into(), "--untardir".into(), dir.display().to_string()];
    if let Some(v) = version {
        a.extend(["--version".into(), v.to_string()]);
    }
    helm.run(a, CHART_TIMEOUT, token).await?;
    found(&dir).ok_or_else(|| EngineError::Io(format!("helm pulled {} but Quayside couldn't find its Chart.yaml.", chart.arg())))
}

/// A chart's name, version, defaults and whether it has a values schema.
pub async fn chart_info(data_dir: &Path, helm: &Helm, chart: &str, version: Option<&str>, token: &CancellationToken) -> EngineResult<ChartInfo> {
    let chart = chart_ref(chart)?;
    let version = version.map(str::trim).filter(|v| !v.is_empty()).map(chart_version).transpose()?;
    let dir = local_chart(data_dir, helm, &chart, version.as_deref(), token).await?;
    tokio::task::spawn_blocking(move || {
        let meta: Value = oneyaml::from_str(&std::fs::read_to_string(dir.join("Chart.yaml"))?)
            .map_err(|e| EngineError::Io(format!("The chart's Chart.yaml isn't valid: {e}")))?;
        let defaults = std::fs::read_to_string(dir.join("values.yaml")).unwrap_or_default();
        Ok(ChartInfo {
            name: text(&meta, "/name").unwrap_or_default(),
            version: text(&meta, "/version").unwrap_or_default(),
            app_version: text(&meta, "/appVersion"),
            description: text(&meta, "/description"),
            defaults: if defaults.len() > MAX_VALUES { String::new() } else { defaults },
            has_schema: dir.join("values.schema.json").is_file(),
        })
    })
    .await
    .map_err(|e| EngineError::Io(e.to_string()))?
}

/// Renders the chart with the values on this computer, as `helm template` does: it fails on values
/// the chart's schema refuses and on templates that don't render. Nothing reaches the cluster.
pub async fn check_values(
    data_dir: &Path,
    helm: &Helm,
    chart: &str,
    version: Option<&str>,
    values: &str,
    token: &CancellationToken,
) -> EngineResult<ValuesCheck> {
    let chart = chart_ref(chart)?;
    let version = version.map(str::trim).filter(|v| !v.is_empty()).map(chart_version).transpose()?;
    let values = match values_file(values) {
        Ok(v) => v,
        Err(e) => return Ok(ValuesCheck { ok: false, problems: vec![e.to_string()] }),
    };
    let dir = local_chart(data_dir, helm, &chart, version.as_deref(), token).await?;
    let file = OwnFile::write(&values)?;
    let rendered = helm
        .run(vec!["template".into(), "quayside-check".into(), dir.display().to_string(), "-f".into(), file.0.display().to_string()], CHART_TIMEOUT, token)
        .await;
    Ok(match rendered {
        Ok(_) => ValuesCheck { ok: true, problems: Vec::new() },
        Err(EngineError::Command { message, detail }) => ValuesCheck { ok: false, problems: values_problems(&detail.unwrap_or(message)) },
        Err(e) => return Err(e),
    })
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ChartVersion {
    pub version: String,
    pub app_version: Option<String>,
}

/// `helm search repo <repo>/<chart> --versions -o json`, that chart's rows only.
pub fn parse_search(out: &str, name: &str) -> Vec<ChartVersion> {
    let list: Vec<Value> = serde_json::from_str(out.trim()).unwrap_or_default();
    list.iter()
        .filter(|row| row.get("name").and_then(Value::as_str) == Some(name))
        .filter_map(|row| Some(ChartVersion { version: text(row, "/version")?, app_version: text(row, "/app_version").filter(|v| !v.is_empty()) }))
        .collect()
}

/// The versions a chart has: its repository's index, an OCI registry's tags, or a local chart's own.
pub async fn chart_versions(helm: &Helm, chart: &str, token: &CancellationToken) -> EngineResult<Vec<ChartVersion>> {
    match chart_ref(chart)? {
        ChartRef::Repo { repo, chart } => {
            let name = format!("{repo}/{chart}");
            let out =
                helm.run(vec!["search".into(), "repo".into(), name.clone(), "--versions".into(), "-o".into(), "json".into()], QUERY_TIMEOUT, token).await?;
            Ok(parse_search(&out, &name))
        }
        ChartRef::Oci(reference) => {
            let path = reference.trim_start_matches("oci://");
            let (host, repo) = path.split_once('/').ok_or_else(|| EngineError::InvalidInput(format!("{reference} has no registry in it.")))?;
            let tags = crate::hub::registry_tags(host, repo).await?;
            Ok(tags.into_iter().map(|t| ChartVersion { version: t.name, app_version: None }).collect())
        }
        ChartRef::Local(path) => {
            let meta: Value = oneyaml::from_str(&std::fs::read_to_string(path.join("Chart.yaml")).unwrap_or_default()).unwrap_or(Value::Null);
            Ok(text(&meta, "/version").map(|v| ChartVersion { version: v, app_version: text(&meta, "/appVersion") }).into_iter().collect())
        }
        ChartRef::Url(_) => Ok(Vec::new()),
    }
}

/// Repositories in Helm's list that have a chart named `name`, for a release whose chart's source
/// Helm doesn't record.
pub async fn charts_named(helm: &Helm, name: &str, token: &CancellationToken) -> EngineResult<Vec<String>> {
    if !plain_name(name) {
        return Err(EngineError::InvalidInput(format!("{name} isn't a chart's name.")));
    }
    let out = helm.run(vec!["search".into(), "repo".into(), name.to_string(), "-o".into(), "json".into()], QUERY_TIMEOUT, token).await;
    let out = match out {
        Ok(out) => out,
        Err(e) if e.to_string().to_lowercase().contains("no repositories") => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let list: Vec<Value> = serde_json::from_str(out.trim()).unwrap_or_default();
    Ok(list.iter().filter_map(|r| r.get("name").and_then(Value::as_str)).filter(|n| n.rsplit('/').next() == Some(name)).map(str::to_string).collect())
}

// ───────────── Repositories ─────────────

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Repo {
    pub name: String,
    pub url: String,
}

/// `helm repo list -o json`. With none, helm fails and says so, which is an empty list.
pub fn parse_repos(out: Result<String, String>) -> Result<Vec<Repo>, String> {
    match out {
        Ok(json) => {
            let mut list: Vec<Repo> = serde_json::from_str(json.trim()).map_err(|e| format!("helm's list of repositories wasn't JSON: {e}"))?;
            list.sort_by(|a, b| a.name.cmp(&b.name));
            Ok(list)
        }
        Err(e) if e.to_lowercase().contains("no repositories") => Ok(Vec::new()),
        Err(e) => Err(e),
    }
}

pub async fn repos(helm: &Helm) -> EngineResult<Vec<Repo>> {
    let out = helm.run(strings(&["repo", "list", "-o", "json"]), QUERY_TIMEOUT, &CancellationToken::new()).await.map_err(|e| e.to_string());
    parse_repos(out).map_err(|message| EngineError::Command { message, detail: None })
}

pub async fn repo_add(helm: &Helm, name: &str, url: &str, token: &CancellationToken, log: Log<'_>) -> EngineResult<()> {
    let (name, url) = (repo_name(name)?, repo_url(url)?);
    log(format!("helm repo add {name} {url}"));
    let out = helm.run(vec!["repo".into(), "add".into(), name, url, "--force-update".into()], CHART_TIMEOUT, token).await?;
    for line in out.lines().filter(|l| !l.trim().is_empty()) {
        log(line.trim().to_string());
    }
    Ok(())
}

pub async fn repo_remove(helm: &Helm, name: &str) -> EngineResult<()> {
    let name = repo_name(name)?;
    helm.run(vec!["repo".into(), "remove".into(), name], QUERY_TIMEOUT, &CancellationToken::new()).await.map(drop)
}

pub async fn repo_update(helm: &Helm, token: &CancellationToken, log: Log<'_>) -> EngineResult<()> {
    let out = helm.run(strings(&["repo", "update"]), CHART_TIMEOUT, token).await?;
    for line in out.lines().filter(|l| !l.trim().is_empty()) {
        log(line.trim().to_string());
    }
    Ok(())
}

// ───────────── Artifact Hub ─────────────

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct HubPackage {
    pub name: String,
    pub description: Option<String>,
    pub version: Option<String>,
    pub app_version: Option<String>,
    pub stars: u64,
    /// The repository it's in, with the address `helm repo add` takes.
    pub repo: String,
    pub repo_url: String,
    pub repo_display: Option<String>,
    /// What to install: `repo/chart`, or the `oci://` reference for a chart in an OCI registry,
    /// which needs no repository added.
    pub chart: String,
    pub needs_repo: bool,
    pub official: bool,
    pub verified_publisher: bool,
    /// Its page on artifacthub.io.
    pub url: String,
}

/// Artifact Hub's search answer, Helm charts only.
pub fn parse_hub(answer: &Value) -> Vec<HubPackage> {
    answer
        .get("packages")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|p| {
            let name = text(p, "/name")?;
            let repo = text(p, "/repository/name")?;
            let repo_url = text(p, "/repository/url")?;
            let flag = |ptr: &str| p.pointer(ptr).and_then(Value::as_bool).unwrap_or(false);
            let oci = repo_url.starts_with("oci://");
            Some(HubPackage {
                url: format!("https://artifacthub.io/packages/helm/{repo}/{name}"),
                description: text(p, "/description"),
                version: text(p, "/version"),
                app_version: text(p, "/app_version"),
                stars: p.get("stars").and_then(Value::as_u64).unwrap_or(0),
                repo_display: text(p, "/repository/display_name"),
                chart: if oci { repo_url.clone() } else { format!("{repo}/{name}") },
                needs_repo: !oci,
                official: flag("/official") || flag("/repository/official"),
                verified_publisher: flag("/repository/verified_publisher"),
                name,
                repo,
                repo_url,
            })
        })
        .collect()
}

const HUB_SEARCH: &str = "https://artifacthub.io/api/v1/packages/search";
const HUB_TTL: Duration = Duration::from_secs(600);
static HUB_CACHE: Mutex<Vec<(String, Instant, Vec<HubPackage>)>> = Mutex::new(Vec::new());

/// Searches Artifact Hub for Helm charts. Only a search contacts artifacthub.io; answers are kept
/// for ten minutes.
pub async fn search_hub(query: &str) -> EngineResult<Vec<HubPackage>> {
    let q = query.trim();
    if q.is_empty() {
        return Ok(Vec::new());
    }
    if q.len() > 100 || q.chars().any(char::is_control) {
        return Err(EngineError::InvalidInput("Search for a chart's name or a word in its description.".into()));
    }
    if let Some((.., found)) = HUB_CACHE.lock_safe().iter().find(|(k, at, _)| k == q && at.elapsed() < HUB_TTL) {
        return Ok(found.clone());
    }
    let net = |e: &dyn std::fmt::Display| EngineError::Command { message: "Couldn't search Artifact Hub.".into(), detail: Some(e.to_string()) };
    let client = crate::http::client(crate::http::Purpose::Api(Duration::from_secs(15))).map_err(|e| net(&e))?;
    let response = client
        .get(HUB_SEARCH)
        .query(&[("ts_query_web", q), ("kind", "0"), ("limit", "20"), ("offset", "0"), ("facets", "false"), ("deprecated", "false"), ("sort", "relevance")])
        .header("Accept", "application/json")
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|e| net(&e))?;
    let answer: Value = crate::http::json_capped(response, 4 << 20).await.map_err(|e| net(&e))?;
    let found = parse_hub(&answer);
    let mut cache = HUB_CACHE.lock_safe();
    cache.retain(|(k, at, _)| k != q && at.elapsed() < HUB_TTL);
    cache.push((q.to_string(), Instant::now(), found.clone()));
    Ok(found)
}

// ───────────── Commands ─────────────

async fn job<T, F, Fut>(state: &AppState, job_id: &str, on_output: tauri::ipc::Channel<String>, work: F) -> EngineResult<T>
where
    F: FnOnce(CancellationToken, Box<dyn FnMut(String) + Send>) -> Fut,
    Fut: std::future::Future<Output = EngineResult<T>>,
{
    let token = state.start_job(job_id)?;
    let log = Box::new(move |line: String| {
        let _ = on_output.send(line);
    });
    let result = work(token, log).await;
    state.finish_job(job_id);
    result
}

#[crate::telemetry::command]
pub async fn helm_status(state: tauri::State<'_, AppState>) -> EngineResult<HelmStatus> {
    Ok(locate(&state.data_dir()).await)
}

/// Gets Quayside's pinned helm.
#[crate::telemetry::command]
pub async fn helm_get(state: tauri::State<'_, AppState>, job_id: String, on_output: tauri::ipc::Channel<String>) -> EngineResult<HelmStatus> {
    let data_dir = state.data_dir();
    job(
        &state,
        &job_id,
        on_output,
        |token, mut log| async move { dockertools::ensure_kube_tool(&data_dir, Tool::Helm, false, &token, &mut log).await.map(drop) },
    )
    .await?;
    Ok(locate(&state.data_dir()).await)
}

#[crate::telemetry::command]
pub async fn kube_helm_release(context: String, namespace: String, name: String, revision: Option<u32>) -> EngineResult<ReleaseDetail> {
    release(&Kubectl::new(&context)?, &namespace, &name, revision).await
}

#[crate::telemetry::command]
pub async fn kube_helm_upgrade_preview(state: tauri::State<'_, AppState>, context: String, request: ChangeRequest, job_id: String) -> EngineResult<Preview> {
    let helm = Helm::new(&state.data_dir(), Some(&context)).await?;
    let k = Kubectl::new(&context)?;
    let token = state.start_job(&job_id)?;
    let result = preview_upgrade(&helm, &k, &request, &token).await;
    state.finish_job(&job_id);
    result
}

#[crate::telemetry::command]
pub async fn kube_helm_upgrade(
    state: tauri::State<'_, AppState>,
    context: String,
    request: ChangeRequest,
    job_id: String,
    on_output: tauri::ipc::Channel<String>,
) -> EngineResult<u32> {
    let helm = Helm::new(&state.data_dir(), Some(&context)).await?;
    job(&state, &job_id, on_output, |token, mut log| async move { upgrade(&helm, &request, &token, &mut log).await }).await
}

#[crate::telemetry::command]
pub async fn kube_helm_rollback_preview(context: String, namespace: String, name: String, revision: u32) -> EngineResult<Preview> {
    preview_rollback(&Kubectl::new(&context)?, &namespace, &name, revision).await
}

#[crate::telemetry::command]
pub async fn kube_helm_rollback(
    state: tauri::State<'_, AppState>,
    context: String,
    namespace: String,
    name: String,
    revision: u32,
    job_id: String,
    on_output: tauri::ipc::Channel<String>,
) -> EngineResult<u32> {
    let helm = Helm::new(&state.data_dir(), Some(&context)).await?;
    let k = Kubectl::new(&context)?;
    job(&state, &job_id, on_output, |token, mut log| async move { rollback(&helm, &k, &namespace, &name, revision, &token, &mut log).await }).await
}

#[crate::telemetry::command]
pub async fn kube_helm_uninstall(
    state: tauri::State<'_, AppState>,
    context: String,
    namespace: String,
    name: String,
    job_id: String,
    on_output: tauri::ipc::Channel<String>,
) -> EngineResult<()> {
    let helm = Helm::new(&state.data_dir(), Some(&context)).await?;
    job(&state, &job_id, on_output, |token, mut log| async move { uninstall(&helm, &namespace, &name, &token, &mut log).await }).await
}

#[crate::telemetry::command]
pub async fn kube_helm_install_preview(state: tauri::State<'_, AppState>, context: String, request: ChangeRequest, job_id: String) -> EngineResult<Preview> {
    let helm = Helm::new(&state.data_dir(), Some(&context)).await?;
    let token = state.start_job(&job_id)?;
    let result = preview_install(&helm, &request, &token).await;
    state.finish_job(&job_id);
    result
}

#[crate::telemetry::command]
pub async fn kube_helm_install(
    state: tauri::State<'_, AppState>,
    context: String,
    request: ChangeRequest,
    job_id: String,
    on_output: tauri::ipc::Channel<String>,
) -> EngineResult<u32> {
    let helm = Helm::new(&state.data_dir(), Some(&context)).await?;
    job(&state, &job_id, on_output, |token, mut log| async move { install(&helm, &request, &token, &mut log).await }).await
}

#[crate::telemetry::command]
pub async fn helm_chart(state: tauri::State<'_, AppState>, chart: String, version: Option<String>) -> EngineResult<ChartInfo> {
    let data_dir = state.data_dir();
    let helm = Helm::new(&data_dir, None).await?;
    chart_info(&data_dir, &helm, &chart, version.as_deref(), &CancellationToken::new()).await
}

#[crate::telemetry::command]
pub async fn helm_check_values(state: tauri::State<'_, AppState>, chart: String, version: Option<String>, values: String) -> EngineResult<ValuesCheck> {
    let data_dir = state.data_dir();
    let helm = Helm::new(&data_dir, None).await?;
    check_values(&data_dir, &helm, &chart, version.as_deref(), &values, &CancellationToken::new()).await
}

#[crate::telemetry::command]
pub async fn helm_chart_versions(state: tauri::State<'_, AppState>, chart: String) -> EngineResult<Vec<ChartVersion>> {
    let helm = Helm::new(&state.data_dir(), None).await?;
    chart_versions(&helm, &chart, &CancellationToken::new()).await
}

#[crate::telemetry::command]
pub async fn helm_charts_named(state: tauri::State<'_, AppState>, name: String) -> EngineResult<Vec<String>> {
    let helm = Helm::new(&state.data_dir(), None).await?;
    charts_named(&helm, &name, &CancellationToken::new()).await
}

#[crate::telemetry::command]
pub async fn helm_repos(state: tauri::State<'_, AppState>) -> EngineResult<Vec<Repo>> {
    repos(&Helm::new(&state.data_dir(), None).await?).await
}

#[crate::telemetry::command]
pub async fn helm_repo_add(
    state: tauri::State<'_, AppState>,
    name: String,
    url: String,
    job_id: String,
    on_output: tauri::ipc::Channel<String>,
) -> EngineResult<Vec<Repo>> {
    let helm = Helm::new(&state.data_dir(), None).await?;
    let h = helm.clone();
    job(&state, &job_id, on_output, |token, mut log| async move { repo_add(&h, &name, &url, &token, &mut log).await }).await?;
    repos(&helm).await
}

#[crate::telemetry::command]
pub async fn helm_repo_remove(state: tauri::State<'_, AppState>, name: String) -> EngineResult<Vec<Repo>> {
    let helm = Helm::new(&state.data_dir(), None).await?;
    repo_remove(&helm, &name).await?;
    repos(&helm).await
}

#[crate::telemetry::command]
pub async fn helm_repo_update(state: tauri::State<'_, AppState>, job_id: String, on_output: tauri::ipc::Channel<String>) -> EngineResult<()> {
    let helm = Helm::new(&state.data_dir(), None).await?;
    job(&state, &job_id, on_output, |token, mut log| async move { repo_update(&helm, &token, &mut log).await }).await
}

/// Searches Artifact Hub, the only call that contacts artifacthub.io.
#[crate::telemetry::command]
pub async fn helm_hub_search(query: String) -> EngineResult<Vec<HubPackage>> {
    search_hub(&query).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A release as Helm 3 and 4 store it, encoded the way their Secrets hold it.
    fn secret(name: &str, revision: u32, status: &str, release: &Value) -> Value {
        use std::io::Write;
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        gz.write_all(release.to_string().as_bytes()).unwrap();
        let b64 = |bytes: &[u8]| base64::Engine::encode(&base64::engine::general_purpose::STANDARD, bytes);
        json!({ "metadata": { "namespace": "shop", "labels": { "name": name, "version": revision.to_string(), "status": status, "owner": "helm" } }, "data": { "release": b64(b64(&gz.finish().unwrap()).as_bytes()) } })
    }

    fn fixture(file: &str) -> String {
        std::fs::read_to_string(crate::persist::fixtures::path(&format!("helm/{file}"))).unwrap()
    }

    fn redis(revision: u32, replicas: u64, status: &str, description: &str) -> Value {
        let manifest = fixture("redis-manifest.yaml").replace("replicas: 1", &format!("replicas: {replicas}"));
        json!({
            "name": "redis", "version": revision, "namespace": "shop",
            "info": { "status": status, "last_deployed": format!("2026-12-2{revision}T09:00:00Z"), "description": description, "notes": "Redis can be reached at redis-master.shop.svc." },
            "chart": { "metadata": { "name": "redis", "version": format!("21.2.{revision}"), "appVersion": "8.0.2" }, "values": { "architecture": "replication", "auth": { "enabled": true }, "replica": { "replicaCount": 3 } }, "schema": "eyJ0eXBlIjoib2JqZWN0In0=" },
            "config": if replicas == 1 { json!({}) } else { json!({ "replica": { "replicaCount": replicas }, "auth": { "enabled": null } }) },
            "manifest": manifest,
        })
    }

    #[test]
    fn history_values_and_manifest_come_from_helms_secrets() {
        let list = json!({ "items": [
            secret("redis", 1, "superseded", &redis(1, 1, "superseded", "Install complete")),
            secret("redis", 2, "deployed", &redis(2, 2, "deployed", "Upgrade complete")),
            secret("cache", 1, "deployed", &redis(1, 1, "deployed", "Install complete")),
        ] });
        let d = detail(&list, "redis", "shop", None).unwrap();
        assert_eq!((d.revision.revision, d.revision.status.as_str(), d.revision.chart_version.as_deref()), (2, "deployed", Some("21.2.2")));
        assert_eq!(
            d.history.iter().map(|r| (r.revision, r.description.as_deref().unwrap())).collect::<Vec<_>>(),
            [(2, "Upgrade complete"), (1, "Install complete")]
        );
        assert_eq!(d.values.trim(), "replica:\n  replicaCount: 2\nauth:\n  enabled: null", "in the order Helm stored them");
        let computed: Value = oneyaml::from_str(&d.computed).unwrap();
        assert_eq!(computed, json!({ "architecture": "replication", "auth": {}, "replica": { "replicaCount": 2 } }), "a null takes the default away");
        assert!(d.has_schema);
        assert_eq!(d.notes.as_deref(), Some("Redis can be reached at redis-master.shop.svc."));
        let kinds: Vec<(&str, &str)> = d.objects.iter().map(|o| (o.kind.as_str(), o.name.as_str())).collect();
        assert_eq!(kinds, [("Secret", "redis"), ("ConfigMap", "redis-configuration"), ("Service", "redis-master"), ("StatefulSet", "redis-replicas")]);
        assert_eq!(d.objects[3].source.as_deref(), Some("redis/templates/replicas/statefulset.yaml"));
        assert_eq!(detail(&list, "redis", "shop", Some(1)).unwrap().values, "", "no values given");
        assert!(detail(&list, "redis", "shop", Some(9)).is_none());
        assert!(detail(&list, "missing", "shop", None).is_none());
    }

    #[test]
    fn an_upgrade_diffs_each_object_and_hides_secret_values() {
        let before = fixture("redis-manifest.yaml");
        let after = fixture("redis-manifest-upgraded.yaml");
        let diffs = diff_manifests(&before, &after);
        let summary: Vec<(&str, &str, Change)> = diffs.iter().map(|d| (d.object.kind.as_str(), d.object.name.as_str(), d.change)).collect();
        assert_eq!(
            summary,
            [
                ("Secret", "redis", Change::Changed),
                ("StatefulSet", "redis-replicas", Change::Changed),
                ("NetworkPolicy", "redis", Change::Added),
                ("ConfigMap", "redis-configuration", Change::Removed),
                ("Service", "redis-master", Change::Unchanged),
            ]
        );
        let replicas = &diffs[1];
        assert_eq!((replicas.added, replicas.removed), (1, 1));
        assert!(replicas.lines.iter().any(|l| l.kind == DiffKind::Add && l.text.contains("replicas: 3")), "{:?}", replicas.lines);
        let secret: String = diffs[0].lines.iter().map(|l| l.text.clone()).collect::<Vec<_>>().join("\n");
        assert!(!secret.contains("aHVudGVyMg") && !secret.contains("czNjcjN0"), "{secret}");
        assert!(secret.contains("<hidden, 7 bytes,") && secret.contains("<hidden, 6 bytes,"), "{secret}");
        assert!(diffs[4].lines.is_empty(), "unchanged objects carry no lines");
    }

    #[test]
    fn helm_coalesces_values_as_helm_does() {
        let defaults = json!({ "image": { "tag": "8.0", "pullPolicy": "IfNotPresent" }, "replicas": 1, "extra": [1, 2] });
        let values = json!({ "image": { "tag": "8.2" }, "replicas": null, "extra": [3] });
        assert_eq!(coalesce(&defaults, &values), json!({ "image": { "tag": "8.2", "pullPolicy": "IfNotPresent" }, "extra": [3] }));
        assert_eq!(coalesce(&defaults, &Value::Null), defaults);
    }

    #[test]
    fn requests_are_checked_before_helm_runs() {
        assert!(release_name("redis").is_ok() && release_name("my.app-2").is_ok());
        for bad in ["", "Redis", "-x", "x-", "--set", &"a".repeat(54)] {
            assert!(release_name(bad).is_err(), "{bad}");
        }
        assert!(namespace("shop").is_ok() && namespace("kube-system").is_ok() && namespace("a.b").is_err() && namespace("--all").is_err());
        assert_eq!(chart_ref("bitnami/redis").unwrap(), ChartRef::Repo { repo: "bitnami".into(), chart: "redis".into() });
        assert_eq!(
            chart_ref("oci://registry-1.docker.io/bitnamicharts/redis").unwrap(),
            ChartRef::Oci("oci://registry-1.docker.io/bitnamicharts/redis".into())
        );
        assert!(matches!(chart_ref("https://charts.example.com/redis-21.2.0.tgz").unwrap(), ChartRef::Url(_)));
        for bad in ["redis", "--set=x", "bitnami/redis extra", "oci://", "file:///etc/passwd", "../charts/redis", "bitnami/../x"] {
            assert!(chart_ref(bad).is_err(), "{bad}");
        }
        let dir = std::env::temp_dir().join(format!("quayside-chart-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(chart_ref(&dir.display().to_string()).is_err(), "a folder without Chart.yaml");
        std::fs::write(dir.join("Chart.yaml"), "name: demo\nversion: 0.1.0\n").unwrap();
        assert_eq!(chart_ref(&dir.display().to_string()).unwrap(), ChartRef::Local(dir.clone()));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(chart_version("21.2.0").is_ok() && chart_version(">=21.0.0 <22").is_ok() && chart_version("--devel").is_err());
        assert!(repo_url("https://charts.bitnami.com/bitnami").is_ok() && repo_url("oci://ghcr.io/x").is_err() && repo_url("not a url").is_err());
        assert_eq!(values_file("").unwrap(), "{}\n");
        assert!(values_file("- a\n- b\n").is_err(), "a list isn't values");
        assert!(values_file("replicas: [").is_err());
        assert!(values_file(&"x".repeat(MAX_VALUES + 1)).is_err());
    }

    #[test]
    fn upgrades_replace_the_values_and_previews_run_on_the_server() {
        let c = check_request(&ChangeRequest {
            namespace: "shop".into(),
            release: "redis".into(),
            chart: "bitnami/redis".into(),
            version: Some("21.2.3".into()),
            values: "replica:\n  replicaCount: 3\n".into(),
            create_namespace: false,
        })
        .unwrap();
        let preview = change_args("upgrade", &c, Path::new("/tmp/v.yaml"), true, false);
        assert_eq!(
            preview,
            strings(&[
                "upgrade",
                "redis",
                "bitnami/redis",
                "-n",
                "shop",
                "-f",
                "/tmp/v.yaml",
                "-o",
                "json",
                "--version",
                "21.2.3",
                "--reset-values",
                "--dry-run=server"
            ])
        );
        let install = change_args("install", &c, Path::new("/tmp/v.yaml"), false, true);
        assert!(
            install.contains(&"--create-namespace".to_string())
                && install.ends_with(&strings(&["--timeout", "5m0s"]))
                && !install.contains(&"--reset-values".to_string())
        );
        let helm = Helm { exe: "helm".into(), context: Some("quayside".into()), global: strings(&["--kubeconfig", "/tmp/k"]) };
        assert_eq!(helm.argv(strings(&["list"]))[..4], strings(&["--kube-context", "quayside", "--kubeconfig", "/tmp/k"]));
    }

    #[test]
    fn helms_errors_and_schema_complaints_read_plainly() {
        let e = helm_error("Error: UPGRADE FAILED: another operation (install/upgrade/rollback) is in progress", "");
        assert_eq!(e.to_string(), "Another operation (install/upgrade/rollback) is in progress");
        let schema = "Error: values don't meet the specifications of the schema(s) in the following chart(s):\nredis:\n- replica.replicaCount: Invalid type. Expected: integer, given: string\n- auth: Additional property secret is not allowed\n";
        assert_eq!(
            values_problems(schema),
            ["replica.replicaCount: Invalid type. Expected: integer, given: string", "auth: Additional property secret is not allowed"]
        );
        assert_eq!(
            values_problems("Error: template: redis/templates/x.yaml:3:9: executing \"x\" at <.Values.a.b>: nil pointer"),
            ["template: redis/templates/x.yaml:3:9: executing \"x\" at <.Values.a.b>: nil pointer"]
        );
    }

    #[test]
    fn repositories_and_search_read_helms_json() {
        assert_eq!(
            parse_repos(Ok(r#"[{"name":"jetstack","url":"https://charts.jetstack.io"},{"name":"bitnami","url":"https://charts.bitnami.com/bitnami"}]"#.into()))
                .unwrap()[0]
                .name,
            "bitnami"
        );
        assert_eq!(parse_repos(Err("Error: no repositories to show".into())).unwrap(), vec![]);
        assert!(parse_repos(Err("Error: couldn't load repositories file".into())).is_err());
        let search = r#"[{"name":"bitnami/redis","version":"21.2.3","app_version":"8.0.3","description":"Redis"},{"name":"bitnami/redis-cluster","version":"12.0.0","app_version":"8.0.3"},{"name":"bitnami/redis","version":"21.2.2","app_version":""}]"#;
        assert_eq!(
            parse_search(search, "bitnami/redis"),
            [ChartVersion { version: "21.2.3".into(), app_version: Some("8.0.3".into()) }, ChartVersion { version: "21.2.2".into(), app_version: None }]
        );
    }

    #[test]
    fn artifact_hub_answers_become_charts_with_their_repository() {
        let answer: Value = serde_json::from_str(&fixture("artifacthub-search.json")).unwrap();
        let found = parse_hub(&answer);
        assert_eq!(found.len(), 3);
        let first = &found[0];
        assert_eq!((first.name.as_str(), first.repo.as_str(), first.repo_url.as_str()), ("redis", "bitnami", "https://charts.bitnami.com/bitnami"));
        assert_eq!((first.chart.as_str(), first.needs_repo), ("bitnami/redis", true));
        assert_eq!((first.version.as_deref(), first.stars, first.verified_publisher), (Some("21.2.3"), 312, true));
        assert_eq!(first.url, "https://artifacthub.io/packages/helm/bitnami/redis");
        assert!(found[1].official);
        assert_eq!(
            (found[2].chart.as_str(), found[2].needs_repo),
            ("oci://registry-1.docker.io/cloudpirates/redis", false),
            "an OCI chart needs no repository"
        );
    }

    #[test]
    fn helms_json_answer_is_found_after_its_warnings() {
        let out = "WARNING: Kubernetes configuration file is group-readable.\n{\"version\":3,\"manifest\":\"---\\nkind: ConfigMap\\nmetadata:\\n  name: a\\n\",\"chart\":{\"metadata\":{\"name\":\"demo\",\"version\":\"0.2.0\"}}}";
        let release = parse_release(out).unwrap();
        let (manifest, preview) = preview_of(&release);
        assert_eq!((preview.revision, preview.chart_version.as_deref()), (Some(3), Some("0.2.0")));
        assert!(manifest.contains("kind: ConfigMap"));
        assert!(parse_release("no json here").is_err());
    }
}
