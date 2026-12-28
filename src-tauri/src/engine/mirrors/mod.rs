//! Registry mirrors (docs/specs/w1-registry-mirrors.md): for a registry such as Docker Hub, an
//! ordered list of other registries that serve its images, such as a company's Harbor or
//! Artifactory, or Google's `mirror.gcr.io`.
//!
//! - Quayside's own registry reads (Explore, layers, update checks) go through
//!   `layers::remote::Registry`, which asks [`for_upstream`] for a registry's mirrors and tries each
//!   in order before the registry itself. A mirror that can't be reached is skipped for ten
//!   minutes, so a mirror that's down costs one failed connection rather than one per read.
//! - `engines` writes the mirrors into the engines Quayside runs on Apply (Docker Engine's
//!   `daemon.json` in a WSL distro, a `registries.conf.d` drop-in for Podman) and reads them
//!   from the rest.
//! - `probe` is Settings' Test and the health each mirror shows, kept for ten minutes.
//!
//! The list is `mirrors.json` in the data folder. A policy's `registries.mirrors` sets it: the
//! registries a locked policy names can't be changed here, and an unlocked one is where Quayside
//! starts until someone saves their own.

pub mod commands;
pub mod engines;
#[cfg(test)]
mod live;
pub mod probe;

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Mutex, RwLock},
    time::{Duration, Instant},
};

use reqwest::Url;
use serde::{Deserialize, Serialize};

use crate::locks::{LockExt, RwLockExt};

/// How long a mirror that couldn't be reached is skipped, and how long a check's answer is kept.
pub const HEALTH_TTL: Duration = Duration::from_secs(10 * 60);
/// The most registries the list holds, and mirrors for each.
pub const MAX_REGISTRIES: usize = 32;
pub const MAX_MIRRORS: usize = 8;
const MAX_URL: usize = 512;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Scheme {
    Https,
    Http,
}

impl Scheme {
    pub fn as_str(self) -> &'static str {
        match self {
            Scheme::Https => "https",
            Scheme::Http => "http",
        }
    }
}

/// One mirror.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Mirror {
    /// As saved and shown: `https://mirror.gcr.io`, `http://10.0.0.5:5000`,
    /// `https://harbor.contoso.com/dockerhub-proxy`.
    pub url: String,
    pub scheme: Scheme,
    /// `host` or `host:port`, lower case.
    pub host: String,
    /// Where the registry's repositories sit inside the mirror, as Harbor's proxy projects and
    /// Artifactory's remote repositories have them: `dockerhub-proxy`.
    pub namespace: Option<String>,
}

impl Mirror {
    /// The API address of `path` under `repository`: `https://host/v2/<namespace>/<repository>/<path>`.
    pub fn api(&self, repository: &str, path: &str) -> String {
        let namespace = self.namespace.as_deref().map(|n| format!("{n}/")).unwrap_or_default();
        format!("{}://{}/v2/{namespace}{repository}/{path}", self.scheme.as_str(), self.host)
    }

    /// The registry API's root, `https://host/v2/`.
    pub fn root(&self) -> String {
        format!("{}://{}/v2/", self.scheme.as_str(), self.host)
    }

    /// Where the mirror keeps an upstream's repositories, as Podman's `registries.conf` names it:
    /// `host[:port][/namespace]`.
    pub fn location(&self) -> String {
        match &self.namespace {
            Some(n) => format!("{}/{n}", self.host),
            None => self.host.clone(),
        }
    }

    pub fn loopback(&self) -> bool {
        crate::engine::parse::is_loopback_registry(&self.host)
    }
}

fn component(part: &str) -> bool {
    !part.is_empty()
        && part.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "._-".contains(c))
        && part.starts_with(|c: char| c.is_ascii_alphanumeric())
        && part.ends_with(|c: char| c.is_ascii_alphanumeric())
}

