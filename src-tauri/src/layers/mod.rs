//! Browsing the files inside image layers without running or pulling the image.
//!
//! Local images stream out of the engine's own `save` (a Docker archive, an OCI layout, or both
//! at once, as WSL Containers and Docker 25+ write), and each layer is indexed as it passes.
//! Remote images come straight from the registry: the manifest and config first, then single
//! layer blobs only when someone opens them. Either way a layer is cached once, by `diff_id`,
//! as its uncompressed tar plus a compact index, so reopening is instant and reading a file is
//! a seek.

pub(crate) mod archive;
mod cache;
mod compare;
mod efficiency;
mod history;
pub(crate) mod index;
pub mod oci;
pub(crate) mod remote;
mod tree;
pub mod updates;

use std::{
    collections::HashSet,
    fs::File,
    io::{self, BufReader, BufWriter, Read, Write},
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, State, ipc::Channel};
use tokio_util::sync::CancellationToken;

pub use archive::{RunConfig, Step};
use cache::{CACHE_CAP, Cache, digest_hex};
pub use compare::{FileRow, FileTotals, LayerDiff, LayerStatus, PackageChange, PackageDiff, Pair, Semantic, diff_packages};
pub use efficiency::{Efficiency, SuggestionKind};
pub use history::FileHistory;
use index::{Entry, Kind, LayerIndex};
pub use tree::LayerTree;

