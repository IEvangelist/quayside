//! Reading images straight from a registry, without pulling them: resolve a tag to a platform's
//! manifest and config, then download single layer blobs only when someone opens them. Every
//! response is size-capped and every blob is checked against its digest.

use std::{
    collections::{HashMap, VecDeque},
    io::Write,
    path::PathBuf,
    process::Stdio,
    sync::Mutex,
    time::{Duration, Instant},
};

use reqwest::{Method, StatusCode, header};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tokio_util::sync::CancellationToken;

use super::{
    archive::{ImageConfig, Manifest, Platform, choose_platform},
    cache::digest_hex,
    index::hex,
};
use crate::{
    engine::{
        cli,
        error::{EngineError, EngineResult},
        mirrors::{self, Mirror},
        registry::normalize_server,
    },
    http::read_capped,
    locks::LockExt,
    telemetry::TimedSend,
};

pub(super) const MAX_MANIFEST: u64 = 4 << 20;
const MAX_CONFIG: u64 = 16 << 20;
const MAX_TOKEN: u64 = 1 << 20;
/// Registry tokens usually last five minutes; reusing one for a little less saves a round trip
/// per request when a page reads many tags.
const TOKEN_TTL: Duration = Duration::from_secs(240);
pub(crate) const ACCEPT_MANIFESTS: &str = "application/vnd.oci.image.index.v1+json, application/vnd.docker.distribution.manifest.list.v2+json, application/vnd.oci.image.manifest.v1+json, application/vnd.docker.distribution.manifest.v2+json";

/// A reference split into what the registry API needs.
#[derive(Debug, Clone, PartialEq)]
pub struct ImageRef {
    /// The registry as people name it (`docker.io`, `ghcr.io`), for messages and sign-ins.
    pub registry: String,
    /// The host the API lives on (`registry-1.docker.io` for Docker Hub).
    pub api: String,
    pub repository: String,
    /// A tag, or a `sha256:` digest.
    pub reference: String,
}

pub fn parse_reference(input: &str) -> EngineResult<ImageRef> {
    let bad = || EngineError::InvalidInput("Use an image reference like nginx:1.29 or ghcr.io/owner/app:tag.".into());
    let s = input.trim();
    if s.is_empty() || s.len() > 512 || !s.chars().all(|c| c.is_ascii_alphanumeric() || "._-/:@".contains(c)) {
        return Err(bad());
    }
    let (name, reference) = match s.split_once('@') {
        Some((name, digest)) => {
            digest_hex(digest).map_err(|_| bad())?;
            (name, digest.to_string())
        }
        None => {
            let slash = s.rfind('/').map_or(0, |i| i + 1);
            match s[slash..].rfind(':') {
                Some(i) => (&s[..slash + i], s[slash + i + 1..].to_string()),
                None => (s, "latest".to_string()),
            }
        }
    };
    let (registry, path) = match name.split_once('/') {
        Some((first, rest)) if first.contains('.') || first.contains(':') || first == "localhost" => (first.to_ascii_lowercase(), rest.to_string()),
        _ => ("docker.io".to_string(), name.to_string()),
    };
    let registry = normalize_server(&registry).map_err(|_| bad())?;
    let (api, repository) = if registry == "docker.io" {
        ("registry-1.docker.io".to_string(), if path.contains('/') { path } else { format!("library/{path}") })
    } else {
        (registry.clone(), path)
    };
    let valid_tag = |t: &str| !t.is_empty() && t.len() <= 128 && !t.starts_with(['.', '-']) && !t.contains(['/', '@', ':']);
    if repository.is_empty()
        || repository.split('/').any(|p| !p.starts_with(|c: char| c.is_ascii_alphanumeric()) || !p.ends_with(|c: char| c.is_ascii_alphanumeric()))
        || repository.chars().any(|c| c.is_ascii_uppercase() || c == ':' || c == '@')
        || (!reference.starts_with("sha256:") && !valid_tag(&reference))
    {
        return Err(bad());
    }
    Ok(ImageRef { registry, api, repository, reference })
}

