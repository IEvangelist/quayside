//! The Docker API proxy's hook (`dockerapi::proxy::handle`). Before a request goes to the engine,
//! [`seen`] reads who sent it (Testcontainers names itself in `User-Agent`, and most libraries send
//! their session in `x-tc-sid`) and what it does, from the method and path alone: request bodies
//! pass through untouched. After the engine answers, [`Seen::done`] reads the small JSON answers
//! that matter (a create's ID, an inspect's labels, image, ports and health) and hands them back
//! byte for byte. Anything that isn't Testcontainers' costs a few header lookups, and nothing at all
//! while recording is off.

use std::{
    collections::HashMap,
    pin::Pin,
    sync::{Arc, OnceLock},
    task::{Context, Poll},
};

use bytes::Bytes;
use http::{HeaderMap, Method, Request, Response, StatusCode, header};
use http_body_util::BodyExt;
use hyper::body::{Frame, SizeHint};
use serde_json::Value;

use super::{RECORDER, client::Process, model::PortMap, now_ms};
use crate::{dockerapi::proxy, engine::model::EngineKind};

/// What Quayside learned about one client connection, kept with it.
#[derive(Default)]
pub struct Client {
    process: OnceLock<Process>,
    session: OnceLock<Arc<str>>,
    agent: OnceLock<Agent>,
    folder: OnceLock<Option<String>>,
}

impl Client {
    /// The process at the other end, read when the connection was accepted.
    pub fn set_pid(&self, pid: Option<u32>) {
        if let Some(process) = pid.and_then(Process::of) {
            let _ = self.process.set(process);
        }
    }

    fn session(&self) -> Option<&str> {
        self.session.get().map(|s| &**s)
    }

    /// The folder the tests run in, from their process, read the first time a Testcontainers
    /// request needs it.
    fn folder(&self) -> Option<String> {
        self.folder.get_or_init(|| self.process.get().and_then(Process::folder)).clone()
    }
}

/// The Testcontainers library, from `User-Agent`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Agent {
    pub lang: String,
    pub version: Option<String>,
}

/// Who a request comes from, as the hook passes it to the recorder.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct From {
    pub lang: Option<String>,
    pub version: Option<String>,
    pub folder: Option<String>,
    pub distro: Option<String>,
    pub engine: Option<EngineKind>,
    pub process: Option<Process>,
    /// A create request's trace, from its `traceparent` header, for the container it makes.
    pub trace_id: Option<String>,
}

/// `tc-dotnet/4.17.0+5edbe99a` in `Docker.DotNet, tc-dotnet/4.17.0+5edbe99a`, `tc-go/0.45.0`.
pub fn agent(user_agent: &str) -> Option<Agent> {
    user_agent.split([',', ' ', ';']).map(str::trim).find_map(|token| {
        let rest = token.strip_prefix("tc-").or_else(|| token.strip_prefix("testcontainers-"))?;
        let (lang, version) = rest.split_once('/').unwrap_or((rest, ""));
        let lang = lang.to_ascii_lowercase();
        if lang.is_empty() || lang.len() > 16 || !lang.chars().all(|c| c.is_ascii_alphanumeric()) {
            return None;
        }
        Some(Agent { lang, version: version_of(version) })
    })
}

/// A library version to show: `4.17.0` from `4.17.0+5edbe99a`, `0.45.0` from `v0.45.0`.
pub fn version_of(raw: &str) -> Option<String> {
    let version = raw.trim().trim_start_matches('v');
    let version = version.split('+').next().unwrap_or(version);
    (!version.is_empty() && version.len() <= 48 && version.chars().all(|c| c.is_ascii_graphic())).then(|| version.to_string())
}

/// A session ID as Testcontainers writes one: a UUID, or hex.
pub fn session_id(raw: &str) -> Option<String> {
    let raw = raw.trim();
    (!raw.is_empty() && raw.len() <= 128 && raw.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))).then(|| raw.to_string())
}

/// The project folder in `x-tc-pp`, without its trailing separator.
pub fn folder_of(raw: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(raw);
    let folder: String = text.chars().filter(|c| !c.is_control()).take(1024).collect();
    let folder = folder.trim().trim_end_matches(['/', '\\']);
    (!folder.is_empty()).then(|| folder.to_string())
}

