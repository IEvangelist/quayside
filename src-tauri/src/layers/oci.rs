//! What a registry says about an image, read without pulling it: indexes, manifests, configs and
//! the artifacts that refer to them (signatures, SBOMs, attestations). Every document is checked
//! against its digest and kept in memory by it, and a tag is resolved with HEAD first, so opening
//! something again costs nothing and Docker Hub's pull limit (which counts manifest GETs, not
//! HEADs) isn't spent twice.

use std::{
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    sync::{Arc, LazyLock, Mutex},
    time::{Duration, Instant},
};

use reqwest::{Method, StatusCode, header};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::Semaphore;

use super::{
    archive::{self, Platform, choose_platform},
    cache::digest_hex,
    remote::{ACCEPT_MANIFESTS, ImageRef, MAX_MANIFEST, Registry, parse_reference, sha256, unreachable},
};
use crate::{
    engine::error::{EngineError, EngineResult},
    http::{BodyError, read_capped},
    locks::LockExt,
};

/// Blobs read whole for the view: configs, signatures, SBOMs and attestations. Layers are browsed as files instead.
pub const MAX_BLOB: u64 = 4 << 20;
/// Documents and small blobs kept in memory, by digest.
const CACHE_ENTRIES: usize = 256;
const CACHE_BYTES: usize = 48 << 20;
/// How long a tag is trusted to point at the same digest.
const TAG_TTL: Duration = Duration::from_secs(5 * 60);
/// Tag details read at once, so a long tag list doesn't trip a registry's rate limit.
static TAG_READS: Semaphore = Semaphore::const_new(4);
const ACCEPT_INDEX: &str = "application/vnd.oci.image.index.v1+json";

// ───────────── Media types ─────────────

/// What a descriptor or document is, from its media type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    /// An OCI image index or a Docker manifest list: one manifest per platform.
    Index,
    /// An OCI image manifest or a Docker v2 manifest: a config and layers.
    Manifest,
    /// Docker's schema 1 manifests, which registries stopped serving years ago.
    Legacy,
    Config,
    Layer,
    /// The OCI empty descriptor (`{}`), used as an artifact's config.
    Empty,
    /// Anything else: an artifact's payload, such as a signature or an SBOM.
    Blob,
}