#[derive(Deserialize)]
struct Token {
    #[serde(default)]
    token: Option<String>,
    #[serde(default)]
    access_token: Option<String>,
}

/// A username and password (or token) for a registry.
type Credentials = (String, String);

pub struct Registry {
    http: reqwest::Client,
    image: ImageRef,
    token: Option<String>,
    basic: Option<Credentials>,
    credentials: Option<Credentials>,
    credentials_tried: bool,
    challenge: Option<String>,
    /// The registry's mirrors still to try, in order (`engine::mirrors`). The first is the one
    /// being asked; one that can't be reached or doesn't have what's asked for is dropped, and
    /// with none left, the registry itself answers.
    mirrors: VecDeque<Mirror>,
    mirror_http: Option<reqwest::Client>,
    /// Whether the registry answers when its mirrors don't. Settings' Test asks one mirror alone.
    fallback: bool,
}

pub(super) fn unreachable(registry: &str, e: impl std::fmt::Display) -> EngineError {
    EngineError::Command { message: format!("Couldn't reach {registry}."), detail: Some(e.to_string()) }
}

pub(super) fn sha256(bytes: &[u8]) -> String {
    format!("sha256:{}", hex(Sha256::digest(bytes).as_slice()))
}

/// Bearer tokens by registry host and repository.
static TOKENS: Mutex<Option<HashMap<String, (Instant, String)>>> = Mutex::new(None);

/// The shared client for registry reads, so connections are reused across requests until the
/// network settings change.
fn client() -> EngineResult<reqwest::Client> {
    crate::http::client(crate::http::Purpose::Registry).map_err(|e| EngineError::Io(e.to_string()))
}

impl Registry {
    /// Reads `image` from its registry's mirrors first, when it has any, then from the registry.
    pub fn new(image: ImageRef) -> EngineResult<Self> {
        // A registry-wide read (its catalog) is about the registry itself, not what mirrors hold.
        let mirrors = if image.repository.is_empty() { Vec::new() } else { mirrors::for_upstream(&image.registry) };
        Self::with_mirrors(image, mirrors)
    }

    /// Reads `image` from `mirrors` in order, then from its registry.
    pub(crate) fn with_mirrors(image: ImageRef, mirrors: Vec<Mirror>) -> EngineResult<Self> {
        let mirror_http =
            if mirrors.is_empty() { None } else { Some(crate::http::client(crate::http::Purpose::Mirror).map_err(|e| EngineError::Io(e.to_string()))?) };
        let mut registry = Self {
            http: client()?,
            image,
            token: None,
            basic: None,
            credentials: None,
            credentials_tried: false,
            challenge: None,
            mirrors: mirrors.into(),
            mirror_http,
            fallback: true,
        };
        registry.token = registry.kept_token();
        Ok(registry)
    }

    /// Reads `image` from `mirror` alone, never from its registry, to check the mirror.
    pub(crate) fn mirror_only(image: ImageRef, mirror: Mirror) -> EngineResult<Self> {
        let mut registry = Self::with_mirrors(image, vec![mirror])?;
        registry.fallback = false;
        Ok(registry)
    }

    pub fn image(&self) -> &ImageRef {
        &self.image
    }

    /// The mirror that answered the last request, when one did rather than the registry.
    #[cfg(test)]
    pub fn via(&self) -> Option<&Mirror> {
        self.mirrors.front()
    }

    /// Who answered the last request, and where the repository sits there: a mirror's host, with
    /// its namespace in front of the repository, or the registry's own API host. Links in an
    /// answer, such as the next page's, name these.
    pub(crate) fn answering(&self) -> (String, String) {
        match self.mirrors.front() {
            Some(m) => (m.host.clone(), m.namespace.as_deref().map_or_else(|| self.image.repository.clone(), |n| format!("{n}/{}", self.image.repository))),
            None => (self.image.api.clone(), self.image.repository.clone()),
        }
    }

    fn http(&self) -> &reqwest::Client {
        match (self.mirrors.front(), &self.mirror_http) {
            (Some(_), Some(client)) => client,
            _ => &self.http,
        }
    }

