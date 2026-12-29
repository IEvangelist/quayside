//! Offline bundles: everything Quayside downloads, in one zip, for computers that can't reach the
//! internet. Create Offline Bundle… picks the docker CLI with Compose and Buildx, the scanners
//! and their vulnerability databases, Kubernetes (k3s, k3d, Helm, kubectl and their images),
//! cosign, BusyBox and the other helper images Quayside runs, and optionally every template's
//! images, then writes them with a `manifest.json` and `SHA256SUMS`. Images go in as OCI archives,
//! read straight from their registries (and refused, like any pull, when the policy's registry list
//! leaves them out).
//!
//! Install from Offline Bundle… checks the whole bundle before it writes anything: the manifest and
//! the checksum file agree, every file's SHA-256 matches, every tool is one this Quayside pins, and
//! the bundle is for this OS and processor. Then each item goes where Quayside decides by what it
//! is, never by a path in the bundle, so nothing lands outside Quayside's data folder. Pinned
//! downloads go into a cache by their SHA-256 (`offline/files`), which every later download checks
//! first; cosign, k3d and Helm are installed from it, scanners into the tools folder, databases
//! beside them (and scans stop trying to update them), and images into the engine.

use std::{
    collections::BTreeSet,
    fs,
    io::{Read, Write},
    path::{Component, Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tauri::{State, ipc::Channel};
use tokio_util::sync::CancellationToken;

use crate::{
    dockertools::{self, Tool},
    engine::{
        Backend,
        error::{EngineError, EngineResult},
        model::EngineKind,
    },
    security::ScannerKind,
    state::AppState,
};

pub const FORMAT: u32 = 1;
const MANIFEST: &str = "manifest.json";
const SUMS: &str = "SHA256SUMS";
const MAX_MANIFEST: u64 = 1 << 20;
/// A tool or binary is never bigger than this; a bigger entry isn't one.
const MAX_DOWNLOAD: u64 = 400 << 20;
const MAX_ITEMS: usize = 500;
const INSTALLED: &str = "installed.json";
const DATABASES: &str = "databases.json";

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn sha256(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

/// Quayside's offline folder in its data folder.
pub fn dir(data_dir: &Path) -> PathBuf {
    data_dir.join("offline")
}

// ───────────── What a bundle holds ─────────────

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[serde(rename_all = "camelCase")]
pub enum Group {
    DockerCli,
    Scanners,
    Databases,
    Kubernetes,
    Cosign,
    Helpers,
    Templates,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    /// A pinned tool Quayside installs: the docker CLI, Compose, Buildx, k3d, Helm, cosign.
    Tool,
    /// A pinned download kept for when it's needed: k3s, kubectl, Alpine's root filesystem.
    Binary,
    /// Trivy's or Grype's Windows release.
    Scanner,
    /// A scanner's vulnerability database, as a tar of its folder.
    Database,
    /// An image as an OCI archive.
    Image,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    /// What it is, which decides where it goes: `tool:cosign`, `binary:k3s`, `scanner:trivy`,
    /// `database:grype`, `image:docker.io/library/busybox:1.37`.
    pub id: String,
    pub kind: Kind,
    pub group: Group,
    pub name: String,
    pub version: String,
    /// Where it came from: the download's address, or the image's reference.
    pub source: String,
    /// Its path in the zip.
    pub file: String,
    pub sha256: String,
    pub size: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Manifest {
    pub format: u32,
    pub created_ms: u64,
    /// The Quayside that made it.
    pub quayside: String,
    /// The OS and processor it's for, as Rust names them (`windows`, `x86_64`).
    pub os: String,
    pub arch: String,
    pub items: Vec<Item>,
}

// ───────────── What can go in ─────────────

/// One thing a bundle can carry, before it's fetched.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Planned {
    pub id: String,
    pub kind: Kind,
    pub group: Group,
    pub name: String,
    pub version: String,
    pub source: String,
    /// The SHA-256 Quayside pins it to, when it does.
    pub pinned: Option<String>,
    /// Why it can't go in: the registry list leaves its registry out.
    pub blocked: Option<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PlanGroup {
    pub id: Group,
    pub title: &'static str,
    pub summary: &'static str,
    pub items: Vec<Planned>,
    pub available: bool,
    pub reason: Option<String>,
    /// Ticked when the dialog opens.
    pub chosen: bool,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Plan {
    pub os: String,
    pub arch: String,
    pub groups: Vec<PlanGroup>,
    /// Where tool downloads come from when the policy names a mirror.
    pub mirror: Option<String>,
}

fn tool_id(tool: Tool) -> &'static str {
    match tool {
        Tool::Cli => "docker",
        Tool::Compose => "docker-compose",
        Tool::Buildx => "docker-buildx",
        Tool::K3d => "k3d",
        Tool::Helm => "helm",
        Tool::Cosign => "cosign",
    }
}

fn tool_of(id: &str) -> Option<Tool> {
    [Tool::Cli, Tool::Compose, Tool::Buildx, Tool::K3d, Tool::Helm, Tool::Cosign].into_iter().find(|t| tool_id(*t) == id)
}

fn tool_title(tool: Tool) -> &'static str {
    match tool {
        Tool::Cli => "The docker CLI",
        Tool::Compose => "Docker Compose",
        Tool::Buildx => "Docker Buildx",
        Tool::K3d => "k3d",
        Tool::Helm => "Helm",
        Tool::Cosign => "cosign",
    }
}

fn pinned_tool(tool: Tool, group: Group, os: &str, arch: &str) -> Option<Planned> {
    let pin = dockertools::pinned(tool, os, arch)?;
    Some(Planned {
        id: format!("tool:{}", tool_id(tool)),
        kind: Kind::Tool,
        group,
        name: tool_title(tool).into(),
        version: pin.version.into(),
        source: pin.url,
        pinned: Some(pin.sha256.into()),
        blocked: None,
    })
}

fn binary(id: &str, name: &str, version: &str, pin: Option<crate::kube::cluster::Pinned>) -> Option<Planned> {
    let pin = pin?;
    Some(Planned {
        id: format!("binary:{id}"),
        kind: Kind::Binary,
        group: Group::Kubernetes,
        name: name.into(),
        version: version.into(),
        source: pin.url,
        pinned: Some(pin.sha256.into()),
        blocked: None,
    })
}

fn image(reference: &str, group: Group, engine: Option<EngineKind>) -> Planned {
    let shown = crate::templates::catalog::display_image(reference);
    let version = shown.rsplit_once(':').map_or("latest", |(_, t)| t).to_string();
    Planned {
        id: format!("image:{reference}"),
        kind: Kind::Image,
        group,
        name: shown,
        version,
        source: reference.into(),
        pinned: None,
        blocked: crate::org::allow::current().check(engine, reference).err().map(|r| r.message),
    }
}

/// The images Quayside itself runs as helpers.
pub fn helper_images() -> Vec<&'static str> {
    vec![
        crate::engine::volumes::HELPER_PULL,
        crate::engine::debug::Toolbox::Busybox.image(),
        crate::engine::debug::Toolbox::Netshoot.image(),
        crate::cloudnet::GATEWAY_IMAGE,
        crate::extensions::BRIDGE_IMAGE,
        crate::sandbox::egress::GATEWAY_IMAGE,
    ]
}

/// What a bundle for `os` and `arch` can carry, grouped as the dialog shows it.
pub fn plan(os: &str, arch: &str, engine: Option<EngineKind>) -> Plan {
    let release = crate::kube::versions::find(crate::kube::versions::default_version());
    let mut kube: Vec<Planned> = [Tool::K3d, Tool::Helm].into_iter().filter_map(|t| pinned_tool(t, Group::Kubernetes, os, arch)).collect();
    kube.extend(binary("kubectl", "kubectl", crate::kube::cluster::KUBECTL_VERSION, crate::kube::cluster::kubectl(os, arch)));
    if let Some(release) = release {
        kube.extend(binary("k3s", "k3s", release.version, crate::kube::cluster::k3s(release, arch)));
        if os == "windows" {
            kube.extend(binary("alpine", "Alpine Linux root filesystem", crate::kube::cluster::ALPINE_VERSION, crate::kube::cluster::alpine(arch)));
        }
        kube.push(image(&crate::kube::versions::image(release), Group::Kubernetes, engine));
    }
    for reference in [crate::kube::k3d::LOADBALANCER_IMAGE, crate::kube::k3d::TOOLS_IMAGE, crate::kube::metrics::IMAGE] {
        kube.push(image(reference, Group::Kubernetes, engine));
    }
    let scanners_here = os == "windows";
    let scanners: Vec<Planned> = [ScannerKind::Trivy, ScannerKind::Grype]
        .into_iter()
        .map(|k| Planned {
            id: format!("scanner:{}", k.exe()),
            kind: Kind::Scanner,
            group: Group::Scanners,
            name: k.name().into(),
            version: "latest".into(),
            source: format!("https://github.com/{}/releases/latest", if k == ScannerKind::Trivy { "aquasecurity/trivy" } else { "anchore/grype" }),
            pinned: None,
            blocked: None,
        })
        .collect();
    let databases: Vec<Planned> = [ScannerKind::Trivy, ScannerKind::Grype]
        .into_iter()
        .map(|k| Planned {
            id: format!("database:{}", k.exe()),
            kind: Kind::Database,
            group: Group::Databases,
            name: format!("{}'s vulnerability database", k.name()),
            version: "latest".into(),
            source: if k == ScannerKind::Trivy { "ghcr.io/aquasecurity/trivy-db".into() } else { "https://grype.anchore.io/databases".into() },
            pinned: None,
            blocked: None,
        })
        .collect();
    let mut templates: Vec<String> = crate::templates::catalog::catalog().map(|c| c.templates.iter().flat_map(|t| t.images()).collect()).unwrap_or_default();
    templates.sort();
    templates.dedup();
    let group = |id, title, summary, items: Vec<Planned>, chosen| PlanGroup { id, title, summary, available: !items.is_empty(), reason: None, items, chosen };
    let mut scanners_group = group(Group::Scanners, "Scanners", "Trivy and Grype, which scan images for vulnerabilities", scanners, scanners_here);
    if !scanners_here {
        scanners_group.available = false;
        scanners_group.reason = Some("Quayside installs Trivy and Grype on Windows. Elsewhere, install them with your package manager.".into());
    }
    Plan {
        os: os.into(),
        arch: arch.into(),
        groups: vec![
            group(
                Group::DockerCli,
                "Docker CLI",
                "The docker CLI with Compose and Buildx, for Quayside's Docker API",
                [Tool::Cli, Tool::Compose, Tool::Buildx].into_iter().filter_map(|t| pinned_tool(t, Group::DockerCli, os, arch)).collect(),
                true,
            ),
            scanners_group,
            group(Group::Databases, "Vulnerability databases", "What Trivy and Grype check images against, as of today", databases, true),
            group(Group::Kubernetes, "Kubernetes", "k3s, k3d, Helm and kubectl, and the images Quayside's cluster runs", kube, true),
            group(Group::Cosign, "cosign", "Checks image signatures", pinned_tool(Tool::Cosign, Group::Cosign, os, arch).into_iter().collect(), true),
            group(
                Group::Helpers,
                "Helper images",
                "BusyBox and the other images Quayside runs to look inside containers and networks",
                helper_images().into_iter().map(|r| image(r, Group::Helpers, engine)).collect(),
                true,
            ),
            group(
                Group::Templates,
                "Template images",
                "Every image the templates launch",
                templates.iter().map(|r| image(r, Group::Templates, engine)).collect(),
                false,
            ),
        ],
        mirror: crate::org::mirror::mirror(),
    }
}

// ───────────── Fetching ─────────────

/// Where a bundle's contents come from: the internet (or the policy's mirror) normally, small
/// stand-ins in tests.
#[async_trait::async_trait]
pub trait Source: Send + Sync {
    /// A pinned download's bytes; the caller checks them against the pin.
    async fn download(&self, item: &Planned, token: &CancellationToken) -> EngineResult<Vec<u8>>;
    /// A scanner's Windows release: its version, the archive's name and its checked bytes.
    async fn scanner(&self, kind: ScannerKind, token: &CancellationToken) -> EngineResult<(String, String, Vec<u8>)>;
    /// A scanner's database, filled into `dir`; returns when it was built.
    async fn database(&self, kind: ScannerKind, dir: &Path, token: &CancellationToken) -> EngineResult<String>;
    /// An image for `arch`, written to `out` as an OCI archive.
    async fn image(&self, reference: &str, arch: &str, out: &Path, token: &CancellationToken) -> EngineResult<()>;
}

/// The internet, through Settings > Network and the policy's mirror.
pub struct Online {
    pub data_dir: PathBuf,
}

#[async_trait::async_trait]
impl Source for Online {
    async fn download(&self, item: &Planned, token: &CancellationToken) -> EngineResult<Vec<u8>> {
        use crate::telemetry::TimedSend;
        let net = |e: &dyn std::fmt::Display| EngineError::Command { message: format!("Couldn't download {}.", item.name), detail: Some(e.to_string()) };
        if let Some(bytes) = item.pinned.as_deref().and_then(cached) {
            return Ok(bytes);
        }
        let response = crate::security::http()?
            .get(crate::org::mirror::url(&item.source))
            .send_timed()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(|e| net(&e))?;
        tokio::select! {
            bytes = crate::http::read_capped(response, MAX_DOWNLOAD) => bytes.map_err(|e| net(&e)),
            () = token.cancelled() => Err(EngineError::Cancelled),
        }
    }

    async fn scanner(&self, kind: ScannerKind, token: &CancellationToken) -> EngineResult<(String, String, Vec<u8>)> {
        crate::security::fetch_release(&crate::security::release_spec(kind), token, &mut |_| {}).await
    }

    async fn database(&self, kind: ScannerKind, dir: &Path, token: &CancellationToken) -> EngineResult<String> {
        let (exe, _, _) = crate::security::locate(&self.data_dir, kind.exe())
            .await
            .ok_or_else(|| EngineError::InvalidInput(format!("Get {} first: its database comes from its own download.", kind.name())))?;
        fs::create_dir_all(dir)?;
        let dir_text = dir.to_string_lossy().into_owned();
        let mut cmd = crate::engine::cli::command(
            &exe,
            &match kind {
                ScannerKind::Trivy => vec!["image".to_string(), "--download-db-only".into(), "--cache-dir".into(), dir_text.clone()],
                ScannerKind::Grype => vec!["db".to_string(), "update".into()],
            },
        );
        if kind == ScannerKind::Grype {
            cmd.env("GRYPE_DB_CACHE_DIR", &dir_text);
        }
        let child = cmd.spawn().map_err(|e| EngineError::Io(format!("Couldn't start {}: {e}", kind.name())))?;
        let output = tokio::select! {
            out = crate::engine::cli::finish(child, std::time::Duration::from_secs(900), None) => out?,
            () = token.cancelled() => return Err(EngineError::Cancelled),
        };
        if !output.status.success() {
            return Err(EngineError::Command {
                message: format!("{} couldn't download its database.", kind.name()),
                detail: Some(String::from_utf8_lossy(&output.stderr).chars().take(400).collect()),
            });
        }
        Ok(time::OffsetDateTime::now_utc().date().to_string())
    }

    async fn image(&self, reference: &str, arch: &str, out: &Path, token: &CancellationToken) -> EngineResult<()> {
        write_oci_archive(reference, arch, out, token).await
    }
}

/// `x86_64` → `amd64`, as image platforms name it.
fn platform_arch(arch: &str) -> &str {
    match arch {
        "aarch64" => "arm64",
        _ => "amd64",
    }
}

/// An image read from its registry into an OCI archive: `oci-layout`, `index.json` and the blobs,
/// with Docker's `manifest.json` beside them so older Docker Engines load it too. Every blob is
/// checked against its digest as it arrives.
pub async fn write_oci_archive(reference: &str, arch: &str, out: &Path, token: &CancellationToken) -> EngineResult<()> {
    use crate::layers::{
        archive::{Manifest, choose_platform},
        remote::{ACCEPT_MANIFESTS, Registry, parse_reference},
    };
    let image = parse_reference(reference)?;
    let mut registry = Registry::new(image.clone())?;
    let raw = |bytes: Vec<u8>| -> EngineResult<(Manifest, Vec<u8>, String)> {
        let manifest: Manifest = serde_json::from_slice(&bytes)
            .map_err(|e| EngineError::Command { message: format!("{reference}'s manifest couldn't be read."), detail: Some(e.to_string()) })?;
        let digest = format!("sha256:{}", sha256(&bytes));
        Ok((manifest, bytes, digest))
    };
    let fetch = async |registry: &mut Registry, what: &str| -> EngineResult<Vec<u8>> {
        let response = registry.request(reqwest::Method::GET, &format!("manifests/{what}"), Some(ACCEPT_MANIFESTS)).await?;
        registry.check(response.status(), "manifest")?;
        crate::http::read_capped(response, 4 << 20).await.map_err(|e| EngineError::Io(e.to_string()))
    };
    let (mut manifest, mut bytes, mut digest) = raw(fetch(&mut registry, &image.reference).await?)?;
    if image.reference.starts_with("sha256:") && digest != image.reference {
        return Err(EngineError::Command { message: format!("{reference}'s manifest doesn't match its digest."), detail: None });
    }
    if let Some(list) = manifest.manifests.take() {
        let wanted = format!("linux/{}", platform_arch(arch));
        let pick =
            choose_platform(&list, Some(&wanted)).ok_or_else(|| EngineError::InvalidInput(format!("{reference} has no {wanted} image.")))?.digest.clone();
        (manifest, bytes, digest) = raw(fetch(&mut registry, &pick).await?)?;
        if digest != pick {
            return Err(EngineError::Command { message: format!("{reference}'s manifest doesn't match its digest."), detail: None });
        }
    }
    let config = manifest.config.clone().ok_or_else(|| EngineError::Unsupported(format!("{reference} uses an old manifest format Quayside can't bundle.")))?;
    let config_bytes = registry.small_blob(&config.digest).await?;
    let layers = manifest.layers.clone().unwrap_or_default();

    if let Some(parent) = out.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut file = std::io::BufWriter::new(fs::File::create(out)?);
    let entry = |file: &mut std::io::BufWriter<fs::File>, name: &str, size: u64| -> std::io::Result<()> {
        let mut header = tar::Header::new_ustar();
        header.set_path(name)?;
        header.set_size(size);
        header.set_mode(0o644);
        header.set_mtime(0);
        header.set_cksum();
        file.write_all(header.as_bytes())
    };
    let pad = |file: &mut std::io::BufWriter<fs::File>, size: u64| file.write_all(&vec![0u8; (size.div_ceil(512) * 512 - size) as usize]);
    let small = |file: &mut std::io::BufWriter<fs::File>, name: &str, data: &[u8]| -> std::io::Result<()> {
        entry(file, name, data.len() as u64)?;
        file.write_all(data)?;
        pad(file, data.len() as u64)
    };
    let blob = |digest: &str| format!("blobs/sha256/{}", digest.trim_start_matches("sha256:"));
    small(&mut file, "oci-layout", br#"{"imageLayoutVersion":"1.0.0"}"#)?;
    small(&mut file, &blob(&digest), &bytes)?;
    small(&mut file, &blob(&config.digest), &config_bytes)?;
    for layer in &layers {
        entry(&mut file, &blob(&layer.digest), layer.size)?;
        registry.download(&layer.digest, layer.size, &mut file, token, |_| {}).await?;
        pad(&mut file, layer.size)?;
    }
    let name = reference.split('@').next().unwrap_or(reference);
    let tagged = name.rsplit('/').next().is_some_and(|last| last.contains(':'));
    let annotations = if tagged {
        serde_json::json!({ "io.containerd.image.name": reference, "org.opencontainers.image.ref.name": name.rsplit_once(':').map_or("latest", |(_, t)| t) })
    } else {
        serde_json::json!({ "io.containerd.image.name": reference })
    };
    let index = serde_json::json!({
        "schemaVersion": 2,
        "mediaType": "application/vnd.oci.image.index.v1+json",
        "manifests": [{ "mediaType": "application/vnd.oci.image.manifest.v1+json", "digest": digest, "size": bytes.len(), "annotations": annotations }]
    });
    small(&mut file, "index.json", index.to_string().as_bytes())?;
    let docker = serde_json::json!([{
        "Config": blob(&config.digest),
        "RepoTags": if tagged { vec![name.to_string()] } else { Vec::new() },
        "Layers": layers.iter().map(|l| blob(&l.digest)).collect::<Vec<_>>(),
    }]);
    small(&mut file, "manifest.json", docker.to_string().as_bytes())?;
    file.write_all(&[0u8; 1024])?;
    file.flush()?;
    Ok(())
}

// ───────────── Creating ─────────────

/// Progress through making or installing a bundle, for Activity.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub item: String,
    pub name: String,
    /// From 1.
    pub index: usize,
    pub total: usize,
    pub phase: Phase,
    pub note: Option<String>,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Phase {
    Fetching,
    Writing,
    Checking,
    Installing,
    Done,
    Skipped,
}

/// What the dialog asks for.
#[derive(Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Choices {
    pub groups: Vec<Group>,
    /// The OS and processor it's for; this computer's when left out.
    #[serde(default)]
    pub os: Option<String>,
    #[serde(default)]
    pub arch: Option<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Created {
    pub path: String,
    pub bytes: u64,
    pub manifest: Manifest,
    /// What was left out, and why.
    pub skipped: Vec<(String, String)>,
}

fn file_name(planned: &Planned, version: &str) -> String {
    let safe = |s: &str| s.chars().map(|c| if c.is_ascii_alphanumeric() || "._-".contains(c) { c } else { '_' }).collect::<String>();
    match planned.kind {
        Kind::Tool | Kind::Binary => {
            format!("{}/{}", if planned.kind == Kind::Tool { "tools" } else { "binaries" }, safe(planned.source.rsplit('/').next().unwrap_or(&planned.id)))
        }
        Kind::Scanner => format!("scanners/{}", safe(version)),
        Kind::Database => format!("databases/{}.tar", safe(planned.id.trim_start_matches("database:"))),
        Kind::Image => format!("images/{}.tar", safe(&crate::templates::catalog::display_image(&planned.source))),
    }
}

/// A folder as a tar, for a scanner's database.
fn tar_folder(folder: &Path, out: &Path) -> EngineResult<()> {
    let mut builder = tar::Builder::new(std::io::BufWriter::new(fs::File::create(out)?));
    builder.follow_symlinks(false);
    builder.append_dir_all(".", folder)?;
    builder.into_inner()?.flush()?;
    Ok(())
}

/// Copies `from` into the zip as `name`, hashing it on the way; returns its SHA-256 and size.
fn add_file<W: Write + std::io::Seek>(zip: &mut zip::ZipWriter<W>, name: &str, from: &Path, deflate: bool) -> EngineResult<(String, u64)> {
    let method = if deflate { zip::CompressionMethod::Deflated } else { zip::CompressionMethod::Stored };
    let options = zip::write::SimpleFileOptions::default().compression_method(method).large_file(true);
    zip.start_file(name, options).map_err(|e| EngineError::Io(e.to_string()))?;
    let mut input = fs::File::open(from)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    let mut size = 0u64;
    loop {
        let n = input.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        zip.write_all(&buf[..n])?;
        size += n as u64;
    }
    Ok((hex(&hasher.finalize()), size))
}

/// Makes a bundle of `choices` at `out` (a `.zip`), fetching each item from `source`.
pub async fn create(
    source: &dyn Source,
    data_dir: &Path,
    choices: &Choices,
    out: &Path,
    token: &CancellationToken,
    on: &mut (dyn FnMut(Progress) + Send),
) -> EngineResult<Created> {
    if !out.is_absolute() || out.extension().is_none_or(|e| !e.eq_ignore_ascii_case("zip")) || !out.parent().is_some_and(Path::is_dir) {
        return Err(EngineError::InvalidInput("Choose where to save the bundle, as a .zip file.".into()));
    }
    let os = choices.os.clone().unwrap_or_else(|| std::env::consts::OS.into());
    let arch = choices.arch.clone().unwrap_or_else(|| std::env::consts::ARCH.into());
    if !matches!(os.as_str(), "windows" | "macos" | "linux") || !matches!(arch.as_str(), "x86_64" | "aarch64") {
        return Err(EngineError::InvalidInput("Quayside makes bundles for Windows, macOS and Linux, on x64 or Arm64.".into()));
    }
    let chosen: BTreeSet<Group> = choices.groups.iter().copied().collect();
    let planned: Vec<Planned> = plan(&os, &arch, None).groups.into_iter().filter(|g| chosen.contains(&g.id) && g.available).flat_map(|g| g.items).collect();
    if planned.is_empty() {
        return Err(EngineError::InvalidInput("Choose at least one thing to put in the bundle.".into()));
    }
    let staging = dir(data_dir).join(format!("staging-{}", std::process::id()));
    let _ = fs::remove_dir_all(&staging);
    fs::create_dir_all(&staging)?;
    let partial = out.with_extension("zip.partial");
    let result = build(source, &staging, &planned, &os, &arch, &partial, token, on).await;
    let _ = fs::remove_dir_all(&staging);
    match result {
        Ok((manifest, skipped)) => {
            fs::rename(&partial, out)?;
            let bytes = fs::metadata(out).map_or(0, |m| m.len());
            Ok(Created { path: out.to_string_lossy().into_owned(), bytes, manifest, skipped })
        }
        Err(e) => {
            let _ = fs::remove_file(&partial);
            Err(e)
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn build(
    source: &dyn Source,
    staging: &Path,
    planned: &[Planned],
    os: &str,
    arch: &str,
    partial: &Path,
    token: &CancellationToken,
    on: &mut (dyn FnMut(Progress) + Send),
) -> EngineResult<(Manifest, Vec<(String, String)>)> {
    let mut zip = Some(zip::ZipWriter::new(fs::File::create(partial)?));
    let mut items: Vec<Item> = Vec::new();
    let mut skipped = Vec::new();
    let total = planned.len();
    for (i, p) in planned.iter().enumerate() {
        let progress = |phase: Phase, note: Option<String>| Progress { item: p.id.clone(), name: p.name.clone(), index: i + 1, total, phase, note };
        if token.is_cancelled() {
            return Err(EngineError::Cancelled);
        }
        if let Some(reason) = &p.blocked {
            skipped.push((p.name.clone(), reason.clone()));
            on(progress(Phase::Skipped, Some(reason.clone())));
            continue;
        }
        on(progress(Phase::Fetching, None));
        let temp = staging.join(format!("item-{i}"));
        let mut version = p.version.clone();
        match p.kind {
            Kind::Tool | Kind::Binary => {
                let bytes = source.download(p, token).await?;
                if p.pinned.as_deref() != Some(sha256(&bytes).as_str()) {
                    return Err(EngineError::Command {
                        message: format!("The download of {} didn't match its pinned checksum, so Quayside left the bundle unfinished.", p.name),
                        detail: None,
                    });
                }
                fs::write(&temp, bytes)?;
            }
            Kind::Scanner => {
                let kind = if p.id.ends_with("trivy") { ScannerKind::Trivy } else { ScannerKind::Grype };
                let (v, _, bytes) = source.scanner(kind, token).await?;
                version = v;
                fs::write(&temp, bytes)?;
            }
            Kind::Database => {
                let kind = if p.id.ends_with("trivy") { ScannerKind::Trivy } else { ScannerKind::Grype };
                let folder = staging.join(format!("db-{i}"));
                version = source.database(kind, &folder, token).await?;
                let (folder, temp) = (folder.clone(), temp.clone());
                tokio::task::spawn_blocking(move || tar_folder(&folder, &temp)).await.map_err(|e| EngineError::Io(e.to_string()))??;
            }
            Kind::Image => source.image(&p.source, arch, &temp, token).await?,
        }
        on(progress(Phase::Writing, None));
        let name = file_name(p, &version);
        let deflate = p.kind == Kind::Database;
        let mut writer = zip.take().expect("kept between items");
        let (writer, sha, size) = tokio::task::spawn_blocking({
            let (name, temp) = (name.clone(), temp.clone());
            move || -> EngineResult<_> {
                let (sha, size) = add_file(&mut writer, &name, &temp, deflate)?;
                Ok((writer, sha, size))
            }
        })
        .await
        .map_err(|e| EngineError::Io(e.to_string()))??;
        zip = Some(writer);
        let _ = fs::remove_file(&temp);
        items.push(Item {
            id: p.id.clone(),
            kind: p.kind,
            group: p.group,
            name: p.name.clone(),
            version,
            source: p.source.clone(),
            file: name,
            sha256: sha,
            size,
        });
        on(progress(Phase::Done, None));
    }
    let manifest = Manifest { format: FORMAT, created_ms: now_ms(), quayside: env!("CARGO_PKG_VERSION").into(), os: os.into(), arch: arch.into(), items };
    let sums: String = manifest.items.iter().map(|i| format!("{}  {}\n", i.sha256, i.file)).collect();
    let mut writer = zip.take().expect("kept between items");
    let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    let manifest_text = serde_json::to_string_pretty(&manifest).map_err(|e| EngineError::Io(e.to_string()))?;
    tokio::task::spawn_blocking(move || -> EngineResult<()> {
        writer.start_file(MANIFEST, options).map_err(|e| EngineError::Io(e.to_string()))?;
        writer.write_all(manifest_text.as_bytes())?;
        writer.start_file(SUMS, options).map_err(|e| EngineError::Io(e.to_string()))?;
        writer.write_all(sums.as_bytes())?;
        writer.finish().map_err(|e| EngineError::Io(e.to_string()))?.sync_all()?;
        Ok(())
    })
    .await
    .map_err(|e| EngineError::Io(e.to_string()))??;
    Ok((manifest, skipped))
}

// ───────────── Checking a bundle ─────────────

/// What Quayside trusts a bundle's tools to be: the SHA-256 it pins for each.
pub trait Pins: Send + Sync {
    fn pinned(&self, item: &Item, os: &str, arch: &str) -> Option<String>;
}

/// The pins this Quayside ships with.
pub struct Shipped;

impl Pins for Shipped {
    fn pinned(&self, item: &Item, os: &str, arch: &str) -> Option<String> {
        let (kind, name) = item.id.split_once(':')?;
        match (kind, name) {
            ("tool", name) => tool_of(name).and_then(|t| dockertools::pinned(t, os, arch)).map(|p| p.sha256.to_string()),
            ("binary", "kubectl") => crate::kube::cluster::kubectl(os, arch).map(|p| p.sha256.to_string()),
            ("binary", "k3s") => crate::kube::versions::RELEASES
                .iter()
                .filter_map(|r| crate::kube::cluster::k3s(r, arch))
                .map(|p| p.sha256.to_string())
                .find(|s| *s == item.sha256),
            ("binary", "alpine") => crate::kube::cluster::alpine(arch).map(|p| p.sha256.to_string()),
            _ => None,
        }
    }
}

/// A bundle as Install from Offline Bundle… shows it before anything changes.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct View {
    pub path: String,
    pub bytes: u64,
    pub manifest: Manifest,
    /// Where each item goes, in the same order.
    pub destinations: Vec<String>,
}

/// A path in a bundle Quayside reads: relative, plain names only.
fn safe_entry(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 255
        && name.chars().all(|c| c.is_ascii_alphanumeric() || "._-/".contains(c))
        && Path::new(name).components().all(|c| matches!(c, Component::Normal(_)))
        && !name.starts_with('/')
}

/// Where an item goes, decided by Quayside from what it is; `None` for anything it doesn't know.
fn destination(item: &Item) -> Option<String> {
    let (kind, name) = item.id.split_once(':')?;
    Some(match (item.kind, kind, name) {
        (Kind::Tool, "tool", name) if tool_of(name).is_some() => "Quayside's tools folder".into(),
        (Kind::Binary, "binary", "k3s" | "kubectl" | "alpine") => "Quayside's offline downloads, used when a cluster is set up".into(),
        (Kind::Scanner, "scanner", "trivy" | "grype") => "Quayside's tools folder".into(),
        (Kind::Database, "database", "trivy" | "grype") => "Quayside's tools folder, for scans to use without updating".into(),
        (Kind::Image, "image", reference) if crate::layers::remote::parse_reference(reference).is_ok() => "The engine, loaded from its OCI archive".into(),
        _ => return None,
    })
}

fn bad(text: impl Into<String>) -> EngineError {
    EngineError::InvalidInput(text.into())
}

/// Reads a bundle's manifest and checksum file and checks they describe a bundle this Quayside can
/// install here, without reading the items themselves.
pub fn inspect(path: &Path, pins: &dyn Pins) -> EngineResult<View> {
    let file = fs::File::open(path).map_err(|e| bad(format!("Quayside couldn't open the bundle: {e}")))?;
    let bytes = file.metadata().map_or(0, |m| m.len());
    let mut zip = zip::ZipArchive::new(file).map_err(|_| bad("That file isn't an offline bundle: it isn't a zip."))?;
    let mut read = |name: &str| -> EngineResult<String> {
        let entry = zip.by_name(name).map_err(|_| bad(format!("That file isn't an offline bundle: it has no {name}.")))?;
        let mut text = String::new();
        entry.take(MAX_MANIFEST + 1).read_to_string(&mut text).map_err(|_| bad(format!("The bundle's {name} isn't text.")))?;
        if text.len() as u64 > MAX_MANIFEST {
            return Err(bad(format!("The bundle's {name} is too big.")));
        }
        Ok(text)
    };
    let manifest: Manifest = serde_json::from_str(&read(MANIFEST)?).map_err(|e| bad(format!("The bundle's manifest can't be read: {e}.")))?;
    let sums = read(SUMS)?;
    if manifest.format != FORMAT {
        return Err(bad(format!("This bundle is format {}, and this Quayside reads format {FORMAT}. Make it with this version of Quayside.", manifest.format)));
    }
    let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
    if manifest.os != os || manifest.arch != arch {
        return Err(bad(format!(
            "This bundle is for {} on {}, and this computer is {} on {}.",
            os_name(&manifest.os),
            arch_name(&manifest.arch),
            os_name(os),
            arch_name(arch)
        )));
    }
    if manifest.items.is_empty() || manifest.items.len() > MAX_ITEMS {
        return Err(bad("The bundle's manifest lists nothing to install."));
    }
    let mut files = BTreeSet::new();
    let mut destinations = Vec::new();
    for item in &manifest.items {
        if !safe_entry(&item.file) || !files.insert(item.file.clone()) {
            return Err(bad(format!("The bundle names a file Quayside won't read: {}.", item.file.chars().take(80).collect::<String>())));
        }
        let destination = destination(item)
            .ok_or_else(|| bad(format!("The bundle holds {}, which Quayside doesn't know how to install.", item.id.chars().take(80).collect::<String>())))?;
        if item.sha256.len() != 64 || !item.sha256.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(bad(format!("The bundle's manifest has no checksum for {}.", item.file)));
        }
        let listed = crate::security::expected_sha256(&sums, &item.file);
        if listed.as_deref() != Some(item.sha256.to_ascii_lowercase().as_str()) {
            return Err(bad(format!("The bundle's {SUMS} and manifest disagree about {}, so Quayside won't install it.", item.file)));
        }
        let entry = zip.by_name(&item.file).map_err(|_| bad(format!("The bundle is missing {}.", item.file)))?;
        if entry.size() != item.size || entry.is_dir() || entry.is_symlink() {
            return Err(bad(format!("{} in the bundle isn't the size its manifest says.", item.file)));
        }
        if matches!(item.kind, Kind::Tool | Kind::Binary) && pins.pinned(item, &manifest.os, &manifest.arch).as_deref() != Some(item.sha256.as_str()) {
            return Err(bad(format!(
                "{} {} in the bundle isn't the build this Quayside uses, so it won't install it. Make the bundle with this version of Quayside.",
                item.name, item.version
            )));
        }
        destinations.push(destination);
    }
    Ok(View { path: path.to_string_lossy().into_owned(), bytes, manifest, destinations })
}

fn os_name(os: &str) -> &str {
    match os {
        "windows" => "Windows",
        "macos" => "macOS",
        "linux" => "Linux",
        other => other,
    }
}

fn arch_name(arch: &str) -> &str {
    match arch {
        "x86_64" => "x64",
        "aarch64" => "Arm64",
        other => other,
    }
}

// ───────────── Installing ─────────────

/// What became of each item.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Placed {
    pub id: String,
    pub name: String,
    pub version: String,
    pub kind: Kind,
    /// `installed`, `kept` (in the offline downloads), `loaded` (into an engine) or `waiting`.
    pub outcome: String,
    pub note: Option<String>,
}

/// The bundle installed last, as `offline/installed.json` keeps it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Installed {
    pub file: String,
    pub installed_ms: u64,
    pub created_ms: u64,
    pub quayside: String,
    pub items: Vec<Placed>,
}

pub fn installed(data_dir: &Path) -> Option<Installed> {
    crate::persist::load_json(&dir(data_dir).join(INSTALLED))
}

/// Reads an entry whole, checked against its SHA-256 and capped at its declared size.
fn read_entry(zip: &mut zip::ZipArchive<fs::File>, item: &Item, cap: u64) -> EngineResult<Vec<u8>> {
    if item.size > cap {
        return Err(bad(format!("{} in the bundle is bigger than Quayside allows for it.", item.file)));
    }
    let entry = zip.by_name(&item.file).map_err(|_| bad(format!("The bundle is missing {}.", item.file)))?;
    let mut bytes = Vec::with_capacity(item.size as usize);
    entry.take(item.size + 1).read_to_end(&mut bytes)?;
    if sha256(&bytes) != item.sha256 {
        return Err(bad(format!("{} in the bundle doesn't match its checksum.", item.file)));
    }
    Ok(bytes)
}

/// Streams an entry to `out` (or nowhere), returning its SHA-256.
fn hash_entry(zip: &mut zip::ZipArchive<fs::File>, item: &Item, mut out: Option<&mut dyn Write>) -> EngineResult<String> {
    let mut entry = zip.by_name(&item.file).map_err(|_| bad(format!("The bundle is missing {}.", item.file)))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    let mut total = 0u64;
    loop {
        let n = entry.read(&mut buf)?;
        if n == 0 {
            break;
        }
        total += n as u64;
        if total > item.size {
            return Err(bad(format!("{} in the bundle is bigger than its manifest says.", item.file)));
        }
        hasher.update(&buf[..n]);
        if let Some(out) = out.as_mut() {
            out.write_all(&buf[..n])?;
        }
    }
    Ok(hex(&hasher.finalize()))
}

/// Puts a pinned download in the offline cache, where later downloads look first.
pub fn cache_put(data_dir: &Path, sha: &str, bytes: &[u8]) -> EngineResult<()> {
    let files = dir(data_dir).join("files");
    fs::create_dir_all(&files)?;
    crate::persist::write_atomic(&files.join(sha), bytes)?;
    Ok(())
}

/// A download an offline bundle put in the cache, read and checked again.
pub fn cached(sha: &str) -> Option<Vec<u8>> {
    if sha.len() != 64 || !sha.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let path = dir(&crate::home::dir()?).join("files").join(sha.to_ascii_lowercase());
    let bytes = fs::read(path).ok()?;
    (bytes.len() as u64 <= MAX_DOWNLOAD && sha256(&bytes) == sha.to_ascii_lowercase()).then_some(bytes)
}

/// Unpacks a database's tar under `to`, refusing any entry that would land outside it.
fn unpack_database(bytes_from: &mut dyn Read, to: &Path) -> EngineResult<()> {
    let mut archive = tar::Archive::new(bytes_from);
    fs::create_dir_all(to)?;
    for entry in archive.entries()? {
        let mut entry = entry?;
        let path = entry.path()?.into_owned();
        let kind = entry.header().entry_type();
        if !path.components().all(|c| matches!(c, Component::Normal(_) | Component::CurDir)) || !(kind.is_file() || kind.is_dir()) {
            return Err(bad(format!("A database in the bundle has an entry Quayside won't write: {}.", path.display())));
        }
        let target = to.join(&path);
        if kind.is_dir() {
            fs::create_dir_all(&target)?;
            continue;
        }
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut out = fs::File::create(&target)?;
        std::io::copy(&mut entry, &mut out)?;
    }
    Ok(())
}

/// Which scanner databases came from a bundle, so scans use them without updating.
#[derive(Serialize, Deserialize, Default, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DatabaseMarks {
    #[serde(default)]
    pub trivy: Option<u64>,
    #[serde(default)]
    pub grype: Option<u64>,
}

/// The bundle's databases in use, as scans need them.
#[derive(Default, Clone, Debug, PartialEq)]
pub struct Databases {
    pub trivy: Option<PathBuf>,
    /// Grype's config naming the bundle's database.
    pub grype: Option<PathBuf>,
}

fn trivy_dir(data_dir: &Path) -> PathBuf {
    crate::security::tools_dir(data_dir).join("trivy-cache")
}

fn grype_dir(data_dir: &Path) -> PathBuf {
    crate::security::tools_dir(data_dir).join("grype-db")
}

pub fn databases_in(data_dir: &Path) -> Databases {
    let marks: DatabaseMarks = crate::persist::load_json(&dir(data_dir).join(DATABASES)).unwrap_or_default();
    Databases {
        trivy: marks.trivy.map(|_| trivy_dir(data_dir)).filter(|d| d.is_dir()),
        grype: marks.grype.map(|_| grype_dir(data_dir).join("grype.yaml")).filter(|f| f.is_file()),
    }
}

pub fn databases() -> Databases {
    crate::home::dir().map(|d| databases_in(&d)).unwrap_or_default()
}

/// The arguments that point a scanner at the bundle's database and keep it from updating.
pub fn scanner_args(kind: ScannerKind, db: &Databases) -> Vec<String> {
    match (kind, db) {
        (ScannerKind::Trivy, Databases { trivy: Some(_), .. }) => vec!["--skip-db-update".into(), "--skip-java-db-update".into(), "--offline-scan".into()],
        (ScannerKind::Grype, Databases { grype: Some(config), .. }) => vec!["-c".into(), config.to_string_lossy().into_owned()],
        _ => Vec::new(),
    }
}

/// Stops scans using a bundle's databases, so they update them again.
pub fn release_databases(data_dir: &Path) -> EngineResult<()> {
    let path = dir(data_dir).join(DATABASES);
    if path.exists() {
        fs::remove_file(path)?;
    }
    Ok(())
}

/// Checks every item, then installs each where it goes. `engine` loads the images; without one
/// they wait in the offline folder for Load Images.
pub async fn install(
    data_dir: &Path,
    path: &Path,
    pins: &dyn Pins,
    engine: Option<&Backend>,
    token: &CancellationToken,
    on: &mut (dyn FnMut(Progress) + Send),
) -> EngineResult<Installed> {
    let view = inspect(path, pins)?;
    let manifest = view.manifest.clone();
    let total = manifest.items.len();
    // First, every checksum, before anything is written.
    for (i, item) in manifest.items.iter().enumerate() {
        if token.is_cancelled() {
            return Err(EngineError::Cancelled);
        }
        on(Progress { item: item.id.clone(), name: item.name.clone(), index: i + 1, total, phase: Phase::Checking, note: None });
        let (path, item) = (path.to_path_buf(), item.clone());
        let sha = tokio::task::spawn_blocking(move || -> EngineResult<String> {
            let mut zip = zip::ZipArchive::new(fs::File::open(&path)?).map_err(|e| EngineError::Io(e.to_string()))?;
            hash_entry(&mut zip, &item, None)
        })
        .await
        .map_err(|e| EngineError::Io(e.to_string()))??;
        if sha != manifest.items[i].sha256 {
            return Err(bad(format!("{} in the bundle doesn't match its checksum, so Quayside installed nothing from it.", manifest.items[i].file)));
        }
    }
    let offline = dir(data_dir);
    fs::create_dir_all(&offline)?;
    let mut placed = Vec::new();
    let mut marks: DatabaseMarks = crate::persist::load_json(&offline.join(DATABASES)).unwrap_or_default();
    for (i, item) in manifest.items.iter().enumerate() {
        on(Progress { item: item.id.clone(), name: item.name.clone(), index: i + 1, total, phase: Phase::Installing, note: None });
        let name = item.id.split_once(':').map_or("", |(_, n)| n).to_string();
        let mut outcome = ("installed".to_string(), None);
        let (data, path, item_c) = (data_dir.to_path_buf(), path.to_path_buf(), item.clone());
        match item.kind {
            Kind::Tool | Kind::Binary => {
                tokio::task::spawn_blocking(move || -> EngineResult<()> {
                    let mut zip = zip::ZipArchive::new(fs::File::open(&path)?).map_err(|e| EngineError::Io(e.to_string()))?;
                    let bytes = read_entry(&mut zip, &item_c, MAX_DOWNLOAD)?;
                    cache_put(&data, &item_c.sha256, &bytes)
                })
                .await
                .map_err(|e| EngineError::Io(e.to_string()))??;
                // cosign, k3d and Helm live in Quayside's tools folder; the docker CLI waits for
                // Settings > Docker CLI, which also tells Docker where its plugins are.
                match tool_of(&name).filter(|t| matches!(t, Tool::Cosign | Tool::K3d | Tool::Helm)) {
                    Some(Tool::Cosign) => dockertools::download_cosign(data_dir, token, &mut |_| {}).await?,
                    Some(tool) => {
                        dockertools::ensure_kube_tool(data_dir, tool, false, token, &mut |_| {}).await?;
                    }
                    None => outcome = ("kept".into(), Some("Ready for when Quayside needs it".into())),
                }
            }
            Kind::Scanner => {
                tokio::task::spawn_blocking(move || -> EngineResult<()> {
                    let mut zip = zip::ZipArchive::new(fs::File::open(&path)?).map_err(|e| EngineError::Io(e.to_string()))?;
                    let bytes = read_entry(&mut zip, &item_c, MAX_DOWNLOAD)?;
                    let title = if name == "trivy" { "Trivy" } else { "Grype" };
                    crate::security::unpack(bytes, title, &crate::security::exe_name(&name), &crate::security::tools_dir(&data))
                })
                .await
                .map_err(|e| EngineError::Io(e.to_string()))??;
            }
            Kind::Database => {
                let trivy = name == "trivy";
                let to = if trivy { trivy_dir(data_dir) } else { grype_dir(data_dir) };
                tokio::task::spawn_blocking(move || -> EngineResult<()> {
                    let mut zip = zip::ZipArchive::new(fs::File::open(&path)?).map_err(|e| EngineError::Io(e.to_string()))?;
                    let mut entry = zip.by_name(&item_c.file).map_err(|_| bad(format!("The bundle is missing {}.", item_c.file)))?;
                    unpack_database(&mut entry, &to)?;
                    if !trivy {
                        let config =
                            format!("db:\n  cache-dir: \"{}\"\n  auto-update: false\n  validate-age: false\n", to.to_string_lossy().replace('\\', "/"));
                        fs::write(to.join("grype.yaml"), config)?;
                    }
                    Ok(())
                })
                .await
                .map_err(|e| EngineError::Io(e.to_string()))??;
                if trivy {
                    marks.trivy = Some(now_ms());
                } else {
                    marks.grype = Some(now_ms());
                }
                crate::persist::write_json(&offline.join(DATABASES), &marks).map_err(|e| EngineError::Io(e.to_string()))?;
            }
            Kind::Image => {
                let images = offline.join("images");
                fs::create_dir_all(&images)?;
                let target = images.join(item.file.rsplit('/').next().unwrap_or("image.tar"));
                let target_c = target.clone();
                tokio::task::spawn_blocking(move || -> EngineResult<()> {
                    let mut zip = zip::ZipArchive::new(fs::File::open(&path)?).map_err(|e| EngineError::Io(e.to_string()))?;
                    let mut out = std::io::BufWriter::new(fs::File::create(&target_c)?);
                    let sha = hash_entry(&mut zip, &item_c, Some(&mut out))?;
                    out.flush()?;
                    if sha != item_c.sha256 {
                        return Err(bad(format!("{} changed while Quayside read it.", item_c.file)));
                    }
                    Ok(())
                })
                .await
                .map_err(|e| EngineError::Io(e.to_string()))??;
                outcome = match engine {
                    Some(backend) => match load(backend, &target, token).await {
                        Ok(()) => ("loaded".into(), Some(format!("Loaded into {}", backend.kind.display_name()))),
                        Err(e) => ("waiting".into(), Some(e.to_string())),
                    },
                    None => ("waiting".into(), Some("Loads when an engine runs".into())),
                };
            }
        }
        placed.push(Placed {
            id: item.id.clone(),
            name: item.name.clone(),
            version: item.version.clone(),
            kind: item.kind,
            outcome: outcome.0,
            note: outcome.1,
        });
        on(Progress { item: item.id.clone(), name: item.name.clone(), index: i + 1, total, phase: Phase::Done, note: None });
    }
    let record = Installed {
        file: path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
        installed_ms: now_ms(),
        created_ms: manifest.created_ms,
        quayside: manifest.quayside.clone(),
        items: placed,
    };
    crate::persist::write_json(&offline.join(INSTALLED), &record).map_err(|e| EngineError::Io(e.to_string()))?;
    Ok(record)
}

async fn load(backend: &Backend, archive: &Path, token: &CancellationToken) -> EngineResult<()> {
    let args = backend.args_file_op(&crate::engine::images::ImageFileOp::Load { path: archive.to_string_lossy().into_owned() })?;
    crate::streams::stream_lines(&backend.exe, &args, token.clone(), |_| {}).await
}

/// Loads the images a bundle left waiting into the engine.
pub async fn load_waiting(data_dir: &Path, backend: &Backend, token: &CancellationToken) -> EngineResult<Installed> {
    let mut record = installed(data_dir).ok_or_else(|| bad("No offline bundle is installed."))?;
    for item in record.items.iter_mut().filter(|i| i.kind == Kind::Image && i.outcome == "waiting") {
        let file = format!(
            "{}.tar",
            crate::templates::catalog::display_image(item.id.trim_start_matches("image:"))
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() || "._-".contains(c) { c } else { '_' })
                .collect::<String>()
        );
        match load(backend, &dir(data_dir).join("images").join(file), token).await {
            Ok(()) => {
                item.outcome = "loaded".into();
                item.note = Some(format!("Loaded into {}", backend.kind.display_name()));
            }
            Err(e) => item.note = Some(e.to_string()),
        }
    }
    crate::persist::write_json(&dir(data_dir).join(INSTALLED), &record).map_err(|e| EngineError::Io(e.to_string()))?;
    Ok(record)
}