/// Reads a mirror as people type it: `mirror.gcr.io`, `https://mirror.gcr.io/`,
/// `http://10.0.0.5:5000` or `https://harbor.contoso.com/dockerhub-proxy`. Without a scheme it's
/// HTTPS, or HTTP for an address on this computer, as the engines assume.
pub fn parse_mirror(input: &str) -> Result<Mirror, String> {
    let text = input.trim();
    if text.is_empty() {
        return Err("Enter the mirror's address, such as https://mirror.gcr.io.".into());
    }
    if text.len() > MAX_URL {
        return Err("That address is too long.".into());
    }
    let with_scheme = if text.contains("://") {
        text.to_string()
    } else {
        let host = text.split('/').next().unwrap_or_default();
        format!("{}://{text}", if crate::engine::parse::is_loopback_registry(host) { "http" } else { "https" })
    };
    let url = Url::parse(&with_scheme).map_err(|_| "That isn't an address. Use one like https://mirror.gcr.io.".to_string())?;
    let scheme = match url.scheme() {
        "https" => Scheme::Https,
        "http" => Scheme::Http,
        other => return Err(format!("{other}:// isn't a registry address. Use https://, or http:// for a mirror without TLS.")),
    };
    let host = url.host_str().filter(|h| !h.is_empty()).ok_or_else(|| "That address has no host name.".to_string())?;
    if !url.username().is_empty() || url.password().is_some() {
        return Err(format!("A mirror's address can't hold a sign-in, since engines refuse one there. Sign in to {host} in Settings > Registries instead."));
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err(format!("The address for {host} has a query. A mirror is a host and, for some, a path."));
    }
    if !host.chars().all(|c| c.is_ascii_alphanumeric() || ".-:[]".contains(c)) {
        return Err(format!("{host} isn't a host name a registry can have."));
    }
    let host = match url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_string(),
    };
    let path = url.path().trim_matches('/');
    let namespace = if path.is_empty() {
        None
    } else if path == "v2" || path.starts_with("v2/") {
        return Err("Leave /v2 off the address: Quayside and the engines add it.".into());
    } else if path.len() > 255 || !path.split('/').all(component) {
        return Err(format!("{path} isn't a path a registry serves. Use lower-case letters and digits, with . _ or - between them."));
    } else {
        Some(path.to_string())
    };
    let shown = format!("{}://{host}{}", scheme.as_str(), namespace.as_deref().map(|n| format!("/{n}")).unwrap_or_default());
    Ok(Mirror { url: shown, scheme, host, namespace })
}

/// Reads the registry a list of mirrors stands in for: `docker.io`, `ghcr.io`, `quay.io:443`.
pub fn parse_upstream(input: &str) -> Result<String, String> {
    let text = input.trim();
    let bare = text.trim_start_matches("https://").trim_start_matches("http://").trim_end_matches('/');
    if bare.is_empty() {
        return Err("Enter the registry the mirrors stand in for, such as docker.io.".into());
    }
    let host = bare.split('/').next().unwrap_or_default();
    let server = crate::engine::registry::normalize_server(host).map_err(|_| format!("{text} isn't a registry. Use one such as docker.io or ghcr.io."))?;
    // Docker Hub's own names (index.docker.io/v1/) carry a path that isn't a namespace.
    if bare.contains('/') && server != crate::engine::registry::DOCKER_HUB {
        return Err(format!("Mirrors stand in for a whole registry, so enter just its host, {server}."));
    }
    Ok(server)
}

/// What people call a registry.
pub fn label(upstream: &str) -> String {
    match upstream {
        "docker.io" => "Docker Hub",
        "ghcr.io" => "GitHub Container Registry",
        "quay.io" => "Quay",
        "mcr.microsoft.com" => "Microsoft Artifact Registry",
        "gcr.io" => "Google Container Registry",
        "registry.k8s.io" => "Kubernetes registry",
        "public.ecr.aws" => "Amazon ECR Public",
        other => other,
    }
    .to_string()
}

// ───────────── The list ─────────────

/// What `mirrors.json` holds.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Saved {
    pub registries: Vec<SavedRegistry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedRegistry {
    pub upstream: String,
    #[serde(default)]
    pub mirrors: Vec<String>,
}

pub fn path(data_dir: &Path) -> PathBuf {
    data_dir.join("mirrors.json")
}

/// A mirror that is the registry it stands in for.
fn is_itself(mirror: &Mirror, upstream: &str) -> bool {
    mirror.host == upstream || (upstream == crate::engine::registry::DOCKER_HUB && mirror.host == "registry-1.docker.io")
}