    /// Who's being asked now: the mirror's host, or the registry as people name it.
    fn asked(&self) -> &str {
        self.mirrors.front().map_or(self.image.registry.as_str(), |m| m.host.as_str())
    }

    fn token_key(&self) -> String {
        match self.mirrors.front() {
            Some(m) => format!("{}/{}", m.location(), self.image.repository),
            None => format!("{}/{}", self.image.api, self.image.repository),
        }
    }

    fn kept_token(&self) -> Option<String> {
        let key = self.token_key();
        TOKENS.lock_safe().as_ref().and_then(|t| t.get(&key)).filter(|(at, _)| at.elapsed() < TOKEN_TTL).map(|(_, t)| t.clone())
    }

    /// Leaves the mirror being asked for the next one, or the registry, with a sign-in of its own.
    fn next_mirror(&mut self) {
        self.mirrors.pop_front();
        self.basic = None;
        self.credentials = None;
        self.credentials_tried = false;
        self.challenge = None;
        self.token = self.kept_token();
    }

    async fn send(&self, method: Method, url: &str, accept: Option<&str>) -> EngineResult<reqwest::Response> {
        let mut request = self.http().request(method, url);
        if let Some(accept) = accept {
            request = request.header(header::ACCEPT, accept);
        }
        request = match (&self.token, &self.basic) {
            (Some(token), _) => request.bearer_auth(token),
            (None, Some((user, pass))) => request.basic_auth(user, Some(pass)),
            _ => request,
        };
        request.send_timed().await.map_err(|e| unreachable(self.asked(), e))
    }

    /// GETs a path under the repository, signing in as the registry asks: anonymously first,
    /// then with a saved sign-in when that isn't enough.
    async fn get(&mut self, path: &str, accept: Option<&str>) -> EngineResult<reqwest::Response> {
        self.request(Method::GET, path, accept).await
    }

    /// Like `get`, with any method (HEAD reads a manifest's digest without counting as a pull).
    /// Each of the registry's mirrors is asked first, in order; the registry answers when none
    /// has it. When the registry can't be reached, a mirror's answer (such as "not found") stands.
    pub(crate) async fn request(&mut self, method: Method, path: &str, accept: Option<&str>) -> EngineResult<reqwest::Response> {
        if !self.fallback {
            return self.attempt(method, path, accept).await;
        }
        let mut answer = None;
        while let Some(mirror) = self.mirrors.front().cloned() {
            match self.attempt(method.clone(), path, accept).await {
                Ok(response) if response.status().is_success() => {
                    mirrors::served(&mirror);
                    return Ok(response);
                }
                Ok(response) => {
                    mirrors::passed(&mirror, response.status());
                    answer = Some(response);
                }
                Err(e) => mirrors::unreachable(&mirror, &e.to_string()),
            }
            self.next_mirror();
        }
        match (self.attempt(method, path, accept).await, answer) {
            (Err(_), Some(answer)) => Ok(answer),
            (result, _) => result,
        }
    }

    /// One request to whoever is being asked now, with its sign-in dance.
    async fn attempt(&mut self, method: Method, path: &str, accept: Option<&str>) -> EngineResult<reqwest::Response> {
        let url = match self.mirrors.front() {
            Some(mirror) => mirror.api(&self.image.repository, path),
            None => {
                // A registry on this computer speaks plain HTTP, as the engines assume.
                let scheme = if crate::engine::parse::is_loopback_registry(&self.image.api) { "http" } else { "https" };
                // No repository means a registry-wide path, like `_catalog`.
                if self.image.repository.is_empty() {
                    format!("{scheme}://{}/v2/{path}", self.image.api)
                } else {
                    format!("{scheme}://{}/v2/{}/{path}", self.image.api, self.image.repository)
                }
            }
        };
        let mut response = self.send(method.clone(), &url, accept).await?;
        let mut attempts = 0;
        while matches!(response.status(), StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) && attempts < 2 {
            attempts += 1;
            if let Some(c) = response.headers().get(header::WWW_AUTHENTICATE).and_then(|h| h.to_str().ok()) {
                self.challenge = Some(c.to_string());
            }
            let with_credentials = attempts == 2 || response.status() == StatusCode::FORBIDDEN || self.credentials.is_some();
            if with_credentials && self.credentials.is_none() && !self.credentials_tried {
                self.credentials_tried = true;
                // A mirror has sign-ins of its own, under its host.
                let server = self.mirrors.front().map_or_else(|| self.image.registry.clone(), |m| m.host.clone());
                self.credentials = credentials(&server).await;
            }
            if with_credentials && self.credentials.is_none() {
                break;
            }
            let answer = if with_credentials { self.credentials.clone() } else { None };
            if !self.authenticate(answer).await? {
                continue;
            }
            response = self.send(method.clone(), &url, accept).await?;
        }
        Ok(response)
    }

