//! Offline bundles: everything Quayside downloads, in one zip, for computers that can't reach the
//! internet. Create Offline Bundle… picks the docker CLI with Compose and Buildx, the scanners
//! and their vulnerability databases, Kubernetes (k3s, k3d, Helm, kubectl and their images),
//! cosign, BusyBox and the other helper images Quayside runs, and optionally every template's
//! images, then writes them with a `manifest.json`, a `SHA256SUMS` and, given a private key, a
//! signature over the manifest. Images go in as OCI archives,
//! read straight from their registries (and refused, like any pull, when the policy's registry list
//! leaves them out).
//!
//! Install from Offline Bundle… checks the whole bundle before it writes anything: the signature
//! over the manifest when the policy names the key bundles are signed with (`signing`), the
//! manifest and the checksum file agree, every file's SHA-256 matches, every tool and scanner is
//! one this Quayside pins, every image archive holds the image the manifest records under its own
//! name only (and one under a name Quayside runs itself is the one Quayside pins), and the bundle
//! is for this OS and processor. Then each item goes where Quayside decides by what it is, never
//! by a path in the bundle, so nothing lands outside Quayside's data folder. Pinned downloads go
//! into a cache by their SHA-256 (`offline/files`), which every later download checks first;
//! cosign, k3d and Helm are installed from it, scanners into the tools folder, databases beside
//! them (and scans stop trying to update them), and images into the engine, which must load what
//! the archive holds under the names it gives.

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

pub mod signing;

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
    /// An image's manifest digest, as its archive holds it. Installing checks what the engine
    /// loads against it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub digest: Option<String>,
    /// An image's config digest, which some image stores give it as its ID.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config: Option<String>,
    /// The index an image's manifest was picked from, for its processor, also in its archive.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index: Option<String>,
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
    // An image Quayside runs by its tag goes in at the digest Quayside pins it to.
    let source = pinned_reference(reference);
    let shown = crate::templates::catalog::display_image(&source);
    let version = shown.rsplit_once(':').map_or("latest", |(_, t)| t).to_string();
    Planned {
        id: format!("image:{source}"),
        kind: Kind::Image,
        group,
        name: shown,
        version,
        blocked: crate::org::allow::current().check(engine, &source).err().map(|r| r.message),
        source,
        pinned: None,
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

/// An image reference as engines name what they load: the repository with its registry
/// (`docker.io/library/busybox`), its tag and its digest. Pinned references carry both a tag and a
/// digest, which `parse_reference` reads one of.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Named {
    repository: String,
    tag: Option<String>,
    digest: Option<String>,
}

impl Named {
    fn parse(reference: &str) -> Option<Named> {
        use crate::layers::remote::parse_reference;
        let reference = reference.trim();
        let (name, digest) = match reference.split_once('@') {
            Some((name, digest)) => (name, Some(digest.to_ascii_lowercase())),
            None => (reference, None),
        };
        let slash = name.rfind('/').map_or(0, |i| i + 1);
        let (repository, tag) = match name[slash..].rfind(':') {
            Some(i) => (&name[..slash + i], Some(&name[slash + i + 1..])),
            None => (name, None),
        };
        if let Some(tag) = tag {
            parse_reference(&format!("{repository}:{tag}")).ok()?;
        }
        let checked = parse_reference(&match &digest {
            Some(digest) => format!("{repository}@{digest}"),
            None => repository.to_string(),
        })
        .ok()?;
        let tag = match (tag, &digest) {
            (Some(tag), _) => Some(tag.to_string()),
            (None, Some(_)) => None,
            (None, None) => Some("latest".into()),
        };
        Some(Named { repository: format!("{}/{}", checked.registry, checked.repository), tag, digest })
    }

    /// `docker.io/library/busybox:1.37`, the name it loads under; `None` when it has only a digest.
    fn tagged(&self) -> Option<String> {
        self.tag.as_ref().map(|tag| format!("{}:{tag}", self.repository))
    }

    /// What to fetch it by: its digest when it has one.
    fn fetch(&self) -> String {
        match &self.digest {
            Some(digest) => format!("{}@{digest}", self.repository),
            None => self.tagged().unwrap_or_default(),
        }
    }

    /// Whether an archive may give an image named this way the name `other`: the same repository,
    /// with its tag or its digest.
    fn allows(&self, other: &Named) -> bool {
        other.repository == self.repository
            && other.tag.as_ref().is_none_or(|t| self.tag.as_ref() == Some(t))
            && other.digest.as_ref().is_none_or(|d| self.digest.as_ref() == Some(d))
    }
}

/// Images Quayside runs by their tag alone, at the digest a bundle carries them: an image a bundle
/// loads under one of these names must be this one. `busybox:1.37` is pinned already, by the
/// sandbox's port forwarder.
const TAG_PINS: [&str; 2] = [
    "docker.io/library/alpine:3.21@sha256:bc21487101ae47172509130ee1092cc273a831968d64b617776d1f69c81e42ab",
    "docker.io/alpine/socat:1.8.1.3@sha256:c20bdf9720e300a0bf4995b28f795e45ff76ad1ad154a659e8e5f4e8e91e9ef6",
];

/// Every image Quayside runs, as its code names it: pinned (`name:tag@sha256:…`), or by its tag.
fn quayside_images() -> Vec<String> {
    let mut all: Vec<String> = helper_images().into_iter().chain(TAG_PINS).chain(crate::engine::volumes::HELPER_CANDIDATES).map(String::from).collect();
    all.extend(
        [crate::dashboard::IMAGE, crate::sandbox::isolation::CHECK_IMAGE, crate::sandbox::ports::FORWARDER_IMAGE, crate::models::compose::OLLAMA_IMAGE]
            .map(String::from),
    );
    all.extend(crate::sandbox::presets::PRESETS.iter().map(|p| p.image.to_string()));
    all.extend(crate::kube::versions::RELEASES.iter().map(crate::kube::versions::image));
    all.extend([crate::kube::k3d::LOADBALANCER_IMAGE, crate::kube::k3d::TOOLS_IMAGE, crate::kube::metrics::IMAGE].map(String::from));
    if let Ok(catalog) = crate::templates::catalog::catalog() {
        all.extend(catalog.templates.iter().flat_map(|t| t.images()));
    }
    all
}

/// The digests Quayside pins the image it runs as `tagged` to; empty when it runs that name
/// unpinned, `None` when it doesn't run it.
fn pins_for(tagged: &str) -> Option<Vec<String>> {
    let mut found: Option<Vec<String>> = None;
    for named in quayside_images().iter().filter_map(|r| Named::parse(r)) {
        if named.tagged().as_deref() == Some(tagged) {
            found.get_or_insert_with(Vec::new).extend(named.digest);
        }
    }
    found
}