impl Saved {
    pub fn load(data_dir: &Path) -> Option<Self> {
        crate::persist::load_json(&path(data_dir))
    }

    pub fn save(&self, data_dir: &Path) -> std::io::Result<()> {
        crate::persist::write_json(&path(data_dir), self)
    }

    /// Checked and tidied for saving: every registry and mirror parses, each registry appears once
    /// and each mirror once in it. A registry with no mirrors left is dropped.
    pub fn validated(&self) -> Result<Saved, String> {
        let mut out: Vec<SavedRegistry> = Vec::new();
        for entry in &self.registries {
            let upstream = parse_upstream(&entry.upstream)?;
            if out.iter().any(|r| r.upstream == upstream) {
                return Err(format!("{upstream} is in the list twice."));
            }
            let mut mirrors: Vec<String> = Vec::new();
            for text in &entry.mirrors {
                let mirror = parse_mirror(text)?;
                if is_itself(&mirror, &upstream) {
                    return Err(format!("{} is {upstream} itself, which Quayside asks after its mirrors anyway.", mirror.url));
                }
                if mirrors.contains(&mirror.url) {
                    return Err(format!("{} is already in {}'s list.", mirror.url, label(&upstream)));
                }
                mirrors.push(mirror.url);
            }
            if mirrors.len() > MAX_MIRRORS {
                return Err(format!("{upstream} has more than {MAX_MIRRORS} mirrors."));
            }
            if !mirrors.is_empty() {
                out.push(SavedRegistry { upstream, mirrors });
            }
        }
        if out.len() > MAX_REGISTRIES {
            return Err(format!("Quayside keeps mirrors for up to {MAX_REGISTRIES} registries."));
        }
        Ok(Saved { registries: out })
    }

    /// What can be read from a file written elsewhere: entries that don't parse are left out.
    /// Returns the tidy list and how many entries were left out.
    pub fn tidy(&self) -> (Saved, usize) {
        let mut out: Vec<SavedRegistry> = Vec::new();
        let mut dropped = 0;
        for entry in &self.registries {
            let Ok(upstream) = parse_upstream(&entry.upstream) else {
                dropped += 1;
                continue;
            };
            if out.iter().any(|r| r.upstream == upstream) || out.len() >= MAX_REGISTRIES {
                dropped += 1;
                continue;
            }
            let mut mirrors: Vec<String> = Vec::new();
            for text in &entry.mirrors {
                match parse_mirror(text) {
                    Ok(m) if !is_itself(&m, &upstream) && !mirrors.contains(&m.url) && mirrors.len() < MAX_MIRRORS => mirrors.push(m.url),
                    _ => dropped += 1,
                }
            }
            if !mirrors.is_empty() {
                out.push(SavedRegistry { upstream, mirrors });
            }
        }
        (Saved { registries: out }, dropped)
    }
}

/// One registry's mirrors as they apply now.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Upstream {
    pub upstream: String,
    /// "Docker Hub", or the host.
    pub label: String,
    pub mirrors: Vec<Mirror>,
    /// The organization's policy sets this registry's mirrors, so they can't change here.
    pub locked: bool,
    /// Where the policy sets them.
    pub source: Option<String>,
}

/// What a policy's `registries.mirrors` sets, already checked by `policy.rs`.
#[derive(Debug, Clone, PartialEq)]
pub struct Managed {
    pub registries: Vec<(String, Vec<Mirror>)>,
    pub locked: bool,
    pub source: String,
}

/// The mirrors a policy sets: `{ "docker.io": [...] }` locks them, and
/// `{ "value": { ... }, "locked": false }` is where Quayside starts.
pub fn managed(policy: &crate::policy::Policy) -> Option<Managed> {
    let (value, source) = policy.value("registries.mirrors")?;
    let locked = value.get("locked").and_then(serde_json::Value::as_bool).unwrap_or(true);
    let map = value.get("value")?.as_object()?;
    let mut registries: Vec<(String, Vec<Mirror>)> = map
        .iter()
        .filter_map(|(upstream, list)| {
            let upstream = parse_upstream(upstream).ok()?;
            let mirrors: Vec<Mirror> = list.as_array()?.iter().filter_map(|m| parse_mirror(m.as_str()?).ok()).collect();
            (!mirrors.is_empty()).then_some((upstream, mirrors))
        })
        .collect();
    registries.sort_by_key(|(upstream, _)| (upstream != crate::engine::registry::DOCKER_HUB, upstream.clone()));
    (!registries.is_empty()).then(|| Managed { registries, locked, source: source.to_string() })
}

