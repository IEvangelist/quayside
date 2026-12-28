//! Image updates: whether a newer image is published for each local image's tag, what taking it
//! changes, who signed it, and taking it (or going back).
//!
//! A check is registry-side and never pulls anything: a HEAD request for the tag's manifest,
//! through the shared client and the registry's sign-in, names the digest the tag points at now,
//! and that's compared with the digests the engine recorded when it pulled the image
//! (`RepoDigests`). Docker Hub doesn't count HEAD requests toward its pull limit. Only for a tag
//! that moved is a little more read: when it was published and, for an index, whether this
//! computer's platform changed at all. Answers are kept in `image-updates.json` for six hours, so
//! opening a page never contacts a registry.
//!
//! Everything here takes a `Backend` and a data folder rather than Tauri state, so the commands,
//! the MCP tools and a command line can all drive it.

pub mod apply;
#[cfg(test)]
mod live;
pub mod preview;
#[cfg(test)]
mod tests;
pub mod trust;

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};

use reqwest::{Method, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::{State, ipc::Channel};
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;

use super::{
    oci,
    remote::{ACCEPT_MANIFESTS, ImageRef, MAX_MANIFEST, Registry, parse_reference, sha256},
};
use crate::{
    engine::{
        Backend,
        error::{EngineError, EngineResult},
        model::{EngineKind, Image},
    },
    http::read_capped,
    locks::LockExt,
    state::AppState,
    telemetry::TimedSend,
};

/// Where checks, previews' findings and updates taken are kept, in the data folder.
pub const FILE: &str = "image-updates.json";
/// How long a registry's answer stands before a check asks again.
pub const TTL_MS: u64 = 6 * 60 * 60 * 1000;
/// How long the image an update replaced is kept, so the update can be rolled back.
pub const HOLD_MS: u64 = 7 * 24 * 60 * 60 * 1000;
/// Registry requests in flight at once, across every check.
static REQUESTS: Semaphore = Semaphore::const_new(4);
/// The longest one tag's check may take, its sign-in included.
const TAG_TIMEOUT: Duration = Duration::from_secs(30);
/// Results go to the window at most this often, gathered.
const BATCH: Duration = Duration::from_millis(100);
/// The most references one check takes.
const MAX_REFS: usize = 2000;
/// What's kept of answers nobody has asked about in a while.
const FORGET_MS: u64 = 30 * 24 * 60 * 60 * 1000;

pub fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or_default()
}

// ───────────── What a check finds ─────────────

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[serde(rename_all = "camelCase")]
pub enum Status {
    UpToDate,
    UpdateAvailable,
    /// The registry has no such tag (any more).
    NotFound,
    /// The registry wants a sign-in Quayside doesn't have.
    NeedsSignIn,
    /// The registry couldn't be reached or answered something else.
    Error,
    /// Built or loaded here: the engine recorded no registry digest to compare with.
    Local,
}

/// Why a tag couldn't be read.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Problem {
    pub status: Status,
    pub message: String,
}

/// What a registry said about a tag. It's about the registry, so every engine shares it.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Remote {
    pub checked_ms: u64,
    /// The tag's digest: its index, or its manifest for a single-platform image.
    #[serde(default)]
    pub digest: Option<String>,
    #[serde(default)]
    pub media_type: Option<String>,
    /// For an index: the digests of the platform images it lists that Quayside read, so an index
    /// that changed only for other platforms reads as up to date here.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub manifests: Vec<String>,
    /// When the digest was published: Docker Hub's push date, or the date in the image's config.
    #[serde(default)]
    pub published: Option<String>,
    #[serde(default)]
    pub problem: Option<Problem>,
}

impl Remote {
    fn failed(checked_ms: u64, status: Status, message: String) -> Self {
        Remote { checked_ms, problem: Some(Problem { status, message }), ..Default::default() }
    }

    fn fresh(&self, now_ms: u64) -> bool {
        now_ms.saturating_sub(self.checked_ms) < TTL_MS
    }
}