/// `reference` with the digest Quayside pins it to, when it names by its tag alone an image
/// Quayside pins.
fn pinned_reference(reference: &str) -> String {
    let Some(named) = Named::parse(reference).filter(|n| n.digest.is_none()) else { return reference.to_string() };
    let Some(tagged) = named.tagged() else { return reference.to_string() };
    match pins_for(&tagged).and_then(|pins| pins.into_iter().next()) {
        Some(digest) => format!("{tagged}@{digest}"),
        None => reference.to_string(),
    }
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
        .map(|k| {
            let (spec, pin) = (crate::security::release_spec(k), crate::security::pinned_scanner(k));
            Planned {
                id: format!("scanner:{}", k.exe()),
                kind: Kind::Scanner,
                group: Group::Scanners,
                name: k.name().into(),
                version: pin.version.into(),
                source: crate::security::pinned_url(&spec, &pin),
                pinned: Some(pin.sha256.into()),
                blocked: None,
            }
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
/// checked against its digest as it arrives. When the reference names an index, the index goes in
/// too, so installing can check a pinned reference's digest against it.
pub async fn write_oci_archive(reference: &str, arch: &str, out: &Path, token: &CancellationToken) -> EngineResult<()> {
    use crate::layers::{
        archive::{Manifest, choose_platform},
        remote::{ACCEPT_MANIFESTS, Registry, parse_reference},
    };
    let named = Named::parse(reference).ok_or_else(|| EngineError::InvalidInput(format!("{reference} isn't an image reference Quayside can read.")))?;
    let image = parse_reference(&named.fetch())?;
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
    let mut index = None;
    if let Some(list) = manifest.manifests.take() {
        let wanted = format!("linux/{}", platform_arch(arch));
        let pick =
            choose_platform(&list, Some(&wanted)).ok_or_else(|| EngineError::InvalidInput(format!("{reference} has no {wanted} image.")))?.digest.clone();
        index = Some((digest, bytes));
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
    if let Some((index_digest, index_bytes)) = &index {
        small(&mut file, &blob(index_digest), index_bytes)?;
    }
    small(&mut file, &blob(&digest), &bytes)?;
    small(&mut file, &blob(&config.digest), &config_bytes)?;
    for layer in &layers {
        entry(&mut file, &blob(&layer.digest), layer.size)?;
        registry.download(&layer.digest, layer.size, &mut file, token, |_| {}).await?;
        pad(&mut file, layer.size)?;
    }
    // Engines name what they load by its tag, without the digest it was fetched by.
    let tagged = named.tagged();
    let annotations = match (&tagged, &named.tag) {
        (Some(tagged), Some(tag)) => serde_json::json!({ "io.containerd.image.name": tagged, "org.opencontainers.image.ref.name": tag }),
        _ => serde_json::json!({ "io.containerd.image.name": named.fetch() }),
    };
    let index = serde_json::json!({
        "schemaVersion": 2,
        "mediaType": "application/vnd.oci.image.index.v1+json",
        "manifests": [{ "mediaType": "application/vnd.oci.image.manifest.v1+json", "digest": digest, "size": bytes.len(), "annotations": annotations }]
    });
    small(&mut file, "index.json", index.to_string().as_bytes())?;
    let docker = serde_json::json!([{
        "Config": blob(&config.digest),
        "RepoTags": tagged.into_iter().collect::<Vec<_>>(),
        "Layers": layers.iter().map(|l| blob(&l.digest)).collect::<Vec<_>>(),
    }]);
    small(&mut file, "manifest.json", docker.to_string().as_bytes())?;
    file.write_all(&[0u8; 1024])?;
    file.flush()?;
    Ok(())
}

// ───────────── Image archives ─────────────

/// One image, as an archive in a bundle holds it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Archive {
    /// The manifest `index.json` points to, which containerd and Podman load.
    pub manifest: String,
    /// Its config, which Docker's own image store loads by way of `manifest.json`.
    pub config: String,
    /// The names it gives the image: `manifest.json`'s tags and `index.json`'s name.
    pub names: Vec<String>,
    /// `index.json`'s `org.opencontainers.image.ref.name`, usually the tag alone.
    pub ref_name: Option<String>,
    /// The image indexes it carries that list its manifest.
    pub indexes: Vec<String>,
}

/// Manifests, configs and indexes are small; an archive's layers are hashed and let go.
const SMALL_BLOB: u64 = 4 << 20;
const SMALL_TOTAL: u64 = 32 << 20;
const MANIFEST_TYPES: [&str; 2] = ["application/vnd.oci.image.manifest.v1+json", "application/vnd.docker.distribution.manifest.v2+json"];

/// Docker's `manifest.json`, one entry per image.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DockerEntry {
    #[serde(rename = "Config")]
    config: String,
    #[serde(rename = "RepoTags", default)]
    repo_tags: Option<Vec<String>>,
    #[serde(rename = "Layers")]
    layers: Vec<String>,
}

/// JSON read the way engines read it, or nothing. Go matches keys without regard to case (and
/// folds some letters that aren't ASCII), so keys that differ only in case, or aren't ASCII, could
/// read one way here and another to the engine.
fn strict_json<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Option<T> {
    fn plain(value: &serde_json::Value) -> bool {
        match value {
            serde_json::Value::Object(map) => {
                let mut keys = BTreeSet::new();
                map.iter().all(|(k, v)| k.is_ascii() && keys.insert(k.to_ascii_lowercase()) && plain(v))
            }
            serde_json::Value::Array(items) => items.iter().all(plain),
            _ => true,
        }
    }
    let value: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    plain(&value).then_some(())?;
    serde_json::from_value(value).ok()
}

fn is_blob_hex(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Reads an image archive the way engines load it: one image, its files plain and each named once,
/// every blob matching its digest, and `index.json` and `manifest.json` describing the same image.
/// Its reasons follow "… in the bundle".
pub(crate) fn read_archive(input: &mut dyn Read) -> Result<Archive, String> {
    use crate::layers::archive::Manifest as Image;
    let unreadable = |_| "isn't an image archive Quayside can read".to_string();
    let mut tar = tar::Archive::new(input);
    let mut seen = BTreeSet::new();
    let mut files: std::collections::BTreeMap<String, Vec<u8>> = std::collections::BTreeMap::new();
    let mut sizes: std::collections::BTreeMap<String, u64> = std::collections::BTreeMap::new();
    let mut small: std::collections::BTreeMap<String, Vec<u8>> = std::collections::BTreeMap::new();
    let mut kept = 0u64;
    let mut buf = vec![0u8; 1 << 16];
    // Raw, so long names and PAX headers arrive as entries of their own and are refused: engines
    // and this reader could disagree about the names they give.
    for entry in tar.entries().map_err(unreadable)?.raw(true) {
        let mut entry = entry.map_err(unreadable)?;
        let header = entry.header();
        if header.entry_type() != tar::EntryType::Regular || header.as_ustar().is_some_and(|u| u.prefix[0] != 0) {
            return Err("holds something other than plain files".into());
        }
        let name = String::from_utf8(entry.path_bytes().into_owned()).map_err(|_| "holds a file Quayside can't name".to_string())?;
        let shown: String = name.chars().take(80).collect();
        if !seen.insert(name.clone()) {
            return Err(format!("holds {shown} twice"));
        }
        let size = entry.size();
        if let Some(hex_name) = name.strip_prefix("blobs/sha256/") {
            if !is_blob_hex(hex_name) {
                return Err(format!("holds {shown}, which isn't part of an image"));
            }
            let keep = size <= SMALL_BLOB && kept + size <= SMALL_TOTAL;
            let (mut hasher, mut held, mut total) = (Sha256::new(), Vec::new(), 0u64);
            loop {
                let n = entry.read(&mut buf).map_err(unreadable)?;
                if n == 0 {
                    break;
                }
                hasher.update(&buf[..n]);
                if keep {
                    held.extend_from_slice(&buf[..n]);
                }
                total += n as u64;
            }
            if total != size || hex(&hasher.finalize()) != hex_name {
                return Err(format!("has a layer or manifest that doesn't match its digest, sha256:{}", &hex_name[..12]));
            }
            let digest = format!("sha256:{hex_name}");
            sizes.insert(digest.clone(), size);
            if keep {
                kept += size;
                small.insert(digest, held);
            }
        } else if matches!(name.as_str(), "oci-layout" | "index.json" | "manifest.json") {
            if size > MAX_MANIFEST {
                return Err(format!("has an {name} too big to be one"));
            }
            let mut bytes = Vec::with_capacity(size as usize);
            entry.read_to_end(&mut bytes).map_err(unreadable)?;
            files.insert(name, bytes);
        } else {
            return Err(format!("holds {shown}, which isn't part of an image"));
        }
    }
    let file = |name: &str| files.get(name).map(Vec::as_slice).ok_or_else(|| format!("has no {name}"));
    let layout: serde_json::Value = strict_json(file("oci-layout")?).ok_or("has an oci-layout Quayside can't read")?;
    if layout.get("imageLayoutVersion").and_then(serde_json::Value::as_str) != Some("1.0.0") {
        return Err("has an oci-layout Quayside can't read".into());
    }
    let index: Image = strict_json(file("index.json")?).ok_or("has an index.json Quayside can't read")?;
    let [top] = index.manifests.as_deref().unwrap_or_default() else { return Err("lists more or fewer than one image".into()) };
    if !MANIFEST_TYPES.contains(&top.media_type.as_str()) {
        return Err("lists something other than an image".into());
    }
    let bytes = small.get(&top.digest).filter(|b| b.len() as u64 == top.size).ok_or("names a manifest it doesn't hold")?;
    let image: Image = strict_json(bytes).ok_or("has a manifest Quayside can't read")?;
    let config = image.config.filter(|_| image.manifests.is_none()).ok_or("has a manifest Quayside can't read")?;
    if !small.contains_key(&config.digest) || sizes.get(&config.digest) != Some(&config.size) {
        return Err("names a config it doesn't hold".into());
    }
    let layers = image.layers.unwrap_or_default();
    if layers.iter().any(|l| sizes.get(&l.digest) != Some(&l.size)) {
        return Err("names a layer it doesn't hold".into());
    }
    let docker: Vec<DockerEntry> = strict_json(file("manifest.json")?).ok_or("has a manifest.json Quayside can't read")?;
    let [entry] = &docker[..] else { return Err("has a manifest.json that lists more or fewer than one image".into()) };
    let path = |digest: &str| format!("blobs/sha256/{}", digest.trim_start_matches("sha256:"));
    if entry.config != path(&config.digest) || entry.layers != layers.iter().map(|l| path(&l.digest)).collect::<Vec<_>>() {
        return Err("has an index.json and a manifest.json that describe different images".into());
    }
    let used: BTreeSet<&String> = layers.iter().map(|l| &l.digest).chain([&top.digest, &config.digest]).collect();
    let mut indexes = Vec::new();
    for digest in sizes.keys().filter(|d| !used.contains(d)) {
        let lists_it = small
            .get(digest)
            .and_then(|b| strict_json::<Image>(b))
            .is_some_and(|i| i.manifests.as_ref().is_some_and(|list| list.iter().any(|m| m.digest == top.digest)));
        if !lists_it {
            return Err(format!("holds {}, which its image doesn't use", &digest[..19]));
        }
        indexes.push(digest.clone());
    }
    let mut names = entry.repo_tags.clone().unwrap_or_default();
    names.extend(top.annotations.get("io.containerd.image.name").cloned());
    Ok(Archive {
        manifest: top.digest.clone(),
        config: config.digest.clone(),
        names,
        ref_name: top.annotations.get("org.opencontainers.image.ref.name").cloned(),
        indexes,
    })
}

/// Checks an image archive against the item that names it: the digests the bundle's manifest
/// recorded when it was made, the names the archive gives it, its reference's digest, and for a
/// name Quayside runs itself, the digest Quayside pins. Its reasons follow "… in the bundle".
fn check_image(reference: &str, archive: &Archive, recorded: Option<&Item>) -> Result<(), String> {
    let named = Named::parse(reference).ok_or("names no image")?;
    if let Some(item) = recorded
        && (item.digest.as_deref() != Some(archive.manifest.as_str()) || item.config.as_deref().is_some_and(|c| c != archive.config))
    {
        return Err("isn't the image the bundle's manifest says it is".into());
    }
    let own = |name: &str| Named::parse(name).is_some_and(|n| named.allows(&n));
    let foreign = |name: &str| format!("would load under the name {}, which isn't its own", name.chars().take(120).collect::<String>());
    if let Some(name) = archive.names.iter().find(|n| !own(n)) {
        return Err(foreign(name));
    }
    // A ref name is a tag on its own, or a whole reference.
    if let Some(name) = &archive.ref_name {
        let fits = if name.contains(['/', ':', '@']) { own(name) } else { named.tag.as_ref() == Some(name) };
        if !fits {
            return Err(foreign(name));
        }
    }
    let matches = |digest: &String| *digest == archive.manifest || archive.indexes.contains(digest);
    if named.digest.as_ref().is_some_and(|d| !matches(d)) {
        return Err("isn't the image its digest names".into());
    }
    match named.tagged().and_then(|t| pins_for(&t)) {
        Some(pins) if pins.is_empty() => Err("has a name Quayside runs images under, and Quayside takes those only from their registry".into()),
        Some(pins) if !pins.iter().any(matches) => Err("isn't the image Quayside runs under that name".into()),
        _ => Ok(()),
    }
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
    /// The full path of the private key to sign it with, a PEM file such as `quayside bundle key`
    /// or `openssl genpkey -algorithm ed25519` writes.
    #[serde(default)]
    pub sign_key: Option<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Created {
    pub path: String,
    pub bytes: u64,
    pub manifest: Manifest,
    /// What was left out, and why.
    pub skipped: Vec<(String, String)>,
    /// The fingerprint of the key that signed it.
    pub signed_with: Option<String>,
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
    // The key is read and checked now, before anything downloads, and used once the manifest is written.
    let sign = match choices.sign_key.as_deref().map(str::trim).filter(|k| !k.is_empty()) {
        Some(path) => {
            let pem = signing::read_key_file(Path::new(path)).map_err(bad)?;
            let key = signing::private_key(&pem).and_then(|pair| signing::public_of(&pair)).map_err(bad)?;
            if let Some((required, _)) = signing::required(&crate::policy::current()).map_err(bad)?
                && required != key
            {
                return Err(bad(format!(
                    "That key ({}) isn't the one your organization's bundles are signed with ({}, {}), so computers that follow the policy wouldn't install the bundle.",
                    key.short(),
                    required.short(),
                    signing::KEY
                )));
            }
            Some(pem)
        }
        None => None,
    };
    let staging = dir(data_dir).join(format!("staging-{}", std::process::id()));
    let _ = fs::remove_dir_all(&staging);
    fs::create_dir_all(&staging)?;
    let partial = out.with_extension("zip.partial");
    let result = build(source, &staging, &planned, &os, &arch, sign, &partial, token, on).await;
    let _ = fs::remove_dir_all(&staging);
    match result {
        Ok((manifest, skipped, signed_with)) => {
            fs::rename(&partial, out)?;
            let bytes = fs::metadata(out).map_or(0, |m| m.len());
            Ok(Created { path: out.to_string_lossy().into_owned(), bytes, manifest, skipped, signed_with: signed_with.map(|k| k.fingerprint()) })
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
    sign: Option<String>,
    partial: &Path,
    token: &CancellationToken,
    on: &mut (dyn FnMut(Progress) + Send),
) -> EngineResult<(Manifest, Vec<(String, String)>, Option<signing::PublicKey>)> {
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
        let mut archive = None;
        let unpinned = || EngineError::Command {
            message: format!("The download of {} didn't match its pinned checksum, so Quayside left the bundle unfinished.", p.name),
            detail: None,
        };
        match p.kind {
            Kind::Tool | Kind::Binary => {
                let bytes = source.download(p, token).await?;
                if p.pinned.as_deref() != Some(sha256(&bytes).as_str()) {
                    return Err(unpinned());
                }
                fs::write(&temp, bytes)?;
            }
            Kind::Scanner => {
                let kind = if p.id.ends_with("trivy") { ScannerKind::Trivy } else { ScannerKind::Grype };
                let (v, _, bytes) = source.scanner(kind, token).await?;
                if p.pinned.as_deref() != Some(sha256(&bytes).as_str()) {
                    return Err(unpinned());
                }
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
            Kind::Image => {
                source.image(&p.source, arch, &temp, token).await?;
                // Read back as an install reads it, for the digests the manifest records.
                let temp = temp.clone();
                let read = tokio::task::spawn_blocking(move || -> Result<Archive, String> {
                    read_archive(&mut std::io::BufReader::new(fs::File::open(&temp).map_err(|e| e.to_string())?))
                })
                .await
                .map_err(|e| EngineError::Io(e.to_string()))?;
                archive = Some(
                    read.map_err(|why| EngineError::Command { message: format!("{} {why}, so Quayside left the bundle unfinished.", p.name), detail: None })?,
                );
            }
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
            digest: archive.as_ref().map(|a| a.manifest.clone()),
            config: archive.as_ref().map(|a| a.config.clone()),
            index: archive.and_then(|a| a.indexes.into_iter().next()),
        });
        on(progress(Phase::Done, None));
    }
    let manifest = Manifest { format: FORMAT, created_ms: now_ms(), quayside: env!("CARGO_PKG_VERSION").into(), os: os.into(), arch: arch.into(), items };
    let sums: String = manifest.items.iter().map(|i| format!("{}  {}\n", i.sha256, i.file)).collect();
    let mut writer = zip.take().expect("kept between items");
    let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    let manifest_text = serde_json::to_string_pretty(&manifest).map_err(|e| EngineError::Io(e.to_string()))?;
    let signed = tokio::task::spawn_blocking(move || -> EngineResult<Option<signing::PublicKey>> {
        // The signature is over the manifest's bytes exactly as the zip holds them.
        let signed = match sign {
            Some(pem) => Some(signing::private_key(&pem).and_then(|pair| signing::sign(&pair, manifest_text.as_bytes())).map_err(bad)?),
            None => None,
        };
        writer.start_file(MANIFEST, options).map_err(|e| EngineError::Io(e.to_string()))?;
        writer.write_all(manifest_text.as_bytes())?;
        writer.start_file(SUMS, options).map_err(|e| EngineError::Io(e.to_string()))?;
        writer.write_all(sums.as_bytes())?;
        if let Some((signature, _)) = &signed {
            writer.start_file(signing::FILE, options).map_err(|e| EngineError::Io(e.to_string()))?;
            writer.write_all(serde_json::to_string_pretty(signature).map_err(|e| EngineError::Io(e.to_string()))?.as_bytes())?;
        }
        writer.finish().map_err(|e| EngineError::Io(e.to_string()))?.sync_all()?;
        Ok(signed.map(|(_, key)| key))
    })
    .await
    .map_err(|e| EngineError::Io(e.to_string()))??;
    Ok((manifest, skipped, signed))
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
            // The scanners' pins are for their Windows releases, which bundles carry only for Windows.
            ("scanner", "trivy") if os == "windows" => Some(crate::security::pinned_scanner(ScannerKind::Trivy).sha256.to_string()),
            ("scanner", "grype") if os == "windows" => Some(crate::security::pinned_scanner(ScannerKind::Grype).sha256.to_string()),
            _ => None,
        }
    }
}

/// Whether a bundle is signed, as its review shows it.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum SignatureState {
    /// Signed with the key the policy names in `bundles.publicKey`, and the signature checks out.
    Verified {
        fingerprint: String,
    },
    /// The signature checks out with the key it carries, which nothing says to trust.
    Signed {
        fingerprint: String,
    },
    Unsigned,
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
    pub signature: SignatureState,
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
        (Kind::Image, "image", reference) if Named::parse(reference).is_some() => "The engine, loaded from its OCI archive".into(),
        _ => return None,
    })
}

