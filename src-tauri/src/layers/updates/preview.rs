//! What taking an update changes, read from the registry without pulling anything: both images'
//! manifests and configs (size, layers, settings), then packages from the SBOMs the registry
//! holds, then vulnerabilities fixed and new, from Grype (or Trivy) reading those SBOMs. Each part
//! streams as it's ready; the slow one, scanning, comes last.

use std::{collections::BTreeSet, path::Path};

use serde::Serialize;
use serde_json::Value;
use tauri::{State, ipc::Channel};
use tokio_util::sync::CancellationToken;

use super::{
    super::{
        archive::{ImageConfig, Manifest, Platform, RunConfig, choose_platform},
        compare::{self, About, PackageChange},
        oci::{self, Category, Kind},
        remote::ImageRef,
    },
    Facts, Local, Status, change, current_digests, engine_key, find_listed, id_key, local_of, now_ms, read, read_tag, runs, target,
};
use crate::{
    engine::{
        Backend, RunSpec,
        error::{EngineError, EngineResult},
        model::{Container, ContainerState, EngineKind},
        ops::Omitted,
    },
    security::{ScanInput, Scanner, ScannerKind, Severity, Vulnerability},
    state::AppState,
};

/// Package changes sent whole; past this, the counts and the first ones.
const MAX_CHANGES: usize = 500;
/// The most findings listed on each side of the vulnerability comparison.
const MAX_FINDINGS: usize = 12;

/// One side of an update.
#[derive(Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Side {
    /// The tag's digest: an index, or a manifest.
    pub digest: String,
    /// This platform's image in it.
    pub platform_digest: Option<String>,
    pub platform: Option<String>,
    /// When it was built, from its config.
    pub created: Option<String>,
    /// Its layers as downloaded (compressed). `None` when only the engine's copy was readable.
    pub size: Option<u64>,
    pub layers: usize,
    /// It carries a signature (checked or not; the Trust panel checks it).
    pub signed: bool,
    /// Read from the engine because the registry no longer has this digest.
    pub local_only: bool,
}

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Layers {
    pub shared: u32,
    pub changed: u32,
    pub added: u32,
    pub removed: u32,
    /// What pulling the update downloads: the new image's layers the current one doesn't have.
    pub download_bytes: u64,
}

/// A setting whose value differs: `section` is `settings`, `env`, `labels`, `ports` or `volumes`.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ConfigChange {
    pub section: String,
    pub key: String,
    pub before: Option<String>,
    pub after: Option<String>,
}

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Packages {
    pub added: u32,
    pub removed: u32,
    pub changed: u32,
    pub unchanged: u32,
    /// The first `MAX_CHANGES` changes, by type then name.
    pub changes: Vec<PackageChange>,
    pub truncated: bool,
    /// The current image's list came from the engine's own SBOM rather than the registry.
    pub current_from_here: bool,
}

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Counts {
    pub critical: u32,
    pub high: u32,
    pub medium: u32,
    pub low: u32,
    pub unknown: u32,
}

