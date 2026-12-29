//! The Docker API Quayside serves, checked against the organization's policy before a request
//! reaches the engine. `dockerapi/proxy.rs` calls [`screen`] before a resting engine wakes, and
//! [`screen_start`] once it's awake:
//!
//! - `POST /images/create` (a pull) and `POST /images/{name}/push`, against `registries.allow`.
//! - `POST /build` from the classic builder, which sends the context as a tar: the Dockerfile is read
//!   out of it as it streams by and its base images are checked; what was read goes on to the
//!   engine ahead of the rest. A BuildKit build (`version=2`) reads its Dockerfile through a session
//!   Quayside can't see into, so only Quayside's own builds and the classic builder are checked.
//! - `POST /containers/{id}/start`, against `registries.requireSigned`.
//!
//! A refusal is a 403 with the reason as the daemon words its errors, so the client prints it.

use std::{collections::HashMap, io::Write};

use bytes::Bytes;
use http::{Method, Request, Response, StatusCode};
use http_body_util::BodyExt;
use hyper::body::{Frame, Incoming};
use serde_json::Value;

use crate::{
    dockerapi::proxy::{self, Body, Conn},
    engine::model::EngineKind,
};

/// How much of a build context Quayside reads looking for the Dockerfile before giving up.
const MAX_PREFIX: usize = 128 << 20;
const MAX_DOCKERFILE: u64 = 1 << 20;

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

/// `fromImage` with its tag or digest, as `/images/create` names a pull.
fn pulled(query: &HashMap<String, String>) -> Option<String> {
    let image = query.get("fromImage").filter(|i| !i.is_empty())?;
    Some(match query.get("tag").map(String::as_str).filter(|t| !t.is_empty()) {
        Some(digest) if digest.starts_with("sha256:") => format!("{image}@{digest}"),
        Some(tag) if !image.contains('@') && !image.rsplit('/').next().unwrap_or_default().contains(':') => format!("{image}:{tag}"),
        _ => image.clone(),
    })
}

/// Checks a request against the registries the policy allows, from the request alone, so a
/// refused one never reaches the engine or wakes it. Costs nothing without a list.
pub async fn screen(engine: EngineKind, req: Request<Incoming>) -> Screened {
    let allow = super::allow::current();
    if allow.is_empty() {
        return Screened::Pass(req);
    }
    let segments = proxy::segments(req.uri().path());
    let query = proxy::query(req.uri().query());
    let segments: Vec<&str> = segments.iter().map(String::as_str).collect();
    match (req.method(), segments.as_slice()) {
        (&Method::POST, ["images", "create"]) if !query.contains_key("fromSrc") => match pulled(&query) {
            Some(reference) => match allow.check(Some(engine), &reference) {
                Ok(()) => Screened::Pass(req),
                Err(r) => refuse(r.message),
            },
            None => Screened::Pass(req),
        },
        (&Method::POST, ["images", name @ .., "push"]) if !name.is_empty() => {
            let mut reference = name.join("/");
            if let Some(tag) = query.get("tag").filter(|t| !t.is_empty()) {
                reference = format!("{reference}:{tag}");
            }
            match allow.check(Some(engine), &reference) {
                Ok(()) => Screened::Pass(req),
                Err(r) => refuse(r.message),
            }
        }
        (&Method::POST, ["build"]) if engine != EngineKind::Apple && query.get("version").map(String::as_str) != Some("2") => {
            build(engine, &allow, req, &query).await
        }
        _ => Screened::Pass(req),
    }
}

/// Checks a container start against `registries.requireSigned`. It asks the engine which image the
/// container runs, so it comes after the engine wakes. Costs nothing without the key.
pub async fn screen_start(conn: &Conn, engine: EngineKind, req: Request<Incoming>) -> Screened {
    if engine == EngineKind::Apple || super::signed::requirement(&crate::policy::current()).is_none() {
        return Screened::Pass(req);
    }
    let segments = proxy::segments(req.uri().path());
    match (req.method(), segments.iter().map(String::as_str).collect::<Vec<_>>().as_slice()) {
        (&Method::POST, ["containers", id, "start"]) => match signature(conn, id).await {
            Ok(()) => Screened::Pass(req),
            Err(message) => refuse(message),
        },
        _ => Screened::Pass(req),
    }
}

