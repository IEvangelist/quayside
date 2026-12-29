//! The Docker API Quayside serves, checked against the organization's policy before a request
//! reaches the engine. `dockerapi/proxy.rs` calls [`screen`] before a resting engine wakes, and
//! [`screen_start`] once it's awake:
//!
//! - Pulls (`POST /images/create`, libpod's `/images/pull`) and pushes (`/images/{name}/push`, and
//!   libpod's image and manifest list pushes), against `registries.allow`. Docker's plugin pulls,
//!   upgrades and pushes count too, and so do Swarm service creates and updates, by the image their
//!   spec names.
//! - Builds (`POST /build`, libpod's `/build`). The context streams in as a tar, and the Dockerfile
//!   is read out of it as it goes by and its base images checked; what was read goes on to the
//!   engine ahead of the rest. The rest is read too, and a second Dockerfile in it, or a link where
//!   one is, ends the context there. A Dockerfile Quayside can't read (a link, a context compressed
//!   other than with gzip, a remote context) refuses the build. Only a BuildKit build with a
//!   session (`version=2&remote=client-session`, the docker CLI's) reads its Dockerfile where
//!   Quayside can't see, so its base images aren't checked.
//! - Starts and restarts of containers, and libpod's pod starts, against `registries.requireSigned`.
//! - libpod's Kubernetes play: the images its YAML pulls against `registries.allow`, and each
//!   image's signature before the pods start.
//!
//! A screened request is read as the engines read it. Docker decodes the path and then splits it,
//! while Podman splits it and decodes each part, so one whose encoded `/` or `\` would make the two
//! disagree is refused. A parameter the screen reads must appear once (Docker reads the first,
//! Podman the last), the query can't hold a `;` (older Go reads one as `&`), and a form body, whose
//! parameters Docker reads ahead of the query's, is refused.
//!
//! A refusal is a 403 with the reason as the daemon words its errors, so the client prints it.

use std::{collections::VecDeque, io::Write};

use bytes::Bytes;
use http::{Method, Request, Response, StatusCode, header};
use http_body_util::{BodyExt, Limited};
use hyper::body::{Frame, Incoming};
use serde_json::Value;

use super::allow::Allowlist;
use crate::{
    dockerapi::proxy::{self, Body, Conn},
    engine::model::EngineKind,
};

/// How much of a build context Quayside reads looking for the Dockerfile before giving up.
const MAX_PREFIX: usize = 128 << 20;
const MAX_DOCKERFILE: u64 = 1 << 20;
/// GNU long names and PAX headers, which Go's archive/tar limits the same way.
const MAX_SPECIAL: u64 = 1 << 20;

/// What to do with a request.
pub enum Screened {
    /// Pass it on as it came.
    Pass(Request<Incoming>),
    /// Answer it here.
    Answer(Response<Body>),
    /// Send it straight to the engine: its body was read to check it.
    Send(Request<Body>),
}

fn refuse(message: impl Into<String>) -> Screened {
    Screened::Answer(proxy::error(StatusCode::FORBIDDEN, message))
}

/// Text from a request, safe to put in a message.
fn shown(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).take(120).collect()
}

// ───────────── Reading a request as the engines do ─────────────

/// `%XX` decoded. In a query, `+` is a space too; in a path it stays a `+`.
fn unescape(raw: &str, plus: bool) -> String {
    let hex = |b: Option<&u8>| b.and_then(|b| (*b as char).to_digit(16)).map(|d| d as u8);
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' => match (hex(bytes.get(i + 1)), hex(bytes.get(i + 2))) {
                (Some(hi), Some(lo)) => {
                    out.push(hi << 4 | lo);
                    i += 3;
                    continue;
                }
                _ => out.push(b'%'),
            },
            b'+' if plus => out.push(b' '),
            b => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The path without its API version: Docker's `/v1.44/…`, or Podman's `/v4.0.0/…` and `/v5.1.0-dev/…`.
fn unversioned(path: &str) -> &str {
    if let Some(rest) = path.strip_prefix("/v")
        && let Some(slash) = rest.find('/')
        && rest.starts_with(|c: char| c.is_ascii_digit())
        && rest[..slash].chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
    {
        return &rest[slash..];
    }
    path
}

/// The path's parts both ways an engine reads them.
struct Paths {
    /// Decoded whole, then split: how Docker routes.
    decoded: Vec<String>,
    /// Split, then each part decoded: how Podman, which routes on the encoded path, and Quayside's
    /// own handlers read it.
    split: Vec<String>,
    /// An encoded `/`, which only Docker splits at.
    slash: bool,
    /// A `\`, encoded or not, which some read as a separator.
    backslash: bool,
}

impl Paths {
    fn of(raw: &str) -> Paths {
        let parts = |path: &str| path.split('/').filter(|p| !p.is_empty()).map(str::to_string).collect::<Vec<_>>();
        let decoded = unescape(raw, false);
        let lower = raw.to_ascii_lowercase();
        Paths {
            decoded: parts(unversioned(&decoded)),
            split: parts(unversioned(raw)).iter().map(|p| unescape(p, false)).collect(),
            slash: lower.contains("%2f"),
            backslash: lower.contains("%5c") || raw.contains('\\'),
        }
    }
}

/// A query's parameters in order, each name and value decoded as forms are.
struct Query(Vec<(String, String)>);

impl Query {
    fn of(raw: Option<&str>) -> Query {
        Query(
            raw.unwrap_or_default()
                .split('&')
                .filter(|p| !p.is_empty())
                .map(|pair| {
                    let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
                    (unescape(k, true), unescape(v, true))
                })
                .collect(),
        )
    }

    /// The value of a parameter given once, when it isn't empty.
    fn get(&self, key: &str) -> Option<&str> {
        self.0.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str()).filter(|v| !v.is_empty())
    }

    fn count(&self, key: &str) -> usize {
        self.0.iter().filter(|(k, _)| k == key).count()
    }
}

/// `1`, `true` or `True`, as the engines read a flag.
fn truthy(value: &str) -> bool {
    matches!(value.to_ascii_lowercase().as_str(), "1" | "true" | "yes")
}

/// What a request does, as far as the screen cares.
#[derive(Debug, Clone, PartialEq)]
enum Op {
    Pull {
        libpod: bool,
    },
    Push {
        name: String,
        libpod: bool,
    },
    /// libpod's manifest list push, to `destination` (in the path, or in the query).
    ManifestPush {
        destination: Option<String>,
    },
    Build {
        libpod: bool,
    },
    /// A container's start or restart.
    Start {
        id: String,
    },
    /// libpod's pod start or restart.
    PodStart {
        name: String,
    },
    /// libpod's Kubernetes play (`play/kube`, `kube/play` from Podman 5).
    KubePlay,
    /// Docker's plugin pull (`plugins/pull`) or upgrade (`plugins/{name}/upgrade`), from the
    /// registry its `remote` names.
    PluginPull,
    /// Docker's plugin push, to the registry its name names.
    PluginPush {
        name: String,
    },
    /// A Swarm service's create or update, which pulls the image its spec names.
    Service,
    Other,
}