impl Counts {
    fn add(&mut self, severity: Severity) {
        match severity {
            Severity::Critical => self.critical += 1,
            Severity::High => self.high += 1,
            Severity::Medium => self.medium += 1,
            Severity::Low => self.low += 1,
            Severity::Unknown => self.unknown += 1,
        }
    }
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Finding {
    pub id: String,
    pub severity: Severity,
    pub package: String,
    pub version: String,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Vulnerabilities {
    pub fixed: Counts,
    pub new: Counts,
    /// The most severe of each, first.
    pub fixed_top: Vec<Finding>,
    pub new_top: Vec<Finding>,
    /// Which scanner read both SBOMs.
    pub scanner: ScannerKind,
}

/// How Update and Recreate replaces a container on the current image.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Recreation {
    /// Through its Compose app's Apply Changes, from the app's compose file.
    App,
    /// On its own, with everything it was created with but what `left_out` lists.
    Alone,
    /// Not at all: `problem` says why.
    Refused,
}

/// A container on the current image, which Update and Recreate replaces.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UsedBy {
    pub id: String,
    pub name: String,
    pub running: bool,
    pub app: Option<String>,
    pub service: Option<String>,
    pub recreation: Recreation,
    /// What the new container won't get, for one recreated on its own.
    pub left_out: Vec<Omitted>,
    /// Why it can't be recreated.
    pub problem: Option<String>,
}

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Preview {
    pub reference: String,
    pub image_id: String,
    pub current: Side,
    pub latest: Side,
    /// When the latest was published, as the check read it.
    pub published: Option<String>,
    /// The tag moved, but this platform's image didn't change.
    pub same_platform: bool,
    pub layers: Layers,
    pub config: Vec<ConfigChange>,
    pub packages: Option<Packages>,
    pub packages_note: Option<String>,
    pub vulnerabilities: Option<Vulnerabilities>,
    pub vulnerabilities_note: Option<String>,
    pub containers: Vec<UsedBy>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(tag = "part", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum PreviewEvent {
    /// What's being read now.
    Status {
        message: String,
    },
    /// Both images' digests, sizes, layers, settings and the containers on the current one.
    Overview {
        preview: Box<Preview>,
    },
    Packages {
        packages: Option<Packages>,
        note: Option<String>,
    },
    Vulnerabilities {
        vulnerabilities: Option<Vulnerabilities>,
        note: Option<String>,
    },
}

// ───────────── Reading each side ─────────────

/// One side read: what the window shows, and what comparing needs.
struct Read {
    side: Side,
    config: RunConfig,
    chain: Vec<String>,
    /// Each layer's compressed size, beside `chain`; empty for an engine's copy.
    sizes: Vec<u64>,
}

fn unreadable(e: impl std::fmt::Display) -> EngineError {
    EngineError::Command { message: "The image's details couldn't be read.".into(), detail: Some(e.to_string()) }
}

/// A side as its registry has it: the index or manifest by digest, this platform's manifest and
/// its config. Every document is checked against its digest.
async fn from_registry(image: &ImageRef, digest: &str, platform: Option<&str>) -> EngineResult<Read> {
    let name = format!("{}/{}", image.registry, image.repository);
    let top = oci::manifest(&format!("{name}@{digest}")).await?;
    let (manifest, chosen) = if top.described.kind == Kind::Index {
        let listed: Manifest = serde_json::from_str(&top.text).map_err(unreadable)?;
        let list = listed.manifests.unwrap_or_default();
        let pick = choose_platform(&list, platform).ok_or_else(|| EngineError::InvalidInput("The image lists no platforms Quayside can read.".into()))?;
        let label = pick.platform.as_ref().map(Platform::label).filter(|l| !l.is_empty());
        (oci::manifest(&format!("{name}@{}", pick.digest)).await?, label)
    } else {
        (top, None)
    };
    let config_entry =
        manifest.described.config.clone().ok_or_else(|| EngineError::Unsupported("This image uses an old manifest format that Quayside can't read.".into()))?;
    let blob = oci::blob(&format!("{name}@{}", config_entry.digest)).await?;
    let text = blob.text.unwrap_or_default();
    let config: ImageConfig = serde_json::from_str(&text).map_err(unreadable)?;
    let (size, created, _) = oci::size_created_reproducible(manifest.text.as_bytes(), Some(text.as_bytes()));
    let sizes: Vec<u64> = manifest.described.layers.iter().map(|l| l.size).collect();
    let chain = config.rootfs.diff_ids.clone();
    Ok(Read {
        side: Side {
            digest: digest.to_string(),
            platform_digest: Some(manifest.digest.clone()),
            platform: chosen.or_else(|| config.platform()),
            created,
            size,
            layers: chain.len(),
            signed: false,
            local_only: false,
        },
        config: config.run_config(),
        chain,
        sizes,
    })
}

/// A side as the engine has it, for a digest its registry no longer serves.
fn from_engine(digest: &str, inspect: &Value, local: &Local) -> Read {
    let field = |name: &str| inspect.as_object().and_then(|o| o.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v));
    let chain: Vec<String> = field("RootFS")
        .and_then(|r| r.as_object())
        .and_then(|r| r.iter().find(|(k, _)| k.eq_ignore_ascii_case("Layers")).map(|(_, v)| v))
        .and_then(Value::as_array)
        .map(|l| l.iter().filter_map(|d| d.as_str().map(str::to_string)).collect())
        .unwrap_or_default();
    Read {
        side: Side {
            digest: digest.to_string(),
            platform_digest: None,
            platform: local.platform.clone(),
            created: local.created.clone(),
            size: None,
            layers: chain.len(),
            signed: false,
            local_only: true,
        },
        config: field("Config").map(RunConfig::from_value).unwrap_or_default(),
        chain,
        sizes: Vec::new(),
    }
}

/// Whether anything signs `digest`: a cosign signature, a Sigstore bundle or a Notation signature.
async fn signed(image: &ImageRef, digest: &str) -> bool {
    let name = format!("{}/{}", image.registry, image.repository);
    oci::referrers(&format!("{name}@{digest}"), None).await.is_ok_and(|r| r.items.iter().any(|i| i.category == Category::Signature))
}

// ───────────── Comparing ─────────────

/// The layers the two images share, and what pulling the latest downloads.
pub fn layer_changes(current: &[String], latest: &[String], latest_sizes: &[u64]) -> Layers {
    let mut layers = Layers::default();
    for (a, b) in compare::align(current, latest) {
        match (a, b) {
            (Some(i), Some(j)) if current[i] == latest[j] => layers.shared += 1,
            (Some(_), Some(j)) => {
                layers.changed += 1;
                layers.download_bytes += latest_sizes.get(j).copied().unwrap_or(0);
            }
            (Some(_), None) => layers.removed += 1,
            (None, Some(j)) => {
                layers.added += 1;
                layers.download_bytes += latest_sizes.get(j).copied().unwrap_or(0);
            }
            (None, None) => {}
        }
    }
    layers
}

/// The settings that differ, run settings and ports first, labels last.
pub fn config_changes(current: &RunConfig, latest: &RunConfig) -> Vec<ConfigChange> {
    let about = |config| About { platform: None, config: Some(config), os: None, bytes: 0, layers: 0 };
    let semantic = compare::semantic(about(current), about(latest));
    [("settings", semantic.settings), ("ports", semantic.ports), ("volumes", semantic.volumes), ("env", semantic.env), ("labels", semantic.labels)]
        .into_iter()
        .flat_map(|(section, pairs)| {
            pairs.into_iter().filter(|p| p.changed()).map(move |p| ConfigChange { section: section.to_string(), key: p.key, before: p.a, after: p.b })
        })
        .collect()
}

pub fn package_changes(current: &[crate::sbom::Package], latest: &[crate::sbom::Package], current_from_here: bool) -> Packages {
    let diff = compare::diff_packages(current, latest);
    let mut packages = Packages { unchanged: diff.unchanged, current_from_here, ..Default::default() };
    for c in &diff.changes {
        match (&c.a, &c.b) {
            (None, Some(_)) => packages.added += 1,
            (Some(_), None) => packages.removed += 1,
            _ => packages.changed += 1,
        }
    }
    packages.truncated = diff.changes.len() > MAX_CHANGES;
    packages.changes = diff.changes.into_iter().take(MAX_CHANGES).collect();
    packages
}

/// Findings in one list and not the other, by ID and package.
pub fn vulnerability_changes(current: &[Vulnerability], latest: &[Vulnerability], scanner: ScannerKind) -> Vulnerabilities {
    let key = |v: &Vulnerability| (v.id.clone(), v.package.clone());
    let (in_current, in_latest): (BTreeSet<_>, BTreeSet<_>) = (current.iter().map(key).collect(), latest.iter().map(key).collect());
    let side = |list: &[Vulnerability], other: &BTreeSet<(String, String)>| {
        let mut gone: Vec<&Vulnerability> = list.iter().filter(|v| !other.contains(&key(v))).collect();
        gone.sort_by(|a, b| a.severity.cmp(&b.severity).then(a.id.cmp(&b.id)));
        gone.dedup_by(|a, b| a.id == b.id && a.package == b.package);
        let mut counts = Counts::default();
        for v in &gone {
            counts.add(v.severity);
        }
        let top = gone
            .iter()
            .take(MAX_FINDINGS)
            .map(|v| Finding { id: v.id.clone(), severity: v.severity, package: v.package.clone(), version: v.installed.clone() })
            .collect();
        (counts, top)
    };
    let (fixed, fixed_top) = side(current, &in_latest);
    let (new, new_top) = side(latest, &in_current);
    Vulnerabilities { fixed, new, fixed_top, new_top, scanner }
}

// ───────────── SBOMs and scanning ─────────────

/// The SBOM the registry holds for one side, or `None`.
async fn registry_sbom(image: &ImageRef, digest: &str) -> Option<Vec<u8>> {
    oci::attached_sbom(&format!("{}/{}@{digest}", image.registry, image.repository)).await.ok().flatten().map(|s| s.document)
}

/// The SBOM Syft made of the engine's copy, when it has.
fn local_sbom(data_dir: &Path, engine: EngineKind, image_id: &str) -> Option<Vec<u8>> {
    let path = crate::sbom::sbom_file(data_dir, engine, image_id, crate::sbom::SbomFormat::Spdx)?;
    std::fs::read(path).ok()
}

/// Scans both SBOMs with one scanner, Grype when it's installed.
async fn scan_both(
    scanner: &Scanner,
    current: &[u8],
    latest: &[u8],
    token: &CancellationToken,
    log: &mut (dyn FnMut(String) + Send),
) -> EngineResult<(Vec<Vulnerability>, Vec<Vulnerability>)> {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let work = std::env::temp_dir().join(format!("quayside-update-scan-{}-{}-{seq}", std::process::id(), now_ms()));
    std::fs::create_dir_all(&work)?;
    let result = async {
        let mut found = Vec::new();
        for (name, bytes) in [("current", current), ("latest", latest)] {
            let document = crate::sbom::document_of(bytes)?;
            let file = work.join(format!("{name}.{}.json", if document.get("spdxVersion").is_some() { "spdx" } else { "cdx" }));
            std::fs::write(&file, serde_json::to_vec(&document).map_err(|e| EngineError::Io(e.to_string()))?)?;
            let side = work.join(name);
            std::fs::create_dir_all(&side)?;
            found.push(crate::security::run_scanner(scanner, ScanInput::Sbom(&file), &side, token, log).await?);
        }
        let latest = found.pop().unwrap_or_default();
        let current = found.pop().unwrap_or_default();
        Ok((current, latest))
    }
    .await;
    let _ = std::fs::remove_dir_all(&work);
    result
}

// ───────────── The preview ─────────────

/// What Update and Recreate does with `c`, which runs `image`: recreates it through its app's Apply
/// Changes, on its own without what the list names, or not at all, with why. Nothing changes: the
/// engine arguments a recreate would use are only checked.
async fn recreation(backend: &Backend, c: &Container, image: &str) -> (Recreation, Vec<Omitted>, Option<String>) {
    if c.compose_project.is_some() && c.compose_service.is_some() && super::apply::compose_file(c).is_some() {
        return (Recreation::App, Vec::new(), None);
    }
    match backend.recreate_source(&c.id, image).await {
        Ok((_, read)) => {
            let spec = RunSpec { name: Some(read.name.clone()), ..read.spec };
            match backend.args_spec(&spec, c.state == ContainerState::Running) {
                Ok(_) => (Recreation::Alone, read.omitted, None),
                Err(e) => (Recreation::Refused, read.omitted, Some(e.to_string())),
            }
        }
        Err(e) => (Recreation::Refused, Vec::new(), Some(e.to_string())),
    }
}

/// Compares the engine's `reference` with the image its tag points at now (`latest`, else what
/// the last check read, else the registry now). `emit` gets each part as it's ready.
pub async fn preview(
    backend: &Backend,
    data_dir: &Path,
    reference: &str,
    latest: Option<&str>,
    token: &CancellationToken,
    mut emit: impl FnMut(PreviewEvent) + Send,
) -> EngineResult<Preview> {
    let tag = target(reference).ok_or_else(|| EngineError::InvalidInput(format!("“{reference}” isn't an image tag Quayside can compare.")))?;
    let image = &tag.image;
    let on = backend.kind.display_name();
    let (reference, found) = find_listed(backend.images().await?, &tag).ok_or_else(|| EngineError::InvalidInput(format!("{reference} isn't on {on}.")))?;
    let reference = reference.as_str();
    let inspect = backend.inspect_images(std::slice::from_ref(&found.id)).await?.into_iter().next().unwrap_or(Value::Null);
    let (_, local) = local_of(&inspect).ok_or_else(|| EngineError::Command { message: format!("{on} didn't describe {reference}."), detail: None })?;
    let current = current_digests(&local, image)
        .into_iter()
        .next()
        .ok_or_else(|| EngineError::InvalidInput(format!("{reference} was built or loaded on this computer, so there's no registry copy to compare with.")))?;

    emit(PreviewEvent::Status { message: format!("Reading {} from {}…", reference, image.registry) });
    let checked = read(data_dir)
        .checks
        .get(&engine_key(backend.kind))
        .and_then(|c| c.iter().find(|c| c.reference == reference && c.status == Status::UpdateAvailable).cloned());
    let latest = match latest.map(str::to_string).or_else(|| checked.as_ref().and_then(|c| c.latest.clone())) {
        Some(d) => d,
        None => {
            let remote = Box::pin(read_tag(image)).await;
            if let Some(problem) = remote.problem {
                return Err(EngineError::InvalidInput(problem.message));
            }
            remote.digest.ok_or_else(|| EngineError::Command { message: format!("{} didn't name the tag's digest.", image.registry), detail: None })?
        }
    };
    super::super::cache::digest_hex(&latest).map_err(|_| EngineError::InvalidInput("That isn't a sha256 digest.".into()))?;
    if token.is_cancelled() {
        return Err(EngineError::Cancelled);
    }

    let platform = local.platform.as_deref();
    // The registry reads are boxed, so a preview stays small wherever it's held: an agent's tool
    // call keeps it in a future beside every other tool's. The containers on the image are read
    // meanwhile, for what recreating each one keeps.
    let registry = Box::pin(async {
        tokio::join!(from_registry(image, &current, platform), from_registry(image, &latest, platform), signed(image, &current), signed(image, &latest))
    });
    let containers = Box::pin(async {
        let mut used = Vec::new();
        for c in backend.containers().await?.into_iter().filter(|c| runs(&c.image, &tag, &found.id)) {
            let (recreation, left_out, problem) = recreation(backend, &c, &found.id).await;
            used.push(UsedBy {
                running: c.state == ContainerState::Running,
                app: c.compose_project.clone(),
                service: c.compose_service.clone(),
                id: c.id,
                name: c.name,
                recreation,
                left_out,
                problem,
            });
        }
        EngineResult::Ok(used)
    });
    let ((now, next, current_signed, latest_signed), containers) = tokio::join!(registry, containers);
    let mut now = match now {
        Ok(read) => read,
        Err(_) => from_engine(&current, &inspect, &local),
    };
    let mut next = next?;
    now.side.signed = current_signed;
    next.side.signed = latest_signed;

    let containers = containers?;
    let same_platform = now.side.platform_digest.is_some() && now.side.platform_digest == next.side.platform_digest;
    let mut result = Preview {
        reference: reference.to_string(),
        image_id: found.id.clone(),
        published: checked.and_then(|c| c.published),
        same_platform,
        layers: layer_changes(&now.chain, &next.chain, &next.sizes),
        config: config_changes(&now.config, &next.config),
        current: now.side.clone(),
        latest: next.side.clone(),
        containers,
        ..Default::default()
    };
    emit(PreviewEvent::Overview { preview: Box::new(result.clone()) });

    emit(PreviewEvent::Status { message: "Reading SBOMs…".into() });
    let (current_sbom, latest_sbom) = Box::pin(async { tokio::join!(registry_sbom(image, &current), registry_sbom(image, &latest)) }).await;
    let (current_sbom, from_here) = match current_sbom {
        Some(s) => (Some(s), false),
        None => (local_sbom(data_dir, backend.kind, &found.id), true),
    };
    let parse = |bytes: &Option<Vec<u8>>| bytes.as_deref().and_then(|b| crate::sbom::parse_document(b).ok()).map(|p| p.packages);
    match (parse(&current_sbom), parse(&latest_sbom)) {
        (Some(a), Some(b)) => result.packages = Some(package_changes(&a, &b, from_here)),
        (_, None) => {
            result.packages_note = Some(format!("{} holds no SBOM for the latest image, so its packages aren't known until it's pulled.", image.registry))
        }
        (None, _) => {
            result.packages_note =
                Some(format!("{} holds no SBOM for the current image. List its packages on the Packages tab to compare them.", image.registry))
        }
    }
    emit(PreviewEvent::Packages { packages: result.packages.clone(), note: result.packages_note.clone() });

    let scanners = Box::pin(crate::security::detect(data_dir)).await;
    let scanner = scanners.iter().find(|s| s.kind == ScannerKind::Grype).or_else(|| scanners.first());
    match (scanner, &current_sbom, &latest_sbom) {
        (None, ..) => result.vulnerabilities_note = Some("Install Grype on the Security page to compare vulnerabilities.".into()),
        (Some(_), None, _) | (Some(_), _, None) => result.vulnerabilities_note = Some("Comparing vulnerabilities needs an SBOM of both images.".into()),
        (Some(scanner), Some(a), Some(b)) => {
            emit(PreviewEvent::Status { message: format!("Scanning both SBOMs with {}…", scanner.kind.name()) });
            let mut log = |line: String| {
                if line.contains("vulnerability database") {
                    emit(PreviewEvent::Status { message: line });
                }
            };
            match Box::pin(scan_both(scanner, a, b, token, &mut log)).await {
                Ok((before, after)) => result.vulnerabilities = Some(vulnerability_changes(&before, &after, scanner.kind)),
                Err(EngineError::Cancelled) => return Err(EngineError::Cancelled),
                Err(e) => result.vulnerabilities_note = Some(format!("{} couldn't scan the SBOMs: {e}", scanner.kind.name())),
            }
        }
    }
    emit(PreviewEvent::Vulnerabilities { vulnerabilities: result.vulnerabilities.clone(), note: result.vulnerabilities_note.clone() });

    let facts = Facts {
        current: current.clone(),
        fixes_critical: result.vulnerabilities.as_ref().map(|v| v.fixed.critical),
        new_critical: result.vulnerabilities.as_ref().map(|v| v.new.critical),
        signed: Some(result.latest.signed),
        current_signed: Some(result.current.signed),
        at_ms: now_ms(),
    };
    change(data_dir, |store| {
        store.facts.insert(latest.clone(), facts);
        if let Some(locals) = store.local.get_mut(&engine_key(backend.kind)) {
            locals.insert(id_key(&found.id), local);
        }
    });
    Ok(result)
}

/// Previews an update as a cancellable job, streaming each part.
#[crate::telemetry::command]
pub async fn image_update_preview(
    state: State<'_, AppState>,
    engine: EngineKind,
    reference: String,
    latest: Option<String>,
    job_id: String,
    on_event: Channel<PreviewEvent>,
) -> EngineResult<Preview> {
    let backend = state.backend_for(engine)?;
    let data_dir = state.data_dir();
    let token = state.start_job(&job_id)?;
    let work = preview(&backend, &data_dir, &reference, latest.as_deref(), &token, |event| {
        let _ = on_event.send(event);
    });
    let result = crate::telemetry::work("image.update_preview", &reference, work).await;
    state.finish_job(&job_id);
    result
}