/// Checks the image of the container `id` with cosign, as Quayside's own starts do.
async fn signature(conn: &Conn, id: &str) -> Result<(), String> {
    let (status, container) = conn.call(Method::GET, &format!("/containers/{id}/json"), None).await?;
    if !status.is_success() {
        // The engine answers the start itself, with its own reason.
        return Ok(());
    }
    let image_id = container["Image"].as_str().unwrap_or_default();
    let shown = container["Config"]["Image"].as_str().unwrap_or(image_id).to_string();
    let (_, image) = conn.call(Method::GET, &format!("/images/{image_id}/json"), None).await?;
    let dir = crate::home::dir().ok_or("Quayside has no data folder to keep cosign in.")?;
    super::signed::check(&dir, &shown, &super::signed::repo_digests(&image), &tokio_util::sync::CancellationToken::new()).await.map_err(|e| e.to_string())
}

// ───────────── Reading a build context as it streams ─────────────

/// Finds one file in a tar stream fed a piece at a time: ustar names with their prefix, GNU long
/// names and PAX paths.
#[derive(Default)]
pub struct TarScan {
    wanted: String,
    buf: Vec<u8>,
    /// Bytes still to skip: the rest of an entry that isn't wanted, and padding.
    skip: u64,
    /// An entry being read whole: its size, what's read so far and what it is.
    reading: Option<(u64, Vec<u8>, Entry)>,
    /// The name a GNU long-name entry or PAX header gives the next entry.
    pending_name: Option<String>,
    pub found: Option<String>,
    pub ended: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Entry {
    LongName,
    Pax,
    Wanted,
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
    pub fn new(wanted: &str) -> TarScan {
        TarScan { wanted: wanted.trim_start_matches("./").replace('\\', "/"), ..TarScan::default() }
    }

    /// Feeds the next bytes; `found` is set once the file has been read whole.
    pub fn feed(&mut self, bytes: &[u8]) {
        self.buf.extend_from_slice(bytes);
        let mut at = 0;
        while self.found.is_none() && !self.ended {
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
            let header = &self.buf[at..at + 512];
            at += 512;
            if header.iter().all(|b| *b == 0) {
                self.ended = true;
                break;
            }
            let size = octal(&header[124..136]);
            let kind = header[156];
            let mut name = cstr(&header[0..100]);
            if &header[257..262] == b"ustar" {
                let prefix = cstr(&header[345..500]);
                if !prefix.is_empty() {
                    name = format!("{prefix}/{name}");
                }
            }
            if let Some(long) = self.pending_name.take() {
                name = long;
            }
            let entry = match kind {
                b'L' => Some(Entry::LongName),
                b'x' => Some(Entry::Pax),
                b'0' | 0 if name.trim_start_matches("./") == self.wanted => Some(Entry::Wanted),
                _ => None,
            };
            match entry {
                Some(entry) if size <= MAX_DOCKERFILE => self.reading = Some((size, Vec::new(), entry)),
                _ => self.skip = padded(size),
            }
        }
        self.buf.drain(..at);
    }

    fn finish(&mut self, entry: Entry, data: &[u8]) {
        match entry {
            Entry::LongName => self.pending_name = Some(cstr(data)),
            // PAX records: "<length> key=value\n"; `path` names the next entry.
            Entry::Pax => {
                for record in String::from_utf8_lossy(data).split('\n') {
                    if let Some(path) = record.split_once(' ').and_then(|(_, kv)| kv.strip_prefix("path=")) {
                        self.pending_name = Some(path.to_string());
                    }
                }
            }
            Entry::Wanted => self.found = Some(String::from_utf8_lossy(data).into_owned()),
        }
    }
}
/// The context's bytes as the scanner needs them: gzip is undone, anything else read as a plain tar
/// (the Docker CLI sends one unless told to compress).
enum Feed {
    Plain,
    Gzip(Box<flate2::write::GzDecoder<Vec<u8>>>),
}

/// Reads a classic build's context until the Dockerfile has gone by, checks its base images, then
/// sends what was read and the rest on to the engine.
async fn build(engine: EngineKind, allow: &super::allow::Allowlist, req: Request<Incoming>, query: &HashMap<String, String>) -> Screened {
    let wanted = query.get("dockerfile").filter(|d| !d.is_empty()).cloned().unwrap_or_else(|| "Dockerfile".into());
    let args: Vec<(String, String)> = query
        .get("buildargs")
        .and_then(|a| serde_json::from_str::<HashMap<String, Value>>(a).ok())
        .map(|m| m.into_iter().filter_map(|(k, v)| v.as_str().map(|v| (k, v.to_string()))).collect())
        .unwrap_or_default();
    if let Some(cache) = query.get("cachefrom").and_then(|c| serde_json::from_str::<Vec<String>>(c).ok()) {
        for image in cache {
            if let Err(r) = allow.check(Some(engine), &image) {
                return refuse(r.message);
            }
        }
    }
    let (parts, mut body) = req.into_parts();
    let mut scan = TarScan::new(&wanted);
    let mut feed: Option<Feed> = None;
    let mut read: Vec<Bytes> = Vec::new();
    let mut total = 0usize;
    let mut done = false;
    while scan.found.is_none() && !scan.ended {
        let Some(frame) = body.frame().await else {
            done = true;
            break;
        };
        let Ok(frame) = frame else { return Screened::Answer(proxy::error(StatusCode::BAD_REQUEST, "Quayside couldn't read the build context.")) };
        let Ok(data) = frame.into_data() else { continue };
        total += data.len();
        if total > MAX_PREFIX {
            return refuse(format!(
                "Quayside checks a build's base images against your organization's registries ({}), and it didn't find {wanted} in the first {} MB of the build context. Make the context smaller with a .dockerignore, or build in Quayside.",
                super::allow::KEY,
                MAX_PREFIX >> 20
            ));
        }
        let feed = feed
            .get_or_insert_with(|| if data.starts_with(&[0x1f, 0x8b]) { Feed::Gzip(Box::new(flate2::write::GzDecoder::new(Vec::new()))) } else { Feed::Plain });
        match feed {
            Feed::Plain => scan.feed(&data),
            Feed::Gzip(decoder) => {
                if decoder.write_all(&data).is_err() {
                    break;
                }
                let out = std::mem::take(decoder.get_mut());
                scan.feed(&out);
            }
        }
        read.push(data);
    }
    if let Some(text) = &scan.found
        && let Err(r) = super::allow::check_dockerfile(allow, engine, text, &args, &wanted)
    {
        return refuse(r.message);
    }
    // What was read goes first, then whatever the client still sends.
    let body: Body = if done { proxy::full(read.concat()) } else { Chain { head: read.into(), rest: body }.boxed() };
    Screened::Send(Request::from_parts(parts, body))
}

/// A body that yields the bytes already read, then the rest of the client's.
struct Chain {
    head: std::collections::VecDeque<Bytes>,
    rest: Incoming,
}

impl hyper::body::Body for Chain {
    type Data = Bytes;
    type Error = hyper::Error;