/// What the engine recorded about a local image when it was pulled.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Local {
    /// `RepoDigests`: `repository@sha256:…` for each registry digest it was pulled as.
    #[serde(default)]
    pub digests: Vec<String>,
    #[serde(default)]
    pub platform: Option<String>,
    #[serde(default)]
    pub created: Option<String>,
}

/// One image reference on one engine, as the Images page shows it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Check {
    /// As the engine lists it, such as `postgres:17-alpine`.
    pub reference: String,
    pub image_id: String,
    pub status: Status,
    /// The registry digest the local image was pulled as.
    #[serde(default)]
    pub current: Option<String>,
    /// The digest the tag points at now.
    #[serde(default)]
    pub latest: Option<String>,
    #[serde(default)]
    pub published: Option<String>,
    #[serde(default)]
    pub message: Option<String>,
    pub registry: String,
    pub checked_ms: u64,
}

/// What a preview or a signature check learned about one update, kept so insights can say it
/// without asking a registry again.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Facts {
    /// The digest the update replaces.
    pub current: String,
    /// Critical vulnerabilities the update fixes, and new ones it brings, when both were scanned.
    #[serde(default)]
    pub fixes_critical: Option<u32>,
    #[serde(default)]
    pub new_critical: Option<u32>,
    /// Whether each side carries a signature.
    #[serde(default)]
    pub signed: Option<bool>,
    #[serde(default)]
    pub current_signed: Option<bool>,
    pub at_ms: u64,
}

/// An update Quayside took, so it can be rolled back.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Applied {
    pub engine: EngineKind,
    pub reference: String,
    /// The image the update replaced, and the registry digest it was pulled as.
    pub previous_id: String,
    #[serde(default)]
    pub previous_digest: Option<String>,
    /// The image the update pulled, and its digest.
    pub id: String,
    pub digest: String,
    /// Containers recreated on the new image, by name.
    #[serde(default)]
    pub containers: Vec<String>,
    pub at_ms: u64,
    /// Until when the previous image is kept.
    pub until_ms: u64,
    #[serde(default)]
    pub rolled_back_ms: Option<u64>,
    /// The save points it took of its containers' volumes before replacing them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saved: Option<Saved>,
}

/// Save points an update took together, so Roll Back can put the data back as it was before.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Saved {
    /// What a restore names them by (`savepoints::Target::Group`).
    pub group: String,
    pub volumes: Vec<String>,
}

/// `image-updates.json`.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Store {
    /// By `registry/repository:tag`.
    #[serde(default)]
    pub remote: BTreeMap<String, Remote>,
    /// By engine (`docker`, `wslc`…), then image ID.
    #[serde(default)]
    pub local: BTreeMap<String, BTreeMap<String, Local>>,
    /// The latest results by engine.
    #[serde(default)]
    pub checks: BTreeMap<String, Vec<Check>>,
    /// When each engine's images were last all checked.
    #[serde(default)]
    pub checked_ms: BTreeMap<String, u64>,
    /// By the digest an update would take.
    #[serde(default)]
    pub facts: BTreeMap<String, Facts>,
    #[serde(default)]
    pub applied: Vec<Applied>,
}

impl Store {
    /// Drops what no longer matters: answers and findings nobody used in a month, and updates
    /// whose previous image is no longer kept.
    fn tidy(&mut self, now_ms: u64) {
        self.remote.retain(|_, r| now_ms.saturating_sub(r.checked_ms) < FORGET_MS);
        self.facts.retain(|_, f| now_ms.saturating_sub(f.at_ms) < FORGET_MS);
        self.applied.retain(|a| a.until_ms > now_ms);
    }