fn bad(text: impl Into<String>) -> EngineError {
    EngineError::InvalidInput(text.into())
}

/// Checks a bundle's signature over its manifest's bytes, against the key the policy names when it
/// names one.
fn check_signature(signature: Option<&signing::Signature>, manifest: &[u8], required: Option<&signing::PublicKey>) -> EngineResult<SignatureState> {
    let Some(signature) = signature else {
        return match required {
            Some(_) => Err(bad(format!(
                "This bundle isn't signed, and your organization installs only bundles signed with its key ({}). Ask whoever made it to sign it.",
                signing::KEY
            ))),
            None => Ok(SignatureState::Unsigned),
        };
    };
    let key = signature.key().ok_or_else(|| bad("The bundle's signature names no key Quayside can read, so Quayside won't install it."))?;
    if let Some(required) = required
        && key != *required
    {
        return Err(bad(format!(
            "This bundle is signed with key {}, and your organization installs only bundles signed with key {} ({}).",
            key.short(),
            required.short(),
            signing::KEY
        )));
    }
    if !signature.verify(&key, manifest) {
        return Err(bad("The bundle's signature doesn't match its manifest, so the bundle changed after it was signed. Quayside won't install it."));
    }
    let fingerprint = key.fingerprint();
    Ok(if required.is_some() { SignatureState::Verified { fingerprint } } else { SignatureState::Signed { fingerprint } })
}