// ───────────── Commands ─────────────

#[crate::telemetry::command]
pub fn bundle_plan(engine: Option<EngineKind>, os: Option<String>, arch: Option<String>) -> Plan {
    let os = os.filter(|o| matches!(o.as_str(), "windows" | "macos" | "linux")).unwrap_or_else(|| std::env::consts::OS.into());
    let arch = arch.filter(|a| matches!(a.as_str(), "x86_64" | "aarch64")).unwrap_or_else(|| std::env::consts::ARCH.into());
    plan(&os, &arch, engine)
}

#[crate::telemetry::command]
pub async fn bundle_create(
    state: State<'_, AppState>,
    choices: Choices,
    path: String,
    job_id: String,
    on_progress: Channel<Progress>,
) -> EngineResult<Created> {
    let token = state.start_job(&job_id)?;
    let data_dir = state.data_dir();
    let source = Online { data_dir: data_dir.clone() };
    let mut on = |p: Progress| {
        let _ = on_progress.send(p);
    };
    let result = create(&source, &data_dir, &choices, Path::new(path.trim()), &token, &mut on).await;
    state.finish_job(&job_id);
    crate::telemetry::outcome("bundle.created", "Create an offline bundle", &[], &result);
    result
}

#[crate::telemetry::command]
pub async fn bundle_inspect(path: String) -> EngineResult<View> {
    tokio::task::spawn_blocking(move || inspect(Path::new(path.trim()), &Shipped)).await.map_err(|e| EngineError::Io(e.to_string()))?
}