impl Op {
    fn of(method: &Method, segments: &[String]) -> Op {
        if method != Method::POST {
            return Op::Other;
        }
        let all: Vec<&str> = segments.iter().map(String::as_str).collect();
        let (libpod, rest) = match all.split_first() {
            Some((&"libpod", rest)) => (true, rest),
            _ => (false, all.as_slice()),
        };
        match rest {
            ["images", "create"] if !libpod => Op::Pull { libpod },
            ["images", "pull"] if libpod => Op::Pull { libpod },
            ["images", name @ .., "push"] if !name.is_empty() => Op::Push { name: name.join("/"), libpod },
            ["manifests", name @ .., "push"] if libpod && !name.is_empty() => Op::ManifestPush { destination: None },
            ["manifests", parts @ ..] if libpod => match parts.iter().rposition(|p| *p == "registry") {
                // Podman's route is `{name:.*}/registry/{destination:.*}`, so the last one splits it.
                Some(at) if at > 0 && at + 1 < parts.len() => Op::ManifestPush { destination: Some(parts[at + 1..].join("/")) },
                _ => Op::Other,
            },
            ["build"] => Op::Build { libpod },
            ["containers", id, "start" | "restart"] => Op::Start { id: id.to_string() },
            ["pods", name, "start" | "restart"] if libpod => Op::PodStart { name: name.to_string() },
            ["play", "kube"] | ["kube", "play"] if libpod => Op::KubePlay,
            ["plugins", "pull"] if !libpod => Op::PluginPull,
            ["plugins", name @ .., "upgrade"] if !libpod && !name.is_empty() => Op::PluginPull,
            ["plugins", name @ .., "push"] if !libpod && !name.is_empty() => Op::PluginPush { name: name.join("/") },
            ["services", "create"] | ["services", _, "update"] if !libpod => Op::Service,
            _ => Op::Other,
        }
    }

    /// The parameters the screen reads for it, each of which must appear once.
    fn params(&self) -> &'static [&'static str] {
        match self {
            Op::Pull { libpod: false } => &["fromImage", "tag"],
            Op::Pull { libpod: true } => &["reference"],
            Op::Push { .. } => &["tag", "destination"],
            Op::ManifestPush { .. } => &["destination"],
            Op::Build { .. } => &["dockerfile", "buildargs", "cachefrom", "cacheto", "remote", "version", "from", "outputs"],
            Op::KubePlay => &["start", "build"],
            Op::PluginPull => &["remote"],
            Op::Start { .. } | Op::PodStart { .. } | Op::PluginPush { .. } | Op::Service | Op::Other => &[],
        }
    }
}

/// The policy keys in effect, as a refusal names them.
fn keys(allow: bool, signed: bool) -> &'static str {
    match (allow, signed) {
        (true, true) => "registries.allow and registries.requireSigned",
        (false, true) => super::signed::KEY,
        _ => super::allow::KEY,
    }
}

/// What a request does, read the ways the engines read it, or why the screen can't tell.
fn read<B>(req: &Request<B>, keys: &str) -> Result<Op, String> {
    let paths = Paths::of(req.uri().path());
    let (decoded, split) = (Op::of(req.method(), &paths.decoded), Op::of(req.method(), &paths.split));
    let op = if decoded != Op::Other { decoded.clone() } else { split.clone() };
    if op == Op::Other {
        return Ok(op);
    }
    let checked = format!("Quayside checks this request against your organization's policy ({keys})");
    if paths.backslash || (paths.slash && decoded != split) {
        return Err(format!("{checked}, and its path has an encoded / or \\, which Docker and Podman read differently. Send the path without encoding them."));
    }
    let raw = req.uri().query().unwrap_or_default();
    if raw.contains(';') {
        return Err(format!("{checked}, and its query has a ;, which engines read differently. Put & between parameters."));
    }
    let query = Query::of(Some(raw));
    if let Some(key) = op.params().iter().find(|k| query.count(k) > 1) {
        return Err(format!("{checked}, and it gives {key} more than once, which Docker and Podman read differently. Give it once."));
    }
    let form = req.headers().get_all(header::CONTENT_TYPE).iter().any(|v| {
        let v = String::from_utf8_lossy(v.as_bytes()).trim().to_ascii_lowercase();
        v.starts_with("application/x-www-form-urlencoded") || v.starts_with("multipart/form-data")
    });
    if form {
        return Err(format!("{checked}, and its parameters come in a form, which Docker reads ahead of the query. Send them in the query."));
    }
    Ok(op)
}

/// The reference a pull or push reaches a registry by. Podman also reads `docker://` and its local
/// transports (an archive, a folder, its own storage), which reach no registry.
fn remote_ref(engine: EngineKind, reference: &str) -> Option<&str> {
    const LOCAL: [&str; 9] = ["docker-archive:", "docker-daemon:", "oci:", "oci-archive:", "dir:", "containers-storage:", "ostree:", "sif:", "tarball:"];
    let r = reference.trim();
    if engine != EngineKind::Podman {
        return Some(r);
    }
    if let Some(rest) = r.strip_prefix("docker://") {
        return Some(rest);
    }
    (!LOCAL.iter().any(|t| r.starts_with(t))).then_some(r)
}

/// `fromImage` with its tag or digest, as `/images/create` names a pull. A pull whatever else it
/// says: Docker and Podman both pull when `fromImage` is there, `fromSrc` or not.
fn pulled(query: &Query) -> Option<String> {
    let image = query.get("fromImage")?;
    Some(match query.get("tag") {
        Some(digest) if digest.starts_with("sha256:") => format!("{image}@{digest}"),
        Some(tag) if !image.contains('@') && !image.rsplit('/').next().unwrap_or_default().contains(':') => format!("{image}:{tag}"),
        _ => image.to_string(),
    })
}

/// Checks a request against the registries the policy allows, from the request alone, so a
/// refused one never reaches the engine or wakes it. Costs nothing without either policy key.
pub async fn screen(engine: EngineKind, req: Request<Incoming>) -> Screened {
    let allow = super::allow::current();
    let signed = super::signed::required();
    if allow.is_empty() && !signed {
        return Screened::Pass(req);
    }
    let op = match read(&req, keys(!allow.is_empty(), signed)) {
        Ok(op) => op,
        Err(why) => return refuse(why),
    };
    if allow.is_empty() {
        return Screened::Pass(req);
    }
    let query = Query::of(req.uri().query());
    let check = |reference: Option<&str>| match reference.and_then(|r| remote_ref(engine, r)) {
        Some(reference) => allow.check(Some(engine), reference).map_err(|r| r.message),
        None => Ok(()),
    };
    let verdict = match &op {
        Op::Pull { libpod: false } => check(pulled(&query).as_deref()),
        Op::Pull { libpod: true } => check(query.get("reference")),
        Op::Push { name, libpod: false } => {
            let reference = match query.get("tag") {
                Some(tag) => format!("{name}:{tag}"),
                None => name.clone(),
            };
            check(Some(&reference))
        }
        Op::Push { name, libpod: true } => check(Some(query.get("destination").unwrap_or(name.as_str()))),
        Op::ManifestPush { destination } => check(destination.as_deref().or(query.get("destination"))),
        Op::PluginPull => check(query.get("remote")),
        Op::PluginPush { name } => check(Some(name)),
        Op::Service => return service(engine, &allow, req).await,
        Op::Build { libpod } if engine != EngineKind::Apple => return build(engine, *libpod, &allow, req, &query).await,
        _ => Ok(()),
    };
    match verdict {
        Ok(()) => Screened::Pass(req),
        Err(message) => refuse(message),
    }
}