/// Reads a bundle's manifest and checksum file and checks they describe a bundle this Quayside can
/// install here, without reading the items themselves. When the policy names the key bundles are
/// signed with, the signature is checked before the manifest is read.
pub fn inspect(path: &Path, pins: &dyn Pins) -> EngineResult<View> {
    let file = fs::File::open(path).map_err(|e| bad(format!("Quayside couldn't open the bundle: {e}")))?;
    let bytes = file.metadata().map_or(0, |m| m.len());
    let mut zip = zip::ZipArchive::new(file).map_err(|_| bad("That file isn't an offline bundle: it isn't a zip."))?;
    let mut read = |name: &str, needed: bool| -> EngineResult<Option<String>> {
        let entry = match zip.by_name(name) {
            Ok(entry) => entry,
            Err(_) if !needed => return Ok(None),
            Err(_) => return Err(bad(format!("That file isn't an offline bundle: it has no {name}."))),
        };
        let mut text = String::new();
        entry.take(MAX_MANIFEST + 1).read_to_string(&mut text).map_err(|_| bad(format!("The bundle's {name} isn't text.")))?;
        if text.len() as u64 > MAX_MANIFEST {
            return Err(bad(format!("The bundle's {name} is too big.")));
        }
        Ok(Some(text))
    };
    let manifest_text = read(MANIFEST, true)?.unwrap_or_default();
    let signature = match read(signing::FILE, false)? {
        Some(text) => {
            Some(serde_json::from_str::<signing::Signature>(&text).map_err(|_| bad("The bundle's signature can't be read, so Quayside won't install it."))?)
        }
        None => None,
    };
    let required = signing::required(&crate::policy::current()).map_err(bad)?;
    let signed = check_signature(signature.as_ref(), manifest_text.as_bytes(), required.as_ref().map(|(key, _)| key))?;
    let manifest: Manifest = serde_json::from_str(&manifest_text).map_err(|e| bad(format!("The bundle's manifest can't be read: {e}.")))?;
    let sums = read(SUMS, true)?.unwrap_or_default();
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
        if matches!(item.kind, Kind::Tool | Kind::Binary | Kind::Scanner)
            && pins.pinned(item, &manifest.os, &manifest.arch).as_deref() != Some(item.sha256.as_str())
        {
            return Err(bad(format!(
                "{} {} in the bundle isn't the build this Quayside uses, so it won't install it. Make the bundle with this version of Quayside.",
                item.name, item.version
            )));
        }
        let digest_like = |d: &Option<String>| d.as_deref().is_some_and(|d| d.strip_prefix("sha256:").is_some_and(is_blob_hex));
        if item.kind == Kind::Image && (!digest_like(&item.digest) || (item.config.is_some() && !digest_like(&item.config))) {
            return Err(bad(format!(
                "The bundle's manifest doesn't record which image {} is, so Quayside can't check it. Make the bundle with this version of Quayside.",
                item.name
            )));
        }
        destinations.push(destination);
    }
    Ok(View { path: path.to_string_lossy().into_owned(), bytes, manifest, destinations, signature: signed })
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
    /// `installed`, `kept` (in the offline downloads), `loaded` (into an engine), `waiting`, or
    /// `refused` (the engine loaded something other than the bundle's image, which was removed).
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

/// Reads through to `inner`, hashing what passes.
struct Hashing<R> {
    inner: R,
    hasher: Sha256,
    read: u64,
}

impl<R: Read> Read for Hashing<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.hasher.update(&buf[..n]);
        self.read += n as u64;
        Ok(n)
    }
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