    /// Answers the last challenge. Returns false when there's nothing to answer it with.
    async fn authenticate(&mut self, credentials: Option<Credentials>) -> EngineResult<bool> {
        let Some(challenge) = self.challenge.clone() else { return Ok(false) };
        if challenge.trim_start().to_ascii_lowercase().starts_with("basic") {
            self.token = None;
            self.basic = credentials;
            return Ok(self.basic.is_some());
        }
        let Some(url) = crate::hub::token_url(&challenge) else { return Ok(false) };
        let mut request = self.http().get(&url);
        if let Some((user, pass)) = &credentials {
            request = request.basic_auth(user, Some(pass));
        }
        let reply = request.send_timed().await.map_err(|e| unreachable(self.asked(), e))?;
        if !reply.status().is_success() {
            return Ok(false);
        }
        let asked = self.asked().to_string();
        let token: Token =
            serde_json::from_slice(&read_capped(reply, MAX_TOKEN).await.map_err(|e| unreachable(&asked, e))?).map_err(|e| unreachable(&asked, e))?;
        self.token = token.token.or(token.access_token);
        self.basic = None;
        if let Some(token) = &self.token {
            let key = self.token_key();
            let mut tokens = TOKENS.lock_safe();
            let tokens = tokens.get_or_insert_with(HashMap::new);
            tokens.retain(|_, (at, _)| at.elapsed() < TOKEN_TTL);
            tokens.insert(key, (Instant::now(), token.clone()));
        }
        Ok(self.token.is_some())
    }

    fn denied(&self) -> EngineError {
        let what = if self.image.repository.is_empty() { "its repositories" } else { &self.image.repository };
        EngineError::InvalidInput(format!(
            "{} wouldn't share {what} without a sign-in. Sign in to it from Explore or Settings, or with `docker login`.",
            self.image.registry
        ))
    }

    pub(crate) fn check(&self, status: StatusCode, what: &str) -> EngineResult<()> {
        match status {
            s if s.is_success() => Ok(()),
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => Err(self.denied()),
            StatusCode::NOT_FOUND => Err(EngineError::InvalidInput(format!("{} has no {what} for {}.", self.image.registry, self.image.repository))),
            StatusCode::TOO_MANY_REQUESTS => Err(EngineError::Command { message: format!("{} is limiting requests right now. Try again in a few minutes.", self.image.registry), detail: None }),
            s => Err(EngineError::Command { message: format!("{} couldn't send the {what} ({s}).", self.image.registry), detail: None }),
        }
    }

    /// A manifest or index by tag or digest, with its digest.
    pub async fn manifest(&mut self, reference: &str) -> EngineResult<(Manifest, String)> {
        let response = self.get(&format!("manifests/{reference}"), Some(ACCEPT_MANIFESTS)).await?;
        let what = if reference.starts_with("sha256:") { "manifest".to_string() } else { format!("tag {reference}") };
        self.check(response.status(), &what)?;
        let bytes = read_capped(response, MAX_MANIFEST).await.map_err(|e| unreachable(&self.image.registry, e))?;
        let digest = sha256(&bytes);
        if reference.starts_with("sha256:") && digest != reference {
            return Err(EngineError::Command { message: format!("{} sent a manifest that doesn't match its digest.", self.image.registry), detail: None });
        }
        let manifest: Manifest = serde_json::from_slice(&bytes).map_err(|e| EngineError::Command { message: "The registry's manifest couldn't be read.".into(), detail: Some(e.to_string()) })?;
        Ok((manifest, digest))
    }