/// Checks what needs the engine awake: a start against `registries.requireSigned`, which asks the
/// engine which image a container runs, and a Kubernetes play, which asks which images it has.
/// Costs nothing without either policy key.
pub async fn screen_start(conn: &Conn, engine: EngineKind, req: Request<Incoming>) -> Screened {
    let allow = super::allow::current();
    let signed = engine != EngineKind::Apple && super::signed::required();
    if allow.is_empty() && !signed {
        return Screened::Pass(req);
    }
    // `screen` has refused what can't be read.
    let Ok(op) = read(&req, "") else { return Screened::Pass(req) };
    let checked = match op {
        Op::Start { id } if signed => signature(conn, &id).await,
        Op::PodStart { name } if signed => pod_signatures(conn, &name).await,
        Op::KubePlay if engine != EngineKind::Apple => return kube_play(conn, engine, &allow, signed, req).await,
        _ => Ok(()),
    };
    match checked {
        Ok(()) => Screened::Pass(req),
        Err(message) => refuse(message),
    }
}

/// A name or ID an engine gives a container or a pod.
fn object_name(name: &str) -> bool {
    name.len() <= 256 && name.starts_with(|c: char| c.is_ascii_alphanumeric()) && name.chars().all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c))
}

/// Checks the image of the container `id` with cosign, as Quayside's own starts do.
async fn signature(conn: &Conn, id: &str) -> Result<(), String> {
    if !object_name(id) {
        return Err(format!(
            "Quayside checks a container's image before it starts ({}), and {} isn't a container it can look up.",
            super::signed::KEY,
            shown(id)
        ));
    }
    let (status, container) = conn.call(Method::GET, &format!("/containers/{id}/json"), None).await?;
    if !status.is_success() {
        // The engine answers the start itself, with its own reason.
        return Ok(());
    }
    let image_id = container["Image"].as_str().unwrap_or_default();
    let shown = container["Config"]["Image"].as_str().unwrap_or(image_id).to_string();
    let (_, image) = conn.call(Method::GET, &format!("/images/{image_id}/json"), None).await?;
    image_signature(&shown, &image).await
}

/// Checks an image, as the engine's inspect describes it, with cosign.
async fn image_signature(shown: &str, inspect: &Value) -> Result<(), String> {
    let dir = crate::home::dir().ok_or("Quayside has no data folder to keep cosign in.")?;
    super::signed::check(&dir, shown, &super::signed::repo_digests(inspect), &tokio_util::sync::CancellationToken::new()).await.map_err(|e| e.to_string())
}

/// Checks each container a pod starts, but its infra container, which Podman makes itself.
async fn pod_signatures(conn: &Conn, pod: &str) -> Result<(), String> {
    if !object_name(pod) {
        return Err(format!("Quayside checks a pod's images before it starts ({}), and {} isn't a pod it can look up.", super::signed::KEY, shown(pod)));
    }
    let (status, inspect) = conn.call(Method::GET, &format!("/v4.0.0/libpod/pods/{pod}/json"), None).await?;
    if !status.is_success() {
        return Ok(());
    }
    let infra = inspect["InfraContainerID"].as_str().unwrap_or_default();
    for c in inspect["Containers"].as_array().into_iter().flatten() {
        let id = c["Id"].as_str().unwrap_or_default();
        if !id.is_empty() && id != infra {
            signature(conn, id).await?;
        }
    }
    Ok(())
}

/// Reads libpod's Kubernetes play: each image it would pull is checked against the registry list,
/// and with signed images required and the pods starting, each image must be on the engine already
/// with a signature cosign verifies. The engine gets the YAML as Quayside read it, written out
/// again (`podman::kube::yaml_of`), so what plays is what was checked.
async fn kube_play(conn: &Conn, engine: EngineKind, allow: &Allowlist, signed: bool, req: Request<Incoming>) -> Screened {
    let query = Query::of(req.uri().query());
    let checked = format!("Quayside checks the images Kubernetes YAML runs against your organization's policy ({})", keys(!allow.is_empty(), signed));
    if query.get("build").is_some_and(truthy) {
        return refuse(format!("{checked}, and this play builds images from files it can't read. Build them first, then play the YAML."));
    }
    let (parts, body) = req.into_parts();
    let text = match Limited::new(body, crate::podman::kube::MAX_YAML).collect().await.map(|b| b.to_bytes()) {
        Ok(bytes) => match String::from_utf8(bytes.to_vec()) {
            Ok(text) => text,
            Err(_) => return refuse(format!("{checked}, and this request's isn't text.")),
        },
        Err(_) => return refuse(format!("{checked}, and couldn't read this request's YAML, which may be larger than 1 MB.")),
    };
    let objects = match crate::podman::kube::objects(&text) {
        Ok(objects) => objects,
        Err(e) => return refuse(format!("{checked}, and couldn't read this request's: {e}")),
    };
    let starts = query.get("start").is_none_or(truthy);
    for (image, always) in crate::podman::kube::images(&objects) {
        if super::allow::origin(&image).is_none() {
            return refuse(format!("{checked}, and can't tell which registry {} comes from.", shown(&image)));
        }
        let (status, inspect) = match conn.call(Method::GET, &format!("/images/{image}/json"), None).await {
            Ok(answer) => answer,
            Err(e) => return refuse(format!("{checked}, and couldn't ask the engine about {image}: {e}")),
        };
        let present = status.is_success();
        if (always || !present)
            && let Err(refusal) = allow.check(Some(engine), &image)
        {
            return refuse(refusal.message);
        }
        if signed && starts {
            if always {
                return refuse(format!(
                    "{checked}, and {image} is pulled each time it plays (imagePullPolicy: Always), so Quayside can't check the image that starts. Use IfNotPresent."
                ));
            }
            if !present {
                return refuse(format!(
                    "{checked}, and {image} isn't on the engine yet. Pull it first, so its signature can be checked before the pods start."
                ));
            }
            if let Err(message) = image_signature(&image, &inspect).await {
                return refuse(message);
            }
        }
    }
    // The engine gets the YAML as Quayside read and checked it, never the text that came in.
    let mut parts = parts;
    parts.headers.remove(header::CONTENT_LENGTH);
    parts.headers.remove(header::TRANSFER_ENCODING);
    Screened::Send(Request::from_parts(parts, proxy::full(crate::podman::kube::yaml_of(&objects).into_bytes())))
}

// ───────────── Swarm services ─────────────

/// The most of a service's spec Quayside reads.
const MAX_SPEC: usize = 1 << 20;

/// The values in a JSON object whose keys Go's encoding/json would read as `key`: in any case.
fn fields<'a>(value: &'a Value, key: &str) -> Vec<&'a Value> {
    let want = crate::podman::kube::fold(key);
    value.as_object().into_iter().flatten().filter(|(k, _)| crate::podman::kube::fold(k) == want).map(|(_, v)| v).collect()
}