fn header_text<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name).and_then(|v| v.to_str().ok())
}

/// What a request does, from its method and path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Op {
    Create,
    Start(String),
    Inspect(String),
    Logs {
        id: String,
        follow: bool,
    },
    Exec(String),
    Archive(String),
    Remove(String),
    Kill(String),
    Stop(String),
    /// `POST /containers/prune`, with the session its filters name.
    Prune(Option<String>),
    /// Reads that say nothing about where the tests are: ping, version, lists, exec results.
    Neutral,
    Other,
}

impl Op {
    /// The container it's about.
    pub fn container(&self) -> Option<&str> {
        match self {
            Op::Start(id) | Op::Inspect(id) | Op::Logs { id, .. } | Op::Exec(id) | Op::Archive(id) | Op::Remove(id) | Op::Kill(id) | Op::Stop(id) => Some(id),
            _ => None,
        }
    }

    /// Keep Containers holds these back.
    pub fn removes(&self) -> bool {
        matches!(self, Op::Remove(_) | Op::Kill(_) | Op::Stop(_) | Op::Prune(_))
    }

    /// The tests checking on a container while it starts.
    fn waits(&self) -> bool {
        matches!(self, Op::Inspect(_) | Op::Logs { .. } | Op::Exec(_) | Op::Archive(_))
    }

    pub fn verb(&self) -> &'static str {
        match self {
            Op::Remove(_) => "remove",
            Op::Kill(_) => "kill",
            Op::Stop(_) => "stop",
            Op::Prune(_) => "prune",
            _ => "other",
        }
    }
}

/// The session a prune's `filters` name: `{"label":["org.testcontainers.sessionId=…"]}`.
fn pruned_session(query: &HashMap<String, String>) -> Option<String> {
    let filters: Value = serde_json::from_str(query.get("filters")?).ok()?;
    let labels = filters.get("label")?;
    let mut values: Vec<&str> = match labels {
        Value::Array(list) => list.iter().filter_map(Value::as_str).collect(),
        Value::Object(map) => map.iter().filter(|(_, on)| on.as_bool() != Some(false)).map(|(k, _)| k.as_str()).collect(),
        _ => Vec::new(),
    };
    values.retain(|l| l.starts_with("org.testcontainers."));
    values.iter().find_map(|l| SESSION_LABELS.iter().find_map(|key| l.strip_prefix(key).and_then(|v| v.strip_prefix('='))).and_then(session_id))
}

pub fn classify(method: &Method, path: &str, query: Option<&str>) -> Op {
    let api = proxy::api_path(path);
    let Some(rest) = api.strip_prefix("/containers/") else {
        return match (method, api) {
            (&Method::GET | &Method::HEAD, "/_ping" | "/version" | "/info" | "/events") => Op::Neutral,
            (&Method::GET, p) if p.starts_with("/exec/") || p.starts_with("/images/") || p.starts_with("/networks/") || p == "/networks" => Op::Neutral,
            (&Method::POST, p) if p.starts_with("/exec/") => Op::Neutral,
            _ => Op::Other,
        };
    };
    let segments: Vec<String> = proxy::segments(path).into_iter().skip(1).collect();
    let id = || segments.first().cloned().unwrap_or_default();
    match (method, segments.iter().map(String::as_str).collect::<Vec<_>>().as_slice()) {
        (&Method::POST, ["create"]) => Op::Create,
        (&Method::GET, ["json"]) => Op::Neutral,
        (&Method::POST, ["prune"]) => Op::Prune(pruned_session(&proxy::query(query))),
        (&Method::POST, [_, "start"]) => Op::Start(id()),
        (&Method::GET, [_, "json"]) => Op::Inspect(id()),
        (&Method::GET, [_, "logs"]) => Op::Logs { id: id(), follow: proxy::flag(&proxy::query(query), "follow") },
        (&Method::POST, [_, "exec"]) => Op::Exec(id()),
        (_, [_, "archive"]) => Op::Archive(id()),
        (&Method::DELETE, [_]) => Op::Remove(id()),
        (&Method::POST, [_, "kill"]) => Op::Kill(id()),
        (&Method::POST, [_, "stop"]) => Op::Stop(id()),
        (&Method::POST, [_, "wait" | "resize" | "attach"]) | (&Method::GET, [_, "top" | "stats" | "changes"]) => Op::Neutral,
        _ if rest.is_empty() => Op::Other,
        _ => Op::Other,
    }
}