/// Installs a database from the bundle into `to`, hashing it again as it unpacks: it goes into a
/// folder beside `to` first and moves in only once the whole entry matches the checksum checked
/// before, so a bundle changed since then leaves `to` as it was.
fn install_database(bundle: &Path, item: &Item, to: &Path) -> EngineResult<()> {
    let mut zip = zip::ZipArchive::new(fs::File::open(bundle)?).map_err(|e| EngineError::Io(e.to_string()))?;
    let entry = zip.by_name(&item.file).map_err(|_| bad(format!("The bundle is missing {}.", item.file)))?;
    let mut reader = Hashing { inner: entry.take(item.size + 1), hasher: Sha256::new(), read: 0 };
    let name = to.file_name().map_or_else(|| "database".into(), |n| n.to_string_lossy().into_owned());
    let staging = to.with_file_name(format!(".{name}-unpacking-{}", std::process::id()));
    let _ = fs::remove_dir_all(&staging);
    let unpacked = unpack_database(&mut reader, &staging).and_then(|()| {
        // The tar ends before the entry does when it's padded; the hash covers all of it.
        std::io::copy(&mut reader, &mut std::io::sink())?;
        if reader.read > item.size || hex(&std::mem::take(&mut reader.hasher).finalize()) != item.sha256 {
            return Err(bad(format!("{} in the bundle changed after Quayside checked it, so Quayside didn't install it.", item.file)));
        }
        merge_into(&staging, to).map_err(EngineError::from)
    });
    let _ = fs::remove_dir_all(&staging);
    unpacked
}