    /// A small blob (a config), checked against its digest.
    pub async fn small_blob(&mut self, digest: &str) -> EngineResult<Vec<u8>> {
        digest_hex(digest)?;
        let response = self.get(&format!("blobs/{digest}"), None).await?;
        self.check(response.status(), "config")?;
        let bytes = read_capped(response, MAX_CONFIG).await.map_err(|e| unreachable(&self.image.registry, e))?;
        if sha256(&bytes) != digest {
            return Err(EngineError::Command { message: format!("{} sent a config that doesn't match its digest.", self.image.registry), detail: None });
        }
        Ok(bytes)
    }

    /// Streams a layer blob to `out`, never past its declared size, and checks its digest.
    pub async fn download(&mut self, digest: &str, size: u64, out: &mut impl Write, cancel: &CancellationToken, mut progress: impl FnMut(u64)) -> EngineResult<()> {
        digest_hex(digest)?;
        let mut response = self.get(&format!("blobs/{digest}"), None).await?;
        self.check(response.status(), "layer")?;
        if response.content_length().is_some_and(|n| n > size) {
            return Err(EngineError::Command { message: format!("{} sent a layer larger than its manifest says.", self.image.registry), detail: None });
        }
        let mut hasher = Sha256::new();
        let mut received = 0u64;
        loop {
            let chunk = tokio::select! {
                _ = cancel.cancelled() => return Err(EngineError::Cancelled),
                chunk = response.chunk() => chunk.map_err(|e| unreachable(&self.image.registry, e))?,
            };
            let Some(chunk) = chunk else { break };
            received += chunk.len() as u64;
            if received > size {
                return Err(EngineError::Command { message: format!("{} sent a layer larger than its manifest says.", self.image.registry), detail: None });
            }
            hasher.update(&chunk);
            out.write_all(&chunk)?;
            progress(received);
        }
        if received != size || format!("sha256:{}", hex(hasher.finalize().as_slice())) != digest {
            return Err(EngineError::Command { message: format!("The layer from {} didn't match its digest, so Quayside discarded it.", self.image.registry), detail: None });
        }
        Ok(())
    }
}

/// A layer as the registry lists it, with its uncompressed identity from the config.
#[derive(Debug, Clone)]
pub struct RemoteLayer {
    pub blob: String,
    pub diff_id: String,
    pub size: u64,
    pub media_type: String,
}

pub struct Resolved {
    pub digest: String,
    pub platform: Option<String>,
    pub platforms: Vec<String>,
    pub config: ImageConfig,
    pub layers: Vec<RemoteLayer>,
}

/// Finds a reference's image for one platform: its manifest, config and layer list.
pub async fn resolve(input: &str, platform: Option<&str>) -> EngineResult<Resolved> {
    let mut registry = Registry::new(parse_reference(input)?)?;
    let reference = registry.image().reference.clone();
    let (mut manifest, mut digest) = registry.manifest(&reference).await?;
    let mut platforms = Vec::new();
    let mut chosen = None;
    if let Some(list) = manifest.manifests.take() {
        let label = |d: &super::archive::Descriptor| d.platform.as_ref().map(Platform::label).unwrap_or_default();
        platforms = list.iter().filter(|d| d.platform.as_ref().is_some_and(|p| p.os != "unknown")).map(label).collect();
        let pick = choose_platform(&list, platform).ok_or_else(|| EngineError::InvalidInput("This image lists no platforms Quayside can read.".into()))?;
        chosen = Some(label(pick)).filter(|l| !l.is_empty());
        (manifest, digest) = registry.manifest(&pick.digest.clone()).await?;
    }
    let config = manifest.config.ok_or_else(|| EngineError::Unsupported("This image uses an old manifest format (schema 1) that Quayside can't read.".into()))?;
    let config: ImageConfig = serde_json::from_slice(&registry.small_blob(&config.digest).await?)
        .map_err(|e| EngineError::Command { message: "The image's config couldn't be read.".into(), detail: Some(e.to_string()) })?;
    let blobs = manifest.layers.unwrap_or_default();
    if blobs.len() != config.rootfs.diff_ids.len() {
        return Err(EngineError::Command { message: "The image's manifest and config disagree about its layers.".into(), detail: None });
    }
    let layers = blobs
        .into_iter()
        .zip(&config.rootfs.diff_ids)
        .map(|(b, diff_id)| RemoteLayer { blob: b.digest, diff_id: diff_id.clone(), size: b.size, media_type: b.media_type })
        .collect();
    Ok(Resolved { digest, platform: chosen.or_else(|| config.platform()), platforms, config, layers })
}