    fn poll_frame(mut self: std::pin::Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> std::task::Poll<Option<Result<Frame<Bytes>, hyper::Error>>> {
        if let Some(next) = self.head.pop_front() {
            return std::task::Poll::Ready(Some(Ok(Frame::data(next))));
        }
        std::pin::Pin::new(&mut self.rest).poll_frame(cx)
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

    #[test]
    fn the_dockerfile_is_found_in_a_context_fed_a_few_bytes_at_a_time() {
        let long = format!("{}/Dockerfile", "deep/".repeat(40));
        let context = tar(&[("src/app.js", &[b'x'; 3000]), (&long, b"FROM nope\n"), ("Dockerfile", b"FROM redis:7\nRUN true\n"), ("z.txt", b"after")]);
        for chunk in [1, 7, 512, 4096] {
            let mut scan = TarScan::new("Dockerfile");
            for piece in context.chunks(chunk) {
                scan.feed(piece);
                if scan.found.is_some() {
                    break;
                }
            }
            assert_eq!(scan.found.as_deref(), Some("FROM redis:7\nRUN true\n"), "fed {chunk} at a time");
        }
        let mut deep = TarScan::new(&long);
        deep.feed(&context);
        assert_eq!(deep.found.as_deref(), Some("FROM nope\n"), "a long name, which GNU tar writes as an entry of its own");
        let mut missing = TarScan::new("Containerfile");
        missing.feed(&context);
        assert!(missing.found.is_none() && missing.ended);
    }

    #[test]
    fn a_pull_names_its_tag_or_digest() {
        let q = |pairs: &[(&str, &str)]| pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect::<HashMap<_, _>>();
        assert_eq!(pulled(&q(&[("fromImage", "redis"), ("tag", "7")])).as_deref(), Some("redis:7"));
        assert_eq!(pulled(&q(&[("fromImage", "ghcr.io/a/b"), ("tag", "sha256:abc")])).as_deref(), Some("ghcr.io/a/b@sha256:abc"));
        assert_eq!(pulled(&q(&[("fromImage", "localhost:5000/app:1")])).as_deref(), Some("localhost:5000/app:1"));
        assert_eq!(pulled(&q(&[("tag", "1")])), None);
    }
}