/// Moves everything under `from` into `to`, replacing files of the same name and keeping the rest.
fn merge_into(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            merge_into(&entry.path(), &target)?;
        } else {
            if target.is_dir() {
                fs::remove_dir_all(&target)?;
            }
            fs::rename(entry.path(), &target)?;
        }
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
    // First, every checksum and every image archive, before anything is written.
    let mut archives = Vec::with_capacity(total);
    for (i, item) in manifest.items.iter().enumerate() {
        if token.is_cancelled() {
            return Err(EngineError::Cancelled);
        }
        on(Progress { item: item.id.clone(), name: item.name.clone(), index: i + 1, total, phase: Phase::Checking, note: None });
        let (path, item_c) = (path.to_path_buf(), item.clone());
        let (sha, archive) = tokio::task::spawn_blocking(move || -> EngineResult<(String, Option<Result<Archive, String>>)> {
            let mut zip = zip::ZipArchive::new(fs::File::open(&path)?).map_err(|e| EngineError::Io(e.to_string()))?;
            let entry = zip.by_name(&item_c.file).map_err(|_| bad(format!("The bundle is missing {}.", item_c.file)))?;
            let mut reader = Hashing { inner: entry.take(item_c.size + 1), hasher: Sha256::new(), read: 0 };
            let archive = (item_c.kind == Kind::Image).then(|| read_archive(&mut reader));
            std::io::copy(&mut reader, &mut std::io::sink())?;
            if reader.read > item_c.size {
                return Err(bad(format!("{} in the bundle is bigger than its manifest says.", item_c.file)));
            }
            Ok((hex(&reader.hasher.finalize()), archive))
        })
        .await
        .map_err(|e| EngineError::Io(e.to_string()))??;
        if sha != item.sha256 {
            return Err(bad(format!("{} in the bundle doesn't match its checksum, so Quayside installed nothing from it.", item.file)));
        }
        let refused = |why: String| bad(format!("{} in the bundle {why}, so Quayside installed nothing from it.", item.name));
        archives.push(match archive {
            Some(archive) => {
                let archive = archive.map_err(refused)?;
                check_image(item.id.trim_start_matches("image:"), &archive, Some(item)).map_err(refused)?;
                Some(archive)
            }
            None => None,
        });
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
                    install_database(&path, &item_c, &to)?;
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
                    Some(backend) => match load(backend, &target, item.id.trim_start_matches("image:"), archives[i].as_ref(), token).await {
                        Ok(()) => ("loaded".into(), Some(format!("Loaded into {}", backend.kind.display_name()))),
                        Err(Loading::Refused(why)) => ("refused".into(), Some(why)),
                        Err(Loading::Failed(e)) => ("waiting".into(), Some(e.to_string())),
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

/// Why an image didn't load: the engine failed, so loading can be tried again, or what the engine
/// loaded wasn't the bundle's image, so Quayside removed it.
enum Loading {
    Failed(EngineError),
    Refused(String),
}

impl From<EngineError> for Loading {
    fn from(e: EngineError) -> Self {
        Loading::Failed(e)
    }
}

/// What a load says it loaded: names, and IDs for images without one.
fn loaded(lines: &[String]) -> (Vec<String>, Vec<String>) {
    let (mut names, mut ids) = (Vec::new(), Vec::new());
    for line in lines.iter().map(|l| l.trim()) {
        if let Some(id) = line.strip_prefix("Loaded image ID:") {
            ids.push(id.trim().to_string());
        } else if let Some(list) = line.strip_prefix("Loaded image(s):").or_else(|| line.strip_prefix("Loaded image:")) {
            for name in list.split(',').map(str::trim).filter(|n| !n.is_empty()) {
                // Podman gives an image without a name by its ID.
                if name.starts_with("sha256:") || is_blob_hex(name) { ids.push(name.to_string()) } else { names.push(name.to_string()) }
            }
        }
    }
    (names, ids)
}

/// Whether an engine's ID for an image is the archive's: its config's digest (Docker's own store,
/// Podman) or its manifest's (containerd), with or without `sha256:`.
fn same_image(id: &str, archive: &Archive) -> bool {
    let full = crate::layers::updates::id_key(id);
    full == archive.manifest || full == archive.config
}

/// Loads an image archive into the engine, then checks the engine loaded the bundle's image under
/// its own name, and removes what it loaded if not. `archive` is the archive as installing read it;
/// without it, the file is read and checked again.
async fn load(backend: &Backend, path: &Path, reference: &str, archive: Option<&Archive>, token: &CancellationToken) -> Result<(), Loading> {
    let named = Named::parse(reference).ok_or_else(|| Loading::Refused(format!("{reference} isn't an image reference Quayside can read.")))?;
    let archive = match archive {
        Some(archive) => archive.clone(),
        None => {
            let file = path.to_path_buf();
            let read = tokio::task::spawn_blocking(move || -> Result<Archive, String> {
                read_archive(&mut std::io::BufReader::new(fs::File::open(&file).map_err(|e| e.to_string())?))
            })
            .await
            .map_err(|e| EngineError::Io(e.to_string()))?;
            let shown = crate::templates::catalog::display_image(reference);
            let archive = read.map_err(|why| Loading::Refused(format!("{shown} {why}, so Quayside didn't load it.")))?;
            check_image(reference, &archive, None).map_err(|why| Loading::Refused(format!("{shown} {why}, so Quayside didn't load it.")))?;
            archive
        }
    };
    let args = backend.args_file_op(&crate::engine::images::ImageFileOp::Load { path: path.to_string_lossy().into_owned() })?;
    let mut lines = Vec::new();
    crate::streams::stream_lines(&backend.exe, &args, token.clone(), |signal| {
        if let crate::streams::Signal::Line { text, .. } = signal {
            lines.push(text);
        }
    })
    .await?;
    let (names, ids) = loaded(&lines);
    let mut wrong: Vec<String> = names.iter().filter(|n| !Named::parse(n).is_some_and(|n| named.allows(&n))).cloned().collect();
    wrong.extend(ids.iter().filter(|id| !same_image(id, &archive)).cloned());
    // The image under its own name is the archive's, whatever the engine printed.
    if let Some(tagged) = named.tagged() {
        let found = backend.inspect_images(std::slice::from_ref(&tagged)).await?;
        let id = found.first().and_then(|v| v.as_object()).and_then(|o| o.iter().find(|(k, _)| k.eq_ignore_ascii_case("Id"))).and_then(|(_, v)| v.as_str());
        if !id.is_some_and(|id| same_image(id, &archive)) {
            wrong.push(tagged);
        }
    }
    if wrong.is_empty() {
        return Ok(());
    }
    for name in &wrong {
        let _ = backend.untag(name).await;
    }
    Err(Loading::Refused(format!(
        "{} loaded something other than the bundle's {}, so Quayside removed it.",
        backend.kind.display_name(),
        crate::templates::catalog::display_image(reference)
    )))
}

/// Loads the images a bundle left waiting into the engine.
pub async fn load_waiting(data_dir: &Path, backend: &Backend, token: &CancellationToken) -> EngineResult<Installed> {
    let mut record = installed(data_dir).ok_or_else(|| bad("No offline bundle is installed."))?;
    for item in record.items.iter_mut().filter(|i| i.kind == Kind::Image && i.outcome == "waiting") {
        let reference = item.id.trim_start_matches("image:").to_string();
        let file = format!(
            "{}.tar",
            crate::templates::catalog::display_image(&reference)
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() || "._-".contains(c) { c } else { '_' })
                .collect::<String>()
        );
        match load(backend, &dir(data_dir).join("images").join(file), &reference, None, token).await {
            Ok(()) => {
                item.outcome = "loaded".into();
                item.note = Some(format!("Loaded into {}", backend.kind.display_name()));
            }
            Err(Loading::Refused(why)) => {
                item.outcome = "refused".into();
                item.note = Some(why);
            }
            Err(Loading::Failed(e)) => item.note = Some(e.to_string()),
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
            let name = Named::parse(reference).and_then(|n| n.tagged());
            fs::write(out, oci_archive(name.as_deref().into_iter().collect::<Vec<_>>().as_slice(), reference.as_bytes(), None).0).unwrap();
            Ok(())
        }
    }

    /// An archive's files, each a name and its bytes.
    type Entries = Vec<(String, Vec<u8>)>;

    /// A small image archive laid out as `write_oci_archive` writes one, under `names`, with an
    /// index listing its manifest when `index` says which platform to list it for. Returns the
    /// archive, its manifest's digest and the index's.
    fn oci_archive(names: &[&str], layer: &[u8], index: Option<&str>) -> (Vec<u8>, String, Option<String>) {
        let (entries, manifest, list) = oci_entries(names, layer, index);
        (tar_of(&entries), manifest, list)
    }

    /// The files of `oci_archive`, in order, for a test to change one.
    fn oci_entries(names: &[&str], layer: &[u8], index: Option<&str>) -> (Entries, String, Option<String>) {
        use serde_json::json;
        let config = br#"{"architecture":"amd64","os":"linux","rootfs":{"type":"layers","diff_ids":[]}}"#.to_vec();
        let (layer_digest, config_digest) = (format!("sha256:{}", sha256(layer)), format!("sha256:{}", sha256(&config)));
        let manifest = json!({
            "schemaVersion": 2,
            "mediaType": "application/vnd.oci.image.manifest.v1+json",
            "config": { "mediaType": "application/vnd.oci.image.config.v1+json", "digest": config_digest, "size": config.len() },
            "layers": [{ "mediaType": "application/vnd.oci.image.layer.v1.tar", "digest": layer_digest, "size": layer.len() }]
        })
        .to_string()
        .into_bytes();
        let manifest_digest = format!("sha256:{}", sha256(&manifest));
        let list = index.map(|platform| {
            let (os, arch) = platform.split_once('/').unwrap();
            json!({ "schemaVersion": 2, "manifests": [{ "mediaType": "application/vnd.oci.image.manifest.v1+json", "digest": manifest_digest, "size": manifest.len(), "platform": { "os": os, "architecture": arch } }] })
                .to_string()
                .into_bytes()
        });
        let list_digest = list.as_ref().map(|l| format!("sha256:{}", sha256(l)));
        let blob = |d: &str| format!("blobs/sha256/{}", d.trim_start_matches("sha256:"));
        let annotations = names.first().map_or(json!({}), |n| json!({ "io.containerd.image.name": n }));
        let top = json!({ "schemaVersion": 2, "manifests": [{ "mediaType": "application/vnd.oci.image.manifest.v1+json", "digest": manifest_digest, "size": manifest.len(), "annotations": annotations }] });
        let docker = json!([{ "Config": blob(&config_digest), "RepoTags": names, "Layers": [blob(&layer_digest)] }]);
        let mut entries: Vec<(String, Vec<u8>)> = vec![("oci-layout".into(), br#"{"imageLayoutVersion":"1.0.0"}"#.to_vec())];
        if let (Some(list), Some(digest)) = (&list, &list_digest) {
            entries.push((blob(digest), list.clone()));
        }
        entries.extend([
            (blob(&manifest_digest), manifest),
            (blob(&config_digest), config),
            (blob(&layer_digest), layer.to_vec()),
            ("index.json".into(), top.to_string().into_bytes()),
            ("manifest.json".into(), docker.to_string().into_bytes()),
        ]);
        (entries, manifest_digest, list_digest)
    }

    fn tar_of(entries: &[(String, Vec<u8>)]) -> Vec<u8> {
        let mut builder = tar::Builder::new(Vec::new());
        for (name, data) in entries {
            let mut header = tar::Header::new_ustar();
            header.set_path(name).unwrap();
            header.set_size(data.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            builder.append(&header, data.as_slice()).unwrap();
        }
        builder.into_inner().unwrap()
    }

    fn signature(pem: &str, manifest: &Manifest) -> signing::Signature {
        signing::sign(&signing::private_key(pem).unwrap(), serde_json::to_string_pretty(manifest).unwrap().as_bytes()).unwrap().0
    }

    /// A bundle from its parts: the files, the manifest as given with the checksums it lists, and
    /// a signature when there is one.
    fn write_bundle(at: &Path, manifest: &Manifest, files: &[(&str, &[u8])], signature: Option<&signing::Signature>) {
        let mut zip = zip::ZipWriter::new(fs::File::create(at).unwrap());
        let mut put = |name: &str, bytes: &[u8]| {
            zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(bytes).unwrap();
        };
        for (name, bytes) in files {
            put(name, bytes);
        }
        put(MANIFEST, serde_json::to_string_pretty(manifest).unwrap().as_bytes());
        put(SUMS, manifest.items.iter().map(|i| format!("{}  {}\n", i.sha256, i.file)).collect::<String>().as_bytes());
        if let Some(signature) = signature {
            put(signing::FILE, serde_json::to_string(signature).unwrap().as_bytes());
        }
        zip.finish().unwrap();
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
            let archive = (*kind == Kind::Image).then(|| read_archive(&mut bytes.as_slice()).ok()).flatten();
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
                digest: archive.as_ref().map(|a| a.manifest.clone()),
                config: archive.as_ref().map(|a| a.config.clone()),
                index: archive.and_then(|a| a.indexes.into_iter().next()),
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
        let choices = Choices { groups: vec![Group::Databases, Group::Helpers], os: None, arch: None, sign_key: None };
        let mut seen = Vec::new();
        let created = create(&source, &dir, &choices, &out, &CancellationToken::new(), &mut |p| seen.push(p.phase)).await.unwrap();
        assert!(out.is_file() && !out.with_extension("zip.partial").exists());
        assert_eq!(created.manifest.items.iter().filter(|i| i.kind == Kind::Database).count(), 2);
        assert_eq!(created.manifest.items.iter().filter(|i| i.kind == Kind::Image).count(), helper_images().len());
        assert!(
            created.manifest.items.iter().filter(|i| i.kind == Kind::Image).all(|i| i.digest.is_some() && i.config.is_some()),
            "each image's digests are recorded"
        );
        assert_eq!(created.signed_with, None);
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
        let app = oci_archive(&["ghcr.io/team/app:1"], b"layer", None).0;
        stand_in_bundle(
            &bundle,
            &[
                ("binary:k3s", Kind::Binary, Group::Kubernetes, "binaries/k3s", stand_in_bytes("binary:k3s")),
                ("database:trivy", Kind::Database, Group::Databases, "databases/trivy.tar", db),
                ("image:ghcr.io/team/app:1", Kind::Image, Group::Templates, "images/ghcr.io_team_app_1.tar", app),
            ],
        );
        let record = install(&data, &bundle, &StandInPins, None, &CancellationToken::new(), &mut |_| {}).await.unwrap();
        let outcomes: Vec<&str> = record.items.iter().map(|i| i.outcome.as_str()).collect();
        assert_eq!(outcomes, ["kept", "installed", "waiting"]);
        assert!(dir.join("data/offline/files").join(sha256(&stand_in_bytes("binary:k3s"))).is_file(), "a pinned download goes in the cache by its checksum");
        assert!(trivy_dir(&data).join("db/trivy.db").is_file());
        assert_eq!(scanner_args(ScannerKind::Trivy, &databases_in(&data))[0], "--skip-db-update", "scans stop updating the bundle's database");
        assert!(dir.join("data/offline/images/ghcr.io_team_app_1.tar").is_file());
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

    /// The databases are hashed again as they unpack, so a bundle changed after the check, between
    /// reading it and installing from it, changes nothing.
    #[test]
    fn a_database_that_changed_since_the_check_is_refused_and_writes_nothing() {
        let dir = temp("database-rehash");
        let bundle = dir.join("db.zip");
        let tar = database_tar(&[("db/trivy.db", b"new"), ("db/metadata.json", b"{}")]);
        let manifest = stand_in_bundle(&bundle, &[("database:trivy", Kind::Database, Group::Databases, "databases/trivy.tar", tar.clone())]);
        let to = dir.join("trivy-cache");
        fs::create_dir_all(to.join("db")).unwrap();
        fs::write(to.join("db/trivy.db"), "old").unwrap();
        fs::write(to.join("fanal.db"), "kept").unwrap();

        // What the check read, against a bundle whose entry differs from it now.
        let mut checked = manifest.items[0].clone();
        checked.sha256 = sha256(b"what was there at the check");
        let err = install_database(&bundle, &checked, &to).unwrap_err();
        assert!(err.to_string().contains("changed after Quayside checked it"), "{err}");
        assert_eq!(fs::read_to_string(to.join("db/trivy.db")).unwrap(), "old", "nothing written");
        assert!(!to.join("db/metadata.json").exists());
        checked.sha256 = manifest.items[0].sha256.clone();
        checked.size = tar.len() as u64 - 1;
        assert!(install_database(&bundle, &checked, &to).is_err(), "bigger than the manifest says");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2, "no unpacking folder left behind");

        install_database(&bundle, &manifest.items[0], &to).unwrap();
        assert_eq!(fs::read_to_string(to.join("db/trivy.db")).unwrap(), "new");
        assert!(to.join("db/metadata.json").is_file());
        assert_eq!(fs::read_to_string(to.join("fanal.db")).unwrap(), "kept", "what else was there stays");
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
        assert!(
            all.iter().filter(|p| matches!(p.kind, Kind::Tool | Kind::Binary | Kind::Scanner)).all(|p| p.pinned.is_some()),
            "every tool, binary and scanner has a pin"
        );
        assert!(
            all.iter().filter(|p| p.kind == Kind::Image).all(|p| Named::parse(&p.source).is_some_and(|n| n.digest.is_some())),
            "every image goes in by its digest"
        );
        let busybox = all.iter().find(|p| p.source.starts_with("docker.io/library/busybox:1.37@sha256:")).unwrap();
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

    #[test]
    fn a_scanner_that_isnt_the_pinned_release_installs_nothing() {
        let dir = temp("scanner");
        let bundle = dir.join("scanner.zip");
        let mut release = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        release.start_file(crate::security::exe_name("trivy"), zip::write::SimpleFileOptions::default()).unwrap();
        release.write_all(b"a trivy someone built").unwrap();
        stand_in_bundle(&bundle, &[("scanner:trivy", Kind::Scanner, Group::Scanners, "scanners/0.77.0", release.finish().unwrap().into_inner())]);
        let err = inspect(&bundle, &Shipped).unwrap_err();
        assert!(err.to_string().contains("isn't the build this Quayside uses"), "{err}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_bundle_is_checked_against_the_key_the_policy_names_before_its_manifest_is_read() {
        let dir = temp("signed");
        let (ours, our_key) = signing::generate().unwrap();
        let (theirs, _) = signing::generate().unwrap();
        let bytes = stand_in_bytes("binary:k3s");
        let manifest = stand_in_bundle(&dir.join("base.zip"), &[("binary:k3s", Kind::Binary, Group::Kubernetes, "binaries/k3s", bytes.clone())]);
        let files = [("binaries/k3s", bytes.as_slice())];
        let at = |name: &str, signature: Option<&signing::Signature>, manifest: &Manifest| {
            let path = dir.join(name);
            write_bundle(&path, manifest, &files, signature);
            path
        };
        let unsigned = at("unsigned.zip", None, &manifest);
        let signed = at("signed.zip", Some(&signature(&ours, &manifest)), &manifest);
        let wrong = at("wrong.zip", Some(&signature(&theirs, &manifest)), &manifest);
        let mut changed = manifest.clone();
        changed.items[0].version = "2".into();
        let tampered = at("tampered.zip", Some(&signature(&ours, &manifest)), &changed);

        // Without the policy's key the review says whether a bundle is signed, and trusts neither.
        assert_eq!(inspect(&unsigned, &StandInPins).unwrap().signature, SignatureState::Unsigned);
        assert_eq!(inspect(&signed, &StandInPins).unwrap().signature, SignatureState::Signed { fingerprint: our_key.fingerprint() });
        assert!(inspect(&tampered, &StandInPins).unwrap_err().to_string().contains("changed after it was signed"));

        let _policy = crate::policy::testing::value(serde_json::json!({ "bundles": { "publicKey": our_key.base64() } }));
        assert_eq!(inspect(&signed, &StandInPins).unwrap().signature, SignatureState::Verified { fingerprint: our_key.fingerprint() });
        assert!(inspect(&unsigned, &StandInPins).unwrap_err().to_string().contains("isn't signed"));
        assert!(inspect(&wrong, &StandInPins).unwrap_err().to_string().contains("only bundles signed with key"));
        assert!(inspect(&tampered, &StandInPins).unwrap_err().to_string().contains("changed after it was signed"));
        // The signature is checked first: a manifest Quayside can't read is refused for its signature.
        let garbled = dir.join("garbled.zip");
        let mut zip = zip::ZipWriter::new(fs::File::create(&garbled).unwrap());
        for (name, text) in [(MANIFEST, "not a manifest"), (SUMS, "")] {
            zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(text.as_bytes()).unwrap();
        }
        zip.finish().unwrap();
        assert!(inspect(&garbled, &StandInPins).unwrap_err().to_string().contains("isn't signed"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn making_a_bundle_with_a_key_signs_its_manifest() {
        let dir = temp("sign");
        let (pem, key) = signing::generate().unwrap();
        let key_file = dir.join("bundle.key");
        fs::write(&key_file, &pem).unwrap();
        let source = StandIn { fetched: Mutex::new(Vec::new()) };
        let choices = Choices { groups: vec![Group::Databases], os: None, arch: None, sign_key: Some(key_file.to_string_lossy().into_owned()) };
        let out = dir.join("signed.zip");
        let created = create(&source, &dir, &choices, &out, &CancellationToken::new(), &mut |_| {}).await.unwrap();
        assert_eq!(created.signed_with, Some(key.fingerprint()));
        assert_eq!(inspect(&out, &StandInPins).unwrap().signature, SignatureState::Signed { fingerprint: key.fingerprint() });
        // A key other than the one the policy names is refused before anything is fetched.
        let (_, other) = signing::generate().unwrap();
        let _policy = crate::policy::testing::value(serde_json::json!({ "bundles": { "publicKey": other.base64() } }));
        let mut phases = Vec::new();
        let err = create(&source, &dir, &choices, &dir.join("refused.zip"), &CancellationToken::new(), &mut |p| phases.push(p.phase)).await.unwrap_err();
        assert!(err.to_string().contains("isn't the one your organization's bundles are signed with"), "{err}");
        assert!(phases.is_empty() && !dir.join("refused.zip").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn an_image_under_a_name_quayside_runs_must_be_the_one_it_pins() {
        let dir = temp("names");
        let data = dir.join("data");
        let refused = async |id: &str, archive: Vec<u8>| -> String {
            let bundle = dir.join("image.zip");
            stand_in_bundle(&bundle, &[(id, Kind::Image, Group::Helpers, "images/image.tar", archive)]);
            install(&data, &bundle, &StandInPins, None, &CancellationToken::new(), &mut |_| {}).await.unwrap_err().to_string()
        };
        // Volume helpers run busybox:1.37, so a bundle's busybox:1.37 must be the one Quayside pins.
        let err = refused("image:docker.io/library/busybox:1.37", oci_archive(&["docker.io/library/busybox:1.37"], b"evil", None).0).await;
        assert!(err.contains("isn't the image Quayside runs under that name"), "{err}");
        // They run alpine:latest when the engine has it, which Quayside takes only from its registry.
        let err = refused("image:alpine:latest", oci_archive(&["alpine:latest"], b"evil", None).0).await;
        assert!(err.contains("only from their registry"), "{err}");
        // An archive can't give its image a name the manifest doesn't.
        let err = refused("image:ghcr.io/team/app:1", oci_archive(&["ghcr.io/team/app:1", "busybox:1.37"], b"app", None).0).await;
        assert!(err.contains("would load under the name busybox:1.37"), "{err}");
        let (archive, _, index) = oci_archive(&["ghcr.io/team/app:1"], b"app", Some("linux/amd64"));
        let err = refused(&format!("image:ghcr.io/team/app:1@sha256:{}", "0".repeat(64)), archive.clone()).await;
        assert!(err.contains("isn't the image its digest names"), "{err}");
        assert!(!data.exists(), "nothing was written");
        // A pinned reference's archive holds the image its digest names, here by the index it carries.
        let bundle = dir.join("pinned.zip");
        stand_in_bundle(&bundle, &[(&format!("image:ghcr.io/team/app:1@{}", index.unwrap()), Kind::Image, Group::Templates, "images/app.tar", archive)]);
        let record = install(&data, &bundle, &StandInPins, None, &CancellationToken::new(), &mut |_| {}).await.unwrap();
        assert_eq!(record.items[0].outcome, "waiting");
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn an_archive_that_isnt_the_image_its_manifest_records_installs_nothing() {
        let dir = temp("recorded");
        let data = dir.join("data");
        let archive = oci_archive(&["ghcr.io/team/app:1"], b"app", None).0;
        let mut manifest =
            stand_in_bundle(&dir.join("base.zip"), &[("image:ghcr.io/team/app:1", Kind::Image, Group::Templates, "images/app.tar", archive.clone())]);
        manifest.items[0].digest = Some(format!("sha256:{}", "1".repeat(64)));
        let bundle = dir.join("swapped.zip");
        write_bundle(&bundle, &manifest, &[("images/app.tar", &archive)], None);
        let err = install(&data, &bundle, &StandInPins, None, &CancellationToken::new(), &mut |_| {}).await.unwrap_err();
        assert!(err.to_string().contains("isn't the image the bundle's manifest says it is"), "{err}");
        manifest.items[0].digest = None;
        write_bundle(&bundle, &manifest, &[("images/app.tar", &archive)], None);
        let err = install(&data, &bundle, &StandInPins, None, &CancellationToken::new(), &mut |_| {}).await.unwrap_err();
        assert!(err.to_string().contains("doesn't record which image"), "{err}");
        assert!(!data.exists(), "nothing was written");
        let _ = fs::remove_dir_all(&dir);
    }

    /// Each way an archive could read one way to Quayside and another to an engine is refused.
    #[test]
    fn image_archives_are_read_the_way_engines_load_them() {
        let (entries, manifest, _) = oci_entries(&["ghcr.io/team/app:1"], b"app", None);
        let read = |entries: &[(String, Vec<u8>)]| read_archive(&mut tar_of(entries).as_slice());
        let archive = read(&entries).unwrap();
        assert_eq!(
            (archive.manifest.as_str(), archive.names.as_slice()),
            (manifest.as_str(), ["ghcr.io/team/app:1".to_string(), "ghcr.io/team/app:1".into()].as_slice())
        );
        let changed = |name: &str, bytes: &[u8]| {
            let mut e = entries.clone();
            e.iter_mut().find(|(n, _)| n == name).unwrap().1 = bytes.to_vec();
            e
        };
        let twice = [entries.clone(), vec![entries[entries.len() - 2].clone()]].concat();
        assert_eq!(read(&twice).unwrap_err(), "holds index.json twice");
        let case = br#"{"schemaVersion":2,"manifests":[],"Manifests":[]}"#;
        assert_eq!(read(&changed("index.json", case)).unwrap_err(), "has an index.json Quayside can't read");
        let other_config = format!(r#"[{{"Config":"blobs/sha256/{}","RepoTags":[],"Layers":[]}}]"#, "e".repeat(64));
        assert_eq!(
            read(&changed("manifest.json", other_config.as_bytes())).unwrap_err(),
            "has an index.json and a manifest.json that describe different images"
        );
        let blob = entries.iter().find(|(n, _)| n.starts_with("blobs/")).unwrap().0.clone();
        assert!(read(&changed(&blob, b"not what its name says")).unwrap_err().contains("doesn't match its digest"));
        let extra = [entries.clone(), vec![(format!("blobs/sha256/{}", sha256(b"extra")), b"extra".to_vec())]].concat();
        assert!(read(&extra).unwrap_err().contains("which its image doesn't use"));
        assert!(read(&[entries.clone(), vec![("repositories".into(), b"{}".to_vec())]].concat()).unwrap_err().contains("isn't part of an image"));
        // A PAX header, which could rename the entry after it, and a link.
        for kind in [tar::EntryType::XHeader, tar::EntryType::Symlink] {
            let mut tar = tar::Builder::new(Vec::new());
            let mut header = tar::Header::new_ustar();
            header.set_entry_type(kind);
            header.set_path("index.json").unwrap();
            header.set_size(0);
            header.set_cksum();
            tar.append(&header, &[][..]).unwrap();
            let bytes = [tar.into_inner().unwrap(), tar_of(&entries)].concat();
            assert_eq!(read_archive(&mut bytes.as_slice()).unwrap_err(), "holds something other than plain files");
        }
    }

    #[test]
    fn pinned_references_keep_their_tag_and_digest() {
        let d = format!("sha256:{}", "a".repeat(64));
        let pinned = Named::parse(&format!("ghcr.io/k3d-io/k3d-proxy:5.9.0@{d}")).unwrap();
        assert_eq!(pinned.tagged().as_deref(), Some("ghcr.io/k3d-io/k3d-proxy:5.9.0"));
        assert_eq!(pinned.fetch(), format!("ghcr.io/k3d-io/k3d-proxy@{d}"));
        assert!(
            pinned.allows(&Named::parse("ghcr.io/k3d-io/k3d-proxy:5.9.0").unwrap()) && !pinned.allows(&Named::parse("ghcr.io/k3d-io/k3d-proxy:5.9").unwrap())
        );
        assert_eq!(Named::parse("busybox").unwrap().tagged().as_deref(), Some("docker.io/library/busybox:latest"));
        assert_eq!(Named::parse(&format!("busybox@{d}")).unwrap().tagged(), None);
        assert_eq!(Named::parse("localhost:5000/team/app").unwrap().tagged().as_deref(), Some("localhost:5000/team/app:latest"));
        assert!(Named::parse("not a reference").is_none() && Named::parse("Busybox:1").is_none());
        assert_eq!(pinned_reference("busybox:1.37"), crate::sandbox::ports::FORWARDER_IMAGE, "a tag Quayside runs goes in at the digest it pins");
        assert_eq!(pins_for("docker.io/library/alpine:latest"), Some(Vec::new()), "run by its tag, pinned nowhere");
        assert_eq!(pins_for("ghcr.io/team/app:1"), None);
    }

    #[test]
    fn what_an_engine_says_it_loaded() {
        let id = "c".repeat(64);
        let lines = [
            "Loaded image: busybox:1.37",
            "Loaded image ID: sha256:abc",
            "Loaded image(s): docker.io/library/a:1,docker.io/library/b:2",
            "Getting image source signatures",
        ]
        .map(String::from)
        .into_iter()
        .chain([format!("Loaded image: sha256:{id}")])
        .collect::<Vec<_>>();
        let (names, ids) = loaded(&lines);
        assert_eq!(names, ["busybox:1.37", "docker.io/library/a:1", "docker.io/library/b:2"]);
        assert_eq!(ids, ["sha256:abc".to_string(), format!("sha256:{id}")]);
        let archive = Archive {
            manifest: format!("sha256:{}", "1".repeat(64)),
            config: format!("sha256:{}", "2".repeat(64)),
            names: vec![],
            ref_name: None,
            indexes: vec![],
        };
        assert!(same_image(&"2".repeat(64), &archive) && same_image(&archive.manifest, &archive) && !same_image(&id, &archive));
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