/// The mirrors that apply: a locked policy's registries first, then the saved ones it doesn't
/// name. An unlocked policy's are used until something is saved.
pub fn merge(saved: Option<&Saved>, managed: Option<&Managed>) -> Vec<Upstream> {
    let parsed = |entry: &SavedRegistry| Upstream {
        upstream: entry.upstream.clone(),
        label: label(&entry.upstream),
        mirrors: entry.mirrors.iter().filter_map(|m| parse_mirror(m).ok()).collect(),
        locked: false,
        source: None,
    };
    let from_policy = |m: &Managed| -> Vec<Upstream> {
        m.registries
            .iter()
            .map(|(upstream, mirrors)| Upstream {
                upstream: upstream.clone(),
                label: label(upstream),
                mirrors: mirrors.clone(),
                locked: m.locked,
                source: m.locked.then(|| m.source.clone()),
            })
            .collect()
    };
    let mut out = match (managed, saved) {
        (Some(m), saved) if m.locked => {
            let mut list = from_policy(m);
            let named: Vec<String> = list.iter().map(|u| u.upstream.clone()).collect();
            list.extend(saved.into_iter().flat_map(|s| &s.registries).filter(|r| !named.contains(&r.upstream)).map(parsed));
            list
        }
        (Some(m), None) => from_policy(m),
        (_, Some(s)) => s.registries.iter().map(parsed).collect(),
        (None, None) => Vec::new(),
    };
    out.retain(|u| !u.mirrors.is_empty());
    out
}

/// The saved list: `None` until `init`, then `Some(None)` while nothing is saved.
static SAVED: RwLock<Option<Option<Saved>>> = RwLock::new(None);

/// Reads `mirrors.json` at startup, before anything reads a registry.
pub fn init(data_dir: &Path) {
    let saved = Saved::load(data_dir).map(|s| {
        let (tidy, dropped) = s.tidy();
        if dropped > 0 {
            crate::telemetry::warn(
                "registry mirrors",
                path(data_dir).display(),
                &format!(
                    "{dropped} saved {} couldn't be read, so Quayside left {} out.",
                    if dropped == 1 { "entry" } else { "entries" },
                    if dropped == 1 { "it" } else { "them" }
                ),
            );
        }
        tidy
    });
    *SAVED.write_safe() = Some(saved);
}

fn saved() -> Option<Saved> {
    SAVED.read_safe().clone().flatten()
}

/// Every registry's mirrors as they apply now.
pub fn effective() -> Vec<Upstream> {
    merge(saved().as_ref(), managed(&crate::policy::current()).as_ref())
}

/// The mirrors to try for `upstream`, in order, leaving out any that couldn't be reached in the
/// last ten minutes.
pub fn for_upstream(upstream: &str) -> Vec<Mirror> {
    effective().into_iter().find(|u| u.upstream == upstream).map(|u| u.mirrors.into_iter().filter(usable).collect()).unwrap_or_default()
}

/// Whether any mirrors are set for `upstream`, skipped or not.
pub fn has_mirrors(upstream: &str) -> bool {
    effective().iter().any(|u| u.upstream == upstream)
}

/// What `next` saves as under `managed`: the registries a locked policy sets have to come back as
/// they are, and stay out of the file, since the policy supplies them.
pub fn kept_for_saving(next: &Saved, managed: Option<&Managed>) -> Result<Saved, String> {
    let next = next.validated()?;
    let Some(m) = managed.filter(|m| m.locked) else { return Ok(next) };
    for (upstream, mirrors) in &m.registries {
        let urls: Vec<String> = mirrors.iter().map(|m| m.url.clone()).collect();
        match next.registries.iter().find(|r| &r.upstream == upstream) {
            Some(r) if r.mirrors == urls => {}
            _ => return Err(format!("Your organization sets the mirrors for {}, so they can't be changed here.", label(upstream))),
        }
    }
    Ok(Saved { registries: next.registries.into_iter().filter(|r| !m.registries.iter().any(|(u, _)| u == &r.upstream)).collect() })
}