/// One request the hook cares about, carried from before the engine sees it to after it answers.
pub struct Seen {
    op: Op,
    /// The container, resolved to its full ID when Quayside knows it.
    container: Option<String>,
    session: Option<String>,
    /// From the tests themselves, rather than Ryuk or another client touching their containers.
    from_tests: bool,
    /// Who a removal is by: the tests, the docker CLI, or `None` to work out from the session.
    remover: Option<super::model::RemovedBy>,
    /// A create's `name`.
    name: Option<String>,
    from: From,
}

/// Reads a request before it goes to the engine. `None` for anything the Tests page doesn't need,
/// which is everything while recording is off.
pub fn seen<B>(client: &Client, origin: Option<&str>, engine: Option<EngineKind>, req: &Request<B>) -> Option<Seen> {
    if !RECORDER.recording() {
        return None;
    }
    let headers = req.headers();
    if client.agent.get().is_none()
        && let Some(found) = header_text(headers, header::USER_AGENT.as_str()).and_then(agent)
    {
        let _ = client.agent.set(found);
    }
    if client.session.get().is_none()
        && let Some(sid) = header_text(headers, "x-tc-sid").and_then(session_id)
    {
        let _ = client.session.set(sid.into());
    }
    let tests = client.agent.get().is_some() || client.session.get().is_some();
    if !tests {
        // Another client touching a session's containers: Ryuk going through Quayside (Apple's
        // containers), or `docker rm`. Only what removes one matters, and only once there are any.
        if !matches!(*req.method(), Method::DELETE | Method::POST) || !RECORDER.has_containers() {
            return None;
        }
        let op = classify(req.method(), req.uri().path(), req.uri().query());
        if !op.removes() {
            return None;
        }
        let container = op.container().and_then(|c| RECORDER.resolve(c));
        let session = match &op {
            Op::Prune(Some(sid)) => Some(sid.clone()),
            _ => container.as_deref().and_then(|c| RECORDER.owner(c)),
        };
        session.as_ref()?;
        // The docker CLI names itself; anything else touching a session's containers is Ryuk's work
        // when the session has one.
        let cli = header_text(headers, header::USER_AGENT.as_str()).is_some_and(|ua| ua.starts_with("Docker-Client/"));
        let remover = cli.then_some(super::model::RemovedBy::Other);
        return Some(Seen { op, container, session, from_tests: false, remover, name: None, from: From::default() });
    }
    let op = classify(req.method(), req.uri().path(), req.uri().query());
    let agent = client.agent.get();
    let from = From {
        lang: agent.map(|a| a.lang.clone()),
        version: agent.and_then(|a| a.version.clone()),
        // Go sends its project's folder; the others are named by where their process runs.
        folder: headers.get("x-tc-pp").and_then(|v| folder_of(v.as_bytes())).or_else(|| client.folder()),
        distro: origin.map(str::to_string),
        engine,
        // Through the WSL bridge, the process is the bridge's.
        process: if origin.is_some() { None } else { client.process.get().cloned() },
        // Only a create's: that's the request a container's lane shows the trace of.
        trace_id: if op == Op::Create { header_text(headers, "traceparent").and_then(crate::telemetry::trace_id_of) } else { None },
    };
    let container = op.container().map(|c| RECORDER.resolve(c).unwrap_or_else(|| c.to_string()));
    let session = client.session().map(str::to_string).or_else(|| container.as_deref().and_then(|c| RECORDER.owner(c)));
    let at = now_ms();
    if let Some(sid) = &session {
        let activity = match &op {
            Op::Neutral => Activity::Neutral,
            op if op.waits() => Activity::Wait(container.clone().unwrap_or_default()),
            _ => Activity::Move,
        };
        RECORDER.touch(sid, &from, &activity, at);
    }
    if let (Op::Remove(_), Some(id)) = (&op, &container) {
        RECORDER.removing(id);
    }
    let name = matches!(op, Op::Create).then(|| proxy::query(req.uri().query()).remove("name")).flatten().filter(|n| !n.is_empty());
    Some(Seen { op, container, session, from_tests: true, remover: Some(super::model::RemovedBy::Test), name, from })
}