    /// The newest update of `reference` on `engine` that can still be rolled back.
    pub fn undoable(&self, engine: EngineKind, reference: &str, now_ms: u64) -> Option<&Applied> {
        let key = target(reference).map(|t| t.key);
        self.applied.iter().rev().find(|a| {
            a.engine == engine && (a.reference == reference || target(&a.reference).map(|t| t.key) == key) && a.rolled_back_ms.is_none() && a.until_ms > now_ms
        })
    }
}

pub fn engine_key(kind: EngineKind) -> String {
    serde_json::to_value(kind).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default()
}

static STORES: LazyLock<Mutex<HashMap<PathBuf, Store>>> = LazyLock::new(Default::default);

fn store_path(data_dir: &Path) -> PathBuf {
    data_dir.join(FILE)
}

/// The store as last saved.
pub fn read(data_dir: &Path) -> Store {
    let path = store_path(data_dir);
    let mut stores = STORES.lock_safe();
    stores.entry(path.clone()).or_insert_with(|| crate::persist::load_json(&path).unwrap_or_default()).clone()
}

/// Changes the store and saves it.
pub fn change<T>(data_dir: &Path, f: impl FnOnce(&mut Store) -> T) -> T {
    let path = store_path(data_dir);
    let mut stores = STORES.lock_safe();
    let store = stores.entry(path.clone()).or_insert_with(|| crate::persist::load_json(&path).unwrap_or_default());
    let out = f(store);
    store.tidy(now_ms());
    if let Err(e) = crate::persist::write_json(&path, store) {
        crate::telemetry::warn("save image updates", path.display(), &e.to_string());
    }
    out
}

// ───────────── Reading a tag ─────────────

/// A tag a check reads, with the key its answer is kept under.
#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub image: ImageRef,
    /// `registry/repository:tag`.
    pub key: String,
}

/// The tag `reference` names, or `None` for a digest or something that isn't a reference.
pub fn target(reference: &str) -> Option<Target> {
    let image = parse_reference(reference).ok()?;
    if image.reference.starts_with("sha256:") {
        return None;
    }
    let key = format!("{}/{}:{}", image.registry, image.repository, image.reference);
    Some(Target { image, key })
}

/// The image the engine lists for `tag`, with the name it lists it under, which is how the window
/// names it: `alpine:3.21` and `docker.io/library/alpine:3.21` find the same image.
pub fn find_listed(images: Vec<Image>, tag: &Target) -> Option<(String, Image)> {
    images.into_iter().find_map(|i| {
        let listed = format!("{}:{}", i.repository.as_deref()?, i.tag.as_deref()?);
        (target(&listed)?.key == tag.key).then_some((listed, i))
    })
}

/// Whether a container was created from `tag`, or runs the image `id`. WSL Containers keeps the
/// name a container was created with as it was written, so `docker.io/library/alpine:3.21` is
/// the same tag as `alpine:3.21`.
pub fn runs(container_image: &str, tag: &Target, id: &str) -> bool {
    crate::engine::disk::uses_image(container_image, None, id) || target(container_image).is_some_and(|t| t.key == tag.key)
}

/// What a registry's status for a tag means. Docker Hub answers a repository that doesn't exist
/// as if it were private, so for its official images (`library/`), that means there's no such image.
pub fn problem(image: &ImageRef, status: StatusCode) -> Option<Problem> {
    let (registry, repository, tag) = (&image.registry, &image.repository, &image.reference);
    let (status, message) = match status {
        s if s.is_success() => return None,
        StatusCode::NOT_FOUND => (Status::NotFound, format!("{registry} has no tag {tag} for {repository}.")),
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN if registry == "docker.io" && repository.starts_with("library/") => {
            (Status::NotFound, format!("Docker Hub has no official image named {}.", repository.trim_start_matches("library/")))
        }
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
            (Status::NeedsSignIn, format!("{registry} wants a sign-in to read {repository}. Sign in under Settings > Registries."))
        }
        StatusCode::TOO_MANY_REQUESTS => (Status::Error, format!("{registry} is limiting requests right now. Try again in a few minutes.")),
        s => (Status::Error, format!("{registry} answered {s}.")),
    };
    Some(Problem { status, message })
}