use crate::{
    engine::{
        Backend, ObjectType,
        cli::{command_error, operand},
        error::{EngineError, EngineResult},
        files::preview_limit,
        model::EngineKind,
    },
    locks::LockExt,
    state::AppState,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayerInfo {
    /// The layer's identity: the digest of its uncompressed tar.
    pub diff_id: String,
    /// Bytes to read: the uncompressed tar for local images, the compressed download for remote ones.
    pub size: u64,
    /// The registry blob (remote images only).
    pub blob: Option<String>,
    pub media_type: Option<String>,
    /// Whether its files can be browsed now.
    #[serde(default)]
    pub ready: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageLayers {
    pub reference: String,
    /// The image ID (local) or manifest digest (remote).
    pub digest: Option<String>,
    pub platform: Option<String>,
    /// Every platform a remote index offers.
    #[serde(default)]
    pub platforms: Vec<String>,
    pub layers: Vec<LayerInfo>,
    pub steps: Vec<Step>,
    pub remote: bool,
    /// What containers start with. Summaries saved before Quayside kept it don't have it.
    #[serde(default)]
    pub config: Option<RunConfig>,
}

impl ImageLayers {
    fn refreshed(mut self, cache: &Cache) -> Self {
        for layer in &mut self.layers {
            layer.ready = cache.has(&layer.diff_id);
        }
        self
    }
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Phase {
    Exporting,
    Downloading,
    Reading,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub phase: Phase,
    /// Layers finished, and how many there are (0 when unknown).
    pub done: usize,
    pub total: usize,
    /// Bytes of the current layer moved so far, and its size when known.
    pub bytes: u64,
    pub size: Option<u64>,
    /// Layers ready to browse, so the UI can show them before the whole image is read.
    pub ready: Vec<String>,
}

/// Sends progress at most every 120ms, plus every phase or layer change.
struct Reporter {
    channel: Channel<Progress>,
    state: Progress,
    last: Instant,
}

impl Reporter {
    fn new(channel: Channel<Progress>, phase: Phase, total: usize) -> Self {
        let state = Progress { phase, done: 0, total, bytes: 0, size: None, ready: Vec::new() };
        let _ = channel.send(state.clone());
        Self { channel, state, last: Instant::now() }
    }

    fn send(&mut self, force: bool) {
        if force || self.last.elapsed() >= Duration::from_millis(120) {
            let _ = self.channel.send(self.state.clone());
            self.last = Instant::now();
        }
    }

    fn start(&mut self, phase: Phase, size: Option<u64>) {
        self.state.phase = phase;
        self.state.size = size;
        self.state.bytes = 0;
        self.send(true);
    }

    fn ready(&mut self, diff_id: &str) {
        self.state.done += 1;
        self.state.ready.push(diff_id.to_string());
        self.send(true);
    }
}

/// Where layers are cached: their tars, indexes and image summaries.
pub fn cache_root(app: &AppHandle) -> EngineResult<PathBuf> {
    app.path().app_cache_dir().map(|d| crate::places::under(&d, "layers")).map_err(|e| EngineError::Io(format!("Quayside couldn't find its cache folder: {e}")))
}

fn cache_of(app: &AppHandle) -> EngineResult<Cache> {
    cache_root(app).map(Cache::new)
}

fn joined<T>(result: Result<EngineResult<T>, tauri::Error>) -> EngineResult<T> {
    result.map_err(|e| EngineError::Io(e.to_string()))?
}

fn io_error(e: io::Error) -> EngineError {
    match e.kind() {
        io::ErrorKind::InvalidInput => EngineError::InvalidInput(e.to_string()),
        _ => EngineError::Io(e.to_string()),
    }
}

fn keep(layers: &[LayerInfo]) -> HashSet<String> {
    layers.iter().map(|l| l.diff_id.clone()).collect()
}

// ───────────── Local images ─────────────

/// What Quayside already knows about a local image's layers, or nothing if it hasn't read it.
#[crate::telemetry::command]
pub async fn layers_cached(app: AppHandle, image_id: String) -> EngineResult<Option<ImageLayers>> {
    let cache = cache_of(&app)?;
    joined(tauri::async_runtime::spawn_blocking(move || Ok(cache.load_summary::<ImageLayers>(&image_id).map(|s| s.refreshed(&cache)))).await)
}

/// Reads a local image's layers through the engine's `save`, as a cancellable job.
#[crate::telemetry::command]
#[allow(clippy::too_many_arguments)]
pub async fn layers_local(
    app: AppHandle,
    state: State<'_, AppState>,
    engine: EngineKind,
    image_id: String,
    reference: String,
    layers: usize,
    job_id: String,
    on_progress: Channel<Progress>,
) -> EngineResult<ImageLayers> {
    let backend = state.backend_for(engine)?;
    let cache = cache_of(&app)?;
    let token = state.start_job(&job_id)?;
    let result = read_local(&backend, cache, &image_id, &reference, layers, &token, on_progress).await;
    state.finish_job(&job_id);
    result
}

/// `save` arguments that write the archive to stdout.
pub fn save_args(backend: &Backend, reference: &str) -> EngineResult<Vec<String>> {
    let mut args = vec!["save".to_string()];
    if backend.kind == EngineKind::Podman {
        // Without `--uncompressed`, Podman gzips every layer only for Quayside to unzip it.
        args.extend(["--format".into(), "oci-archive".into(), "--uncompressed".into()]);
    }
    args.push(operand(reference, "image")?);
    Ok(backend.argv(args))
}

/// Keeps the end of a stream, where errors are.
fn tail(mut pipe: impl Read) -> String {
    let mut kept = Vec::new();
    let mut chunk = [0u8; 8192];
    while let Ok(n) = pipe.read(&mut chunk) {
        if n == 0 {
            break;
        }
        kept.extend_from_slice(&chunk[..n]);
        if kept.len() > 128 << 10 {
            kept.drain(..kept.len() - (64 << 10));
        }
    }
    String::from_utf8_lossy(&kept).into_owned()
}

async fn read_local(
    backend: &Backend,
    cache: Cache,
    image_id: &str,
    reference: &str,
    expected: usize,
    token: &CancellationToken,
    channel: Channel<Progress>,
) -> EngineResult<ImageLayers> {
    let args = save_args(backend, reference)?;
    let _live = crate::streams::live();
    let started = crate::telemetry::start();
    let mut command = std::process::Command::new(&backend.exe);
    command.args(&args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let mut child = command.spawn()?;
    let (Some(stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else {
        let _ = child.kill();
        return Err(EngineError::Io("Quayside couldn't read the engine's output.".into()));
    };
    let child = Arc::new(Mutex::new(child));
    let errors = std::thread::spawn(move || tail(stderr));
    let killer = {
        let (child, token) = (child.clone(), token.clone());
        tauri::async_runtime::spawn(async move {
            token.cancelled().await;
            let _ = child.lock_safe().kill();
        })
    };

    let reader_cache = cache.clone();
    let read = tauri::async_runtime::spawn_blocking(move || {
        let mut reporter = Reporter::new(channel, Phase::Exporting, expected);
        let found = archive::read_archive(BufReader::with_capacity(1 << 20, stdout), &reader_cache, |event| match event {
            archive::Event::Layer { size } => reporter.start(Phase::Reading, Some(size)),
            archive::Event::Bytes(n) => {
                reporter.state.bytes = n;
                reporter.send(false);
            }
            archive::Event::Ready(diff_id) => reporter.ready(diff_id),
        })?;
        found.image()
    })
    .await;
    killer.abort();
    if !matches!(read, Ok(Ok(_))) {
        // Stop an engine still writing into a pipe nobody reads.
        let _ = child.lock_safe().kill();
    }
    let status = {
        let child = child.clone();
        tauri::async_runtime::spawn_blocking(move || child.lock_safe().wait()).await
    };
    let stderr = errors.join().unwrap_or_default();
    let result = match (read, status) {
        _ if token.is_cancelled() => Err(EngineError::Cancelled),
        (_, Ok(Ok(status))) if !status.success() => Err(command_error(&stderr, "")),
        (Ok(Ok(found)), _) => Ok(found),
        (Ok(Err(e)), _) => Err(EngineError::Io(format!("Quayside couldn't read the image archive: {e}"))),
        (Err(e), _) => Err(EngineError::Io(e.to_string())),
    };
    let kind = crate::telemetry::CallKind::Stream;
    crate::telemetry::process(kind, &backend.exe, &args, started, result.as_ref().map(|_| Some(0)));
    let (config, found) = result?;

    let config_ids = &config.rootfs.diff_ids;
    if !config_ids.is_empty() && config_ids.iter().ne(found.iter().map(|f| &f.diff_id)) {
        crate::telemetry::warn("read layers", reference, "The image's config lists different layer digests than its archive holds; Quayside shows what the archive holds.");
    }
    let layers: Vec<LayerInfo> = found.iter().map(|f| LayerInfo { diff_id: f.diff_id.clone(), size: f.tar_size, blob: None, media_type: None, ready: true }).collect();
    let summary = ImageLayers {
        reference: reference.to_string(),
        digest: Some(image_id.to_string()),
        platform: config.platform(),
        platforms: Vec::new(),
        steps: archive::steps(&config.history, layers.len()),
        layers,
        remote: false,
        config: Some(config.run_config()),
    };
    let kept = keep(&summary.layers);
    let saved = summary.clone();
    let key = image_id.to_string();
    joined(
        tauri::async_runtime::spawn_blocking(move || {
            if let Err(e) = cache.save_summary(&key, &saved) {
                crate::telemetry::warn("read layers", &key, &format!("Couldn't remember the image's layers: {e}"));
            }
            cache.evict(CACHE_CAP, &kept);
            Ok(())
        })
        .await,
    )?;
    Ok(summary)
}

// ───────────── Remote images ─────────────

/// A remote image's layers for one platform, straight from the registry.
#[crate::telemetry::command]
pub async fn layers_remote(app: AppHandle, reference: String, platform: Option<String>) -> EngineResult<ImageLayers> {
    let cache = cache_of(&app)?;
    let resolved = remote::resolve(&reference, platform.as_deref()).await?;
    let layers: Vec<LayerInfo> = resolved
        .layers
        .iter()
        .map(|l| LayerInfo { diff_id: l.diff_id.clone(), size: l.size, blob: Some(l.blob.clone()), media_type: Some(l.media_type.clone()), ready: false })
        .collect();
    let summary = ImageLayers {
        reference: reference.trim().to_string(),
        digest: Some(resolved.digest),
        platform: resolved.platform,
        platforms: resolved.platforms,
        steps: archive::steps(&resolved.config.history, layers.len()),
        layers,
        remote: true,
        config: Some(resolved.config.run_config()),
    };
    joined(tauri::async_runtime::spawn_blocking(move || Ok(summary.refreshed(&cache))).await)
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FetchLayer {
    pub blob: String,
    pub diff_id: String,
    pub size: u64,
}

/// Downloads and reads remote layers, as a cancellable job.
#[crate::telemetry::command]
pub async fn layers_fetch(
    app: AppHandle,
    state: State<'_, AppState>,
    reference: String,
    layers: Vec<FetchLayer>,
    job_id: String,
    on_progress: Channel<Progress>,
) -> EngineResult<()> {
    let cache = cache_of(&app)?;
    let token = state.start_job(&job_id)?;
    let result = fetch(cache, &reference, &layers, &token, on_progress).await;
    state.finish_job(&job_id);
    result
}

/// The most entries a downloaded layer may hold.
const MAX_LAYER_ENTRIES: usize = 2_000_000;
/// Downloaded layers may unpack to this many times their compressed size (but at least
/// `MIN_LAYER_UNPACKED`, and never more than the cache holds), so a small blob can't fill the disk.
const MAX_LAYER_RATIO: u64 = 64;
const MIN_LAYER_UNPACKED: u64 = 1 << 30;

fn unpacked_cap(compressed: u64) -> u64 {
    compressed.saturating_mul(MAX_LAYER_RATIO).clamp(MIN_LAYER_UNPACKED, CACHE_CAP)
}

/// Decompresses and indexes a downloaded blob into the cache, checking it is the layer the
/// config names.
fn index_download(cache: &Cache, blob: &Path, expected: &str, token: &CancellationToken) -> io::Result<()> {
    let file = File::open(blob)?;
    let compressed = file.metadata()?.len();
    let mut raw = BufReader::with_capacity(1 << 20, file);
    let prefix = index::peek(&mut raw, index::SNIFF_BYTES)?;
    let compression = index::sniff(&prefix).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "The registry's layer isn't a tar archive Quayside can read."))?;
    let (tar, out) = cache.temp_file()?;
    let result = (|| {
        let mut out = BufWriter::with_capacity(1 << 20, out);
        let cancelled = || token.is_cancelled();
        let limits = index::Limits { max_bytes: unpacked_cap(compressed), max_entries: MAX_LAYER_ENTRIES, cancelled: &cancelled };
        let indexed = index::index_layer_limited(io::Cursor::new(prefix).chain(raw), compression, &mut out, |_| {}, &limits)?;
        out.flush()?;
        drop(out);
        if indexed.diff_id != expected {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "The layer's contents don't match the image's config, so Quayside discarded it."));
        }
        cache.commit(expected, &tar, &indexed.index)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tar);
    }
    result
}

async fn fetch(cache: Cache, reference: &str, layers: &[FetchLayer], token: &CancellationToken, channel: Channel<Progress>) -> EngineResult<()> {
    for layer in layers {
        digest_hex(&layer.blob).map_err(io_error)?;
        digest_hex(&layer.diff_id).map_err(io_error)?;
    }
    let mut registry = remote::Registry::new(remote::parse_reference(reference)?)?;
    let mut reporter = Reporter::new(channel, Phase::Downloading, layers.len());
    for layer in layers {
        if token.is_cancelled() {
            return Err(EngineError::Cancelled);
        }
        if cache.has(&layer.diff_id) {
            cache.touch(&layer.diff_id);
            reporter.ready(&layer.diff_id);
            continue;
        }
        reporter.start(Phase::Downloading, Some(layer.size));
        let (blob, file) = cache.temp_file()?;
        let downloaded = async {
            let mut out = BufWriter::with_capacity(1 << 20, file);
            registry
                .download(&layer.blob, layer.size, &mut out, token, |n| {
                    reporter.state.bytes = n;
                    reporter.send(false);
                })
                .await?;
            out.flush()?;
            Ok::<_, EngineError>(())
        }
        .await;
        if let Err(e) = downloaded {
            let _ = std::fs::remove_file(&blob);
            return Err(e);
        }
        reporter.start(Phase::Reading, Some(layer.size));
        let (worker, path, expected, cancel) = (cache.clone(), blob.clone(), layer.diff_id.clone(), token.clone());
        let indexed = tauri::async_runtime::spawn_blocking(move || index_download(&worker, &path, &expected, &cancel)).await;
        let _ = std::fs::remove_file(&blob);
        if token.is_cancelled() {
            return Err(EngineError::Cancelled);
        }
        indexed.map_err(|e| EngineError::Io(e.to_string()))?.map_err(io_error)?;
        let _ = cache.remember_blob(&layer.blob, &layer.diff_id);
        reporter.ready(&layer.diff_id);
    }
    let kept: HashSet<String> = layers.iter().map(|l| l.diff_id.clone()).collect();
    joined(tauri::async_runtime::spawn_blocking(move || Ok(cache.evict(CACHE_CAP, &kept))).await)?;
    Ok(())
}

// ───────────── Trees and files ─────────────

/// The files of layer `layer` in `chain` (diff_ids, base first): its own changes, or
/// everything up to it.
#[crate::telemetry::command]
pub async fn layer_tree(app: AppHandle, chain: Vec<String>, layer: usize, merged: bool) -> EngineResult<LayerTree> {
    if layer >= chain.len() || chain.len() > 1024 {
        return Err(EngineError::InvalidInput("That layer isn't in this image.".into()));
    }
    for id in &chain {
        digest_hex(id).map_err(io_error)?;
    }
    let cache = cache_of(&app)?;
    joined(
        tauri::async_runtime::spawn_blocking(move || {
            let loaded: Vec<_> = chain[..=layer].iter().map(|id| if cache.has(id) { cache.load(id).ok() } else { None }).collect();
            if loaded[layer].is_none() {
                return Err(EngineError::InvalidInput("This layer hasn't been read yet.".into()));
            }
            tree::build(&loaded, layer, merged).ok_or_else(|| EngineError::InvalidInput("Read the layers below this one to see everything up to it.".into()))
        })
        .await,
    )
}

fn evicted() -> EngineError {
    EngineError::InvalidInput("This layer was cleared from Quayside's cache to save space. Open the image's files again to read it.".into())
}

// ───────────── Efficiency ─────────────

/// The step that made each layer, or an empty string where the history doesn't say.
fn instructions_of(summary: &ImageLayers) -> Vec<String> {
    let mut out = vec![String::new(); summary.layers.len()];
    for step in &summary.steps {
        if let Some(slot) = step.layer.and_then(|l| out.get_mut(l)) {
            *slot = step.instruction.clone();
        }
    }
    out
}

fn efficiency_of(cache: &Cache, chain: &[String], instructions: &[String]) -> EngineResult<Efficiency> {
    let layers = chain
        .iter()
        .map(|id| if cache.has(id) { cache.load(id).ok() } else { None })
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| EngineError::InvalidInput("Read every layer of this image first.".into()))?;
    Ok(efficiency::analyze(&layers, instructions))
}

/// How efficiently an image is built, from every layer in `chain` (diff_ids, base first, all
/// read). `instructions` holds the step that made each layer, or an empty string.
#[crate::telemetry::command]
pub async fn layer_efficiency(app: AppHandle, chain: Vec<String>, instructions: Vec<String>) -> EngineResult<Efficiency> {
    if chain.len() > 1024 {
        return Err(EngineError::InvalidInput("That image has too many layers.".into()));
    }
    for id in &chain {
        digest_hex(id).map_err(io_error)?;
    }
    let cache = cache_of(&app)?;
    joined(tauri::async_runtime::spawn_blocking(move || efficiency_of(&cache, &chain, &instructions)).await)
}

/// A local image's layers, read through the engine first when Quayside hasn't yet.
async fn local_layers(backend: &Backend, cache: &Cache, image_id: &str, reference: &str, token: &CancellationToken) -> EngineResult<ImageLayers> {
    crate::telemetry::work("layers.read", reference, read_local_layers(backend, cache, image_id, reference, token)).await
}

async fn read_local_layers(backend: &Backend, cache: &Cache, image_id: &str, reference: &str, token: &CancellationToken) -> EngineResult<ImageLayers> {
    let known = {
        let (cache, key) = (cache.clone(), image_id.to_string());
        joined(tauri::async_runtime::spawn_blocking(move || Ok(cache.load_summary::<ImageLayers>(&key).map(|s| s.refreshed(&cache)))).await)?
    };
    match known {
        Some(summary) if summary.layers.iter().all(|l| l.ready) => Ok(summary),
        _ => read_local(backend, cache.clone(), image_id, reference, 0, token, Channel::new(|_| Ok(()))).await,
    }
}

/// Scores a local image for an agent, reading its layers first when Quayside hasn't yet.
pub async fn local_efficiency(backend: &Backend, root: PathBuf, image_id: &str, reference: &str, token: &CancellationToken) -> EngineResult<(ImageLayers, Efficiency)> {
    let cache = Cache::new(root);
    let summary = local_layers(backend, &cache, image_id, reference, token).await?;
    let chain: Vec<String> = summary.layers.iter().map(|l| l.diff_id.clone()).collect();
    let instructions = instructions_of(&summary);
    let efficiency = joined(tauri::async_runtime::spawn_blocking(move || efficiency_of(&cache, &chain, &instructions)).await)?;
    Ok((summary, efficiency))
}

/// A path in an image's final filesystem, as publish readiness checks it.
#[derive(Debug, Clone, PartialEq)]
pub struct FinalFile {
    /// Without a leading slash: `usr/bin/su`.
    pub path: String,
    pub mode: u32,
    pub dir: bool,
    pub link: bool,
    pub size: u64,
}

/// What a local image holds: its layers, efficiency and final filesystem.
pub struct Contents {
    pub summary: ImageLayers,
    pub efficiency: Efficiency,
    pub files: Vec<FinalFile>,
}

/// The final filesystem of `layers` (base first), whiteouts and opaque folders applied.
fn final_files(layers: &[Arc<LayerIndex>]) -> Vec<FinalFile> {
    let map = tree::merged(layers, layers.len());
    map.values()
        .map(|&(l, i)| {
            let e = &layers[l].entries[i];
            FinalFile { path: e.path.clone(), mode: e.mode, dir: e.kind == Kind::Dir, link: matches!(e.kind, Kind::Symlink | Kind::Hardlink), size: e.size }
        })
        .collect()
}

/// A local image's contents. With `read` false, only when Quayside has already read every layer;
/// with `read` true, reading them through the engine first.
pub async fn local_contents(
    backend: &Backend,
    root: PathBuf,
    image_id: &str,
    reference: &str,
    read: bool,
    token: &CancellationToken,
) -> EngineResult<Option<Contents>> {
    let cache = Cache::new(root);
    let known = {
        let (cache, key) = (cache.clone(), image_id.to_string());
        joined(tauri::async_runtime::spawn_blocking(move || Ok(cache.load_summary::<ImageLayers>(&key).map(|s| s.refreshed(&cache)))).await)?
    };
    let summary = match known {
        Some(s) if s.layers.iter().all(|l| l.ready) => s,
        _ if read => local_layers(backend, &cache, image_id, reference, token).await?,
        _ => return Ok(None),
    };
    joined(
        tauri::async_runtime::spawn_blocking(move || {
            let layers = load_chain(&cache, &summary)?;
            let efficiency = efficiency::analyze(&layers, &instructions_of(&summary));
            let files = final_files(&layers);
            Ok(Some(Contents { summary, efficiency, files }))
        })
        .await,
    )
}

// ───────────── Comparing ─────────────

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompareSide {
    /// The image's layers, every one read, as `layers_cached`, `layers_local` or `layers_remote` gave them.
    pub summary: ImageLayers,
    /// The engine a local image is on, to read its settings when its summary predates them.
    #[serde(default)]
    pub engine: Option<EngineKind>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum CompareEvent {
    /// What each image is and which layers they share; sent before the files are compared.
    Summary { semantic: Box<Semantic>, layers: LayerDiff },
    /// The next paths that differ, folder by folder.
    Files { rows: Vec<FileRow> },
    Done { totals: FileTotals },
}

/// Rows per `Files` event, so a long list arrives in pieces the page can show as they come.
const COMPARE_CHUNK: usize = 4000;
/// How much of `/etc/os-release` is read.
const OS_RELEASE_BYTES: u64 = 64 << 10;

fn load_chain(cache: &Cache, summary: &ImageLayers) -> EngineResult<Vec<Arc<LayerIndex>>> {
    summary
        .layers
        .iter()
        .map(|l| {
            if !cache.has(&l.diff_id) {
                return Err(EngineError::InvalidInput(format!("Read every layer of {} first.", summary.reference)));
            }
            cache.load(&l.diff_id).map_err(|_| evicted())
        })
        .collect()
}

/// The first bytes of a file entry in a cached layer, following a hard link inside the layer.
fn read_head(cache: &Cache, diff_id: &str, layer: &LayerIndex, entry: &Entry, limit: u64) -> Option<Vec<u8>> {
    let tar = cache.tar_path(diff_id).ok()?;
    let content = index::content_entry(layer, entry).ok()?;
    let mut bytes = Vec::new();
    index::open_contents(&tar, content).ok()?.take(limit).read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

/// The settings in an engine's `inspect` of an image.
async fn inspect_config(backend: &Backend, image: &str) -> Option<RunConfig> {
    let value = backend.inspect(ObjectType::Image, image).await.ok()?;
    let config = value.as_object()?.iter().find(|(k, _)| k.eq_ignore_ascii_case("config")).map(|(_, v)| v)?;
    Some(RunConfig::from_value(config))
}

async fn config_of(backend: Option<Backend>, summary: &ImageLayers) -> Option<RunConfig> {
    if let Some(config) = &summary.config {
        return Some(config.clone());
    }
    let image = summary.digest.as_deref().unwrap_or(&summary.reference);
    inspect_config(&backend?, image).await
}

fn about<'c>(cache: &Cache, image: &compare::Image, map: &tree::Merged, summary: &ImageLayers, config: Option<&'c RunConfig>) -> compare::About<'c> {
    let read = |l: usize, e: &Entry| read_head(cache, &image.chain[l], &image.layers[l], e, OS_RELEASE_BYTES);
    compare::About {
        platform: summary.platform.clone(),
        config,
        os: compare::os_release(map, image.layers, &read),
        bytes: image.layers.iter().map(|l| l.tar_size).sum(),
        layers: image.layers.len(),
    }
}

/// Compares two images whose layers are all cached. `emit` gets the summary first, then the
/// differing files in chunks, then the totals.
fn compare_cached(
    cache: &Cache,
    a: (&ImageLayers, Option<RunConfig>),
    b: (&ImageLayers, Option<RunConfig>),
    token: &CancellationToken,
    mut emit: impl FnMut(CompareEvent),
) -> EngineResult<FileTotals> {
    let panicked = || EngineError::Io("Quayside couldn't compare these images.".into());
    let (la, lb) = std::thread::scope(|s| {
        let other = s.spawn(|| load_chain(cache, b.0));
        (load_chain(cache, a.0), other.join())
    });
    let (la, lb) = (la?, lb.map_err(|_| panicked())??);
    let chains = [a.0, b.0].map(|s| s.layers.iter().map(|l| l.diff_id.clone()).collect::<Vec<_>>());
    let instructions = [instructions_of(a.0), instructions_of(b.0)];
    let ia = compare::Image { chain: &chains[0], layers: &la, instructions: &instructions[0] };
    let ib = compare::Image { chain: &chains[1], layers: &lb, instructions: &instructions[1] };
    let (ma, mb) = std::thread::scope(|s| {
        let other = s.spawn(|| tree::merged(&lb, lb.len()));
        (tree::merged(&la, la.len()), other.join())
    });
    let mb = mb.map_err(|_| panicked())?;
    if token.is_cancelled() {
        return Err(EngineError::Cancelled);
    }

    let semantic = Box::new(compare::semantic(about(cache, &ia, &ma, a.0, a.1.as_ref()), about(cache, &ib, &mb, b.0, b.1.as_ref())));
    emit(CompareEvent::Summary { semantic, layers: compare::diff_layers(&ia, &ib) });

    let (rows, totals) = compare::diff_files(&ia, &ib, &ma, &mb, &|| token.is_cancelled()).ok_or(EngineError::Cancelled)?;
    let mut rows = rows.into_iter();
    loop {
        let chunk: Vec<FileRow> = rows.by_ref().take(COMPARE_CHUNK).collect();
        if chunk.is_empty() {
            break;
        }
        if token.is_cancelled() {
            return Err(EngineError::Cancelled);
        }
        emit(CompareEvent::Files { rows: chunk });
    }
    emit(CompareEvent::Done { totals: totals.clone() });
    Ok(totals)
}

fn check_side(side: &ImageLayers) -> EngineResult<()> {
    if side.layers.len() > 1024 {
        return Err(EngineError::InvalidInput("That image has too many layers.".into()));
    }
    for layer in &side.layers {
        digest_hex(&layer.diff_id).map_err(io_error)?;
    }
    Ok(())
}

/// Compares two images, local or remote, whose layers are read, as a cancellable job. Results
/// stream over `on_event`: what the images are and their layers first, then the files.
#[crate::telemetry::command]
pub async fn layers_compare(app: AppHandle, state: State<'_, AppState>, a: CompareSide, b: CompareSide, job_id: String, on_event: Channel<CompareEvent>) -> EngineResult<()> {
    check_side(&a.summary)?;
    check_side(&b.summary)?;
    let cache = cache_of(&app)?;
    let backend = |side: &CompareSide| side.engine.filter(|_| !side.summary.remote).and_then(|e| state.backend_for(e).ok());
    let config_a = config_of(backend(&a), &a.summary).await;
    let config_b = config_of(backend(&b), &b.summary).await;
    let token = state.start_job(&job_id)?;
    let worker = token.clone();
    let result = joined(
        tauri::async_runtime::spawn_blocking(move || {
            compare_cached(&cache, (&a.summary, config_a), (&b.summary, config_b), &worker, |event| {
                let _ = on_event.send(event);
            })
            .map(drop)
        })
        .await,
    );
    state.finish_job(&job_id);
    result
}

/// Compares two local images for an agent, reading their layers first when Quayside hasn't yet.
/// Each image is `(id, reference)`; returns the summary, then every differing file and the totals.
pub async fn local_compare(
    backend: &Backend,
    root: PathBuf,
    a: (&str, &str),
    b: (&str, &str),
    token: &CancellationToken,
) -> EngineResult<(Semantic, LayerDiff, Vec<FileRow>, FileTotals)> {
    let cache = Cache::new(root);
    let summary_a = local_layers(backend, &cache, a.0, a.1, token).await?;
    let summary_b = local_layers(backend, &cache, b.0, b.1, token).await?;
    let config_a = config_of(Some(backend.clone()), &summary_a).await;
    let config_b = config_of(Some(backend.clone()), &summary_b).await;
    let token = token.clone();
    joined(
        tauri::async_runtime::spawn_blocking(move || {
            let (mut summary, mut rows) = (None, Vec::new());
            let totals = compare_cached(&cache, (&summary_a, config_a), (&summary_b, config_b), &token, |event| match event {
                CompareEvent::Summary { semantic, layers } => summary = Some((semantic, layers)),
                CompareEvent::Files { rows: more } => rows.extend(more),
                CompareEvent::Done { .. } => {}
            })?;
            let (semantic, layers) = summary.ok_or(EngineError::Cancelled)?;
            Ok((*semantic, layers, rows, totals))
        })
        .await,
    )
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TextDiff {
    /// Either version isn't text, so there are no lines to show.
    pub binary: bool,
    /// A version was longer than Quayside reads, or the diff longer than it shows.
    pub truncated: bool,
    pub lines: Vec<crate::ai::fix::DiffLine>,
}

/// How much of each version a text diff reads.
const TEXT_DIFF_BYTES: u64 = 1 << 20;
/// The most lines a text diff returns.
const TEXT_DIFF_LINES: usize = 5_000;

fn looks_binary(bytes: &[u8]) -> bool {
    bytes[..bytes.len().min(8000)].contains(&0) || std::str::from_utf8(bytes).is_err_and(|e| e.error_len().is_some())
}

fn text_diff(cache: &Cache, a: &str, b: &str, path: &str) -> EngineResult<TextDiff> {
    let read = |diff_id: &str| -> EngineResult<(Vec<u8>, bool)> {
        let (tar, entry, _) = locate(cache, diff_id, path)?;
        let mut bytes = Vec::with_capacity(entry.size.min(TEXT_DIFF_BYTES) as usize);
        index::open_contents(&tar, &entry)?.take(TEXT_DIFF_BYTES).read_to_end(&mut bytes)?;
        Ok((bytes, entry.size > TEXT_DIFF_BYTES))
    };
    let ((old, cut_a), (new, cut_b)) = (read(a)?, read(b)?);
    if looks_binary(&old) || looks_binary(&new) {
        return Ok(TextDiff { binary: true, truncated: false, lines: Vec::new() });
    }
    let mut lines = crate::ai::fix::diff(&String::from_utf8_lossy(&old), &String::from_utf8_lossy(&new), 3);
    let long = lines.len() > TEXT_DIFF_LINES;
    lines.truncate(TEXT_DIFF_LINES);
    Ok(TextDiff { binary: false, truncated: cut_a || cut_b || long, lines })
}

/// A line diff of one path's two versions: `a` and `b` are the layers holding each.
#[crate::telemetry::command]
pub async fn layers_compare_file(app: AppHandle, a: String, b: String, path: String) -> EngineResult<TextDiff> {
    let cache = cache_of(&app)?;
    joined(tauri::async_runtime::spawn_blocking(move || text_diff(&cache, &a, &b, &path)).await)
}

/// VS Code's command-line launcher, when it's on PATH.
fn vscode() -> Option<PathBuf> {
    on_path(if cfg!(windows) { &["code.cmd", "code.exe"] } else { &["code"] })
}

fn on_path(names: &[&str]) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?).flat_map(|dir| names.iter().map(move |n| dir.join(n))).find(|p| p.is_file())
}

fn quiet(program: &Path) -> std::process::Command {
    let mut command = std::process::Command::new(program);
    command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    command
}

/// Where a changed file opens side by side: the diff tool set in git (`diff.tool`, the one
/// `git difftool` runs), or VS Code.
enum DiffTool {
    Git { git: PathBuf, tool: String },
    VsCode(PathBuf),
}

impl DiffTool {
    fn find() -> Option<DiffTool> {
        if let Some(git) = on_path(if cfg!(windows) { &["git.exe"] } else { &["git"] }) {
            let output = quiet(&git).args(["config", "--get", "diff.tool"]).current_dir(std::env::temp_dir()).stdout(Stdio::piped()).output().ok();
            if let Some(tool) = output.filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).filter(|t| !t.is_empty()) {
                return Some(DiffTool::Git { git, tool });
            }
        }
        vscode().map(DiffTool::VsCode)
    }

    fn label(&self) -> String {
        match self {
            DiffTool::VsCode(_) => "VS Code".into(),
            DiffTool::Git { tool, .. } => tool_label(tool),
        }
    }

    fn open(&self, left: &Path, right: &Path) -> std::io::Result<()> {
        let mut command = match self {
            DiffTool::VsCode(code) => {
                let mut c = quiet(code);
                c.arg("--diff").arg(left).arg(right);
                c
            }
            DiffTool::Git { git, .. } => {
                let mut c = quiet(git);
                c.args(["difftool", "--no-prompt", "--no-index", "--"]).arg(left).arg(right).current_dir(left.parent().unwrap_or(Path::new(".")));
                c
            }
        };
        command.spawn().map(drop)
    }
}