/// Where the tests are, for working out when a container became ready.
#[derive(Clone, Debug, PartialEq)]
pub enum Activity {
    /// Checking on this container: an inspect, its log, an exec, a copy.
    Wait(String),
    /// Something else: the tests moved on.
    Move,
    Neutral,
}

impl Seen {
    /// Waits while Keep Containers holds the request back, and returns at once otherwise.
    pub async fn hold(&self) {
        if !self.op.removes() || !RECORDER.keeping() {
            return;
        }
        let Some(session) = self.session.as_deref() else { return };
        let target = self.container.clone().unwrap_or_default();
        let Some(held) = RECORDER.hold(session, &target, &self.op, now_ms()) else { return };
        held.wait().await;
    }

    /// Records what the engine answered, and hands the answer on unchanged.
    pub async fn done(self, client: &Client, response: Response<proxy::Body>) -> Response<proxy::Body> {
        let status = response.status();
        let at = now_ms();
        match &self.op {
            Op::Create if status == StatusCode::CREATED => {
                let (parts, bytes) = match read(response).await {
                    Ok(read) => read,
                    Err(response) => return response,
                };
                if let Some(id) = serde_json::from_slice::<Value>(&bytes).ok().and_then(|v| v.get("Id").and_then(Value::as_str).map(str::to_string)) {
                    RECORDER.created(self.session.as_deref(), &self.from, &id, self.name.as_deref(), at);
                }
                rebuilt(parts, bytes)
            }
            Op::Start(_) if status.is_success() || status == StatusCode::NOT_MODIFIED => {
                if let Some(id) = &self.container {
                    RECORDER.started(id, at);
                }
                response
            }
            Op::Inspect(_) if status == StatusCode::OK && self.from_tests => {
                let (parts, bytes) = match read(response).await {
                    Ok(read) => read,
                    Err(response) => return response,
                };
                if let Some(found) = inspected(&bytes) {
                    let sid = self.session.clone().or_else(|| found.session.clone());
                    if client.session.get().is_none()
                        && let Some(sid) = &found.session
                    {
                        let _ = client.session.set(sid.as_str().into());
                    }
                    RECORDER.inspected(sid.as_deref(), &self.from, &found, at);
                }
                rebuilt(parts, bytes)
            }
            Op::Remove(_) if status.is_success() || status == StatusCode::NOT_FOUND => {
                if let Some(id) = &self.container {
                    RECORDER.removed(id, self.remover, at);
                }
                response
            }
            Op::Remove(_) => {
                if let Some(id) = &self.container {
                    RECORDER.not_removing(id);
                }
                response
            }
            Op::Logs { follow: true, .. } if status == StatusCode::OK => match self.container {
                Some(id) => response.map(|body| Watched { inner: body, ended: false, id: Some(id) }.boxed()),
                None => response,
            },
            _ => response,
        }
    }
}

/// A followed log's body, which says when the tests stop following before it ends: a log wait
/// (Testcontainers for Java and Node.js) has seen the line it waited for.
struct Watched {
    inner: proxy::Body,
    ended: bool,
    id: Option<String>,
}

impl hyper::body::Body for Watched {
    type Data = Bytes;
    type Error = hyper::Error;