/// Reads the digest a tag points at: HEAD, which names it without counting as a pull, or GET
/// from a registry that answers HEAD without naming it.
async fn read_tag(image: &ImageRef) -> Remote {
    let checked_ms = now_ms();
    let error = |e: EngineError| Remote::failed(checked_ms, Status::Error, e.to_string());
    let mut registry = match Registry::new(image.clone()) {
        Ok(r) => r,
        Err(e) => return error(e),
    };
    let path = format!("manifests/{}", image.reference);
    let head = match registry.request(Method::HEAD, &path, Some(ACCEPT_MANIFESTS)).await {
        Ok(r) => r,
        Err(e) => return error(e),
    };
    if let Some(problem) = problem(image, head.status()) {
        return Remote { checked_ms, problem: Some(problem), ..Default::default() };
    }
    if let Some(digest) = oci::digest_header(&head) {
        return Remote { checked_ms, digest: Some(digest), media_type: oci::content_type(&head), ..Default::default() };
    }
    let response = match registry.request(Method::GET, &path, Some(ACCEPT_MANIFESTS)).await {
        Ok(r) => r,
        Err(e) => return error(e),
    };
    if let Some(problem) = problem(image, response.status()) {
        return Remote { checked_ms, problem: Some(problem), ..Default::default() };
    }
    let (claimed, media_type) = (oci::digest_header(&response), oci::content_type(&response));
    let bytes = match read_capped(response, MAX_MANIFEST).await {
        Ok(b) => b,
        Err(e) => return Remote::failed(checked_ms, Status::Error, format!("Couldn't read {}'s manifest: {e}", image.registry)),
    };
    let digest = sha256(&bytes);
    if claimed.is_some_and(|c| c != digest) {
        return Remote::failed(checked_ms, Status::Error, format!("{} sent a manifest that doesn't match its digest.", image.registry));
    }
    Remote { checked_ms, digest: Some(digest), media_type, ..Default::default() }
}

const HUB_API: &str = "https://hub.docker.com/v2";

/// Docker Hub's own record of a tag: when it was pushed and the digest of each platform's image.
/// Its API doesn't count toward the registry's pull limit.
async fn hub_tag(image: &ImageRef, digest: &str) -> Option<(Option<String>, Vec<String>)> {
    #[derive(Deserialize)]
    struct HubImage {
        #[serde(default)]
        digest: Option<String>,
    }
    #[derive(Deserialize)]
    struct HubTag {
        #[serde(default)]
        digest: Option<String>,
        #[serde(default)]
        tag_last_pushed: Option<String>,
        #[serde(default)]
        last_updated: Option<String>,
        #[serde(default)]
        images: Vec<HubImage>,
    }
    let url = format!("{HUB_API}/repositories/{}/tags/{}", image.repository, image.reference);
    let client = crate::http::client(crate::http::Purpose::Api(Duration::from_secs(10))).ok()?;
    let response = client.get(&url).send_timed().await.ok()?;
    if !response.status().is_success() {
        return None;
    }
    let tag: HubTag = crate::http::json_capped(response, 1 << 20).await.ok()?;
    // The Hub's record can trail the registry by a moment; its facts are this digest's only if they agree.
    if tag.digest.as_deref() != Some(digest) {
        return None;
    }
    Some((tag.tag_last_pushed.or(tag.last_updated), tag.images.into_iter().filter_map(|i| i.digest).collect()))
}

/// When a digest was published, and the digests of the platform images it lists that were read.
async fn details(image: &ImageRef, digest: &str) -> (Option<String>, Vec<String>) {
    if image.registry == "docker.io" {
        return hub_tag(image, digest).await.unwrap_or_default();
    }
    let reference = format!("{}/{}@{digest}", image.registry, image.repository);
    match oci::tag_details(&reference).await {
        Ok(d) => (d.created, Some(d.platform_digest).filter(|p| p != digest).into_iter().collect()),
        Err(_) => (None, Vec::new()),
    }
}