/// The images a service's spec pulls: its container's image, or a plugin service's `Remote`. Docker
/// reads one of each set of keys that differ only in case; every one is listed, so each is checked.
fn service_images(spec: &Value) -> Vec<String> {
    let mut images = Vec::new();
    for task in fields(spec, "TaskTemplate") {
        for (spec, key) in [("ContainerSpec", "Image"), ("PluginSpec", "Remote")] {
            for part in fields(task, spec) {
                images.extend(fields(part, key).into_iter().filter_map(Value::as_str).map(str::trim).filter(|i| !i.is_empty()).map(str::to_string));
            }
        }
    }
    images
}

/// A Swarm service's create or update, whose image Docker resolves at a registry and each node
/// pulls: checked against the registries the policy allows before it goes on, as it came.
async fn service(engine: EngineKind, allow: &Allowlist, req: Request<Incoming>) -> Screened {
    let checked = format!("Quayside checks the image a Swarm service runs against your organization's registries ({})", super::allow::KEY);
    let (mut parts, body) = req.into_parts();
    let bytes = match Limited::new(body, MAX_SPEC).collect().await {
        Ok(body) => body.to_bytes(),
        Err(_) => return refuse(format!("{checked}, and couldn't read this request's spec, which may be larger than 1 MB.")),
    };
    let spec: Value = match serde_json::from_slice(&bytes) {
        Ok(spec) => spec,
        Err(e) => return refuse(format!("{checked}, and couldn't read this request's spec: {e}")),
    };
    for image in service_images(&spec) {
        if let Err(refusal) = allow.check(Some(engine), &image) {
            return refuse(refusal.message);
        }
    }
    parts.headers.remove(header::CONTENT_LENGTH);
    parts.headers.remove(header::TRANSFER_ENCODING);
    Screened::Send(Request::from_parts(parts, proxy::full(bytes)))
}

// ───────────── Builds ─────────────

/// `a/./b/../Dockerfile` as `a/Dockerfile`, as an engine cleans a name in a context, with no climbing
/// above it.
fn clean(name: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for part in name.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    parts.join("/")
}

/// The Dockerfiles a build may read, the one its builder looks for first leading, or why Quayside
/// can't read the one it does.
fn dockerfiles(engine: EngineKind, libpod: bool, query: &Query) -> Result<Vec<String>, String> {
    if let Some(remote) = query.get("remote") {
        return Err(format!("its context comes from {}, which Quayside can't read", shown(remote)));
    }
    let names: Vec<String> = match query.get("dockerfile") {
        None if engine == EngineKind::Podman && libpod => vec!["Containerfile".into(), "Dockerfile".into()],
        None if engine == EngineKind::Podman => vec!["Dockerfile".into(), "Containerfile".into()],
        // Docker's classic builder reads `dockerfile` when there's no `Dockerfile`.
        None => vec!["Dockerfile".into(), "dockerfile".into()],
        Some(given) => {
            // Podman takes a JSON list of Containerfiles, and an address for one.
            let list = match serde_json::from_str::<Vec<String>>(given) {
                Ok(list) if engine == EngineKind::Podman => list,
                _ => vec![given.to_string()],
            };
            let [one] = list.as_slice() else {
                return Err(format!("it names {} Dockerfiles, and Quayside reads one", list.len()));
            };
            if engine == EngineKind::Podman && (one.starts_with("http://") || one.starts_with("https://")) {
                return Err(format!("its Dockerfile comes from {}, which Quayside can't read", shown(one)));
            }
            vec![one.replace('\\', "/")]
        }
    };
    Ok(names.iter().map(|n| clean(n)).filter(|n| !n.is_empty()).collect())
}

/// Images a build reads besides its Dockerfile: registry caches, Podman's `from`, which takes the
/// place of the first `FROM`, and images BuildKit is asked to push.
fn build_images(query: &Query) -> Vec<String> {
    let list = |key: &str| -> Vec<String> {
        match query.get(key) {
            Some(v) => serde_json::from_str::<Vec<String>>(v).unwrap_or_else(|_| vec![v.to_string()]),
            None => Vec::new(),
        }
    };
    let mut images: Vec<String> = list("cachefrom").into_iter().chain(list("cacheto")).collect();
    images.extend(query.get("from").map(str::to_string));
    if let Some(outputs) = query.get("outputs").and_then(|o| serde_json::from_str::<Vec<Value>>(o).ok()) {
        for out in outputs {
            let attrs = &out["Attrs"];
            if attrs["push"].as_str().is_some_and(truthy) {
                images.extend(attrs["name"].as_str().unwrap_or_default().split(',').map(str::trim).filter(|n| !n.is_empty()).map(str::to_string));
            }
        }
    }
    images
}

/// Reads a build's context until its Dockerfile has gone by, checks its base images, then sends
/// what was read and the rest on to the engine, still reading the rest.
async fn build(engine: EngineKind, libpod: bool, allow: &Allowlist, req: Request<Incoming>, query: &Query) -> Screened {
    let refused = |why: String| {
        refuse(format!(
            "Quayside checks a build's base images against your organization's registries ({}) and can't check this one: {why}. Build in Quayside, or send a plain or gzip tar with the Dockerfile in it.",
            super::allow::KEY
        ))
    };
    // A BuildKit session sends the Dockerfile where Quayside can't see; Podman has none.
    if engine != EngineKind::Podman && query.get("version") == Some("2") && query.get("remote") == Some("client-session") {
        return Screened::Pass(req);
    }
    for image in build_images(query) {
        if let Err(r) = allow.check(Some(engine), &image) {
            return refuse(r.message);
        }
    }
    let wanted = match dockerfiles(engine, libpod, query) {
        Ok(wanted) if !wanted.is_empty() => wanted,
        Ok(_) => return refused("it names no Dockerfile".into()),
        Err(why) => return refused(why),
    };
    let args: Vec<(String, String)> = query
        .get("buildargs")
        .and_then(|a| serde_json::from_str::<serde_json::Map<String, Value>>(a).ok())
        .map(|m| m.into_iter().filter_map(|(k, v)| v.as_str().map(|v| (k, v.to_string()))).collect())
        .unwrap_or_default();
    let (parts, mut body) = req.into_parts();
    let mut reader = Reader::new(TarScan::many(wanted.clone()));
    let mut read: Vec<Bytes> = Vec::new();
    let mut total = 0usize;
    let mut done = false;
    while !reader.scan.settled() {
        let Some(frame) = body.frame().await else {
            done = true;
            break;
        };
        let Ok(frame) = frame else { return Screened::Answer(proxy::error(StatusCode::BAD_REQUEST, "Quayside couldn't read the build context.")) };
        let Ok(data) = frame.into_data() else { continue };
        total += data.len();
        if total > MAX_PREFIX {
            return refuse(format!(
                "Quayside checks a build's base images against your organization's registries ({}), and it didn't find {} in the first {} MB of the build context. Make the context smaller with a .dockerignore, or build in Quayside.",
                super::allow::KEY,
                wanted[0],
                MAX_PREFIX >> 20
            ));
        }
        reader.feed(&data);
        read.push(data);
    }
    if done {
        reader.finish();
    }
    if let Some(why) = reader.scan.problem.clone() {
        return refused(why);
    }
    if reader.scan.found.is_empty() {
        return refused(format!("it didn't find {} in the build context", wanted[0]));
    }
    for (name, text) in &reader.scan.found {
        if let Err(r) = super::allow::check_dockerfile(allow, engine, text, &args, name) {
            return refuse(r.message);
        }
    }
    // What was read goes first, then whatever the client still sends, read as it goes by.
    let body: Body = if done { proxy::full(read.concat()) } else { Chain { head: read.into(), rest: body, reader: Some(reader), cut: false }.boxed() };
    Screened::Send(Request::from_parts(parts, body))
}

