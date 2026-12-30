//! Finding images to pull. Each public registry exposes discovery differently (the OCI spec has no
//! search), so every source is its own command and the UI queries them side by side:
//! Docker Hub's search API, Quay's v1 search, and Microsoft Artifact Registry's catalog, which is
//! cached and matched here. Tags work for any registry: Docker Hub, Quay and MCR through their own
//! APIs (with dates and sizes), anything else through the standard `tags/list`, signed in when the registry asks.

use std::{
    sync::Mutex,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};

use crate::{
    engine::error::{EngineError, EngineResult},
    http::{json_capped, text_capped},
    locks::LockExt,
    telemetry::TimedSend,
};

pub(crate) const HUB: &str = "https://hub.docker.com/v2";
const QUAY: &str = "https://quay.io";
const MCR: &str = "https://mcr.microsoft.com";
const MAX_RESULTS: usize = 25;
const MAX_TAGS: usize = 100;
/// Registry API pages are far smaller than this; anything bigger is a broken or hostile server.
const MAX_BODY: u64 = 8 << 20;
/// Microsoft's catalog lists every repository it hosts in one response.
const MAX_CATALOG: u64 = 32 << 20;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum SearchSource {
    Hub,
    Quay,
    Mcr,
}

impl SearchSource {
    fn label(self) -> &'static str {
        match self {
            Self::Hub => "Docker Hub",
            Self::Quay => "Quay",
            Self::Mcr => "Microsoft Artifact Registry",
        }
    }
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SearchHit {
    /// What to pull: `redis`, `bitnami/redis`, `quay.io/org/app`, `mcr.microsoft.com/dotnet/sdk`.
    pub name: String,
    pub description: String,
    pub stars: Option<u64>,
    pub pulls: Option<u64>,
    pub official: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct HubTag {
    pub name: String,
    pub updated: Option<String>,
    pub size_bytes: Option<u64>,
    pub platforms: Vec<String>,
    /// The Windows builds its Windows images are for, such as `10.0.20348.2655`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub os_versions: Vec<String>,
}

// ───────────── Docker Hub ─────────────

#[derive(Deserialize)]
struct SearchPage {
    #[serde(default)]
    results: Vec<SearchResult>,
}

#[derive(Deserialize)]
struct SearchResult {
    repo_name: String,
    #[serde(default)]
    short_description: Option<String>,
    #[serde(default)]
    star_count: u64,
    #[serde(default)]
    pull_count: u64,
    #[serde(default)]
    is_official: bool,
}

#[derive(Deserialize)]
struct TagsPage {
    #[serde(default)]
    results: Vec<TagResult>,
}

#[derive(Deserialize)]
struct TagResult {
    name: String,
    #[serde(default)]
    last_updated: Option<String>,
    #[serde(default)]
    full_size: Option<u64>,
    #[serde(default)]
    images: Vec<TagImage>,
}

#[derive(Deserialize)]
struct TagImage {
    #[serde(default)]
    os: Option<String>,
    #[serde(default)]
    architecture: Option<String>,
    #[serde(default)]
    variant: Option<String>,
    #[serde(default)]
    os_version: Option<String>,
}

pub fn repositories(page: &str) -> Vec<SearchHit> {
    serde_json::from_str::<SearchPage>(page)
        .map(|p| {
            p.results
                .into_iter()
                .map(|r| SearchHit {
                    name: r.repo_name.trim_start_matches("library/").to_string(),
                    description: r.short_description.unwrap_or_default().trim().to_string(),
                    stars: Some(r.star_count),
                    pulls: Some(r.pull_count),
                    official: r.is_official,
                })
                .collect()
        })
        .unwrap_or_default()
}

pub fn tags(page: &str) -> Vec<HubTag> {
    serde_json::from_str::<TagsPage>(page)
        .map(|p| {
            p.results
                .into_iter()
                .map(|t| {
                    let mut platforms: Vec<String> = t
                        .images
                        .iter()
                        .filter_map(|i| {
                            let (os, arch) = (i.os.as_deref()?, i.architecture.as_deref()?);
                            (os != "unknown").then(|| match i.variant.as_deref().filter(|v| !v.is_empty()) {
                                Some(v) => format!("{os}/{arch}/{v}"),
                                None => format!("{os}/{arch}"),
                            })
                        })
                        .collect();
                    platforms.sort();
                    platforms.dedup();
                    let mut os_versions: Vec<String> =
                        t.images.iter().filter(|i| i.os.as_deref() == Some("windows")).filter_map(|i| i.os_version.clone().filter(|v| !v.is_empty())).collect();
                    os_versions.sort();
                    os_versions.dedup();
                    HubTag { name: t.name, updated: t.last_updated, size_bytes: t.full_size, platforms, os_versions }
                })
                .collect()
        })
        .unwrap_or_default()
}

// ───────────── Quay ─────────────

#[derive(Deserialize)]
struct QuaySearch {
    #[serde(default)]
    results: Vec<QuayRepo>,
}

#[derive(Deserialize)]
struct QuayRepo {
    name: String,
    #[serde(default)]
    description: Option<String>,
}

#[derive(Deserialize)]
struct QuayTags {
    #[serde(default)]
    tags: Vec<QuayTag>,
}

#[derive(Deserialize)]
struct QuayTag {
    name: String,
    #[serde(default)]
    last_modified: Option<String>,
    #[serde(default)]
    size: Option<u64>,
}

pub fn quay_repositories(page: &str) -> Vec<SearchHit> {
    serde_json::from_str::<QuaySearch>(page)
        .map(|p| {
            p.results
                .into_iter()
                .map(|r| SearchHit {
                    name: format!("quay.io/{}", r.name),
                    description: first_line(r.description.as_deref().unwrap_or_default()),
                    stars: None,
                    pulls: None,
                    official: false,
                })
                .collect()
        })
        .unwrap_or_default()
}

pub fn quay_tags(page: &str) -> Vec<HubTag> {
    serde_json::from_str::<QuayTags>(page)
        .map(|p| {
            p.tags
                .into_iter()
                .map(|t| HubTag {
                    name: t.name,
                    // Quay dates are RFC 2822; the UI reads RFC 3339.
                    updated: t.last_modified
                        .and_then(|d| time::OffsetDateTime::parse(&d, &time::format_description::well_known::Rfc2822).ok())
                        .and_then(|d| d.format(time::macros::format_description!("[year]-[month]-[day]T[hour]:[minute]:[second][offset_hour sign:mandatory]:[offset_minute]")).ok()),
                    size_bytes: t.size,
                    platforms: Vec::new(),
                    os_versions: Vec::new(),
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Descriptions on Quay are often whole READMEs; keep the first line of prose, skipping HTML,
/// badges, rules and code fences.
fn first_line(text: &str) -> String {
    let skip = |l: &str| l.is_empty() || ["<", "![", "[![", "---", "```", "|"].iter().any(|p| l.starts_with(p));
    text.lines().map(|l| l.trim().trim_start_matches('#').trim()).find(|l| !skip(l)).unwrap_or_default().chars().take(200).collect()
}

// ───────────── Microsoft Artifact Registry ─────────────

#[derive(Deserialize)]
struct Catalog {
    #[serde(default)]
    repositories: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct McrTag {
    name: String,
    #[serde(default)]
    last_modified_date: Option<String>,
    #[serde(default)]
    manifest_type: Option<String>,
}

static MCR_CATALOG: Mutex<Option<(Instant, Vec<String>)>> = Mutex::new(None);
const CATALOG_TTL: Duration = Duration::from_secs(60 * 60);

/// Ranks catalog paths against the query: the product family (`dotnet/…`) first, then images named
/// for it (`azure-functions/dotnet`), then any segment, prefix and substring, preferring short,
/// product-like paths over samples, nightlies and tests.
pub fn match_catalog(catalog: &[String], query: &str) -> Vec<SearchHit> {
    let q = query.to_lowercase();
    let mut scored: Vec<(u8, usize, &String)> = catalog
        .iter()
        .filter_map(|path| {
            let lower = path.to_lowercase();
            let first = lower.split('/').next().unwrap_or(&lower);
            let last = lower.rsplit('/').next().unwrap_or(&lower);
            let rank = if lower == q {
                0
            } else if first == q {
                1
            } else if last == q {
                2
            } else if lower.split('/').any(|s| s == q) {
                3
            } else if lower.split('/').any(|s| s.starts_with(&q)) {
                4
            } else if lower.contains(&q) {
                5
            } else {
                return None;
            };
            let noisy = ["sample", "test", "nightly", "preview", "internal"].iter().any(|n| lower.contains(n));
            Some((rank + if noisy { 6 } else { 0 }, path.matches('/').count(), path))
        })
        .collect();
    scored.sort_by(|a, b| (a.0, a.1, a.2.len(), a.2).cmp(&(b.0, b.1, b.2.len(), b.2)));
    scored
        .into_iter()
        .take(MAX_RESULTS)
        .map(|(_, _, path)| SearchHit { name: format!("mcr.microsoft.com/{path}"), description: String::new(), stars: None, pulls: None, official: true })
        .collect()
}

async fn mcr_catalog() -> EngineResult<Vec<String>> {
    if let Some((at, list)) = MCR_CATALOG.lock_safe().as_ref() && at.elapsed() < CATALOG_TTL {
        return Ok(list.clone());
    }
    let source = SearchSource::Mcr;
    let response = client()?.get(format!("{MCR}/v2/_catalog")).send_timed().await.map_err(|e| offline(source, e))?;
    let body = text_capped(response.error_for_status().map_err(|e| offline(source, e))?, MAX_CATALOG).await.map_err(|e| offline(source, e))?;
    let list = serde_json::from_str::<Catalog>(&body).map(|c| c.repositories).unwrap_or_default();
    *MCR_CATALOG.lock_safe() = Some((Instant::now(), list.clone()));
    Ok(list)
}

pub fn mcr_tags(page: &str) -> Vec<HubTag> {
    let mut list: Vec<McrTag> = serde_json::from_str(page).unwrap_or_default();
    // MCR publishes a tag per architecture alongside the multi-platform one; the latter is what people pull.
    let multi = |t: &McrTag| t.manifest_type.as_deref().is_some_and(|m| m.contains("list") || m.contains("index"));
    if list.iter().any(multi) {
        list.retain(multi);
    }
    list.sort_by(|a, b| b.last_modified_date.cmp(&a.last_modified_date));
    let tags = list
        .into_iter()
        .map(|t| HubTag { name: t.name, updated: t.last_modified_date, size_bytes: None, platforms: Vec::new(), os_versions: Vec::new() })
        .collect();
    latest_first(tags).into_iter().take(MAX_TAGS).collect()
}

/// `latest` is what an untagged pull resolves to, so it always leads when it exists.
pub fn latest_first(mut tags: Vec<HubTag>) -> Vec<HubTag> {
    if let Some(at) = tags.iter().position(|t| t.name == "latest") {
        let latest = tags.remove(at);
        tags.insert(0, latest);
    }
    tags
}

/// Adds `latest` when a registry's first page didn't include it.
async fn with_latest(tags: Vec<HubTag>, lookup: impl std::future::Future<Output = Option<HubTag>>) -> Vec<HubTag> {
    if tags.iter().any(|t| t.name == "latest") {
        return latest_first(tags);
    }
    match lookup.await {
        Some(latest) => std::iter::once(latest).chain(tags).collect(),
        None => tags,
    }
}

async fn fetch_text(url: String, params: &[(&str, &str)]) -> Option<String> {
    let response = client().ok()?.get(url).query(params).send_timed().await.ok()?;
    if !response.status().is_success() {
        return None;
    }
    text_capped(response, MAX_BODY).await.ok()
}

// ───────────── Any OCI registry ─────────────

#[derive(Deserialize)]
struct TagList {
    #[serde(default)]
    tags: Option<Vec<String>>,
}

/// Registries list tags oldest first, so show `latest` and then the newest pushes.
pub fn oci_tags(page: &str) -> Vec<HubTag> {
    let tags = serde_json::from_str::<TagList>(page).ok().and_then(|l| l.tags).unwrap_or_default();
    let latest = tags.iter().any(|t| t == "latest");
    latest
        .then(|| "latest".to_string())
        .into_iter()
        .chain(tags.into_iter().rev().filter(|t| t != "latest" && !t.starts_with("sha256-")))
        .take(MAX_TAGS)
        .map(|name| HubTag { name, updated: None, size_bytes: None, platforms: Vec::new(), os_versions: Vec::new() })
        .collect()
}

/// Reads `Bearer realm="…",service="…",scope="…"` into a token URL. Only HTTPS realms are followed.
pub fn token_url(challenge: &str) -> Option<String> {
    let challenge = challenge.trim();
    let rest = challenge.strip_prefix("Bearer ").or_else(|| challenge.strip_prefix("bearer "))?;
    let mut realm = None;
    let mut params = Vec::new();
    for part in rest.split(',') {
        let (key, value) = part.trim().split_once('=')?;
        let value = value.trim_matches('"');
        if key == "realm" {
            realm = Some(value.to_string());
        } else {
            params.push(format!("{key}={}", value.replace(' ', "%20")));
        }
    }
    let realm = realm.filter(|r| r.starts_with("https://"))?;
    Some(if params.is_empty() { realm } else { format!("{realm}{}{}", if realm.contains('?') { '&' } else { '?' }, params.join("&")) })
}

pub(crate) async fn registry_tags(host: &str, path: &str) -> EngineResult<Vec<HubTag>> {
    use crate::layers::remote::{Registry, parse_reference};
    let mut registry = Registry::new(parse_reference(&format!("{host}/{path}"))?)?;
    // Signs in with Docker's saved sign-ins or the provider's CLI when the registry asks.
    let response = registry.request(reqwest::Method::GET, "tags/list", None).await?;
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(Vec::new());
    }
    registry.check(response.status(), "tag list")?;
    let unreachable = |e: &dyn std::fmt::Display| EngineError::Command { message: format!("Couldn't reach {host}."), detail: Some(e.to_string()) };
    Ok(oci_tags(&text_capped(response, MAX_BODY).await.map_err(|e| unreachable(&e))?))
}

/// The repositories a private or self-hosted registry lists, for its tab in Explore.
#[crate::telemetry::command]
pub async fn registry_catalog(server: String) -> EngineResult<Vec<String>> {
    crate::layers::remote::catalog(&server).await
}

// ───────────── GitHub Container Registry ─────────────

/// GHCR has no search, but GitHub lists an owner's container packages to anyone signed in with
/// `read:packages`. Quayside borrows the GitHub CLI's token for the request and never stores it.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct GhcrListing {
    pub packages: Vec<SearchHit>,
    /// Why browsing isn't available, when it isn't.
    pub unavailable: Option<String>,
    /// A command that fixes it.
    pub fix: Option<String>,
}

#[derive(Deserialize)]
struct GhPackage {
    name: String,
    #[serde(default)]
    repository: Option<GhRepository>,
}

#[derive(Deserialize)]
struct GhRepository {
    #[serde(default)]
    description: Option<String>,
}

#[derive(Deserialize)]
struct GhOwner {
    #[serde(rename = "type", default)]
    kind: String,
}

pub fn ghcr_packages(owner: &str, page: &str) -> Vec<SearchHit> {
    let mut list: Vec<SearchHit> = serde_json::from_str::<Vec<GhPackage>>(page)
        .unwrap_or_default()
        .into_iter()
        .map(|p| SearchHit {
            name: format!("ghcr.io/{}/{}", owner.to_lowercase(), p.name.to_lowercase()),
            description: p.repository.and_then(|r| r.description).unwrap_or_default().trim().to_string(),
            stars: None,
            pulls: None,
            official: false,
        })
        .collect();
    list.sort_by(|a, b| a.name.cmp(&b.name));
    list
}

fn unavailable(reason: &str, fix: Option<&str>) -> GhcrListing {
    GhcrListing { packages: Vec::new(), unavailable: Some(reason.into()), fix: fix.map(String::from) }
}

pub(crate) async fn github_token() -> Option<String> {
    if let Some(token) = crate::engine::registry::github_packages_token().await {
        return Some(token);
    }
    let gh = crate::engine::cli::find_executable("gh", &[])?;
    let args = ["auth", "token", "--hostname", "github.com"].map(String::from);
    let token = crate::engine::cli::run(&gh, &args, Duration::from_secs(5)).await.ok()?;
    let token = token.trim().to_string();
    (!token.is_empty()).then_some(token)
}

#[crate::telemetry::command]
pub async fn ghcr_browse(owner: String) -> EngineResult<GhcrListing> {
    let owner = owner.trim();
    if owner.is_empty() || owner.len() > 39 || !owner.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return Err(EngineError::InvalidInput("That isn't a GitHub user or organization name.".into()));
    }
    let Some(token) = github_token().await else {
        return Ok(unavailable("Sign in with the GitHub CLI to browse GitHub packages.", Some("gh auth login -s read:packages")));
    };
    let http = client()?;
    let api = |path: String| http.get(format!("https://api.github.com{path}")).bearer_auth(&token).header("Accept", "application/vnd.github+json");
    let failed = |e: &dyn std::fmt::Display| EngineError::Command { message: "Couldn't reach GitHub.".into(), detail: Some(e.to_string()) };

    let who = api(format!("/users/{owner}")).send_timed().await.map_err(|e| failed(&e))?;
    if who.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(unavailable(&format!("There's no GitHub user or organization named {owner}."), None));
    }
    let kind = json_capped::<GhOwner>(who, MAX_BODY).await.map(|o| o.kind).unwrap_or_default();
    let scope = if kind == "Organization" { "orgs" } else { "users" };
    let response = api(format!("/{scope}/{owner}/packages?package_type=container&per_page=100")).send_timed().await.map_err(|e| failed(&e))?;
    match response.status() {
        s if s.is_success() => Ok(GhcrListing { packages: ghcr_packages(owner, &text_capped(response, MAX_BODY).await.map_err(|e| failed(&e))?), unavailable: None, fix: None }),
        reqwest::StatusCode::FORBIDDEN | reqwest::StatusCode::UNAUTHORIZED => Ok(unavailable(
            "Your GitHub CLI sign-in can't list packages yet. Add the read:packages scope, then try again.",
            Some("gh auth refresh -s read:packages"),
        )),
        s => Err(EngineError::Command { message: format!("GitHub couldn't list packages ({s})."), detail: None }),
    }
}
// ───────────── Repository details ─────────────

/// What a registry says about a repository, for its page in Explore.
#[derive(Debug, Clone, Serialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct RepoInfo {
    pub name: String,
    pub registry: String,
    pub description: String,
    /// The repository's README in Markdown, when the registry has one.
    pub readme: Option<String>,
    pub stars: Option<u64>,
    pub pulls: Option<u64>,
    pub updated: Option<String>,
    pub publisher: Option<String>,
    pub official: bool,
    /// The repository's page on the registry's website.
    pub url: Option<String>,
}

#[derive(Deserialize)]
struct HubRepo {
    #[serde(default)]
    namespace: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    full_description: Option<String>,
    #[serde(default)]
    star_count: Option<u64>,
    #[serde(default)]
    pull_count: Option<u64>,
    #[serde(default)]
    last_updated: Option<String>,
}

/// The exact `pull_count` in Docker Hub's answer for one repository (`/v2/repositories/<namespace>/<name>/`).
/// `Ok(None)` when the answer has no count; `Err` when it isn't a repository answer at all.
pub fn pull_count(page: &str) -> Result<Option<u64>, serde_json::Error> {
    serde_json::from_str::<HubRepo>(page).map(|r| r.pull_count)
}

pub fn hub_info(name: &str, page: &str) -> Option<RepoInfo> {
    let r: HubRepo = serde_json::from_str(page).ok()?;
    let official = r.namespace == "library";
    let short = name.strip_prefix("library/").unwrap_or(name);
    Some(RepoInfo {
        name: short.to_string(),
        registry: "Docker Hub".into(),
        description: r.description.unwrap_or_default().trim().to_string(),
        readme: r.full_description.filter(|d| !d.trim().is_empty()),
        stars: r.star_count,
        pulls: r.pull_count,
        updated: r.last_updated,
        publisher: Some(if official { "Docker Official Image".into() } else { r.namespace.clone() }),
        official,
        url: Some(if official { format!("https://hub.docker.com/_/{short}") } else { format!("https://hub.docker.com/r/{name}") }),
    })
}

#[derive(Deserialize)]
struct QuayRepoInfo {
    #[serde(default)]
    namespace: String,
    #[serde(default)]
    description: Option<String>,
}

pub fn quay_info(name: &str, page: &str) -> Option<RepoInfo> {
    let r: QuayRepoInfo = serde_json::from_str(page).ok()?;
    let readme = r.description.filter(|d| !d.trim().is_empty());
    // Quay keeps one Markdown description; its first line is the summary.
    let description = readme
        .as_deref()
        .and_then(|d| d.lines().map(|l| l.trim().trim_start_matches('#').trim()).find(|l| !l.is_empty()))
        .unwrap_or_default()
        .to_string();
    Some(RepoInfo {
        name: format!("quay.io/{name}"),
        registry: "Quay".into(),
        description,
        readme,
        publisher: Some(r.namespace),
        url: Some(format!("https://quay.io/repository/{name}")),
        ..Default::default()
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct McrDetails {
    #[serde(default)]
    short_description: Option<String>,
    #[serde(default)]
    readme: Option<String>,
    #[serde(default)]
    publisher: Option<String>,
    /// A number, or display text such as "106.4M+".
    #[serde(default)]
    total_pull_count: Option<serde_json::Value>,
    #[serde(default)]
    last_modified_date: Option<String>,
}

pub fn mcr_info(name: &str, page: &str) -> Option<RepoInfo> {
    let r: McrDetails = serde_json::from_str(page).ok()?;
    Some(RepoInfo {
        name: format!("mcr.microsoft.com/{name}"),
        registry: "Microsoft Artifact Registry".into(),
        description: r.short_description.unwrap_or_default().trim().to_string(),
        readme: r.readme.filter(|d| !d.trim().is_empty()),
        pulls: r.total_pull_count.as_ref().and_then(|v| v.as_u64().or_else(|| v.as_str().and_then(parse_compact))),
        updated: r.last_modified_date,
        publisher: r.publisher,
        official: true,
        url: Some(format!("https://mcr.microsoft.com/artifact/mar/{name}")),
        ..Default::default()
    })
}

/// "106.4M+" → 106400000.
pub fn parse_compact(text: &str) -> Option<u64> {
    let t = text.trim().trim_end_matches('+').replace(',', "");
    let (number, factor) = match t.chars().last()? {
        'K' | 'k' => (&t[..t.len() - 1], 1e3),
        'M' | 'm' => (&t[..t.len() - 1], 1e6),
        'B' | 'b' => (&t[..t.len() - 1], 1e9),
        _ => (t.as_str(), 1.0),
    };
    number.trim().parse::<f64>().ok().map(|n| (n * factor).round() as u64)
}

/// Details for a repository on Docker Hub, Quay, Microsoft's registry or GHCR. Registries without a
/// details API still get a page: their name, registry and a link.
#[crate::telemetry::command]
pub async fn repository_info(repository: String) -> EngineResult<RepoInfo> {
    let repository = repository.trim().trim_end_matches('/');
    if repository.is_empty() || !repository.chars().all(|c| c.is_ascii_alphanumeric() || "._-/:".contains(c)) {
        return Err(EngineError::InvalidInput("That isn't a repository name.".into()));
    }
    let (host, path) = match repository.split_once('/') {
        Some((first, rest)) if first.contains('.') || first.contains(':') || first == "localhost" => (first, rest.to_string()),
        _ => ("docker.io", repository.to_string()),
    };
    let info = match host {
        "docker.io" | "index.docker.io" => {
            let path = if path.contains('/') { path.clone() } else { format!("library/{path}") };
            fetch_text(format!("{HUB}/repositories/{path}/"), &[]).await.and_then(|p| hub_info(&path, &p))
        }
        "quay.io" => fetch_text(format!("{QUAY}/api/v1/repository/{path}"), &[]).await.and_then(|p| quay_info(&path, &p)),
        "mcr.microsoft.com" => fetch_text(format!("{MCR}/api/v1/catalog/{path}/details"), &[("reg", "mar")]).await.and_then(|p| mcr_info(&path, &p)),
        _ => None,
    };
    Ok(info.unwrap_or_else(|| {
        let url = match host {
            "ghcr.io" => path.split_once('/').map(|(owner, pkg)| format!("https://github.com/{owner}?tab=packages&q={pkg}")),
            _ => None,
        };
        RepoInfo { name: repository.to_string(), registry: if host == "ghcr.io" { "GitHub".into() } else { host.to_string() }, url, ..Default::default() }
    }))
}

// ───────────── Commands ─────────────

fn client() -> EngineResult<reqwest::Client> {
    client_with(Duration::from_secs(8))
}

pub(crate) fn client_with(timeout: Duration) -> EngineResult<reqwest::Client> {
    crate::http::client(crate::http::Purpose::Api(timeout)).map_err(|e| EngineError::Io(e.to_string()))
}

fn offline(source: SearchSource, e: impl std::fmt::Display) -> EngineError {
    EngineError::Command { message: format!("Couldn't reach {}.", source.label()), detail: Some(e.to_string()) }
}

/// Exact matches first, then official images, then name matches, then described ones, then popularity.
pub fn rank(mut list: Vec<SearchHit>, query: &str) -> Vec<SearchHit> {
    let q = query.to_lowercase();
    list.sort_by_key(|r| {
        let name = r.name.trim_start_matches("quay.io/").to_lowercase();
        let last = name.rsplit('/').next().unwrap_or_default().to_string();
        (name != q, !r.official, last != q, r.description.is_empty(), std::cmp::Reverse(r.pulls.unwrap_or(0)))
    });
    list
}

#[crate::telemetry::command]
pub async fn image_search(source: SearchSource, query: String) -> EngineResult<Vec<SearchHit>> {
    let query = query.trim();
    if query.len() < 2 {
        return Ok(Vec::new());
    }
    let get = |url: String, params: Vec<(&'static str, String)>| async move {
        let response = client()?.get(url).query(&params).send_timed().await.map_err(|e| offline(source, e))?;
        text_capped(response.error_for_status().map_err(|e| offline(source, e))?, MAX_BODY).await.map_err(|e| offline(source, e))
    };
    let list = match source {
        SearchSource::Hub => {
            repositories(&get(format!("{HUB}/search/repositories/"), vec![("query", query.into()), ("page_size", MAX_RESULTS.to_string())]).await?)
        }
        SearchSource::Quay => quay_repositories(&get(format!("{QUAY}/v1/search"), vec![("q", query.into())]).await?),
        SearchSource::Mcr => return Ok(match_catalog(&mcr_catalog().await?, query)),
    };
    Ok(rank(list, query))
}

/// Recent tags for a Docker Hub repository from Docker Hub's own API, with dates and sizes.
async fn hub_tags(path: &str) -> EngineResult<Vec<HubTag>> {
    let source = SearchSource::Hub;
    let response = client()?
        .get(format!("{HUB}/repositories/{path}/tags"))
        .query(&[("page_size", "100"), ("ordering", "last_updated")])
        .send()
        .await
        .map_err(|e| offline(source, e))?;
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(Vec::new());
    }
    let list = tags(&text_capped(response.error_for_status().map_err(|e| offline(source, e))?, MAX_BODY).await.map_err(|e| offline(source, e))?);
    let lookup = async {
        let body = fetch_text(format!("{HUB}/repositories/{path}/tags/latest"), &[]).await?;
        tags(&format!("{{\"results\":[{body}]}}")).into_iter().next()
    };
    Ok(with_latest(list, lookup).await)
}

/// Recent tags for a repository on any registry, newest first when the registry says.
#[crate::telemetry::command]
pub async fn image_tags(repository: String) -> EngineResult<Vec<HubTag>> {
    list_tags(&repository).await
}

/// [`image_tags`], for Quayside's own checks.
pub(crate) async fn list_tags(repository: &str) -> EngineResult<Vec<HubTag>> {
    let repository = repository.trim();
    if repository.is_empty() || !repository.chars().all(|c| c.is_ascii_alphanumeric() || "._-/:".contains(c)) {
        return Err(EngineError::InvalidInput("That isn't a repository name.".into()));
    }
    let (host, path) = match repository.split_once('/') {
        Some((first, rest)) if first.contains('.') || first.contains(':') || first == "localhost" => (first, rest.to_string()),
        _ => ("docker.io", repository.to_string()),
    };
    match host {
        "docker.io" | "index.docker.io" | "registry-1.docker.io" => {
            let path = if path.contains('/') { path } else { format!("library/{path}") };
            match hub_tags(&path).await {
                // When Docker Hub's site can't be reached, its mirrors still list tags.
                Err(e) if crate::engine::mirrors::has_mirrors(crate::engine::registry::DOCKER_HUB) => registry_tags("docker.io", &path).await.map_err(|_| e),
                result => result,
            }
        }
        "quay.io" => {
            let source = SearchSource::Quay;
            let response = client()?
                .get(format!("{QUAY}/api/v1/repository/{path}/tag/"))
                .query(&[("onlyActiveTags", "true"), ("limit", "100")])
                .send()
                .await
                .map_err(|e| offline(source, e))?;
            if !response.status().is_success() {
                return registry_tags(host, &path).await;
            }
            let list = quay_tags(&text_capped(response, MAX_BODY).await.map_err(|e| offline(source, e))?);
            let lookup = async {
                let body = fetch_text(format!("{QUAY}/api/v1/repository/{path}/tag/"), &[("onlyActiveTags", "true"), ("specificTag", "latest")]).await?;
                quay_tags(&body).into_iter().next()
            };
            Ok(with_latest(list, lookup).await)
        }
        "mcr.microsoft.com" => {
            let source = SearchSource::Mcr;
            let response =
                client()?.get(format!("{MCR}/api/v1/catalog/{path}/tags")).query(&[("reg", "mar")]).send_timed().await.map_err(|e| offline(source, e))?;
            if !response.status().is_success() {
                return registry_tags(host, &path).await;
            }
            Ok(mcr_tags(&text_capped(response, MAX_BODY).await.map_err(|e| offline(source, e))?))
        }
        _ => registry_tags(host, &path).await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hit(name: &str, official: bool, pulls: u64) -> SearchHit {
        SearchHit { name: name.into(), description: String::new(), stars: None, pulls: Some(pulls), official }
    }

    #[test]
    fn search_results_drop_the_library_prefix() {
        let page = r#"{"results":[{"repo_name":"redis","short_description":"Redis is a data store","star_count":13000,"pull_count":1000000000,"is_official":true},{"repo_name":"bitnami/redis","star_count":300,"pull_count":5}]}"#;
        let r = repositories(page);
        assert_eq!(r[0].name, "redis");
        assert!(r[0].official);
        assert_eq!(r[1].name, "bitnami/redis");
        assert_eq!(r[1].description, "");
    }

    #[test]
    fn exact_and_official_matches_rank_first() {
        let ranked = rank(vec![hit("mcp/redis", false, 10), hit("redis/redis-stack", false, 500), hit("redis", true, 1_000_000)], "redis");
        let names: Vec<_> = ranked.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["redis", "mcp/redis", "redis/redis-stack"]);
    }

    #[test]
    fn tags_list_platforms() {
        let page = r#"{"results":[{"name":"8","last_updated":"2026-12-01T00:00:00Z","full_size":4000,"images":[{"os":"linux","architecture":"amd64"},{"os":"linux","architecture":"arm64","variant":"v8"},{"os":"unknown","architecture":"unknown"}]}]}"#;
        let t = tags(page);
        assert_eq!(t[0].platforms, ["linux/amd64", "linux/arm64/v8"]);
        assert_eq!(t[0].size_bytes, Some(4000));
    }

    #[test]
    fn quay_results_are_fully_qualified_with_readable_descriptions() {
        let page = r#"{"results":[{"name":"opstree/redis","description":null},{"name":"fedora/redis","description":"<!-- generated -->\n[![build](x)](y)\n# Redis\nIn-memory store"}]}"#;
        let r = quay_repositories(page);
        assert_eq!(r[0].name, "quay.io/opstree/redis");
        assert_eq!(r[1].description, "Redis");
        let ranked = rank(r, "redis");
        assert_eq!(ranked[0].name, "quay.io/fedora/redis");
    }

    #[test]
    fn quay_tag_dates_become_rfc3339() {
        let t = quay_tags(r#"{"tags":[{"name":"v1","last_modified":"Tue, 03 Nov 2026 10:05:15 -0000","size":null}]}"#);
        assert_eq!(t[0].updated.as_deref(), Some("2026-11-03T10:05:15+00:00"));
    }

    #[test]
    fn catalog_matches_whole_segments_before_substrings_and_samples_last() {
        let catalog: Vec<String> = [
            "azure-functions/dotnet",
            "dotnet/samples",
            "dotnet/nightly/sdk",
            "dotnet/sdk",
            "azure-sql-edge",
            "dotnet/runtime",
            "mssql/server",
            "dotnet-buildtools/prereqs",
        ]
        .map(String::from)
        .to_vec();
        let names: Vec<_> = match_catalog(&catalog, "dotnet").into_iter().map(|h| h.name).collect();
        assert_eq!(names[..3], ["mcr.microsoft.com/dotnet/sdk", "mcr.microsoft.com/dotnet/runtime", "mcr.microsoft.com/azure-functions/dotnet"]);
        assert!(names[names.len() - 2..].iter().all(|n| n.contains("samples") || n.contains("nightly")));
        assert!(match_catalog(&catalog, "sql").iter().all(|h| h.name.contains("sql")));
        assert_eq!(match_catalog(&catalog, "mssql")[0].name, "mcr.microsoft.com/mssql/server");
    }

    #[test]
    fn mcr_tags_sort_newest_first() {
        let list = r#"[{"name":"9.0","lastModifiedDate":"2026-01-01T00:00:00Z","manifestType":"application/vnd.oci.image.index.v1+json"},{"name":"10.0-amd64","lastModifiedDate":"2026-12-02T00:00:00Z","manifestType":"application/vnd.oci.image.manifest.v1+json"},{"name":"10.0","lastModifiedDate":"2026-12-01T00:00:00Z","manifestType":"application/vnd.docker.distribution.manifest.list.v2+json"}]"#;
        let names: Vec<_> = mcr_tags(list).into_iter().map(|t| t.name).collect();
        assert_eq!(names, ["10.0", "9.0"]);

        // `latest` leads even when it's older than the tags that would otherwise fill the list.
        let many: Vec<String> = (0..150)
            .map(|i| format!(r#"{{"name":"v{i}","lastModifiedDate":"2026-12-{:02}T00:00:00Z","manifestType":"list"}}"#, 1 + i % 28))
            .chain([r#"{"name":"latest","lastModifiedDate":"2020-01-01T00:00:00Z","manifestType":"list"}"#.to_string()])
            .collect();
        let tags = mcr_tags(&format!("[{}]", many.join(",")));
        assert_eq!(tags.len(), MAX_TAGS);
        assert_eq!(tags[0].name, "latest");
    }

    #[test]
    fn oci_tags_put_latest_first_then_newest() {
        let t: Vec<_> = oci_tags(r#"{"name":"x","tags":["latest","1.0","1.1","sha256-abc.sig","2.0"]}"#).into_iter().map(|t| t.name).collect();
        assert_eq!(t, ["latest", "2.0", "1.1", "1.0"]);
    }

    #[test]
    fn ghcr_packages_are_lowercased_full_references() {
        let page = r#"[{"name":"Profanity-Filter-API","repository":{"description":" A filter "}},{"name":"app","repository":null}]"#;
        let hits = ghcr_packages("IEvangelist", page);
        assert_eq!(hits[0].name, "ghcr.io/ievangelist/app");
        assert_eq!(hits[1].name, "ghcr.io/ievangelist/profanity-filter-api");
        assert_eq!(hits[1].description, "A filter");
    }

    #[test]
    fn bearer_challenges_become_token_urls() {
        assert_eq!(
            token_url(r#"Bearer realm="https://ghcr.io/token",service="ghcr.io",scope="repository:org/app:pull""#).as_deref(),
            Some("https://ghcr.io/token?service=ghcr.io&scope=repository:org/app:pull")
        );
        assert_eq!(token_url(r#"Bearer realm="http://evil/token""#), None);
        assert_eq!(token_url("Basic realm=\"x\""), None);
    }
    #[test]
    fn repository_details() {
        let hub = hub_info("library/redis", r##"{"namespace":"library","description":" Fast. ","full_description":"# Redis","star_count":5,"pull_count":9,"last_updated":"2026-12-11T06:06:50Z"}"##).unwrap();
        assert_eq!((hub.name.as_str(), hub.official, hub.url.as_deref()), ("redis", true, Some("https://hub.docker.com/_/redis")));
        assert_eq!(hub.description, "Fast.");
        let user = hub_info("bitnami/redis", r#"{"namespace":"bitnami","full_description":""}"#).unwrap();
        assert_eq!((user.readme, user.url.as_deref()), (None, Some("https://hub.docker.com/r/bitnami/redis")));
        let quay = quay_info("prometheus/prometheus", r##"{"namespace":"prometheus","description":"\n# Prometheus\n\nMonitoring."}"##).unwrap();
        assert_eq!((quay.name.as_str(), quay.description.as_str()), ("quay.io/prometheus/prometheus", "Prometheus"));
        let mcr = mcr_info("dotnet/sdk", r###"{"shortDescription":"SDK","readme":"## About","publisher":"Microsoft","totalPullCount":42}"###).unwrap();
        assert_eq!((mcr.name.as_str(), mcr.pulls, mcr.publisher.as_deref()), ("mcr.microsoft.com/dotnet/sdk", Some(42), Some("Microsoft")));
        let text = mcr_info("dotnet/sdk", r#"{"totalPullCount":"106.4M+"}"#).unwrap();
        assert_eq!(text.pulls, Some(106_400_000));
        assert_eq!(parse_compact("1,234"), Some(1234));
    }
}