/// Saves the list from Settings.
pub fn save(data_dir: &Path, next: &Saved) -> Result<Vec<Upstream>, String> {
    let kept = kept_for_saving(next, managed(&crate::policy::current()).as_ref())?;
    kept.save(data_dir).map_err(|e| format!("Couldn't save the mirrors: {e}"))?;
    *SAVED.write_safe() = Some(Some(kept));
    engines::forget_all();
    Ok(effective())
}

// ───────────── What reads find ─────────────

/// What Quayside's reads found at a mirror while it's been running.
#[derive(Debug, Clone, Default)]
struct Seen {
    skip_until: Option<Instant>,
    served: u64,
    passed: u64,
    last_served_ms: Option<u64>,
    problem: Option<(u64, String)>,
}

static SEEN: Mutex<Option<HashMap<String, Seen>>> = Mutex::new(None);

fn seen(mirror: &Mirror, change: impl FnOnce(&mut Seen)) {
    let mut all = SEEN.lock_safe();
    change(all.get_or_insert_with(HashMap::new).entry(mirror.url.clone()).or_default());
}

/// A mirror answered a read.
pub fn served(mirror: &Mirror) {
    let now = crate::engine::build::now_ms();
    seen(mirror, |s| {
        s.served += 1;
        s.last_served_ms = Some(now);
        s.skip_until = None;
    });
}

/// A mirror answered, but not with what was asked for, so the read went on to the next.
pub fn passed(mirror: &Mirror, status: reqwest::StatusCode) {
    let now = crate::engine::build::now_ms();
    seen(mirror, |s| {
        s.passed += 1;
        if status != reqwest::StatusCode::NOT_FOUND {
            s.problem = Some((now, format!("It answered {status}, so Quayside asked the next one.")));
        }
    });
}

/// A mirror couldn't be reached: reads skip it for the next ten minutes.
pub fn unreachable(mirror: &Mirror, why: &str) {
    let now = crate::engine::build::now_ms();
    seen(mirror, |s| {
        s.skip_until = Some(Instant::now() + HEALTH_TTL);
        s.problem = Some((now, why.to_string()));
    });
    crate::telemetry::event(
        crate::telemetry::Level::Info,
        "registry.mirror-skipped",
        format_args!("Skipping the mirror {} for ten minutes: {why}", mirror.host),
        &[("quayside.mirror", mirror.host.clone())],
    );
}

/// A check found the mirror reachable, or not.
pub fn checked(mirror: &Mirror, reachable: bool, why: &str) {
    if reachable {
        seen(mirror, |s| s.skip_until = None);
    } else {
        unreachable(mirror, why);
    }
}

/// Whether reads try the mirror now.
pub fn usable(mirror: &Mirror) -> bool {
    SEEN.lock_safe().as_ref().and_then(|all| all.get(&mirror.url)).and_then(|s| s.skip_until).is_none_or(|until| Instant::now() >= until)
}

/// What Quayside's reads found at one mirror, for Settings and agents.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Usage {
    /// Reads the mirror answered since Quayside started.
    pub served: u64,
    /// Reads it didn't have, which went on to the next mirror or the registry.
    pub passed: u64,
    pub last_served_ms: Option<u64>,
    /// The last thing that went wrong there, and when.
    pub problem: Option<String>,
    pub problem_ms: Option<u64>,
    /// Reads skip the mirror until then, after it couldn't be reached.
    pub skipped_until_ms: Option<u64>,
}

pub fn usage(mirror: &Mirror) -> Usage {
    let all = SEEN.lock_safe();
    let Some(s) = all.as_ref().and_then(|all| all.get(&mirror.url)) else { return Usage::default() };
    let now = crate::engine::build::now_ms();
    let skipped_until_ms = s.skip_until.and_then(|until| until.checked_duration_since(Instant::now())).map(|left| now + left.as_millis() as u64);
    Usage {
        served: s.served,
        passed: s.passed,
        last_served_ms: s.last_served_ms,
        problem: s.problem.as_ref().map(|(_, p)| p.clone()),
        problem_ms: s.problem.as_ref().map(|(at, _)| *at),
        skipped_until_ms,
    }
}

#[cfg(test)]
mod tests;