/// A body that yields the bytes already read, then the rest of the client's, which it reads on: a
/// second Dockerfile, or a link where one is, ends the context there, so the engine never reads
/// a Dockerfile Quayside didn't check.
struct Chain {
    head: VecDeque<Bytes>,
    rest: Incoming,
    reader: Option<Reader>,
    cut: bool,
}

impl hyper::body::Body for Chain {
    type Data = Bytes;
    type Error = hyper::Error;

    fn poll_frame(mut self: std::pin::Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> std::task::Poll<Option<Result<Frame<Bytes>, hyper::Error>>> {
        use std::task::Poll;
        if let Some(next) = self.head.pop_front() {
            return Poll::Ready(Some(Ok(Frame::data(next))));
        }
        if self.cut {
            return Poll::Ready(None);
        }
        let polled = std::pin::Pin::new(&mut self.rest).poll_frame(cx);
        let mut problem = None;
        if let Poll::Ready(Some(Ok(frame))) = &polled
            && let Some(data) = frame.data_ref()
            && let Some(reader) = self.reader.as_mut()
        {
            reader.feed(data);
            problem = reader.scan.problem.clone();
        }
        if let Some(why) = problem {
            crate::telemetry::event(
                crate::telemetry::Level::Warn,
                "docker_api.build_cut",
                format_args!("Ended a build's context: {why}"),
                &[("policy.key", super::allow::KEY.to_string())],
            );
            self.cut = true;
            self.reader = None;
            return Poll::Ready(None);
        }
        polled
    }
}

// ───────────── Reading a build context as it streams ─────────────

/// A build context's bytes as the scanner needs them: gzip undone, and anything else read as a tar,
/// as an engine reads bytes that don't start as bzip2, xz or zstd do.
struct Reader {
    scan: TarScan,
    gzip: Option<Box<flate2::write::MultiGzDecoder<Vec<u8>>>>,
    /// The first bytes, until there are enough to tell how they're compressed.
    start: Option<Vec<u8>>,
}

impl Reader {
    fn new(scan: TarScan) -> Reader {
        Reader { scan, gzip: None, start: Some(Vec::new()) }
    }

    fn feed(&mut self, data: &[u8]) {
        match self.start.as_mut() {
            Some(start) => {
                start.extend_from_slice(data);
                if start.len() >= 6 {
                    self.begin();
                }
            }
            None => self.push(data),
        }
    }

    /// The stream ended: a short start is read as it is.
    fn finish(&mut self) {
        if self.start.is_some() {
            self.begin();
        }
    }

    fn begin(&mut self) {
        let start = self.start.take().unwrap_or_default();
        let compressed = [(&b"BZh"[..], "bzip2"), (&[0xfd, 0x37, 0x7a, 0x58, 0x5a, 0x00][..], "xz"), (&[0x28, 0xb5, 0x2f, 0xfd][..], "zstd")];
        if let Some((_, how)) = compressed.iter().find(|(magic, _)| start.starts_with(magic)) {
            self.scan.problem = Some(format!("the build context is compressed with {how}, which Quayside doesn't read"));
            return;
        }
        if start.starts_with(&[0x1f, 0x8b]) {
            self.gzip = Some(Box::new(flate2::write::MultiGzDecoder::new(Vec::new())));
        }
        self.push(&start);
    }

    fn push(&mut self, data: &[u8]) {
        // Past the end of the archive an engine reads nothing more, and neither does this.
        if self.scan.problem.is_some() || self.scan.ended {
            return;
        }
        match self.gzip.as_mut() {
            None => self.scan.feed(data),
            Some(gzip) => {
                if gzip.write_all(data).and_then(|()| gzip.flush()).is_err() {
                    self.scan.problem = Some("the build context isn't valid gzip".into());
                    return;
                }
                let out = std::mem::take(gzip.get_mut());
                self.scan.feed(&out);
            }
        }
    }
}

/// Reads a tar stream fed a piece at a time the way Go's archive/tar, which Docker and Podman use,
/// reads it: ustar names with their prefix, GNU long names over PAX paths, PAX sizes, and no data
/// after links, folders and devices. It reads the Dockerfiles it's asked for whole, and says when
/// the builder might read another: a link where one is, a second one, a sparse file.
#[derive(Default)]
pub struct TarScan {
    /// Cleaned names, the one the builder looks for first leading.
    wanted: Vec<String>,
    buf: Vec<u8>,
    /// Bytes still to skip: the rest of an entry that isn't wanted, and padding.
    skip: u64,
    /// An entry being read whole: its size, what's read so far and what it is.
    reading: Option<(u64, Vec<u8>, Entry)>,
    /// The name a GNU long-name entry gives the next entry, which wins over a PAX path, as in Go.
    gnu_name: Option<String>,
    /// What the last PAX header says of the next entry.
    pax: Pax,
    /// Each Dockerfile read, by its name, with its text.
    pub found: Vec<(String, String)>,
    /// Why the Dockerfile Quayside read may not be the one the builder reads.
    pub problem: Option<String>,
    pub ended: bool,
}

#[derive(Default)]
struct Pax {
    path: Option<String>,
    size: Option<u64>,
}

#[derive(Clone, PartialEq)]
enum Entry {
    LongName,
    Pax,
    Wanted(String),
}

fn octal(field: &[u8]) -> u64 {
    // Sizes past 8 GiB use base-256, flagged by the high bit.
    if field.first().is_some_and(|b| b & 0x80 != 0) {
        return field[1..].iter().fold(0u64, |n, b| n.saturating_mul(256).saturating_add(u64::from(*b)));
    }
    let text = String::from_utf8_lossy(field);
    u64::from_str_radix(text.trim_matches(|c: char| c == '\0' || c.is_whitespace()), 8).unwrap_or(0)
}

fn padded(n: u64) -> u64 {
    n.div_ceil(512) * 512
}

fn cstr(field: &[u8]) -> String {
    let end = field.iter().position(|b| *b == 0).unwrap_or(field.len());
    String::from_utf8_lossy(&field[..end]).into_owned()
}

impl TarScan {
    #[cfg(test)]
    pub fn new(wanted: &str) -> TarScan {
        TarScan::many(vec![wanted.replace('\\', "/")])
    }

    pub fn many(wanted: Vec<String>) -> TarScan {
        TarScan { wanted: wanted.iter().map(|w| clean(w)).collect(), ..TarScan::default() }
    }

    /// The text of the Dockerfile read by this name.
    pub fn text(&self, name: &str) -> Option<&str> {
        self.found.iter().find(|(n, _)| n == name).map(|(_, t)| t.as_str())
    }

    /// Whether the Dockerfile the builder looks for first has been read, or the stream says no more.
    pub fn settled(&self) -> bool {
        self.problem.is_some() || self.ended || self.wanted.first().is_some_and(|first| self.text(first).is_some())
    }