pub fn kind_of(media_type: &str) -> Kind {
    let media_type = media_type.split(';').next().unwrap_or_default().trim().to_ascii_lowercase();
    match media_type.as_str() {
        "application/vnd.oci.image.index.v1+json" | "application/vnd.docker.distribution.manifest.list.v2+json" => Kind::Index,
        "application/vnd.oci.image.manifest.v1+json" | "application/vnd.docker.distribution.manifest.v2+json" => Kind::Manifest,
        "application/vnd.docker.distribution.manifest.v1+json" | "application/vnd.docker.distribution.manifest.v1+prettyjws" => Kind::Legacy,
        "application/vnd.oci.image.config.v1+json" | "application/vnd.docker.container.image.v1+json" => Kind::Config,
        "application/vnd.oci.empty.v1+json" => Kind::Empty,
        m if m.starts_with("application/vnd.oci.image.layer.") || m.starts_with("application/vnd.docker.image.rootfs.") => Kind::Layer,
        _ => Kind::Blob,
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Desc {
    #[serde(default)]
    media_type: String,
    digest: String,
    #[serde(default)]
    size: u64,
    #[serde(default)]
    artifact_type: Option<String>,
    #[serde(default)]
    platform: Option<Platform>,
    #[serde(default)]
    annotations: BTreeMap<String, String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Doc {
    #[serde(default)]
    schema_version: Option<u32>,
    #[serde(default)]
    media_type: Option<String>,
    #[serde(default)]
    artifact_type: Option<String>,
    #[serde(default)]
    manifests: Option<Vec<Desc>>,
    #[serde(default)]
    config: Option<Desc>,
    #[serde(default)]
    layers: Option<Vec<Desc>>,
    #[serde(default)]
    subject: Option<Desc>,
    #[serde(default)]
    annotations: BTreeMap<String, String>,
}

/// A descriptor as the Manifest view lists it.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub media_type: String,
    pub kind: Kind,
    pub digest: String,
    pub size: u64,
    pub platform: Option<String>,
    /// A Windows image's build, such as `10.0.20348.2655`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub os_version: Option<String>,
    pub artifact_type: Option<String>,
    pub annotations: BTreeMap<String, String>,
    /// For a BuildKit attestation in an index: the image manifest it describes.
    pub describes: Option<String>,
}

impl From<Desc> for Entry {
    fn from(d: Desc) -> Self {
        let attestation = d.annotations.get("vnd.docker.reference.type").is_some_and(|t| t == "attestation-manifest");
        let describes = attestation.then(|| d.annotations.get("vnd.docker.reference.digest").cloned()).flatten();
        let platform = d.platform.as_ref().filter(|p| p.os != "unknown").map(Platform::label).filter(|l| !l.is_empty());
        let os_version = d.platform.as_ref().and_then(|p| p.os_version.clone()).filter(|v| !v.is_empty());
        Self {
            kind: kind_of(&d.media_type),
            media_type: d.media_type,
            digest: d.digest,
            size: d.size,
            platform,
            os_version,
            artifact_type: d.artifact_type,
            annotations: d.annotations,
            describes,
        }
    }
}

/// An index or manifest, read into what the view shows.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Described {
    pub media_type: String,
    pub kind: Kind,
    pub artifact_type: Option<String>,
    pub manifests: Vec<Entry>,
    pub config: Option<Entry>,
    pub layers: Vec<Entry>,
    pub subject: Option<Entry>,
    pub annotations: BTreeMap<String, String>,
    /// The layers' total, as downloaded (compressed).
    pub layers_size: u64,
}

fn unreadable(e: impl std::fmt::Display) -> EngineError {
    EngineError::Command { message: "The registry's manifest couldn't be read.".into(), detail: Some(e.to_string()) }
}

/// Reads a manifest or index. Its own `mediaType` says what it is; the response's Content-Type,
/// then its shape, stand in for documents that leave it out.
pub fn describe(bytes: &[u8], content_type: Option<&str>) -> EngineResult<Described> {
    let doc: Doc = serde_json::from_slice(bytes).map_err(unreadable)?;
    let declared = doc
        .media_type
        .clone()
        .filter(|m| !m.is_empty())
        .or_else(|| content_type.map(str::to_string).filter(|m| matches!(kind_of(m), Kind::Index | Kind::Manifest | Kind::Legacy)));
    let media_type = match declared {
        Some(m) => m,
        None if doc.schema_version == Some(1) => "application/vnd.docker.distribution.manifest.v1+json".into(),
        None if doc.manifests.is_some() => "application/vnd.oci.image.index.v1+json".into(),
        None if doc.config.is_some() || doc.layers.is_some() => "application/vnd.oci.image.manifest.v1+json".into(),
        None => return Err(unreadable("It isn't an image index or manifest.")),
    };
    let kind = kind_of(&media_type);
    match kind {
        Kind::Index | Kind::Manifest => {}
        Kind::Legacy => return Err(EngineError::Unsupported("This image uses an old manifest format (schema 1) that Quayside can't read.".into())),
        _ => return Err(unreadable(format!("It's a {media_type}, not an image index or manifest."))),
    }
    let layers: Vec<Entry> = doc.layers.unwrap_or_default().into_iter().map(Entry::from).collect();
    Ok(Described {
        media_type,
        kind,
        artifact_type: doc.artifact_type,
        manifests: doc.manifests.unwrap_or_default().into_iter().map(Entry::from).collect(),
        config: doc.config.map(Entry::from),
        layers_size: layers.iter().map(|l| l.size).sum(),
        layers,
        subject: doc.subject.map(Entry::from),
        annotations: doc.annotations,
    })
}

/// Whether `bytes` are what `digest` names. Only SHA-256 is accepted, as everywhere in Quayside.
pub fn verify(bytes: &[u8], digest: &str) -> bool {
    digest_hex(digest).is_ok() && sha256(bytes) == digest
}

/// The size to show for an image: its layers as downloaded. The date: when its config says it was\r
/// built, unless that's a placeholder (reproducible builds often stamp the Unix epoch).
/// Also whether the date is a reproducible build's placeholder: the Unix epoch, which
/// `SOURCE_DATE_EPOCH=0` and tools like ko and Bazel stamp on purpose.
pub fn size_created_reproducible(manifest: &[u8], config: Option<&[u8]>) -> (Option<u64>, Option<String>, bool) {
    #[derive(Deserialize)]
    struct Created {
        #[serde(default)]
        created: Option<String>,
    }
    let size = serde_json::from_slice::<archive::Manifest>(manifest).ok().and_then(|m| m.layers).map(|l| l.iter().map(|d| d.size).sum());
    let stamp = config.and_then(|c| serde_json::from_slice::<Created>(c).ok()).and_then(|c| c.created).unwrap_or_default();
    let reproducible = stamp.starts_with("1970-01-01T00:00:00");
    let created = Some(stamp).filter(|c| !c.is_empty() && !c.starts_with("0001-") && !reproducible);
    (size, created, reproducible)
}

// ───────────── Fetching, verified and cached ─────────────

#[derive(Clone)]
struct Stored {
    media_type: Option<String>,
    bytes: Arc<Vec<u8>>,
    verified: bool,
}

#[derive(Default)]
struct Memory {
    items: HashMap<String, Stored>,
    order: VecDeque<String>,
    bytes: usize,
}

impl Memory {
    fn get(&mut self, digest: &str) -> Option<Stored> {
        let hit = self.items.get(digest)?.clone();
        self.order.retain(|d| d != digest);
        self.order.push_back(digest.to_string());
        Some(hit)
    }

    fn put(&mut self, digest: &str, stored: Stored) {
        if stored.bytes.len() > CACHE_BYTES / 8 || self.items.contains_key(digest) {
            return;
        }
        self.bytes += stored.bytes.len();
        self.items.insert(digest.to_string(), stored);
        self.order.push_back(digest.to_string());
        while self.items.len() > CACHE_ENTRIES || self.bytes > CACHE_BYTES {
            let Some(old) = self.order.pop_front() else { break };
            if let Some(gone) = self.items.remove(&old) {
                self.bytes -= gone.bytes.len();
            }
        }
    }
}

static MEMORY: LazyLock<Mutex<Memory>> = LazyLock::new(Default::default);
/// Which digest each tag pointed at, and when that was read.
static TAGS: LazyLock<Mutex<HashMap<String, (Instant, String)>>> = LazyLock::new(Default::default);
/// Tag details by the tag's digest; they never change for a digest.
static DETAILS: LazyLock<Mutex<HashMap<String, TagDetails>>> = LazyLock::new(Default::default);

/// A document or blob, checked against its digest.
pub struct Fetched {
    pub digest: String,
    pub media_type: Option<String>,
    pub bytes: Arc<Vec<u8>>,
    /// The digest matched one the reference or the registry named, rather than only being computed.
    pub verified: bool,
}

fn recall(digest: &str) -> Option<Fetched> {
    MEMORY.lock_safe().get(digest).map(|s| Fetched { digest: digest.to_string(), media_type: s.media_type, bytes: s.bytes, verified: s.verified })
}

fn keep(fetched: &Fetched) {
    MEMORY.lock_safe().put(&fetched.digest, Stored { media_type: fetched.media_type.clone(), bytes: fetched.bytes.clone(), verified: fetched.verified });
}

fn tag_key(image: &ImageRef, tag: &str) -> String {
    format!("{}/{}:{tag}", image.api, image.repository)
}

fn remember_tag(key: String, digest: &str) {
    let mut tags = TAGS.lock_safe();
    if tags.len() > 4096 {
        tags.retain(|_, (at, _)| at.elapsed() < TAG_TTL);
    }
    tags.insert(key, (Instant::now(), digest.to_string()));
}

pub(super) fn digest_header(response: &reqwest::Response) -> Option<String> {
    let value = response.headers().get("docker-content-digest")?.to_str().ok()?.trim().to_string();
    digest_hex(&value).is_ok().then_some(value)
}

pub(super) fn content_type(response: &reqwest::Response) -> Option<String> {
    let value = response.headers().get(header::CONTENT_TYPE)?.to_str().ok()?;
    Some(value.split(';').next().unwrap_or_default().trim().to_string()).filter(|v| !v.is_empty())
}

fn mismatch(registry: &str, what: &str) -> EngineError {
    EngineError::Command { message: format!("{registry} sent a {what} that doesn't match its digest, so Quayside discarded it."), detail: None }
}

fn invalid_digest() -> EngineError {
    EngineError::InvalidInput("That isn't a sha256 digest.".into())
}

async fn by_digest(registry: &mut Registry, digest: &str) -> EngineResult<Fetched> {
    digest_hex(digest).map_err(|_| invalid_digest())?;
    if let Some(hit) = recall(digest) {
        return Ok(hit);
    }
    let response = registry.request(Method::GET, &format!("manifests/{digest}"), Some(ACCEPT_MANIFESTS)).await?;
    registry.check(response.status(), "manifest")?;
    let media_type = content_type(&response);
    let name = registry.image().registry.clone();
    let bytes = read_capped(response, MAX_MANIFEST).await.map_err(|e| unreachable(&name, e))?;
    if !verify(&bytes, digest) {
        return Err(mismatch(&name, "manifest"));
    }
    let fetched = Fetched { digest: digest.to_string(), media_type, bytes: Arc::new(bytes), verified: true };
    keep(&fetched);
    Ok(fetched)
}

/// A tag's manifest or index, or `None` when the registry has no such tag.
async fn by_tag(registry: &mut Registry, tag: &str) -> EngineResult<Option<Fetched>> {
    let key = tag_key(registry.image(), tag);
    let known = TAGS.lock_safe().get(&key).filter(|(at, _)| at.elapsed() < TAG_TTL).map(|(_, d)| d.clone());
    if let Some(hit) = known.as_deref().and_then(recall) {
        return Ok(Some(hit));
    }
    let what = format!("tag {tag}");
    // HEAD names the tag's digest without counting as a pull; a digest already read is free.
    let head = registry.request(Method::HEAD, &format!("manifests/{tag}"), Some(ACCEPT_MANIFESTS)).await?;
    match head.status() {
        StatusCode::NOT_FOUND => return Ok(None),
        s if s.is_success() => {
            if let Some(digest) = digest_header(&head) {
                let fetched = by_digest(registry, &digest).await?;
                remember_tag(key, &digest);
                return Ok(Some(fetched));
            }
        }
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN | StatusCode::TOO_MANY_REQUESTS => registry.check(head.status(), &what)?,
        _ => {}
    }
    // Registries that don't answer HEAD, or don't name the digest: read the tag itself.
    let response = registry.request(Method::GET, &format!("manifests/{tag}"), Some(ACCEPT_MANIFESTS)).await?;
    if response.status() == StatusCode::NOT_FOUND {
        return Ok(None);
    }
    registry.check(response.status(), &what)?;
    let claimed = digest_header(&response);
    let media_type = content_type(&response);
    let name = registry.image().registry.clone();
    let bytes = read_capped(response, MAX_MANIFEST).await.map_err(|e| unreachable(&name, e))?;
    let digest = sha256(&bytes);
    if claimed.as_ref().is_some_and(|c| *c != digest) {
        return Err(mismatch(&name, "manifest"));
    }
    let fetched = Fetched { digest: digest.clone(), media_type, bytes: Arc::new(bytes), verified: claimed.is_some() };
    keep(&fetched);
    remember_tag(key, &digest);
    Ok(Some(fetched))
}

async fn fetch_manifest(registry: &mut Registry, reference: &str) -> EngineResult<Fetched> {
    if reference.starts_with("sha256:") {
        return by_digest(registry, reference).await;
    }
    match by_tag(registry, reference).await? {
        Some(fetched) => Ok(fetched),
        None => Err(EngineError::InvalidInput(format!("{} has no tag {reference} for {}.", registry.image().registry, registry.image().repository))),
    }
}

async fn fetch_blob(registry: &mut Registry, digest: &str, limit: u64) -> EngineResult<Fetched> {
    digest_hex(digest).map_err(|_| invalid_digest())?;
    if let Some(hit) = recall(digest) {
        return Ok(hit);
    }
    let response = registry.request(Method::GET, &format!("blobs/{digest}"), None).await?;
    registry.check(response.status(), "blob")?;
    let media_type = content_type(&response);
    let name = registry.image().registry.clone();
    let bytes = read_capped(response, limit).await.map_err(|e| match e {
        BodyError::TooLarge(_) => EngineError::InvalidInput(format!("Quayside opens blobs up to {} MB here; this one is larger.", limit >> 20)),
        e => unreachable(&name, e),
    })?;
    if !verify(&bytes, digest) {
        return Err(mismatch(&name, "blob"));
    }
    let fetched = Fetched { digest: digest.to_string(), media_type, bytes: Arc::new(bytes), verified: true };
    keep(&fetched);
    Ok(fetched)
}

/// `repo@sha256:…`, for the commands that only take a digest.
fn digest_reference(input: &str) -> EngineResult<ImageRef> {
    let image = parse_reference(input)?;
    digest_hex(&image.reference).map_err(|_| EngineError::InvalidInput("Use a reference with a digest, like alpine@sha256:….".into()))?;
    Ok(image)
}

// ───────────── Manifests and blobs ─────────────

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ManifestView {
    pub registry: String,
    pub repository: String,
    /// The tag that was asked for, when it was one.
    pub tag: Option<String>,
    pub digest: String,
    pub size: u64,
    pub verified: bool,
    /// The document exactly as the registry sent it.
    pub text: String,
    #[serde(flatten)]
    pub described: Described,
}

/// An index or manifest by tag or digest.
pub async fn manifest(input: &str) -> EngineResult<ManifestView> {
    let image = parse_reference(input)?;
    let mut registry = Registry::new(image.clone())?;
    let fetched = fetch_manifest(&mut registry, &image.reference).await?;
    let described = describe(&fetched.bytes, fetched.media_type.as_deref())?;
    Ok(ManifestView {
        tag: (!image.reference.starts_with("sha256:")).then(|| image.reference.clone()),
        registry: image.registry,
        repository: image.repository,
        size: fetched.bytes.len() as u64,
        verified: fetched.verified,
        text: String::from_utf8_lossy(&fetched.bytes).into_owned(),
        digest: fetched.digest,
        described,
    })
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BlobView {
    pub digest: String,
    pub size: u64,
    pub verified: bool,
    /// The blob's text, when it is UTF-8; binary blobs (a COSE signature, a tarball) have none.
    pub text: Option<String>,
}

/// A small blob, such as a config, a signature or an SBOM, by `repo@digest`.
pub async fn blob(input: &str) -> EngineResult<BlobView> {
    let image = digest_reference(input)?;
    let mut registry = Registry::new(image.clone())?;
    let fetched = fetch_blob(&mut registry, &image.reference, MAX_BLOB).await?;
    Ok(BlobView { size: fetched.bytes.len() as u64, verified: fetched.verified, text: String::from_utf8(fetched.bytes.to_vec()).ok(), digest: fetched.digest })
}

// ───────────── Referrers ─────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Category {
    Signature,
    Sbom,
    Attestation,
    Other,
}

/// What a referrer is, from its artifact type and the predicate it names.
pub fn category(artifact_type: Option<&str>, media_type: &str, annotations: &BTreeMap<String, String>) -> Category {
    let kind = artifact_type.unwrap_or(media_type).to_ascii_lowercase();
    let predicate = annotations
        .get("dev.sigstore.bundle.predicateType")
        .or_else(|| annotations.get("in-toto.io/predicate-type"))
        .map(|p| p.to_ascii_lowercase())
        .unwrap_or_default();
    let any = |text: &str, words: &[&str]| words.iter().any(|w| text.contains(w));
    if any(&kind, &["signature", "cosign.artifact.sig", "simplesigning"]) || predicate.contains("cosign/sign") {
        Category::Signature
    } else if any(&kind, &["spdx", "cyclonedx", "sbom", "syft"]) || any(&predicate, &["spdx", "cyclonedx"]) {
        Category::Sbom
    } else if any(&kind, &["in-toto", "attestation", "provenance", "vex", "vuln", "sigstore.bundle"]) || !predicate.is_empty() {
        Category::Attestation
    } else {
        Category::Other
    }
}

/// Where a referrer was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Found {
    /// The registry's referrers API (OCI 1.1).
    Api,
    /// The `sha256-<hex>` tag the OCI spec falls back to on registries without the API.
    TagSchema,
    /// Cosign's own `sha256-<hex>.sig`, `.att` and `.sbom` tags.
    CosignTag,
    /// A BuildKit attestation listed beside the image in its index.
    Index,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Referrer {
    #[serde(flatten)]
    pub entry: Entry,
    pub category: Category,
    pub created: Option<String>,
    pub found: Found,
    /// The tag it hangs on, for cosign's tags.
    pub tag: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Referrers {
    /// How the registry's list was read: `api`, `tagSchema`, or `none` when it has neither.
    pub source: Option<Found>,
    pub items: Vec<Referrer>,
}

fn referrer(d: Desc, found: Found, tag: Option<String>) -> Referrer {
    let created = d.annotations.get("org.opencontainers.image.created").cloned();
    let category = category(d.artifact_type.as_deref(), &d.media_type, &d.annotations);
    Referrer { entry: d.into(), category, created, found, tag }
}

/// The manifests an index of referrers lists (the API's answer, or the fallback tag's index).
pub fn referrers_in(index: &[u8], found: Found) -> EngineResult<Vec<Referrer>> {
    let doc: Doc = serde_json::from_slice(index).map_err(unreadable)?;
    Ok(doc.manifests.unwrap_or_default().into_iter().map(|d| referrer(d, found, None)).collect())
}

/// BuildKit's attestations for `digest`, which sit in the image's index rather than in referrers.
pub fn attestations_in(index: &[u8], digest: &str) -> Vec<Referrer> {
    let doc: Doc = serde_json::from_slice(index).unwrap_or_default();
    doc.manifests
        .unwrap_or_default()
        .into_iter()
        .map(Entry::from)
        .filter(|e| e.describes.as_deref() == Some(digest))
        .map(|entry| Referrer { category: Category::Attestation, created: None, found: Found::Index, tag: None, entry })
        .collect()
}

/// The tag the OCI spec's fallback uses for a digest's referrers: `sha256-<hex>`.
pub fn referrers_tag(digest: &str) -> String {
    digest.replacen(':', "-", 1)
}

/// Statuses that mean "no referrers API here", so the tag schema is tried instead.
pub fn referrers_unsupported(status: StatusCode) -> bool {
    matches!(status, StatusCode::NOT_FOUND | StatusCode::METHOD_NOT_ALLOWED | StatusCode::NOT_IMPLEMENTED | StatusCode::BAD_REQUEST)
}

/// The next page of a paginated registry list, from its `Link` header, as a path under the
/// repository (`referrers/sha256:…?n=100&last=…`). Only links back into the same repository on
/// the same registry are followed.
pub fn next_page(link: &str, api: &str, repository: &str) -> Option<String> {
    let is_next = |params: &str| {
        params.split(';').any(|p| {
            let p = p.trim().to_ascii_lowercase();
            p == "rel=\"next\"" || p == "rel=next"
        })
    };
    let entry = link.split(',').find(|part| part.split_once(';').is_some_and(|(_, params)| is_next(params)))?;
    let target = entry.split(';').next()?.trim().trim_start_matches('<').trim_end_matches('>');
    let path = match target.split_once("://") {
        Some((_, rest)) => {
            let (host, path) = rest.split_once('/')?;
            if !host.eq_ignore_ascii_case(api) {
                return None;
            }
            format!("/{path}")
        }
        None => target.to_string(),
    };
    let prefix = format!("/v2/{repository}/");
    path.strip_prefix(&prefix).filter(|p| !p.is_empty() && !p.contains("..")).map(str::to_string)
}

/// Pages of the referrers API read before stopping, in case a registry keeps linking.
const MAX_REFERRER_PAGES: usize = 20;

async fn listed(registry: &mut Registry, digest: &str) -> EngineResult<(Option<Found>, Vec<Referrer>)> {
    let response = registry.request(Method::GET, &format!("referrers/{digest}"), Some(ACCEPT_INDEX)).await?;
    if response.status().is_success() {
        let name = registry.image().registry.clone();
        let (api, repository) = registry.answering();
        let mut next = response.headers().get(header::LINK).and_then(|l| l.to_str().ok()).and_then(|l| next_page(l, &api, &repository));
        let bytes = read_capped(response, MAX_MANIFEST).await.map_err(|e| unreachable(&name, e))?;
        let mut items = referrers_in(&bytes, Found::Api)?;
        for _ in 1..MAX_REFERRER_PAGES {
            let Some(path) = next.take() else { break };
            let page = registry.request(Method::GET, &path, Some(ACCEPT_INDEX)).await?;
            registry.check(page.status(), "referrers")?;
            next = page.headers().get(header::LINK).and_then(|l| l.to_str().ok()).and_then(|l| next_page(l, &api, &repository));
            let bytes = read_capped(page, MAX_MANIFEST).await.map_err(|e| unreachable(&name, e))?;
            items.extend(referrers_in(&bytes, Found::Api)?);
        }
        return Ok((Some(Found::Api), items));
    }
    if !referrers_unsupported(response.status()) {
        registry.check(response.status(), "referrers")?;
    }
    match by_tag(registry, &referrers_tag(digest)).await? {
        Some(index) => Ok((Some(Found::TagSchema), referrers_in(&index.bytes, Found::TagSchema)?)),
        None => Ok((None, Vec::new())),
    }
}

/// Cosign's tags for a digest. HEAD only: it names the digest and type without counting as a pull.
async fn cosign_tags(image: &ImageRef, digest: &str) -> Vec<Referrer> {
    let probe = |suffix: &'static str, category: Category| {
        let image = image.clone();
        let tag = format!("{}.{suffix}", referrers_tag(digest));
        async move {
            let mut registry = Registry::new(image).ok()?;
            let head = registry.request(Method::HEAD, &format!("manifests/{tag}"), Some(ACCEPT_MANIFESTS)).await.ok()?;
            if !head.status().is_success() {
                return None;
            }
            let digest = digest_header(&head)?;
            let media_type = content_type(&head).unwrap_or_default();
            let size = head.headers().get(header::CONTENT_LENGTH).and_then(|v| v.to_str().ok()?.parse().ok()).unwrap_or(0);
            let entry = Entry {
                kind: kind_of(&media_type),
                media_type,
                digest,
                size,
                platform: None,
                os_version: None,
                artifact_type: None,
                annotations: BTreeMap::new(),
                describes: None,
            };
            Some(Referrer { entry, category, created: None, found: Found::CosignTag, tag: Some(tag) })
        }
    };
    let (sig, att, sbom) = tokio::join!(probe("sig", Category::Signature), probe("att", Category::Attestation), probe("sbom", Category::Sbom));
    [sig, att, sbom].into_iter().flatten().collect()
}

/// Everything that refers to `repo@digest`: the registry's referrers (or its fallback tag),
/// cosign's tags and, given the index it came from, BuildKit's attestations.
pub async fn referrers(input: &str, index: Option<&str>) -> EngineResult<Referrers> {
    let image = digest_reference(input)?;
    let digest = image.reference.clone();
    let mut registry = Registry::new(image.clone())?;
    let (listed, cosign) = tokio::join!(listed(&mut registry, &digest), cosign_tags(&image, &digest));
    let (source, mut items) = listed?;
    items.extend(cosign);
    if let Some(index) = index {
        let index = by_digest(&mut registry, index).await?;
        items.extend(attestations_in(&index.bytes, &digest));
    }
    let mut seen = HashSet::new();
    items.retain(|r| seen.insert(r.entry.digest.clone()));
    Ok(Referrers { source, items })
}

// ───────────── Tag details ─────────────

/// The SBOM a registry holds for an image, as found.
pub struct AttachedSbom {
    pub document: Vec<u8>,
}

/// SBOMs run to a few megabytes; Quayside reads up to this much of one.
const MAX_SBOM: u64 = 64 << 20;

/// Whether a layer of an attestation or referrer holds an SBOM, by its predicate type or media type.
fn holds_sbom(entry: &Entry) -> bool {
    let predicate = entry.annotations.get("in-toto.io/predicate-type").map(|p| p.to_ascii_lowercase()).unwrap_or_default();
    let media = entry.media_type.to_ascii_lowercase();
    predicate.contains("spdx") || predicate.contains("cyclonedx") || media.contains("spdx") || media.contains("cyclonedx")
}

/// The SBOM the registry holds for `input` on this computer's platform: BuildKit's attestation in
/// the image's index, an SBOM referrer, or cosign's `.sbom` tag. `None` when there isn't one.
pub async fn attached_sbom(input: &str) -> EngineResult<Option<AttachedSbom>> {
    let image = parse_reference(input)?;
    let name = format!("{}/{}", image.registry, image.repository);
    let mut registry = Registry::new(image.clone())?;
    let top = fetch_manifest(&mut registry, &image.reference).await?;
    let listed: archive::Manifest = serde_json::from_slice(&top.bytes).map_err(unreadable)?;
    let (digest, index) = match &listed.manifests {
        Some(list) => {
            let pick = choose_platform(list, None).ok_or_else(|| EngineError::InvalidInput("This image lists no platforms Quayside can read.".into()))?;
            (pick.digest.clone(), Some(top.digest.clone()))
        }
        None => (top.digest.clone(), None),
    };
    let found = referrers(&format!("{name}@{digest}"), index.as_deref()).await?;
    // BuildKit's attestation first: Docker's own images carry one, with the SBOM as a layer.
    let mut candidates: Vec<&Referrer> = found.items.iter().filter(|r| r.found == Found::Index).collect();
    candidates.extend(found.items.iter().filter(|r| r.found != Found::Index && r.category == Category::Sbom));
    candidates.extend(found.items.iter().filter(|r| r.found != Found::Index && r.category == Category::Attestation));
    for referrer in candidates {
        let manifest = by_digest(&mut registry, &referrer.entry.digest).await?;
        let Ok(described) = describe(&manifest.bytes, manifest.media_type.as_deref()) else { continue };
        let whole_artifact = referrer.category == Category::Sbom;
        let Some(layer) = described.layers.iter().find(|l| holds_sbom(l) || (whole_artifact && described.layers.len() == 1)) else { continue };
        let blob = fetch_blob(&mut registry, &layer.digest, MAX_SBOM).await?;
        return Ok(Some(AttachedSbom { document: blob.bytes.to_vec() }));
    }
    Ok(None)
}

// ───────────── Tag details ─────────────

/// What the tag list shows for a tag the registry's own API didn't describe.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TagDetails {
    /// The tag's digest: its index, or its manifest for single-platform images.
    pub digest: String,
    /// The platform measured, and its manifest's digest.
    pub platform: Option<String>,
    pub platform_digest: String,
    pub size: Option<u64>,
    pub created: Option<String>,
    /// The config's date is the Unix epoch on purpose (a reproducible build), not missing.
    pub reproducible: bool,
    pub platforms: Vec<String>,
    /// The Windows builds its Windows images are for, such as `10.0.20348.2655`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub os_versions: Vec<String>,
}