#[crate::telemetry::command]
pub async fn bundle_install(
    state: State<'_, AppState>,
    engine: Option<EngineKind>,
    path: String,
    job_id: String,
    on_progress: Channel<Progress>,
) -> EngineResult<Installed> {
    let token = state.start_job(&job_id)?;
    let backend = engine.and_then(|e| state.backend_for(e).ok());
    let mut on = |p: Progress| {
        let _ = on_progress.send(p);
    };
    let result = install(&state.data_dir(), Path::new(path.trim()), &Shipped, backend.as_ref(), &token, &mut on).await;
    state.finish_job(&job_id);
    crate::telemetry::outcome("bundle.installed", "Install an offline bundle", &[], &result);
    result
}

#[crate::telemetry::command]
pub async fn bundle_load_images(state: State<'_, AppState>, engine: EngineKind) -> EngineResult<Installed> {
    let backend = state.backend_for(engine)?;
    load_waiting(&state.data_dir(), &backend, &CancellationToken::new()).await
}

#[crate::telemetry::command]
pub fn bundle_release_databases(state: State<'_, AppState>) -> EngineResult<()> {
    release_databases(&state.data_dir())
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;
    use crate::persist::fixtures;

    /// Stand-ins: small tools whose pins the test chooses, a database of two files, and an image
    /// archive of a few bytes.
    struct StandIn {
        fetched: Mutex<Vec<String>>,
    }

    fn stand_in_bytes(id: &str) -> Vec<u8> {
        format!("stand-in for {id}").into_bytes()
    }

    #[async_trait::async_trait]
    impl Source for StandIn {
        async fn download(&self, item: &Planned, _: &CancellationToken) -> EngineResult<Vec<u8>> {
            self.fetched.lock().unwrap().push(item.id.clone());
            Ok(stand_in_bytes(&item.id))
        }
        async fn scanner(&self, kind: ScannerKind, _: &CancellationToken) -> EngineResult<(String, String, Vec<u8>)> {
            let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
            zip.start_file(crate::security::exe_name(kind.exe()), zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(b"scanner").unwrap();
            Ok(("0.1.0".into(), "scanner.zip".into(), zip.finish().unwrap().into_inner()))
        }
        async fn database(&self, _: ScannerKind, dir: &Path, _: &CancellationToken) -> EngineResult<String> {
            fs::create_dir_all(dir.join("db")).unwrap();
            fs::write(dir.join("db").join("metadata.json"), "{\"Version\":2}").unwrap();
            fs::write(dir.join("db").join("trivy.db"), vec![7u8; 4096]).unwrap();
            Ok("2026-12-28".into())
        }
        async fn image(&self, reference: &str, _: &str, out: &Path, _: &CancellationToken) -> EngineResult<()> {
            fs::write(out, format!("oci archive of {reference}")).unwrap();
            Ok(())
        }
    }

    /// Pins every stand-in tool to its own bytes, as the real table pins the real downloads.
    struct StandInPins;

    impl Pins for StandInPins {
        fn pinned(&self, item: &Item, _: &str, _: &str) -> Option<String> {
            Some(sha256(&stand_in_bytes(&item.id)))
        }
    }

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("quayside-bundle-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A bundle of stand-ins, written by hand the way `create` writes one.
    fn stand_in_bundle(at: &Path, items: &[(&str, Kind, Group, &str, Vec<u8>)]) -> Manifest {
        let mut zip = zip::ZipWriter::new(fs::File::create(at).unwrap());
        let mut list = Vec::new();
        for (id, kind, group, file, bytes) in items {
            zip.start_file(*file, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(bytes).unwrap();
            list.push(Item {
                id: id.to_string(),
                kind: *kind,
                group: *group,
                name: id.to_string(),
                version: "1".into(),
                source: "test".into(),
                file: file.to_string(),
                sha256: sha256(bytes),
                size: bytes.len() as u64,
            });
        }
        let manifest = Manifest {
            format: FORMAT,
            created_ms: 1,
            quayside: "test".into(),
            os: std::env::consts::OS.into(),
            arch: std::env::consts::ARCH.into(),
            items: list,
        };
        zip.start_file(MANIFEST, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(serde_json::to_string(&manifest).unwrap().as_bytes()).unwrap();
        zip.start_file(SUMS, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(manifest.items.iter().map(|i| format!("{}  {}\n", i.sha256, i.file)).collect::<String>().as_bytes()).unwrap();
        zip.finish().unwrap();
        manifest
    }

    fn database_tar(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut builder = tar::Builder::new(Vec::new());
        for (name, data) in entries {
            let mut header = tar::Header::new_gnu();
            header.set_size(data.len() as u64);
            header.set_mode(0o644);
            header.set_entry_type(tar::EntryType::Regular);
            // Written raw, so a test can name a path the tar crate itself would refuse.
            let name_bytes = name.as_bytes();
            header.as_old_mut().name[..name_bytes.len()].copy_from_slice(name_bytes);
            header.set_cksum();
            builder.append(&header, *data).unwrap();
        }
        builder.into_inner().unwrap()
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_bundle_holds_a_manifest_and_checksums_for_what_was_chosen() {
        let dir = temp("create");
        let out = dir.join("offline.zip");
        let source = StandIn { fetched: Mutex::new(Vec::new()) };
        // Stand-ins don't match the real pins, so this bundle is made of the groups without them.
        let choices = Choices { groups: vec![Group::Databases, Group::Helpers], os: None, arch: None };
        let mut seen = Vec::new();
        let created = create(&source, &dir, &choices, &out, &CancellationToken::new(), &mut |p| seen.push(p.phase)).await.unwrap();
        assert!(out.is_file() && !out.with_extension("zip.partial").exists());
        assert_eq!(created.manifest.items.iter().filter(|i| i.kind == Kind::Database).count(), 2);
        assert_eq!(created.manifest.items.iter().filter(|i| i.kind == Kind::Image).count(), helper_images().len());
        assert!(seen.contains(&Phase::Fetching) && seen.contains(&Phase::Done));
        let mut zip = zip::ZipArchive::new(fs::File::open(&out).unwrap()).unwrap();
        let mut sums = String::new();
        zip.by_name(SUMS).unwrap().read_to_string(&mut sums).unwrap();
        for item in &created.manifest.items {
            assert_eq!(crate::security::expected_sha256(&sums, &item.file).as_deref(), Some(item.sha256.as_str()), "{}", item.file);
            assert!(safe_entry(&item.file), "{}", item.file);
        }
        assert!(!dir.join("offline").join(format!("staging-{}", std::process::id())).exists(), "nothing is left behind");
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn installing_checks_every_file_then_puts_each_where_quayside_decides() {
        let dir = temp("install");
        let data = dir.join("data");
        let bundle = dir.join("ok.zip");
        let db = database_tar(&[("db/metadata.json", b"{}"), ("db/trivy.db", &[1u8; 300])]);
        stand_in_bundle(
            &bundle,
            &[
                ("binary:k3s", Kind::Binary, Group::Kubernetes, "binaries/k3s", stand_in_bytes("binary:k3s")),
                ("database:trivy", Kind::Database, Group::Databases, "databases/trivy.tar", db),
                ("image:docker.io/library/busybox:1.37", Kind::Image, Group::Helpers, "images/busybox_1.37.tar", b"oci".to_vec()),
            ],
        );
        let record = install(&data, &bundle, &StandInPins, None, &CancellationToken::new(), &mut |_| {}).await.unwrap();
        let outcomes: Vec<&str> = record.items.iter().map(|i| i.outcome.as_str()).collect();
        assert_eq!(outcomes, ["kept", "installed", "waiting"]);
        assert!(dir.join("data/offline/files").join(sha256(&stand_in_bytes("binary:k3s"))).is_file(), "a pinned download goes in the cache by its checksum");
        assert!(trivy_dir(&data).join("db/trivy.db").is_file());
        assert_eq!(scanner_args(ScannerKind::Trivy, &databases_in(&data))[0], "--skip-db-update", "scans stop updating the bundle's database");
        assert!(dir.join("data/offline/images/busybox_1.37.tar").is_file());
        assert_eq!(installed(&data).unwrap().items.len(), 3);
        release_databases(&data).unwrap();
        assert!(scanner_args(ScannerKind::Trivy, &databases_in(&data)).is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_changed_byte_installs_nothing() {
        let dir = temp("tampered");
        let data = dir.join("data");
        let bundle = dir.join("bad.zip");
        let mut manifest = stand_in_bundle(&bundle, &[("binary:k3s", Kind::Binary, Group::Kubernetes, "binaries/k3s", stand_in_bytes("binary:k3s"))]);
        // The same bundle with the file changed and both lists updated to match, which the pins catch.
        let changed = b"something else".to_vec();
        manifest.items[0].sha256 = sha256(&changed);
        manifest.items[0].size = changed.len() as u64;
        let mut zip = zip::ZipWriter::new(fs::File::create(&bundle).unwrap());
        for (name, bytes) in [
            ("binaries/k3s", changed.clone()),
            (MANIFEST, serde_json::to_vec(&manifest).unwrap()),
            (SUMS, format!("{}  binaries/k3s\n", manifest.items[0].sha256).into_bytes()),
        ] {
            zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(&bytes).unwrap();
        }
        zip.finish().unwrap();
        let err = install(&data, &bundle, &StandInPins, None, &CancellationToken::new(), &mut |_| {}).await.unwrap_err();
        assert!(err.to_string().contains("isn't the build this Quayside uses"), "{err}");
        assert!(!data.exists(), "nothing was written");

        // A file that doesn't match the checksum both lists give.
        let lied = dir.join("lied.zip");
        let mut manifest =
            stand_in_bundle(&lied, &[("database:trivy", Kind::Database, Group::Databases, "databases/trivy.tar", database_tar(&[("db/a", b"1")]))]);
        manifest.items[0].sha256 = "0".repeat(64);
        let mut zip = zip::ZipWriter::new(fs::File::create(&lied).unwrap());
        let tar = database_tar(&[("db/a", b"1")]);
        for (name, bytes) in [
            ("databases/trivy.tar", tar),
            (MANIFEST, serde_json::to_vec(&manifest).unwrap()),
            (SUMS, format!("{}  databases/trivy.tar\n", "0".repeat(64)).into_bytes()),
        ] {
            zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(&bytes).unwrap();
        }
        zip.finish().unwrap();
        let err = install(&data, &lied, &StandInPins, None, &CancellationToken::new(), &mut |_| {}).await.unwrap_err();
        assert!(err.to_string().contains("doesn't match its checksum") && err.to_string().contains("installed nothing"), "{err}");
        assert!(!data.exists(), "nothing was written");
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_bundle_cant_write_outside_the_data_folder() {
        let dir = temp("escape");
        let data = dir.join("data");
        // A database whose tar climbs out of its folder.
        let escaping = dir.join("escape.zip");
        stand_in_bundle(
            &escaping,
            &[("database:grype", Kind::Database, Group::Databases, "databases/grype.tar", database_tar(&[("../../../evil.txt", b"x")]))],
        );
        let err = install(&data, &escaping, &StandInPins, None, &CancellationToken::new(), &mut |_| {}).await.unwrap_err();
        assert!(err.to_string().contains("won't write"), "{err}");
        assert!(!dir.join("evil.txt").exists() && !std::env::temp_dir().join("evil.txt").exists());
        // A manifest that names a path outside the zip's own folders, or an item Quayside doesn't know.
        for (id, file) in [("binary:k3s", "../k3s"), ("binary:k3s", "C:/Windows/k3s"), ("tool:evil", "tools/evil"), ("image:not a reference", "images/x.tar")] {
            let bundle = dir.join("named.zip");
            stand_in_bundle(
                &bundle,
                &[(
                    id,
                    if id.starts_with("image") {
                        Kind::Image
                    } else if id.starts_with("tool") {
                        Kind::Tool
                    } else {
                        Kind::Binary
                    },
                    Group::Kubernetes,
                    file,
                    b"x".to_vec(),
                )],
            );
            assert!(inspect(&bundle, &StandInPins).is_err(), "{id} at {file} was accepted");
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_bundle_for_another_computer_or_format_is_refused() {
        let dir = temp("platform");
        let bundle = dir.join("other.zip");
        let mut manifest = stand_in_bundle(&bundle, &[("binary:k3s", Kind::Binary, Group::Kubernetes, "binaries/k3s", stand_in_bytes("binary:k3s"))]);
        manifest.os = if cfg!(windows) { "linux".into() } else { "windows".into() };
        let mut zip = zip::ZipWriter::new(fs::File::create(&bundle).unwrap());
        for (name, bytes) in [
            ("binaries/k3s", stand_in_bytes("binary:k3s")),
            (MANIFEST, serde_json::to_vec(&manifest).unwrap()),
            (SUMS, format!("{}  binaries/k3s\n", manifest.items[0].sha256).into_bytes()),
        ] {
            zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(&bytes).unwrap();
        }
        zip.finish().unwrap();
        assert!(inspect(&bundle, &StandInPins).unwrap_err().to_string().starts_with("This bundle is for "));
        fs::write(dir.join("plain.zip"), b"not a zip").unwrap();
        assert!(inspect(&dir.join("plain.zip"), &StandInPins).unwrap_err().to_string().contains("isn't a zip"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_plan_pins_every_tool_and_marks_blocked_images() {
        let _policy = crate::policy::testing::value(serde_json::json!({ "registries": { "allow": ["ghcr.io", "registry.k8s.io"] } }));
        let plan = plan("windows", "x86_64", Some(EngineKind::Docker));
        let all: Vec<&Planned> = plan.groups.iter().flat_map(|g| &g.items).collect();
        assert!(all.iter().filter(|p| matches!(p.kind, Kind::Tool | Kind::Binary)).all(|p| p.pinned.is_some()), "every tool and binary has a pin");
        let busybox = all.iter().find(|p| p.source == crate::engine::volumes::HELPER_PULL).unwrap();
        assert!(busybox.blocked.as_deref().is_some_and(|b| b.contains("docker.io")), "{:?}", busybox.blocked);
        assert!(all.iter().any(|p| p.source == crate::kube::k3d::TOOLS_IMAGE && p.blocked.is_none()));
        assert!(!plan.groups.iter().find(|g| g.id == Group::Templates).unwrap().chosen, "template images are optional");
        let linux = super::plan("linux", "aarch64", None);
        assert!(!linux.groups.iter().find(|g| g.id == Group::Scanners).unwrap().available);
    }

    #[test]
    fn the_shipped_record_of_an_install_still_reads() {
        let record: Installed = crate::persist::load_json(&fixtures::path("v0.12.0/offline-installed.json")).unwrap();
        assert_eq!(record.items[0].outcome, "installed");
        let manifest: Manifest = serde_json::from_slice(&fs::read(fixtures::path("v0.12.0/offline-manifest.json")).unwrap()).unwrap();
        assert_eq!(manifest.format, FORMAT);
        assert!(manifest.items.iter().all(|i| safe_entry(&i.file) && destination(i).is_some()));
    }

    /// A real image from a registry on 127.0.0.1, written as an OCI archive Docker and Podman load.
    #[tokio::test(flavor = "current_thread")]
    async fn an_image_becomes_an_oci_archive_with_every_blob_checked() {
        let registry = crate::org::testing::Registry::start().await;
        let digest = registry.push("helpers/busybox").await;
        let dir = temp("oci");
        let out = dir.join("busybox.tar");
        write_oci_archive(&format!("{}:latest", digest.split('@').next().unwrap()), "x86_64", &out, &CancellationToken::new()).await.unwrap();
        let mut archive = tar::Archive::new(fs::File::open(&out).unwrap());
        let names: Vec<String> = archive.entries().unwrap().map(|e| e.unwrap().path().unwrap().to_string_lossy().into_owned()).collect();
        assert!(names.contains(&"oci-layout".to_string()) && names.contains(&"index.json".to_string()) && names.contains(&"manifest.json".to_string()));
        assert_eq!(names.iter().filter(|n| n.starts_with("blobs/sha256/")).count(), 3, "manifest, config and a layer: {names:?}");
        let _ = fs::remove_dir_all(&dir);
    }
}