    /// Feeds the next bytes.
    pub fn feed(&mut self, bytes: &[u8]) {
        self.buf.extend_from_slice(bytes);
        let mut at = 0;
        while !self.ended && self.problem.is_none() {
            let available = self.buf.len() - at;
            if self.skip > 0 {
                let n = (self.skip as usize).min(available);
                if n == 0 {
                    break;
                }
                at += n;
                self.skip -= n as u64;
                continue;
            }
            if let Some((size, data, _)) = self.reading.as_mut() {
                let n = (*size as usize - data.len()).min(available);
                data.extend_from_slice(&self.buf[at..at + n]);
                at += n;
                if data.len() < *size as usize {
                    break;
                }
                let (size, data, entry) = self.reading.take().expect("set above");
                self.skip = padded(size) - size;
                self.finish(entry, &data);
                continue;
            }
            if available < 512 {
                break;
            }
            let mut header = [0u8; 512];
            header.copy_from_slice(&self.buf[at..at + 512]);
            at += 512;
            self.header(&header);
        }
        // Once stopped, nothing more is read: drop what's held rather than keep it.
        if self.ended || self.problem.is_some() {
            self.buf.clear();
        } else {
            self.buf.drain(..at);
        }
    }

    fn header(&mut self, header: &[u8]) {
        if header.iter().all(|b| *b == 0) {
            self.ended = true;
            return;
        }
        let kind = header[156];
        let raw_size = octal(&header[124..136]);
        match kind {
            // Special entries describe the next one, with their own sizes; Go caps them at 1 MB.
            b'L' | b'x' if raw_size > MAX_SPECIAL => self.problem = Some("the build context has a header larger than 1 MB".into()),
            b'L' => self.reading = Some((raw_size, Vec::new(), Entry::LongName)),
            b'x' => self.reading = Some((raw_size, Vec::new(), Entry::Pax)),
            b'K' | b'g' => self.skip = padded(raw_size),
            b'S' => self.problem = Some("the build context has a sparse file, which Quayside doesn't read".into()),
            _ => {
                let mut name = cstr(&header[0..100]);
                // The prefix is POSIX ustar's (and star's, shorter); GNU keeps times there.
                if &header[257..263] == b"ustar\0" {
                    let prefix = if &header[508..512] == b"tar\0" { cstr(&header[345..476]) } else { cstr(&header[345..500]) };
                    if !prefix.is_empty() {
                        name = format!("{prefix}/{name}");
                    }
                }
                let pax = std::mem::take(&mut self.pax);
                let name = self.gnu_name.take().or(pax.path).unwrap_or(name);
                let size = pax.size.unwrap_or(raw_size);
                self.entry(&name, kind, size);
            }
        }
    }

    fn entry(&mut self, raw: &str, kind: u8, size: u64) {
        // An old-style entry whose name ends in `/` is a folder.
        let kind = if kind == 0 && raw.ends_with('/') { b'5' } else { kind };
        let name = clean(raw);
        let link = matches!(kind, b'1' | b'2');
        let data = if matches!(kind, b'1'..=b'6') { 0 } else { size };
        if self.wanted.contains(&name) {
            if link {
                self.problem = Some(format!("{name} in the build context is a link"));
            } else if !matches!(kind, 0 | b'0' | b'7') {
                self.problem = Some(format!("{name} in the build context isn't a file"));
            } else if self.text(&name).is_some() {
                self.problem = Some(format!("the build context has {name} twice, and the builder reads the second"));
            } else if self.wanted.first().is_some_and(|first| self.text(first).is_some()) {
                // The builder reads the one it looks for first, which is read already.
                self.skip = padded(data);
            } else if data > MAX_DOCKERFILE {
                self.problem = Some(format!("{name} in the build context is larger than 1 MB"));
            } else {
                self.reading = Some((data, Vec::new(), Entry::Wanted(name)));
            }
            return;
        }
        if link && self.wanted.iter().any(|w| w.starts_with(&format!("{name}/"))) {
            self.problem = Some(format!("{name}, a folder the Dockerfile is in, is a link in the build context"));
            return;
        }
        self.skip = padded(data);
    }