/// The Windows builds in an index's platforms, or in a single image's config.
fn os_versions(list: Option<&[archive::Descriptor]>, config: Option<&archive::ImageConfig>) -> Vec<String> {
    let mut found: Vec<String> = match list {
        Some(list) => list.iter().filter_map(|d| d.platform.as_ref()).filter(|p| p.os == "windows").filter_map(|p| p.os_version.clone()).collect(),
        None => config.filter(|c| c.os == "windows").and_then(|c| c.os_version.clone()).into_iter().collect(),
    };
    found.retain(|v| !v.is_empty());
    found.sort();
    found.dedup();
    found
}

/// A tag's size and date, measured on this computer's platform (or the one most people mean).
pub async fn tag_details(input: &str) -> EngineResult<TagDetails> {
    let _permit = TAG_READS.acquire().await.map_err(|e| EngineError::Io(e.to_string()))?;
    let image = parse_reference(input)?;
    let mut registry = Registry::new(image.clone())?;
    let top = fetch_manifest(&mut registry, &image.reference).await?;
    let top_digest = top.digest.clone();
    if let Some(known) = DETAILS.lock_safe().get(&top_digest) {
        return Ok(known.clone());
    }
    let listed: archive::Manifest = serde_json::from_slice(&top.bytes).map_err(unreadable)?;
    let (manifest, platform, platforms) = match &listed.manifests {
        Some(list) => {
            let platforms = list.iter().filter_map(|d| d.platform.as_ref()).filter(|p| p.os != "unknown").map(Platform::label).collect();
            let pick = choose_platform(list, None).ok_or_else(|| EngineError::InvalidInput("This image lists no platforms Quayside can read.".into()))?;
            let label = pick.platform.as_ref().map(Platform::label).filter(|l| !l.is_empty());
            (by_digest(&mut registry, &pick.digest.clone()).await?, label, platforms)
        }
        None => (top, None, Vec::new()),
    };
    let single: archive::Manifest = serde_json::from_slice(&manifest.bytes).map_err(unreadable)?;
    let config = match single.config.as_ref().filter(|c| kind_of(&c.media_type) == Kind::Config) {
        Some(c) => Some(fetch_blob(&mut registry, &c.digest, MAX_BLOB).await?),
        None => None,
    };
    let (size, created, reproducible) = size_created_reproducible(&manifest.bytes, config.as_ref().map(|c| c.bytes.as_slice()));
    let image_config = config.as_ref().and_then(|c| serde_json::from_slice::<archive::ImageConfig>(&c.bytes).ok());
    let platform = platform.or_else(|| image_config.as_ref().and_then(|c| c.platform()));
    let os_versions = os_versions(listed.manifests.as_deref(), image_config.as_ref());
    let details = TagDetails { digest: top_digest.clone(), platform, platform_digest: manifest.digest, size, created, reproducible, platforms, os_versions };
    let mut known = DETAILS.lock_safe();
    if known.len() > 2048 {
        known.clear();
    }
    known.insert(top_digest, details.clone());
    Ok(details)
}