/// Reads a tag, and for one that moved, when it was published and its platform images.
async fn fetch(target: &Target, current: &[String], known: Option<Remote>) -> Remote {
    let mut remote = read_tag(&target.image).await;
    let Some(digest) = remote.digest.clone() else { return remote };
    if current.contains(&digest) {
        return remote;
    }
    // A digest seen before keeps what was read about it.
    if let Some(known) = known.filter(|k| k.digest.as_deref() == Some(digest.as_str()) && (k.published.is_some() || !k.manifests.is_empty())) {
        remote.published = known.published;
        remote.manifests = known.manifests;
        return remote;
    }
    let (published, manifests) = details(&target.image, &digest).await;
    remote.published = published;
    remote.manifests = manifests;
    remote
}

// ───────────── What the engine has ─────────────

/// The parts of an image's `inspect` a check reads, with its ID. Docker, Podman and WSL
/// Containers name these fields the same way.
pub fn local_of(value: &Value) -> Option<(String, Local)> {
    let field = |name: &str| value.as_object().and_then(|o| o.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v));
    let text = |name: &str| field(name).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
    let id = text("Id")?;
    let digests = field("RepoDigests").and_then(Value::as_array).map(|a| a.iter().filter_map(|d| d.as_str().map(str::to_string)).collect()).unwrap_or_default();
    let platform = match (text("Os"), text("Architecture")) {
        (Some(os), Some(arch)) => Some([Some(os), Some(arch), text("Variant")].into_iter().flatten().collect::<Vec<_>>().join("/")),
        _ => None,
    };
    Some((id_key(&id), Local { digests, platform, created: text("Created") }))
}

/// An image ID as the store keys it: `sha256:` and the hex, whether or not the engine wrote the prefix.
pub fn id_key(id: &str) -> String {
    crate::pins::full_id(id).unwrap_or_else(|| id.trim().to_string())
}

/// The registry digests the engine recorded for `image`'s repository.
pub fn current_digests(local: &Local, image: &ImageRef) -> Vec<String> {
    local
        .digests
        .iter()
        .filter_map(|d| {
            let (name, digest) = d.rsplit_once('@')?;
            let named = parse_reference(name).ok()?;
            (named.registry == image.registry && named.repository == image.repository).then(|| digest.to_string())
        })
        .collect()
}

/// Reads what the engine recorded about the images Quayside doesn't know yet, in one `inspect`.
async fn learn(backend: &Backend, known: &BTreeMap<String, Local>, ids: &[String]) -> BTreeMap<String, Local> {
    let wanted: Vec<String> = ids.iter().filter(|id| !known.contains_key(&id_key(id))).cloned().collect::<BTreeSet<_>>().into_iter().collect();
    let mut found = BTreeMap::new();
    if wanted.is_empty() {
        return found;
    }
    let values = match backend.inspect_images(&wanted).await {
        Ok(v) => v,
        // One image going away between the list and the inspect fails the whole call; ask one at a time.
        Err(_) => {
            let mut each = Vec::new();
            for id in &wanted {
                if let Ok(mut v) = backend.inspect_images(std::slice::from_ref(id)).await {
                    each.append(&mut v);
                }
            }
            each
        }
    };
    for value in &values {
        if let Some((id, local)) = local_of(value) {
            found.insert(id, local);
        }
    }
    found
}