    fn poll_frame(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Result<Frame<Bytes>, hyper::Error>>> {
        let polled = Pin::new(&mut self.inner).poll_frame(cx);
        if matches!(polled, Poll::Ready(None) | Poll::Ready(Some(Err(_)))) {
            self.ended = true;
        }
        polled
    }

    fn is_end_stream(&self) -> bool {
        self.inner.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.inner.size_hint()
    }
}

impl Drop for Watched {
    fn drop(&mut self) {
        if let Some(id) = self.id.take().filter(|_| !self.ended) {
            RECORDER.log_closed(&id, now_ms());
        }
    }
}

/// Reads a JSON answer whole; `Err` is the response to send instead.
async fn read(response: Response<proxy::Body>) -> Result<(http::response::Parts, Bytes), Response<proxy::Body>> {
    let (parts, body) = response.into_parts();
    match proxy::read_limited(body).await {
        Ok(bytes) => Ok((parts, bytes)),
        Err(e) => Err(proxy::error(StatusCode::BAD_GATEWAY, format!("The engine's answer couldn't be read: {e}"))),
    }
}

fn rebuilt(mut parts: http::response::Parts, bytes: Bytes) -> Response<proxy::Body> {
    parts.headers.remove(header::CONTENT_LENGTH);
    parts.headers.remove(header::TRANSFER_ENCODING);
    Response::from_parts(parts, proxy::full(bytes))
}

/// The labels a session's ID goes by: Java and Go write `sessionId`, .NET, Node.js and Python
/// `session-id`.
pub const SESSION_LABELS: [&str; 2] = ["org.testcontainers.sessionId", "org.testcontainers.session-id"];

/// What an inspect says about a container.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Inspected {
    pub id: String,
    pub name: Option<String>,
    pub image: Option<String>,
    pub session: Option<String>,
    pub lang: Option<String>,
    pub version: Option<String>,
    pub ryuk: bool,
    pub healthy: bool,
    pub running: bool,
    pub ports: Vec<PortMap>,
}

/// Reads `GET /containers/{id}/json`.
pub fn inspected(bytes: &[u8]) -> Option<Inspected> {
    let v: Value = serde_json::from_slice(bytes).ok()?;
    let id = v.get("Id")?.as_str()?.to_string();
    let labels = v.pointer("/Config/Labels").and_then(Value::as_object);
    let label = |key: &str| labels.and_then(|l| l.get(key)).and_then(Value::as_str);
    let image = v.pointer("/Config/Image").and_then(Value::as_str).filter(|i| !i.is_empty()).map(|i| i.chars().take(255).collect::<String>());
    let ryuk = label("org.testcontainers.ryuk") == Some("true") || label("org.testcontainers.reaper") == Some("true") || image.as_deref().is_some_and(is_ryuk);
    let mut ports: Vec<PortMap> = Vec::new();
    if let Some(map) = v.pointer("/NetworkSettings/Ports").and_then(Value::as_object) {
        for (key, bindings) in map {
            let (port, protocol) = key.split_once('/').unwrap_or((key, "tcp"));
            let Ok(port) = port.parse::<u16>() else { continue };
            let host_port = bindings
                .as_array()
                .into_iter()
                .flatten()
                .find_map(|b| b.get("HostPort").and_then(Value::as_str).and_then(|p| p.parse::<u16>().ok()).filter(|p| *p != 0));
            ports.push(PortMap { port, protocol: protocol.to_string(), host_port });
        }
    }
    ports.sort_by_key(|p| (p.port, p.protocol.clone()));
    Some(Inspected {
        id,
        name: v.get("Name").and_then(Value::as_str).map(|n| n.trim_start_matches('/').chars().take(255).collect()).filter(|n: &String| !n.is_empty()),
        image,
        session: SESSION_LABELS.iter().find_map(|key| label(key)).and_then(session_id),
        lang: label("org.testcontainers.lang").and_then(|l| agent(&format!("tc-{l}"))).map(|a| a.lang),
        version: label("org.testcontainers.version").and_then(version_of),
        ryuk,
        healthy: v.pointer("/State/Health/Status").and_then(Value::as_str) == Some("healthy"),
        running: v.pointer("/State/Running").and_then(Value::as_bool) == Some(true),
        ports,
    })
}

/// Testcontainers' reaper, from Docker Hub or a mirror.
pub fn is_ryuk(image: &str) -> bool {
    let name = image.split('@').next().unwrap_or(image);
    let repo = match name.rsplit_once(':') {
        Some((repo, tag)) if !tag.contains('/') => repo,
        _ => name,
    };
    repo == "testcontainers/ryuk" || repo.ends_with("/testcontainers/ryuk")
}