// ───────────── Commands ─────────────

/// One platform a reference offers, with its Windows build when it's a Windows image.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PlatformOs {
    pub platform: String,
    pub os: String,
    pub architecture: String,
    pub os_version: Option<String>,
}

/// Each platform a reference offers: from its index, or for a single image, from its config.
pub async fn platforms_os(input: &str) -> EngineResult<Vec<PlatformOs>> {
    let image = parse_reference(input)?;
    let mut registry = Registry::new(image.clone())?;
    let top = fetch_manifest(&mut registry, &image.reference).await?;
    let listed: archive::Manifest = serde_json::from_slice(&top.bytes).map_err(unreadable)?;
    if let Some(list) = &listed.manifests {
        return Ok(list
            .iter()
            .filter_map(|d| d.platform.as_ref())
            .filter(|p| !p.os.is_empty() && p.os != "unknown")
            .map(|p| PlatformOs {
                platform: p.label(),
                os: p.os.clone(),
                architecture: p.architecture.clone(),
                os_version: p.os_version.clone().filter(|v| !v.is_empty()),
            })
            .collect());
    }
    let Some(config) = listed.config.as_ref().filter(|c| kind_of(&c.media_type) == Kind::Config) else { return Ok(Vec::new()) };
    let config: archive::ImageConfig = serde_json::from_slice(&fetch_blob(&mut registry, &config.digest, MAX_BLOB).await?.bytes).map_err(unreadable)?;
    Ok(vec![PlatformOs {
        platform: config.platform().unwrap_or_default(),
        os: config.os.clone(),
        architecture: config.architecture.clone(),
        os_version: config.os_version.clone().filter(|v| !v.is_empty()),
    }])
}