/// One row of the result: a tagged image and what its tag's registry said.
pub fn check_of(reference: &str, image_id: &str, local: Option<&Local>, target: &Target, remote: Option<&Remote>) -> Check {
    let current_all = local.map(|l| current_digests(l, &target.image)).unwrap_or_default();
    let mut check = Check {
        reference: reference.to_string(),
        image_id: image_id.to_string(),
        status: Status::Local,
        current: current_all.first().cloned(),
        latest: None,
        published: None,
        message: None,
        registry: target.image.registry.clone(),
        checked_ms: remote.map_or(0, |r| r.checked_ms),
    };
    if current_all.is_empty() {
        check.message = Some("Built or loaded on this computer, so there's no registry copy to compare with.".into());
        return check;
    }
    let Some(remote) = remote else {
        check.status = Status::Error;
        check.message = Some("Not checked yet.".into());
        return check;
    };
    if let Some(problem) = &remote.problem {
        check.status = problem.status;
        check.message = Some(problem.message.clone());
        return check;
    }
    let Some(latest) = remote.digest.clone() else {
        check.status = Status::Error;
        check.message = Some(format!("{} didn't name the tag's digest.", target.image.registry));
        return check;
    };
    let id = id_key(image_id);
    let same = current_all.contains(&latest) || id == latest || remote.manifests.iter().any(|m| current_all.contains(m) || id == *m);
    if same {
        check.status = Status::UpToDate;
        check.current = Some(latest.clone());
    } else {
        check.status = Status::UpdateAvailable;
        check.published = remote.published.clone();
    }
    check.latest = Some(latest);
    check
}

// ───────────── Checking ─────────────

#[derive(Serialize, Clone, Debug)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum CheckEvent {
    Started { total: usize },
    Checked { checks: Vec<Check>, done: usize, total: usize },
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub checked: usize,
    pub available: usize,
    /// Tags that couldn't be read: not found, sign-in needed, or an error.
    pub problems: usize,
    /// Answered from the last six hours' answers.
    pub cached: usize,
    pub elapsed_ms: u64,
}

/// One check at a time per engine.
static RUNNING: LazyLock<Mutex<BTreeSet<String>>> = LazyLock::new(Default::default);

struct Running(String);

impl Drop for Running {
    fn drop(&mut self) {
        RUNNING.lock_safe().remove(&self.0);
    }
}

/// A tagged image the check covers.
struct Row {
    reference: String,
    id: String,
    target: Target,
    /// The registry digests it was pulled as; empty for an image built here.
    current: Vec<String>,
}

/// Checks the engine's tagged images, or those `refs` names, for updates. Answers less than six
/// hours old are used unless `force`. Results stream through `emit` as they come.
pub async fn check(
    backend: &Backend,
    data_dir: &Path,
    refs: Option<&[String]>,
    force: bool,
    token: &CancellationToken,
    emit: impl FnMut(CheckEvent) + Send,
) -> EngineResult<Summary> {
    let key = engine_key(backend.kind);
    if !RUNNING.lock_safe().insert(key.clone()) {
        return Err(EngineError::InvalidInput(format!("Quayside is already checking {}'s images for updates.", backend.kind.display_name())));
    }
    let _running = Running(key);
    crate::telemetry::work("images.check_updates", backend.kind.display_name(), run_check(backend, data_dir, refs, force, token, emit)).await
}