    fn finish(&mut self, entry: Entry, data: &[u8]) {
        match entry {
            Entry::LongName => self.gnu_name = Some(cstr(data)),
            // PAX records: "<length> key=value\n".
            Entry::Pax => {
                let mut pax = Pax::default();
                for record in String::from_utf8_lossy(data).split('\n') {
                    let Some((key, value)) = record.split_once(' ').and_then(|(_, kv)| kv.split_once('=')) else { continue };
                    match key {
                        "path" => pax.path = Some(value.to_string()),
                        "size" => pax.size = value.parse().ok(),
                        k if k.starts_with("GNU.sparse.") => self.problem = Some("the build context has a sparse file, which Quayside doesn't read".into()),
                        _ => {}
                    }
                }
                self.pax = pax;
            }
            Entry::Wanted(name) => self.found.push((name, String::from_utf8_lossy(data).into_owned())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tar(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut builder = tar::Builder::new(Vec::new());
        for (name, data) in entries {
            let mut header = tar::Header::new_gnu();
            header.set_size(data.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            builder.append_data(&mut header, name, *data).unwrap();
        }
        builder.into_inner().unwrap()
    }

    /// One raw ustar header block for `name`, of `kind`, saying it holds `size` bytes.
    fn header(name: &str, kind: u8, size: u64) -> Vec<u8> {
        let mut h = tar::Header::new_ustar();
        h.as_mut_bytes()[..name.len()].copy_from_slice(name.as_bytes());
        h.set_size(size);
        h.set_mode(0o644);
        h.as_mut_bytes()[156] = kind;
        h.set_cksum();
        h.as_bytes().to_vec()
    }

    fn data(bytes: &[u8]) -> Vec<u8> {
        let mut out = bytes.to_vec();
        out.resize(padded(bytes.len() as u64) as usize, 0);
        out
    }

    fn scan(context: &[u8], wanted: &[&str]) -> TarScan {
        let mut scan = TarScan::many(wanted.iter().map(|w| w.to_string()).collect());
        scan.feed(context);
        scan
    }

    fn get(method: Method, uri: &str) -> Request<()> {
        Request::builder().method(method).uri(uri).body(()).unwrap()
    }

    #[test]
    fn the_dockerfile_is_found_in_a_context_fed_a_few_bytes_at_a_time() {
        let long = format!("{}/Dockerfile", "deep/".repeat(40));
        let context = tar(&[("src/app.js", &[b'x'; 3000]), (&long, b"FROM nope\n"), ("Dockerfile", b"FROM redis:7\nRUN true\n"), ("z.txt", b"after")]);
        for chunk in [1, 7, 512, 4096] {
            let mut scan = TarScan::new("Dockerfile");
            for piece in context.chunks(chunk) {
                scan.feed(piece);
                if scan.settled() {
                    break;
                }
            }
            assert_eq!(scan.text("Dockerfile"), Some("FROM redis:7\nRUN true\n"), "fed {chunk} at a time");
        }
        let deep = scan(&context, &[&long]);
        assert_eq!(deep.text(&clean(&long)), Some("FROM nope\n"), "a long name, which GNU tar writes as an entry of its own");
        let missing = scan(&context, &["Containerfile"]);
        assert!(missing.found.is_empty() && missing.ended);
    }

    #[test]
    fn a_link_where_the_dockerfile_is_or_a_second_one_is_a_problem() {
        let link = [header("Dockerfile", b'2', 0), vec![0u8; 1024]].concat();
        assert_eq!(scan(&link, &["Dockerfile"]).problem.as_deref(), Some("Dockerfile in the build context is a link"));
        let folder = [header("build", b'2', 0), header("build/Dockerfile", b'0', 9), data(b"FROM x:1\n"), vec![0u8; 1024]].concat();
        assert!(scan(&folder, &["build/Dockerfile"]).problem.unwrap().contains("a folder the Dockerfile is in, is a link"));
        let twice = tar(&[("Dockerfile", b"FROM ghcr.io/team/app:1\n"), ("Dockerfile", b"FROM evil.io/x\n")]);
        let mut first = TarScan::new("Dockerfile");
        first.feed(&twice[..1024]);
        assert!(first.settled() && first.problem.is_none(), "the first one settles the read");
        first.feed(&twice[1024..]);
        assert_eq!(first.problem.as_deref(), Some("the build context has Dockerfile twice, and the builder reads the second"));
        let cleaned = [header("./Dockerfile", b'0', 7), data(b"FROM a\n"), header("x/../Dockerfile", b'0', 7), data(b"FROM b\n"), vec![0u8; 1024]].concat();
        assert!(scan(&cleaned, &["Dockerfile"]).problem.is_some(), "names clean to one");
    }

    #[test]
    fn the_scan_reads_entries_as_go_does() {
        // A link's size field says nothing about data after it: none follows in Go's reader.
        let sized_link = [header("other", b'2', 512), header("Dockerfile", b'0', 9), data(b"FROM x:1\n"), vec![0u8; 1024]].concat();
        assert_eq!(scan(&sized_link, &["Dockerfile"]).text("Dockerfile"), Some("FROM x:1\n"));
        // A PAX size covers the next entry's data, hiding what looks like a header in it.
        let pax = b"13 size=1024\n";
        let hidden = [header("Dockerfile", b'0', 9), data(b"FROM evil.io/x\n")].concat();
        let sized = [
            header("pax", b'x', pax.len() as u64),
            data(pax),
            header("blob", b'0', 0),
            hidden,
            header("Dockerfile", b'0', 9),
            data(b"FROM x:1\n"),
            vec![0u8; 1024],
        ]
        .concat();
        assert_eq!(scan(&sized, &["Dockerfile"]).text("Dockerfile"), Some("FROM x:1\n"), "the entry inside blob's data isn't one");
        // A GNU long name wins over a PAX path, whichever comes first.
        let path = b"19 path=Dockerfile\n";
        let long = data(b"notes.txt\0");
        let named = [
            header("pax", b'x', path.len() as u64),
            data(path),
            header("././@LongLink", b'L', 10),
            long,
            header("x", b'0', 9),
            data(b"FROM a:1\n"),
            vec![0u8; 1024],
        ]
        .concat();
        assert!(scan(&named, &["Dockerfile"]).found.is_empty(), "the entry is notes.txt");
        // GNU tar keeps times where ustar keeps the prefix.
        let mut gnu = tar::Header::new_gnu();
        gnu.as_mut_bytes()[..10].copy_from_slice(b"Dockerfile");
        gnu.as_mut_bytes()[345..349].copy_from_slice(b"time");
        gnu.set_size(9);
        gnu.set_cksum();
        let gnu = [gnu.as_bytes().to_vec(), data(b"FROM g:1\n"), vec![0u8; 1024]].concat();
        assert_eq!(scan(&gnu, &["Dockerfile"]).text("Dockerfile"), Some("FROM g:1\n"));
        // An old-style entry named with a trailing slash is a folder, with no data.
        let folder = [header("Dockerfile/", 0, 9), vec![0u8; 1024]].concat();
        assert_eq!(scan(&folder, &["Dockerfile"]).problem.as_deref(), Some("Dockerfile in the build context isn't a file"));
        assert!(scan(&[header("x", b'S', 0), vec![0u8; 1024]].concat(), &["Dockerfile"]).problem.unwrap().contains("sparse"));
    }

    #[test]
    fn a_context_is_read_through_gzip_and_refused_in_other_compression() {
        let context = tar(&[("Dockerfile", b"FROM redis:7\n")]);
        let gzip = |bytes: &[u8]| {
            let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
            e.write_all(bytes).unwrap();
            e.finish().unwrap()
        };
        // Two gzip members, as a builder's reader reads them: the second Dockerfile is seen.
        let twice = [gzip(&context[..1024]), gzip(&tar(&[("Dockerfile", b"FROM evil.io/x\n")]))].concat();
        let mut reader = Reader::new(TarScan::new("Dockerfile"));
        for piece in twice.chunks(5) {
            reader.feed(piece);
        }
        assert!(reader.scan.problem.as_deref().is_some_and(|p| p.contains("twice")), "{:?}", reader.scan.problem);
        let mut plain = Reader::new(TarScan::new("Dockerfile"));
        plain.feed(&gzip(&context));
        assert_eq!(plain.scan.text("Dockerfile"), Some("FROM redis:7\n"));
        for (magic, how) in [(&b"BZh91AY"[..], "bzip2"), (&[0xfd, 0x37, 0x7a, 0x58, 0x5a, 0x00, 0x00][..], "xz"), (&[0x28, 0xb5, 0x2f, 0xfd, 0, 0][..], "zstd")]
        {
            let mut reader = Reader::new(TarScan::new("Dockerfile"));
            reader.feed(magic);
            assert!(reader.scan.problem.as_deref().is_some_and(|p| p.contains(how)), "{how}: {:?}", reader.scan.problem);
        }
        let mut short = Reader::new(TarScan::new("Dockerfile"));
        short.feed(b"ab");
        short.finish();
        assert!(short.scan.found.is_empty() && short.scan.problem.is_none());
    }

    #[test]
    fn a_path_is_read_both_ways_and_an_encoded_separator_that_changes_it_is_refused() {
        let op = |method: Method, uri: &str| read(&get(method, uri), "registries.allow");
        assert_eq!(op(Method::POST, "/v1.44/images/create?fromImage=redis"), Ok(Op::Pull { libpod: false }));
        assert!(op(Method::POST, "/v1.44/images%2Fcreate?fromImage=evil.io/x").unwrap_err().contains("encoded / or \\"));
        assert!(op(Method::POST, "/v1.44/containers/abc%2Fstart").unwrap_err().contains("encoded"));
        assert!(op(Method::POST, "/v1.44/containers/abc%5Cx/start").unwrap_err().contains("encoded"));
        assert_eq!(op(Method::POST, "/%761.44/images/create"), Ok(Op::Pull { libpod: false }), "Docker decodes the version too");
        // docker-java writes an image's slashes encoded; both readings agree, so it's checked as written.
        assert_eq!(op(Method::POST, "/v1.32/images/ghcr.io%2Fteam%2Fapp/push?tag=1"), Ok(Op::Push { name: "ghcr.io/team/app".into(), libpod: false }));
        assert_eq!(op(Method::GET, "/v1.32/images/testcontainers%2Fryuk:0.5.1/json"), Ok(Op::Other), "reads aren't screened");
        assert_eq!(op(Method::POST, "/v1.44/containers/web/restart"), Ok(Op::Start { id: "web".into() }));
        assert_eq!(op(Method::POST, "/v5.1.0-dev/libpod/containers/web/start"), Ok(Op::Start { id: "web".into() }));
        assert_eq!(op(Method::POST, "/v4.0.0/libpod/images/pull?reference=redis"), Ok(Op::Pull { libpod: true }));
        assert_eq!(op(Method::POST, "/v4.0.0/libpod/pods/shop/restart"), Ok(Op::PodStart { name: "shop".into() }));
        assert_eq!(op(Method::POST, "/v4.0.0/libpod/play/kube"), Ok(Op::KubePlay));
        assert_eq!(op(Method::POST, "/v5.0.0/libpod/kube/play"), Ok(Op::KubePlay));
        assert_eq!(
            op(Method::POST, "/v4.0.0/libpod/manifests/list/registry/ghcr.io/team/app"),
            Ok(Op::ManifestPush { destination: Some("ghcr.io/team/app".into()) })
        );
        assert_eq!(op(Method::POST, "/v4.0.0/libpod/build?dockerfile=Containerfile"), Ok(Op::Build { libpod: true }));
    }

    #[test]
    fn a_screened_parameter_given_twice_a_semicolon_or_a_form_is_refused() {
        let op = |uri: &str| read(&get(Method::POST, uri), "registries.allow");
        let twice = op("/v1.44/images/create?fromImage=evil.io/x&tag=1&fromImage=ghcr.io/team/app").unwrap_err();
        assert!(twice.contains("gives fromImage more than once"), "{twice}");
        assert!(op("/v1.44/images/create?from%49mage=evil.io/x&fromImage=ghcr.io/team/app").is_err(), "a name is decoded before it's counted");
        assert!(op("/v1.44/build?version=1&version=2").unwrap_err().contains("version"));
        assert!(op("/v1.44/images/create?x=1;fromImage=evil.io/x&fromImage=ghcr.io/team/app").unwrap_err().contains(';'));
        assert!(op("/v1.44/containers/json?all=1&all=0").is_ok(), "unscreened requests pass as they are");
        let form = Request::builder()
            .method(Method::POST)
            .uri("/v1.44/images/create?fromImage=ghcr.io/team/app")
            .header(header::CONTENT_TYPE, "Application/X-WWW-Form-Urlencoded; charset=utf-8")
            .body(())
            .unwrap();
        assert!(read(&form, "registries.allow").unwrap_err().contains("form"));
    }

    #[test]
    fn a_pull_names_its_tag_or_digest_whatever_else_it_says() {
        let q = |raw: &str| Query::of(Some(raw));
        assert_eq!(pulled(&q("fromImage=redis&tag=7")).as_deref(), Some("redis:7"));
        assert_eq!(pulled(&q("fromImage=ghcr.io/a/b&tag=sha256:abc")).as_deref(), Some("ghcr.io/a/b@sha256:abc"));
        assert_eq!(pulled(&q("fromImage=localhost:5000/app:1")).as_deref(), Some("localhost:5000/app:1"));
        assert_eq!(pulled(&q("fromImage=evil.io/x&fromSrc=-")).as_deref(), Some("evil.io/x"), "fromSrc doesn't make it an import");
        assert_eq!(pulled(&q("tag=1")), None);
        assert_eq!(remote_ref(EngineKind::Podman, "docker://evil.io/x"), Some("evil.io/x"));
        assert_eq!(remote_ref(EngineKind::Podman, "oci-archive:/tmp/x.tar"), None, "an archive reaches no registry");
        assert_eq!(remote_ref(EngineKind::Docker, "oci:5000/x"), Some("oci:5000/x"), "Docker has no transports");
    }

    #[test]
    fn plugin_pulls_and_swarm_services_are_read_as_pulls() {
        let op = |uri: &str| read(&get(Method::POST, uri), "registries.allow");
        assert_eq!(op("/v1.44/plugins/pull?remote=vieux/sshfs&name=sshfs"), Ok(Op::PluginPull));
        assert_eq!(op("/v1.44/plugins/vieux/sshfs:latest/upgrade?remote=vieux/sshfs:next"), Ok(Op::PluginPull));
        assert_eq!(op("/v1.44/plugins/ghcr.io/team/p:1/push"), Ok(Op::PluginPush { name: "ghcr.io/team/p:1".into() }));
        assert_eq!(op("/v1.44/services/create"), Ok(Op::Service));
        assert_eq!(op("/v1.44/services/web/update?version=3"), Ok(Op::Service));
        assert!(op("/v1.44/plugins/pull?remote=mcr.microsoft.com/p&remote=evil.io/p").unwrap_err().contains("gives remote more than once"));
        assert_eq!(op("/v1.44/plugins/create?name=p"), Ok(Op::Other), "a plugin made from a tar sent here reaches no registry");
        assert_eq!(op("/v4.0.0/libpod/services/create"), Ok(Op::Other), "Podman has no Swarm");

        // Docker matches a spec's keys in any case, the long s as an s, and reads one of each set;
        // all are listed, so each is checked.
        let spec = serde_json::json!({
            "TaskTemplate": {"ContainerSpec": {"Image": "a", "IMAGE": "b"}, "containerſpec": {"image": "c"}, "PluginSpec": {"remote": "d"}},
            "taskTemplate": {"ContainerSpec": {"Image": " "}},
            "Labels": {"Image": "not-an-image"}
        });
        let mut images = service_images(&spec);
        images.sort();
        assert_eq!(images, ["a", "b", "c", "d"]);
    }

    #[test]
    fn a_build_says_which_dockerfiles_it_reads_or_why_it_cant() {
        let q = |raw: &str| Query::of(Some(raw));
        assert_eq!(dockerfiles(EngineKind::Docker, false, &q("")).unwrap(), ["Dockerfile", "dockerfile"]);
        assert_eq!(dockerfiles(EngineKind::Podman, true, &q("")).unwrap(), ["Containerfile", "Dockerfile"]);
        assert_eq!(dockerfiles(EngineKind::Podman, true, &q("dockerfile=%5B%22build%2FContainerfile%22%5D")).unwrap(), ["build/Containerfile"]);
        assert_eq!(dockerfiles(EngineKind::Docker, false, &q("dockerfile=./a/../Dockerfile.dev")).unwrap(), ["Dockerfile.dev"]);
        assert!(dockerfiles(EngineKind::Podman, true, &q("dockerfile=%5B%22a%22,%22b%22%5D")).unwrap_err().contains("names 2 Dockerfiles"));
        assert!(dockerfiles(EngineKind::Podman, true, &q("dockerfile=https://evil.io/Containerfile")).unwrap_err().contains("evil.io"));
        assert!(dockerfiles(EngineKind::Docker, false, &q("remote=https://github.com/a/b.git")).unwrap_err().contains("github.com"));
        let images = build_images(&q(
            "cachefrom=%5B%22ghcr.io/a/cache%22%5D&cacheto=evil.io/cache&from=evil.io/base&outputs=%5B%7B%22Type%22:%22image%22,%22Attrs%22:%7B%22name%22:%22evil.io/out%22,%22push%22:%22true%22%7D%7D%5D",
        ));
        assert_eq!(images, ["ghcr.io/a/cache", "evil.io/cache", "evil.io/base", "evil.io/out"]);
    }
}