#[crate::telemetry::command]
pub async fn registry_manifest(reference: String) -> EngineResult<ManifestView> {
    manifest(&reference).await
}

#[crate::telemetry::command]
pub async fn registry_blob(reference: String) -> EngineResult<BlobView> {
    blob(&reference).await
}

#[crate::telemetry::command]
pub async fn registry_referrers(reference: String, index: Option<String>) -> EngineResult<Referrers> {
    referrers(&reference, index.as_deref()).await
}

#[crate::telemetry::command]
pub async fn registry_tag_details(reference: String) -> EngineResult<TagDetails> {
    tag_details(&reference).await
}

// ───────────── For agents ─────────────

/// Picks fields people ask about from an image config, leaving out the long history.
fn config_summary(bytes: &[u8]) -> Value {
    let config: Value = serde_json::from_slice(bytes).unwrap_or_default();
    let inner = config.get("config").cloned().unwrap_or_default();
    let pick =
        |v: &Value, keys: &[&str]| Value::Object(keys.iter().filter_map(|k| v.get(*k).filter(|x| !x.is_null()).map(|x| (k.to_string(), x.clone()))).collect());
    let mut out = pick(&config, &["created", "os", "architecture", "variant", "author"]);
    out["config"] = pick(&inner, &["User", "Env", "Entrypoint", "Cmd", "WorkingDir", "ExposedPorts", "Volumes", "Labels", "StopSignal"]);
    out["historySteps"] = json!(config.get("history").and_then(Value::as_array).map_or(0, Vec::len));
    out
}