async fn run_check(
    backend: &Backend,
    data_dir: &Path,
    refs: Option<&[String]>,
    force: bool,
    token: &CancellationToken,
    mut emit: impl FnMut(CheckEvent) + Send,
) -> EngineResult<Summary> {
    let started = Instant::now();
    let engine = engine_key(backend.kind);
    if refs.is_some_and(|r| r.len() > MAX_REFS) {
        return Err(EngineError::InvalidInput(format!("Check at most {MAX_REFS} images at once.")));
    }
    let wanted: Option<BTreeSet<String>> = refs.map(|r| r.iter().filter_map(|r| target(r).map(|t| t.key)).collect());
    let images = backend.images().await?;
    let mut seen = BTreeSet::new();
    let tagged: Vec<(String, String, Target)> = images
        .iter()
        .filter_map(|i| {
            let reference = format!("{}:{}", i.repository.as_deref()?, i.tag.as_deref()?);
            let target = target(&reference)?;
            Some((reference, i.id.clone(), target))
        })
        .filter(|(reference, _, t)| wanted.as_ref().is_none_or(|w| w.contains(&t.key)) && seen.insert(reference.clone()))
        .collect();
    let total = tagged.len();
    emit(CheckEvent::Started { total });

    let store = read(data_dir);
    let mut locals = store.local.get(&engine).cloned().unwrap_or_default();
    let ids: Vec<String> = tagged.iter().map(|(_, id, _)| id.clone()).collect();
    let learned = learn(backend, &locals, &ids).await;
    locals.extend(learned);
    if token.is_cancelled() {
        return Err(EngineError::Cancelled);
    }
    let rows: Vec<Row> = tagged
        .into_iter()
        .map(|(reference, id, target)| {
            let current = locals.get(&id_key(&id)).map(|l| current_digests(l, &target.image)).unwrap_or_default();
            Row { reference, id, target, current }
        })
        .collect();

    let now = now_ms();
    let mut remotes: BTreeMap<String, Remote> = BTreeMap::new();
    let mut fetching: BTreeMap<String, (Target, Vec<String>)> = BTreeMap::new();
    for row in rows.iter().filter(|r| !r.current.is_empty()) {
        match store.remote.get(&row.target.key).filter(|r| !force && r.fresh(now)) {
            Some(r) => {
                remotes.insert(row.target.key.clone(), r.clone());
            }
            None => fetching.entry(row.target.key.clone()).or_insert_with(|| (row.target.clone(), Vec::new())).1.extend(row.current.iter().cloned()),
        }
    }
    let checks_for = |rows: &[&Row], remotes: &BTreeMap<String, Remote>| -> Vec<Check> {
        rows.iter().map(|r| check_of(&r.reference, &r.id, locals.get(&id_key(&r.id)), &r.target, remotes.get(&r.target.key))).collect()
    };
    // What's known already goes first: answers from the last six hours, and images built here.
    let ready: Vec<&Row> = rows.iter().filter(|r| r.current.is_empty() || !fetching.contains_key(&r.target.key)).collect();
    let mut summary = Summary { cached: ready.iter().filter(|r| !r.current.is_empty()).count(), ..Default::default() };
    let mut pending = checks_for(&ready, &remotes);
    let mut done = pending.len();
    let mut results: Vec<Check> = Vec::with_capacity(total);

    let mut set = tokio::task::JoinSet::new();
    for (key, (target, current)) in fetching.clone() {
        let known = store.remote.get(&key).cloned();
        set.spawn(crate::telemetry::propagate(async move {
            let Ok(_permit) = REQUESTS.acquire().await else { return (key, Remote::failed(now_ms(), Status::Error, "Quayside is shutting down.".into())) };
            let remote = match tokio::time::timeout(TAG_TIMEOUT, fetch(&target, &current, known)).await {
                Ok(r) => r,
                Err(_) => Remote::failed(now_ms(), Status::Error, format!("{} didn't answer within {} seconds.", target.image.registry, TAG_TIMEOUT.as_secs())),
            };
            (key, remote)
        }));
    }
    let mut tick = tokio::time::interval(BATCH);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            _ = token.cancelled() => {
                set.abort_all();
                return Err(EngineError::Cancelled);
            }
            _ = tick.tick() => {
                if !pending.is_empty() {
                    results.extend(pending.iter().cloned());
                    emit(CheckEvent::Checked { checks: std::mem::take(&mut pending), done, total });
                }
            }
            joined = set.join_next() => {
                let Some(joined) = joined else { break };
                let Ok((key, remote)) = joined else { continue };
                remotes.insert(key.clone(), remote);
                let answered: Vec<&Row> = rows.iter().filter(|r| r.target.key == key && !r.current.is_empty()).collect();
                let checks = checks_for(&answered, &remotes);
                done += checks.len();
                pending.extend(checks);
            }
        }
    }
    if !pending.is_empty() {
        results.extend(pending.iter().cloned());
        emit(CheckEvent::Checked { checks: std::mem::take(&mut pending), done, total });
    }

    for c in &results {
        match c.status {
            Status::UpdateAvailable => summary.available += 1,
            Status::NotFound | Status::NeedsSignIn | Status::Error => summary.problems += 1,
            Status::UpToDate | Status::Local => {}
        }
    }
    summary.checked = results.len();
    summary.elapsed_ms = started.elapsed().as_millis() as u64;

    let fetched: Vec<(String, Remote)> = remotes.into_iter().filter(|(k, _)| fetching.contains_key(k)).collect();
    let listed: BTreeSet<String> = images.iter().map(|i| id_key(&i.id)).collect();
    change(data_dir, |store| {
        store.remote.extend(fetched);
        locals.retain(|id, _| listed.contains(id));
        store.local.insert(engine.clone(), locals);
        let checks = store.checks.entry(engine.clone()).or_default();
        // A check of some images keeps the others' results.
        checks.retain(|c| listed.contains(&id_key(&c.image_id)) && !results.iter().any(|r| r.reference == c.reference));
        checks.extend(results);
        checks.sort_by(|a, b| a.reference.cmp(&b.reference));
        if refs.is_none() {
            store.checked_ms.insert(engine.clone(), now_ms());
        }
    });
    Ok(summary)
}