// ───────────── Saved sign-ins ─────────────

fn docker_config_path() -> Option<PathBuf> {
    let dir = std::env::var_os("DOCKER_CONFIG").map(PathBuf::from).or_else(|| std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(|h| PathBuf::from(h).join(".docker")))?;
    Some(dir.join("config.json"))
}

/// The key Docker files a registry's sign-in under.
fn config_key(registry: &str) -> String {
    if registry == "docker.io" { "https://index.docker.io/v1/".to_string() } else { registry.to_string() }
}

pub fn decode_base64(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in text.trim().bytes().filter(|c| *c != b'=') {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return None,
        } as u32;
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

/// A sign-in written inline in Docker's config (`auths.<registry>.auth`), or the name of the
/// credential helper that holds it.
pub fn from_docker_config(config: &str, registry: &str) -> (Option<Credentials>, Option<String>) {
    let value: serde_json::Value = serde_json::from_str(config).unwrap_or_default();
    let inline = value.get("auths").and_then(|a| a.as_object()).and_then(|auths| {
        auths.iter().find(|(k, _)| normalize_server(k).is_ok_and(|s| s == registry)).and_then(|(_, v)| v.get("auth")?.as_str().map(str::to_string))
    });
    let inline = inline.and_then(|a| decode_base64(&a)).and_then(|b| String::from_utf8(b).ok()).and_then(|s| s.split_once(':').map(|(u, p)| (u.to_string(), p.to_string())));
    let helper = value
        .get("credHelpers")
        .and_then(|h| h.as_object())
        .and_then(|h| h.iter().find(|(k, _)| normalize_server(k).is_ok_and(|s| s == registry)).and_then(|(_, v)| v.as_str().map(str::to_string)))
        .or_else(|| value.get("credsStore").and_then(|s| s.as_str()).map(str::to_string))
        .filter(|h| !h.is_empty() && h.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'));
    (inline.filter(|(u, p)| !u.is_empty() && !p.is_empty()), helper)
}

#[derive(Deserialize)]
struct HelperReply {
    #[serde(rename = "Username")]
    username: String,
    #[serde(rename = "Secret")]
    secret: String,
}

async fn from_helper(helper: &str, registry: &str) -> Option<Credentials> {
    let exe = cli::find_executable(&format!("docker-credential-{helper}"), &[])?;
    let args = vec!["get".to_string()];
    let child = cli::command(&exe, &args).stdin(Stdio::piped()).spawn().ok()?;
    let output = cli::finish(child, Duration::from_secs(10), Some(config_key(registry).as_bytes())).await.ok()?;
    if !output.status.success() {
        return None;
    }
    let reply: HelperReply = serde_json::from_slice(&output.stdout).ok()?;
    (!reply.secret.is_empty()).then_some((reply.username, reply.secret))
}

/// Provider CLI tokens by registry, so a page of reads runs `az` or `gcloud` once. Failures are
/// remembered briefly too, so a signed-out CLI isn't asked again for every tag.
type CliCache = HashMap<String, (Instant, Option<Credentials>)>;
static CLI_CREDENTIALS: Mutex<Option<CliCache>> = Mutex::new(None);
const CLI_CREDENTIALS_TTL: Duration = Duration::from_secs(20 * 60);
const CLI_FAILURE_TTL: Duration = Duration::from_secs(60);

/// Drops a remembered CLI token or failure, so reads right after a sign-in ask the CLI again.
pub fn forget_cli_credentials(registry: &str) {
    if let Some(cache) = CLI_CREDENTIALS.lock_safe().as_mut() {
        cache.remove(registry);
    }
}

async fn from_cli(registry: &str) -> Option<Credentials> {
    crate::engine::registry::sign_in_cli(registry)?;
    let cached = CLI_CREDENTIALS.lock_safe().as_ref().and_then(|c| c.get(registry).cloned());
    if let Some((at, found)) = cached
        && at.elapsed() < if found.is_some() { CLI_CREDENTIALS_TTL } else { CLI_FAILURE_TTL }
    {
        return found;
    }
    let found = crate::engine::registry::cli_credentials(registry).await.ok().map(|(_, user, secret)| (user, secret));
    CLI_CREDENTIALS.lock_safe().get_or_insert_with(HashMap::new).insert(registry.to_string(), (Instant::now(), found.clone()));
    found
}

/// Repositories a registry lists at `/v2/_catalog`, read with the same sign-ins as everything
/// else. Docker Hub, GHCR and ECR don't offer this; most private registries (ACR, Artifact
/// Registry, Harbor, a local `registry:2`) do.
pub async fn catalog(server: &str) -> EngineResult<Vec<String>> {
    const MAX_CATALOG: u64 = 8 << 20;
    let server = normalize_server(server)?;
    let api = if server == "docker.io" { "registry-1.docker.io".to_string() } else { server.clone() };
    let mut registry = Registry::new(ImageRef { registry: server.clone(), api, repository: String::new(), reference: "latest".into() })?;
    let response = registry.request(Method::GET, "_catalog?n=1000", None).await?;
    if matches!(response.status(), StatusCode::NOT_FOUND | StatusCode::METHOD_NOT_ALLOWED | StatusCode::NOT_IMPLEMENTED) {
        return Err(EngineError::Unsupported(format!("{server} doesn't list its repositories. Open one by name instead.")));
    }
    registry.check(response.status(), "repository list")?;
    #[derive(Deserialize)]
    struct Catalog {
        #[serde(default)]
        repositories: Option<Vec<String>>,
    }
    let bytes = read_capped(response, MAX_CATALOG).await.map_err(|e| unreachable(&server, e))?;
    let list = serde_json::from_slice::<Catalog>(&bytes).ok().and_then(|c| c.repositories).unwrap_or_default();
    Ok(list.into_iter().filter(|r| !r.is_empty() && r.chars().all(|c| c.is_ascii_alphanumeric() || "._-/".contains(c))).collect())
}

/// Looks for a saved sign-in: Docker's config and credential helpers, then the provider CLI
/// (`gh`, `az`, `aws`, `gcloud`) for registries that have one. Nothing is stored by Quayside.
pub(crate) async fn credentials(registry: &str) -> Option<Credentials> {
    if let Some(config) = docker_config_path().and_then(|p| std::fs::read_to_string(p).ok()) {
        let (inline, helper) = from_docker_config(&config, registry);
        if inline.is_some() {
            return inline;
        }
        if let Some(found) = match helper {
            Some(h) => from_helper(&h, registry).await,
            None => None,
        } {
            return Some(found);
        }
    }
    if registry == "ghcr.io" {
        return crate::hub::github_token().await.map(|t| ("quayside".to_string(), t));
    }
    from_cli(registry).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn references_resolve_to_registry_repository_and_tag() {
        let r = parse_reference("nginx").unwrap();
        assert_eq!((r.registry.as_str(), r.api.as_str(), r.repository.as_str(), r.reference.as_str()), ("docker.io", "registry-1.docker.io", "library/nginx", "latest"));
        let r = parse_reference("ghcr.io/ievangelist/profanity-filter-api:latest").unwrap();
        assert_eq!((r.api.as_str(), r.repository.as_str()), ("ghcr.io", "ievangelist/profanity-filter-api"));
        let r = parse_reference("localhost:5000/app:1.0").unwrap();
        assert_eq!((r.api.as_str(), r.repository.as_str(), r.reference.as_str()), ("localhost:5000", "app", "1.0"));
        let digest = format!("sha256:{}", "a".repeat(64));
        assert_eq!(parse_reference(&format!("mcr.microsoft.com/dotnet/aspnet@{digest}")).unwrap().reference, digest);
        for bad in ["", "Nginx", "a/../b", "nginx:", "nginx@sha256:abc", "-x", "a b", "nginx:-bad"] {
            assert!(parse_reference(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_mirror_that_answers_is_where_its_links_point() {
        let nginx = parse_reference("nginx").unwrap();
        let harbor = crate::engine::mirrors::parse_mirror("https://harbor.contoso.com/dockerhub-proxy").unwrap();
        let mirrored = Registry::with_mirrors(nginx.clone(), vec![harbor]).unwrap();
        assert_eq!(mirrored.answering(), ("harbor.contoso.com".into(), "dockerhub-proxy/library/nginx".into()));
        let (api, repository) = mirrored.answering();
        let link = "<https://harbor.contoso.com/v2/dockerhub-proxy/library/nginx/referrers/sha256:abc?last=x>; rel=\"next\"";
        assert_eq!(crate::layers::oci::next_page(link, &api, &repository).as_deref(), Some("referrers/sha256:abc?last=x"), "the second page is read");
        assert_eq!(Registry::with_mirrors(nginx, Vec::new()).unwrap().answering(), ("registry-1.docker.io".into(), "library/nginx".into()));
    }

    #[test]
    fn docker_config_sign_ins_are_found_inline_or_by_helper() {
        let config = r#"{"auths":{"https://index.docker.io/v1/":{"auth":"dXNlcjpzM2NyZXQ="},"ghcr.io":{}},"credsStore":"wincred","credHelpers":{"myacr.azurecr.io":"acr-env"}}"#;
        assert_eq!(from_docker_config(config, "docker.io"), (Some(("user".into(), "s3cret".into())), Some("wincred".into())));
        assert_eq!(from_docker_config(config, "ghcr.io"), (None, Some("wincred".into())));
        assert_eq!(from_docker_config(config, "myacr.azurecr.io").1.as_deref(), Some("acr-env"));
        assert_eq!(from_docker_config(r#"{"credsStore":"../evil"}"#, "x.io").1, None);
        assert_eq!(decode_base64("aGk=").unwrap(), b"hi");
        assert!(decode_base64("a*b").is_none());
    }

    /// Reads public images from Docker Hub and GHCR without pulling them.
    #[tokio::test]
    #[ignore = "requires internet access"]
    async fn live_registries_resolve_and_serve_layers() {
        let resolved = resolve("alpine:3.20", Some("linux/arm64/v8")).await.unwrap();
        assert_eq!(resolved.platform.as_deref(), Some("linux/arm64/v8"));
        assert!(resolved.platforms.iter().any(|p| p == "linux/amd64"));
        let layer = &resolved.layers[0];
        let mut registry = Registry::new(parse_reference("alpine:3.20").unwrap()).unwrap();
        let mut blob = Vec::new();
        registry.download(&layer.blob, layer.size, &mut blob, &CancellationToken::new(), |_| {}).await.unwrap();
        let indexed = crate::layers::index::index_layer(&blob[..], crate::layers::index::sniff(&blob).unwrap(), &mut std::io::sink(), |_| {}).unwrap();
        assert_eq!(indexed.diff_id, layer.diff_id, "the uncompressed layer matches the config");
        assert!(indexed.index.find("etc/alpine-release").is_some());
        let ghcr = resolve("ghcr.io/ievangelist/profanity-filter-api:latest", None).await.unwrap();
        assert!(!ghcr.layers.is_empty());
        let mcr = resolve("mcr.microsoft.com/aspire/dashboard:latest", None).await.unwrap();
        assert!(!mcr.layers.is_empty());
        eprintln!("alpine {} layers, ghcr {} layers on {:?}", resolved.layers.len(), ghcr.layers.len(), ghcr.platform);
    }
}