/// What the MCP tool `get_registry_manifest` answers: the digest a reference resolves to on each
/// platform, one platform's layers and config, and what refers to it.
pub async fn summary(input: &str, platform: Option<&str>) -> EngineResult<Value> {
    let image = parse_reference(input)?;
    let name = format!("{}/{}", image.registry, image.repository);
    let top = manifest(input).await?;
    let mut out = json!({ "reference": input, "digest": top.digest, "mediaType": top.described.media_type, "verified": top.verified });
    let (chosen, index) = if top.described.kind == Kind::Index {
        let listed: archive::Manifest = serde_json::from_str(&top.text).map_err(unreadable)?;
        let list = listed.manifests.unwrap_or_default();
        let images: Vec<&Entry> = top.described.manifests.iter().filter(|e| e.describes.is_none() && e.platform.is_some()).collect();
        out["platforms"] = json!(images.iter().map(|e| json!({ "platform": e.platform, "digest": e.digest, "size": e.size })).collect::<Vec<_>>());
        let pick = choose_platform(&list, platform).ok_or_else(|| EngineError::InvalidInput("This image lists no platforms Quayside can read.".into()))?;
        let label = pick.platform.as_ref().map(Platform::label).unwrap_or_default();
        if let Some(wanted) = platform.filter(|w| *w != label) {
            let offered: Vec<String> = images.iter().filter_map(|e| e.platform.clone()).collect();
            return Err(EngineError::InvalidInput(format!("{input} has no {wanted} image. It has {}.", offered.join(", "))));
        }
        (manifest(&format!("{name}@{}", pick.digest)).await?, Some(top.digest.clone()))
    } else {
        (top, None)
    };
    let mut registry = Registry::new(parse_reference(&format!("{name}@{}", chosen.digest))?)?;
    let config = match chosen.described.config.as_ref().filter(|c| c.kind == Kind::Config) {
        Some(c) => Some(config_summary(&fetch_blob(&mut registry, &c.digest, MAX_BLOB).await?.bytes)),
        None => None,
    };
    let referrers = match referrers(&format!("{name}@{}", chosen.digest), index.as_deref()).await {
        Ok(r) => json!(r.items.iter().map(|r| json!({ "category": r.category, "artifactType": r.entry.artifact_type, "mediaType": r.entry.media_type, "digest": r.entry.digest, "created": r.created, "tag": r.tag })).collect::<Vec<_>>()),
        Err(e) => json!({ "error": e.to_string() }),
    };
    let platform_label = config
        .as_ref()
        .map(|c| [c.get("os"), c.get("architecture"), c.get("variant")].into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join("/"))
        .filter(|l| !l.is_empty());
    out["manifest"] = json!({
        "digest": chosen.digest,
        "mediaType": chosen.described.media_type,
        "artifactType": chosen.described.artifact_type,
        "platform": platform_label,
        "layers": chosen.described.layers.iter().map(|l| json!({ "digest": l.digest, "mediaType": l.media_type, "size": l.size })).collect::<Vec<_>>(),
        "layersSize": chosen.described.layers_size,
        "annotations": chosen.described.annotations,
    });
    out["config"] = config.unwrap_or(Value::Null);
    out["referrers"] = referrers;
    Ok(out)
}

#[cfg(test)]
pub(crate) mod tests;