/// Results in the order someone acts on them: updates, then tags that couldn't be checked, then
/// the rest, each by name. Agents (`check_image_updates`) and the command line read them so.
pub fn by_urgency(checks: &mut [Check]) {
    let rank = |s: Status| match s {
        Status::UpdateAvailable => 0,
        Status::NeedsSignIn | Status::NotFound | Status::Error => 1,
        Status::UpToDate => 2,
        Status::Local => 3,
    };
    checks.sort_by(|a, b| (rank(a.status), &a.reference).cmp(&(rank(b.status), &b.reference)));
}

// ───────────── Commands ─────────────

/// What the Images page shows before anything is checked: the latest results, from disk.
#[derive(Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Updates {
    pub checks: Vec<Check>,
    /// When every image was last checked.
    pub checked_ms: Option<u64>,
    /// Updates that can be rolled back, newest first.
    pub undoable: Vec<Applied>,
}

pub fn updates(data_dir: &Path, engine: EngineKind) -> Updates {
    let store = read(data_dir);
    let key = engine_key(engine);
    let now = now_ms();
    let mut undoable: Vec<Applied> = store.applied.iter().filter(|a| a.engine == engine && a.rolled_back_ms.is_none() && a.until_ms > now).cloned().collect();
    undoable.reverse();
    Updates { checks: store.checks.get(&key).cloned().unwrap_or_default(), checked_ms: store.checked_ms.get(&key).copied(), undoable }
}

/// Checks images for updates as a cancellable job, streaming results.
#[crate::telemetry::command]
pub async fn images_check_updates(
    state: State<'_, AppState>,
    engine: EngineKind,
    refs: Option<Vec<String>>,
    force: bool,
    job_id: String,
    on_event: Channel<CheckEvent>,
) -> EngineResult<Summary> {
    let backend = state.backend_for(engine)?;
    if let Some(bad) = refs.iter().flatten().find(|r| target(r).is_none()) {
        return Err(EngineError::InvalidInput(format!("“{bad}” isn't an image tag Quayside can check.")));
    }
    let token = state.start_job(&job_id)?;
    let result = check(&backend, &state.data_dir(), refs.as_deref(), force, &token, |event| {
        let _ = on_event.send(event);
    })
    .await;
    state.finish_job(&job_id);
    crate::telemetry::outcome("image.updates_checked", "Check images for updates", &[("quayside.engine", engine.display_name().into())], &result);
    result
}

/// The latest results for an engine, without asking anyone.
#[crate::telemetry::command]
pub fn image_updates(state: State<'_, AppState>, engine: EngineKind) -> Updates {
    updates(&state.data_dir(), engine)
}