/// A `diff.tool` name as people know the program.
pub fn tool_label(tool: &str) -> String {
    match tool.to_ascii_lowercase().as_str() {
        "bc" | "bc3" | "bc4" => "Beyond Compare".into(),
        "vscode" | "code" => "VS Code".into(),
        "meld" => "Meld".into(),
        "kdiff3" => "KDiff3".into(),
        "winmerge" => "WinMerge".into(),
        "p4merge" => "P4Merge".into(),
        "araxis" => "Araxis Merge".into(),
        "tortoisemerge" | "tortoisegitmerge" => "TortoiseGit".into(),
        "vimdiff" | "nvimdiff" | "gvimdiff" => "Vim".into(),
        "opendiff" => "FileMerge".into(),
        "smerge" => "Sublime Merge".into(),
        "kompare" => "Kompare".into(),
        _ => tool.to_string(),
    }
}

/// The external diff tool a changed file can open in, by name, if there is one.
#[crate::telemetry::command]
pub async fn layers_diff_tool() -> Option<String> {
    tauri::async_runtime::spawn_blocking(|| DiffTool::find().map(|t| t.label())).await.ok().flatten()
}

/// Copies both versions of a file to a temporary folder, each under its image's name, and opens
/// them side by side in the diff tool set in git, or VS Code.
#[crate::telemetry::command]
pub async fn layers_diff_open(app: AppHandle, a: String, b: String, path: String, names: [String; 2]) -> EngineResult<()> {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let tool = tauri::async_runtime::spawn_blocking(DiffTool::find)
        .await
        .ok()
        .flatten()
        .ok_or_else(|| EngineError::Unsupported("Set a diff tool with `git config --global diff.tool <name>`, or install Visual Studio Code and add it to PATH, to compare files there.".into()))?;
    let cache = cache_of(&app)?;
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis();
    let dir = crate::commands::open_dir().join(format!("{stamp:x}-compare-{:x}", NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    let file = safe_file_name(&path);
    let folders = diff_folders(&names);
    let (left, right) = (dir.join(&folders[0]).join(&file), dir.join(&folders[1]).join(&file));
    let (l, r) = (left.clone(), right.clone());
    let copied = joined(
        tauri::async_runtime::spawn_blocking(move || {
            for (diff_id, target) in [(&a, &l), (&b, &r)] {
                std::fs::create_dir_all(target.parent().unwrap_or(Path::new(".")))?;
                save_to(&cache, diff_id, &path, target)?;
            }
            Ok(())
        })
        .await,
    );
    let opened = copied.and_then(|()| tool.open(&left, &right).map_err(|e| EngineError::Io(format!("Quayside couldn't open {}: {e}", tool.label()))));
    if opened.is_err() {
        let _ = std::fs::remove_dir_all(&dir);
    }
    opened
}

/// Folder names for the two versions: each image's name made safe, told apart when they match.
fn diff_folders(names: &[String; 2]) -> [String; 2] {
    let [a, b] = names.clone().map(|n| safe_file_name(&n.replace('/', "_")));
    if a == b { [format!("{a} (1)"), format!("{b} (2)")] } else { [a, b] }
}


// ───────────── File history ─────────────

fn history_of(cache: &Cache, chain: &[String], path: &str) -> EngineResult<FileHistory> {
    let layers = chain
        .iter()
        .map(|id| if cache.has(id) { cache.load(id).ok() } else { None })
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| EngineError::InvalidInput("Read every layer of this image first.".into()))?;
    Ok(history::history(&layers, path))
}

/// Every layer in `chain` (diff_ids, base first, all read) that added, changed or removed `path`.
#[crate::telemetry::command]
pub async fn layer_file_history(app: AppHandle, chain: Vec<String>, path: String) -> EngineResult<FileHistory> {
    if chain.len() > 1024 {
        return Err(EngineError::InvalidInput("That image has too many layers.".into()));
    }
    for id in &chain {
        digest_hex(id).map_err(io_error)?;
    }
    let cache = cache_of(&app)?;
    joined(tauri::async_runtime::spawn_blocking(move || history_of(&cache, &chain, &path)).await)
}

/// Finds a path in a cached layer, returning the tar holding its bytes and the entry for them.
fn locate(cache: &Cache, diff_id: &str, path: &str) -> EngineResult<(PathBuf, Entry, String)> {
    let tar = cache.tar_path(diff_id).map_err(io_error)?;
    let index = cache.load(diff_id).map_err(|_| evicted())?;
    let rel = index::normalize(path).ok_or_else(|| EngineError::InvalidInput("Choose a file, not the top folder.".into()))?;
    let entry = index.find(&rel).ok_or_else(|| EngineError::InvalidInput(format!("/{rel} isn't in this layer.")))?;
    match entry.kind {
        Kind::Dir => return Err(EngineError::InvalidInput(format!("/{rel} is a folder."))),
        Kind::Symlink => return Err(EngineError::InvalidInput(format!("/{rel} is a link to {}.", entry.link))),
        Kind::Other => return Err(EngineError::InvalidInput(format!("/{rel} is a special file with no contents."))),
        Kind::File | Kind::Hardlink => {}
    }
    let content = index::content_entry(&index, entry).map_err(|e| EngineError::InvalidInput(e.to_string()))?.clone();
    if !tar.is_file() {
        return Err(evicted());
    }
    Ok((tar, content, rel))
}

/// The first bytes of a file in a layer, for previews.
#[crate::telemetry::command]
pub async fn layer_file_read(app: AppHandle, diff_id: String, path: String, limit: u64) -> EngineResult<tauri::ipc::Response> {
    let cache = cache_of(&app)?;
    let limit = preview_limit(limit);
    joined(
        tauri::async_runtime::spawn_blocking(move || {
            let (tar, entry, _) = locate(&cache, &diff_id, &path)?;
            let mut bytes = Vec::with_capacity(entry.size.min(limit) as usize);
            index::open_contents(&tar, &entry)?.take(limit).read_to_end(&mut bytes)?;
            Ok(tauri::ipc::Response::new(bytes))
        })
        .await,
    )
}

/// Writes a whole file to `destination` through a temporary sibling, so a failure leaves nothing half-written.
fn save_to(cache: &Cache, diff_id: &str, path: &str, destination: &Path) -> EngineResult<u64> {
    if !destination.is_absolute() {
        return Err(EngineError::InvalidInput("Choose where to save the file.".into()));
    }
    let (tar, entry, _) = locate(cache, diff_id, path)?;
    let name = destination.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "file".into());
    let part = destination.with_file_name(format!(".{name}.{}.part", std::process::id()));
    let result = (|| {
        let mut out = BufWriter::with_capacity(1 << 20, File::create(&part)?);
        let written = io::copy(&mut index::open_contents(&tar, &entry)?, &mut out)?;
        out.into_inner().map_err(|e| e.into_error())?.sync_all()?;
        std::fs::rename(&part, destination)?;
        Ok::<_, io::Error>(written)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    Ok(result?)
}

/// Saves a file from a layer to a place the person chose.
#[crate::telemetry::command]
pub async fn layer_file_save(app: AppHandle, diff_id: String, path: String, destination: String) -> EngineResult<()> {
    let cache = cache_of(&app)?;
    joined(tauri::async_runtime::spawn_blocking(move || save_to(&cache, &diff_id, &path, Path::new(&destination)).map(drop)).await)
}

/// A name that's safe to create on Windows, taken from the last part of an image path only.
pub fn safe_file_name(path: &str) -> String {
    let last = path.rsplit('/').next().unwrap_or_default();
    let cleaned: String = last.chars().map(|c| if c.is_control() || "<>:\"\\/|?*".contains(c) { '_' } else { c }).collect();
    let cleaned = cleaned.trim_end_matches(['.', ' ']).to_string();
    let stem = cleaned.split('.').next().unwrap_or_default().to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL") || (stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.as_bytes()[3].is_ascii_digit());
    match cleaned.as_str() {
        "" | "." | ".." => "file".to_string(),
        _ if reserved => format!("_{cleaned}"),
        _ => cleaned,
    }
}

/// Copies a file out to a temporary folder and opens it with the app the system associates with it.
#[crate::telemetry::command]
pub async fn layer_file_open(app: AppHandle, diff_id: String, path: String) -> EngineResult<()> {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let cache = cache_of(&app)?;
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis();
    let dir = crate::commands::open_dir().join(format!("{stamp:x}-layer-{:x}", NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    let local = dir.join(safe_file_name(&path));
    let target = local.clone();
    let result = joined(
        tauri::async_runtime::spawn_blocking(move || {
            std::fs::create_dir_all(target.parent().unwrap_or(Path::new(".")))?;
            save_to(&cache, &diff_id, &path, &target).map(drop)
        })
        .await,
    )
    .and_then(|()| crate::commands::open_copy(&local));
    if result.is_err() {
        let _ = std::fs::remove_dir_all(&dir);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_stream_to_stdout_in_each_engines_format() {
        let wslc = Backend { kind: EngineKind::Wslc, exe: "wslc.exe".into(), prefix: Vec::new() };
        assert_eq!(save_args(&wslc, "node:22-alpine").unwrap(), ["save", "node:22-alpine"]);
        let podman = Backend { kind: EngineKind::Podman, exe: "podman.exe".into(), prefix: Vec::new() };
        assert_eq!(save_args(&podman, "alpine").unwrap(), ["save", "--format", "oci-archive", "--uncompressed", "alpine"]);
        assert!(save_args(&wslc, "--output=x").is_err());
    }

    #[test]
    fn opened_files_get_safe_local_names() {
        assert_eq!(safe_file_name("/etc/nginx/nginx.conf"), "nginx.conf");
        assert_eq!(safe_file_name("/x/..\\..\\evil.exe"), ".._.._evil.exe");
        assert_eq!(safe_file_name("/a/what?.txt"), "what_.txt");
        assert_eq!(safe_file_name("/dev/con"), "_con");
        assert_eq!(safe_file_name("/x/COM1.log"), "_COM1.log");
        assert_eq!(safe_file_name("/x/.."), "file");
        assert_eq!(safe_file_name("/x/trailing. "), "trailing");
        assert_eq!(safe_file_name("/"), "file");
    }

    #[test]
    fn saved_files_are_whole_and_only_go_where_asked() {
        let dir = std::env::temp_dir().join(format!("quayside-layer-save-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let cache = Cache::new(dir.join("cache"));
        let tar = index::tests::layer(&[("etc/", ""), ("etc/hosts", "127.0.0.1 localhost"), ("etc/link", "-> hosts")]);
        let indexed = index::tests::index_of(&tar);
        let (tmp, _) = cache.temp_file().unwrap();
        std::fs::write(&tmp, &tar).unwrap();
        cache.commit(&indexed.diff_id, &tmp, &indexed.index).unwrap();

        let out = dir.join("hosts.txt");
        assert_eq!(save_to(&cache, &indexed.diff_id, "/etc/hosts", &out).unwrap(), 19);
        assert_eq!(std::fs::read_to_string(&out).unwrap(), "127.0.0.1 localhost");
        assert!(save_to(&cache, &indexed.diff_id, "/etc/../../etc/hosts", &dir.join("again.txt")).is_ok(), "paths are resolved inside the image");
        assert!(matches!(save_to(&cache, &indexed.diff_id, "/etc", &dir.join("x")), Err(EngineError::InvalidInput(_))));
        assert!(matches!(save_to(&cache, &indexed.diff_id, "/etc/link", &dir.join("x")), Err(EngineError::InvalidInput(m)) if m.contains("link to hosts")));
        assert!(save_to(&cache, &indexed.diff_id, "/etc/hosts", Path::new("relative.txt")).is_err());
        assert!(save_to(&cache, "sha256:../../x", "/etc/hosts", &dir.join("x")).is_err());
        let names: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert!(names.iter().all(|n| !n.ends_with(".part")), "{names:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn efficiency_needs_every_layer_and_takes_each_layers_step() {
        let dir = std::env::temp_dir().join(format!("quayside-layer-efficiency-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let cache = Cache::new(dir.clone());
        let mut chain = Vec::new();
        for items in [&[("app/main.js", "one")][..], &[("app/main.js", "three")]] {
            let tar = index::tests::layer(items);
            let indexed = index::tests::index_of(&tar);
            let (tmp, _) = cache.temp_file().unwrap();
            std::fs::write(&tmp, &tar).unwrap();
            cache.commit(&indexed.diff_id, &tmp, &indexed.index).unwrap();
            chain.push(indexed.diff_id);
        }
        let summary = ImageLayers {
            reference: "app".into(),
            digest: None,
            platform: None,
            platforms: Vec::new(),
            layers: chain.iter().map(|d| LayerInfo { diff_id: d.clone(), size: 0, blob: None, media_type: None, ready: true }).collect(),
            steps: vec![
                Step { instruction: "COPY main.js /app/".into(), created: None, layer: Some(0) },
                Step { instruction: "ENV A=1".into(), created: None, layer: None },
                Step { instruction: "RUN build".into(), created: None, layer: Some(1) },
            ],
            remote: false,
            config: None,
        };
        let instructions = instructions_of(&summary);
        assert_eq!(instructions, ["COPY main.js /app/", "RUN build"]);
        let e = efficiency_of(&cache, &chain, &instructions).unwrap();
        assert_eq!((e.wasted_bytes, e.layers[1].instruction.as_str()), (8, "RUN build"));
        let missing = vec![chain[0].clone(), format!("sha256:{}", "0".repeat(64))];
        assert!(matches!(efficiency_of(&cache, &missing, &[]), Err(EngineError::InvalidInput(m)) if m.contains("every layer")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Compares with Dive's own analysis of the same `docker save` archive (made with `dive
    /// --source docker-archive image.tar --json image.json`). It only reads those files: set
    /// `QUAYSIDE_DIVE_PARITY` to `image.tar;image.json`, with more pairs separated by `|`.
    #[test]
    fn efficiency_matches_dive_on_saved_images() {
        let Ok(pairs) = std::env::var("QUAYSIDE_DIVE_PARITY") else { return };
        for pair in pairs.split('|') {
            let (tar, json) = pair.split_once(';').expect("image.tar;image.json");
            let dir = std::env::temp_dir().join(format!("quayside-dive-parity-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            let cache = Cache::new(dir.clone());
            let found = archive::read_archive(BufReader::new(File::open(tar).unwrap()), &cache, |_| {}).unwrap();
            let (config, layers) = found.image().unwrap();
            let loaded: Vec<_> = layers.iter().map(|l| cache.load(&l.diff_id).unwrap()).collect();
            let summary = ImageLayers {
                reference: tar.into(),
                digest: None,
                platform: None,
                platforms: Vec::new(),
                steps: archive::steps(&config.history, layers.len()),
                layers: layers.iter().map(|l| LayerInfo { diff_id: l.diff_id.clone(), size: l.tar_size, blob: None, media_type: None, ready: true }).collect(),
                remote: false,
                config: None,
            };
            let e = efficiency::analyze(&loaded, &instructions_of(&summary));
            let dive: serde_json::Value = serde_json::from_slice(&std::fs::read(json).unwrap()).unwrap();
            let image = &dive["image"];
            assert_eq!(e.total_bytes, image["sizeBytes"].as_u64().unwrap(), "{tar}: size");
            assert_eq!(e.wasted_bytes, image["inefficientBytes"].as_u64().unwrap(), "{tar}: wasted bytes");
            assert!((e.score - image["efficiencyScore"].as_f64().unwrap()).abs() < 1e-12, "{tar}: score {} vs {}", e.score, image["efficiencyScore"]);
            let theirs: std::collections::BTreeMap<String, (u64, u64)> = image["fileReference"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|f| f["sizeBytes"].as_u64() > Some(0))
                .map(|f| (f["file"].as_str().unwrap().to_string(), (f["count"].as_u64().unwrap(), f["sizeBytes"].as_u64().unwrap())))
                .collect();
            let ours: std::collections::BTreeMap<String, (u64, u64)> = e.wasted.iter().map(|w| (w.path.clone(), (w.sightings.len() as u64, w.bytes))).collect();
            assert_eq!(ours, theirs, "{tar}: wasted files");
            eprintln!(
                "{tar}: score {:.6} (Dive {}), wasted {} (Dive {}), {} files; hidden {}; {} suggestions: {:?}",
                e.score,
                image["efficiencyScore"],
                e.wasted_bytes,
                image["inefficientBytes"],
                e.wasted_files,
                e.hidden_bytes,
                e.suggestions.len(),
                e.suggestions.iter().map(|s| format!("{} {} {:?}", s.id, s.bytes, s.files.iter().take(3).map(|f| (&f.path, f.size, f.removed_in)).collect::<Vec<_>>())).collect::<Vec<_>>()
            );
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// Compares real images and prints what it found, reading only: set `QUAYSIDE_COMPARE` to
    /// `a|b`, each `local:<reference>` (read through `wslc save`, or the executable in
    /// `QUAYSIDE_COMPARE_ENGINE`) or `remote:<reference>` (downloaded from its registry).
    #[test]
    fn compare_real_images() {
        let Ok(spec) = std::env::var("QUAYSIDE_COMPARE") else { return };
        let dir = std::env::temp_dir().join(format!("quayside-compare-live-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let cache = Cache::new(dir.clone());
        let exe = std::env::var("QUAYSIDE_COMPARE_ENGINE").unwrap_or_else(|_| "wslc.exe".into());
        let read = |side: &str| -> (ImageLayers, Option<RunConfig>) {
            let started = Instant::now();
            let summary = if let Some(reference) = side.strip_prefix("remote:") {
                tauri::async_runtime::block_on(async {
                    let resolved = remote::resolve(reference, None).await.unwrap();
                    let layers: Vec<FetchLayer> = resolved.layers.iter().map(|l| FetchLayer { blob: l.blob.clone(), diff_id: l.diff_id.clone(), size: l.size }).collect();
                    fetch(cache.clone(), reference, &layers, &CancellationToken::new(), Channel::new(|_| Ok(()))).await.unwrap();
                    let infos = resolved.layers.iter().map(|l| LayerInfo { diff_id: l.diff_id.clone(), size: l.size, blob: Some(l.blob.clone()), media_type: None, ready: true }).collect::<Vec<_>>();
                    ImageLayers {
                        reference: reference.into(),
                        digest: Some(resolved.digest),
                        platform: resolved.platform,
                        platforms: Vec::new(),
                        steps: archive::steps(&resolved.config.history, infos.len()),
                        layers: infos,
                        remote: true,
                        config: Some(resolved.config.run_config()),
                    }
                })
            } else {
                let reference = side.strip_prefix("local:").unwrap_or(side);
                let mut child = std::process::Command::new(&exe).args(["save", reference]).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
                let found = archive::read_archive(BufReader::with_capacity(1 << 20, child.stdout.take().unwrap()), &cache, |_| {}).unwrap();
                assert!(child.wait().unwrap().success());
                let (config, layers) = found.image().unwrap();
                let infos = layers.iter().map(|l| LayerInfo { diff_id: l.diff_id.clone(), size: l.tar_size, blob: None, media_type: None, ready: true }).collect::<Vec<_>>();
                ImageLayers {
                    reference: reference.into(),
                    digest: None,
                    platform: config.platform(),
                    platforms: Vec::new(),
                    steps: archive::steps(&config.history, infos.len()),
                    layers: infos,
                    remote: false,
                    config: Some(config.run_config()),
                }
            };
            eprintln!("{side}: {} layers read in {:?}", summary.layers.len(), started.elapsed());
            let config = summary.config.clone();
            (summary, config)
        };
        let (a, b) = spec.split_once('|').expect("a|b");
        let (sa, ca) = read(a);
        let (sb, cb) = read(b);
        let started = Instant::now();
        let mut events = Vec::new();
        let totals = compare_cached(&cache, (&sa, ca), (&sb, cb), &CancellationToken::new(), |e| events.push(e)).unwrap();
        let elapsed = started.elapsed();
        let rows: Vec<&FileRow> = events.iter().flat_map(|e| if let CompareEvent::Files { rows } = e { rows.iter().collect() } else { Vec::new() }).collect();
        let Some(CompareEvent::Summary { semantic, layers }) = events.first() else { panic!("the summary comes first") };
        eprintln!("compared in {elapsed:?}: {} rows in {} events, {} KB as JSON", rows.len(), events.len(), serde_json::to_vec(&events).unwrap().len() >> 10);
        eprintln!("os: {:?}", semantic.os.iter().map(|o| o.as_ref().map(compare::OsRelease::label)).collect::<Vec<_>>());
        eprintln!("platform {:?}, bytes {:?}, layers {:?}", semantic.platform, semantic.bytes, semantic.layers);
        for list in [&semantic.settings, &semantic.ports, &semantic.volumes] {
            for p in list.iter().filter(|p| p.changed()) {
                eprintln!("  {}: {:?} -> {:?}", p.key, p.a, p.b);
            }
        }
        eprintln!("env changed: {:?}", semantic.env.iter().filter(|p| p.changed()).map(|p| format!("{}: {:?} -> {:?}", p.key, p.a, p.b)).collect::<Vec<_>>());
        eprintln!("labels changed: {:?}", semantic.labels.iter().filter(|p| p.changed()).map(|p| &p.key).collect::<Vec<_>>());
        for p in &layers.pairs {
            let side = |l: &Option<compare::LayerRef>| l.as_ref().map(|l| format!("{} {} ({} KB)", l.index + 1, l.instruction.chars().take(60).collect::<String>(), l.size >> 10));
            eprintln!("  {:?}: {:?} | {:?}", p.status, side(&p.a), side(&p.b));
        }
        eprintln!("{totals:?}");
        for r in rows.iter().filter(|r| r.1 == compare::CHANGED).take(15) {
            eprintln!("  ~ {} {:?} {} -> {}", r.0, r.differences(), r.3, r.4);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Docker Engine's containerd image store saves layers as the registry's compressed blobs. A
    /// saved image with a gzip and a zstd layer reads, its files read back, and reading it again
    /// recognizes both blobs without decompressing them.
    #[test]
    fn compressed_layers_in_a_saved_image_read_back_and_are_recognized_again() {
        use sha2::Digest as _;
        use std::io::Write as _;
        let dir = std::env::temp_dir().join(format!("quayside-layer-compressed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let cache = Cache::new(dir.join("cache"));
        let base = index::tests::layer(&[("etc/", ""), ("etc/os-release", "NAME=\"Alpine Linux\"")]);
        let app = index::tests::layer(&[("app/", ""), ("app/main.js", "console.log('hi')")]);
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        gz.write_all(&base).unwrap();
        let gz = gz.finish().unwrap();
        let zst = zstd::stream::encode_all(&app[..], 3).unwrap();
        let digest = |b: &[u8]| format!("sha256:{}", index::hex(sha2::Sha256::digest(b).as_slice()));
        let diff_ids = [digest(&base), digest(&app)];
        let config = format!(r#"{{"architecture":"amd64","os":"linux","history":[{{"created_by":"ADD rootfs.tar /"}},{{"created_by":"COPY main.js /app/"}}],"rootfs":{{"type":"layers","diff_ids":["{}","{}"]}}}}"#, diff_ids[0], diff_ids[1]);
        let blob = |d: &str| format!("blobs/sha256/{}", &d[7..]);
        let manifest = format!(r#"[{{"Config":"{}","RepoTags":["app:1"],"Layers":["{}","{}"]}}]"#, blob(&digest(config.as_bytes())), blob(&digest(&gz)), blob(&digest(&zst)));
        let mut builder = tar::Builder::new(Vec::new());
        for (name, data) in [(blob(&digest(&gz)), &gz[..]), (blob(&digest(&zst)), &zst[..]), (blob(&digest(config.as_bytes())), config.as_bytes()), ("manifest.json".into(), manifest.as_bytes())] {
            let mut header = tar::Header::new_gnu();
            header.set_size(data.len() as u64);
            header.set_mode(0o644);
            builder.append_data(&mut header, name, data).unwrap();
        }
        let saved = builder.into_inner().unwrap();

        let read = || {
            let mut decoded = 0;
            let found = archive::read_archive(&saved[..], &cache, |e| decoded += matches!(e, archive::Event::Layer { .. }) as usize).unwrap();
            let (config, layers) = found.image().unwrap();
            assert_eq!(config.rootfs.diff_ids, layers.iter().map(|l| l.diff_id.clone()).collect::<Vec<_>>(), "computed digests match the config");
            assert_eq!(layers.iter().map(|l| l.tar_size).collect::<Vec<_>>(), [base.len() as u64, app.len() as u64]);
            decoded
        };
        assert_eq!(read(), 2);
        let out = dir.join("main.js");
        save_to(&cache, &diff_ids[1], "/app/main.js", &out).unwrap();
        assert_eq!(std::fs::read_to_string(&out).unwrap(), "console.log('hi')");
        save_to(&cache, &diff_ids[0], "/etc/os-release", &out).unwrap();
        assert_eq!(std::fs::read_to_string(&out).unwrap(), "NAME=\"Alpine Linux\"");
        assert_eq!(read(), 0, "a reread recognizes the compressed blobs it already read");

        cache.evict(0, &HashSet::new());
        assert_eq!(std::fs::read_dir(dir.join("cache").join("aliases")).unwrap().count(), 0, "aliases go with their layers");
        assert_eq!(read(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    crate::live::on_every_engine!(live_images_are_read_from_save);

    /// Streams real images out of the engine's `save` and reports how long reading them takes.
    async fn live_images_are_read_from_save(backend: Backend) {
        for image in ["node:22-alpine", "python:3.12-slim"] {
            crate::live::ensure_image(&backend, image).await;
        }
        tokio::task::spawn_blocking(move || read_saved_images(&backend)).await.unwrap();
    }

    fn read_saved_images(backend: &Backend) {
        let dir = std::env::temp_dir().join(format!("quayside-layer-live-{:?}-{}", backend.kind, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let cache = Cache::new(dir.clone());
        let read = |image: &str| {
            let started = Instant::now();
            let mut child =
                std::process::Command::new(&backend.exe).args(save_args(backend, image).unwrap()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
            let found = archive::read_archive(BufReader::with_capacity(1 << 20, child.stdout.take().unwrap()), &cache, |_| {}).unwrap();
            assert!(child.wait().unwrap().success());
            let (config, layers) = found.image().unwrap();
            assert_eq!(config.rootfs.diff_ids, layers.iter().map(|l| l.diff_id.clone()).collect::<Vec<_>>(), "computed digests match the config");
            (started.elapsed(), layers)
        };
        for image in ["node:22-alpine", "python:3.12-slim"] {
            let (first, layers) = read(image);
            let (again, _) = read(image);
            let tar: u64 = layers.iter().map(|l| l.tar_size).sum();
            let index: u64 = layers.iter().map(|l| std::fs::metadata(dir.join("index").join(format!("{}.idx", &l.diff_id[7..]))).unwrap().len()).sum();
            let started = Instant::now();
            let loaded: Vec<_> = layers.iter().map(|l| Some(cache.load(&l.diff_id).unwrap())).collect();
            let tree = tree::build(&loaded, layers.len() - 1, true).unwrap();
            let merged = started.elapsed();
            let json = serde_json::to_vec(&tree).unwrap().len();
            eprintln!(
                "{image}: {} layers, {} MB; first read {first:?}, cached {again:?}; index {} KB; merged tree of {} entries in {merged:?} ({} KB as JSON)",
                layers.len(),
                tar >> 20,
                index >> 10,
                tree.nodes.len(),
                json >> 10
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
