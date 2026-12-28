//! What's installed in an image, from Syft: the OS release, OS packages (apk, dpkg, rpm) and
//! language packages (npm, pip, NuGet, Go modules, Cargo, Maven...). Syft reads the image the way
//! the scanners do, from the engine's own `save`, and writes the package list Quayside shows plus
//! CycloneDX and SPDX SBOMs in one pass. Everything is kept per image ID, so a later Grype scan reads
//! the SBOM instead of exporting the image again, and an export is a copy.
//!
//! Like the scanners, Quayside can fetch Syft itself: a pinned release, checked against the
//! SHA-256 its release published, into Quayside's tools folder.

use std::{
    fs,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use crate::{
    engine::{
        Backend,
        build::now_ms,
        error::{EngineError, EngineResult},
        model::EngineKind,
    },
    persist,
    security::{self, Pinned, ReleaseSpec, ScannerKind},
    streams::{Signal, stream_lines},
};

/// The Syft release Quayside downloads, and its archive's SHA-256 from that release's checksums.
pub const SYFT_VERSION: &str = "1.58.0";
const SYFT_SHA256: &str = "ded1dc54ffa38b527ec49d075ae3725ed1b772582c0388a848cfdaebbae73d5f";

pub(crate) const SYFT: ReleaseSpec = ReleaseSpec {
    name: "Syft",
    repo: "anchore/syft",
    exe: "syft",
    zip: |v| format!("syft_{v}_windows_amd64.zip"),
    checksums: |v| format!("syft_{v}_checksums.txt"),
    pinned: Some(Pinned { version: SYFT_VERSION, sha256: SYFT_SHA256 }),
};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Syft {
    pub path: String,
    pub version: Option<String>,
    /// Installed by Quayside into its data folder.
    pub managed: bool,
}

/// The image's `/etc/os-release`, as Syft read it.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct OsRelease {
    /// `alpine`, `debian`, `ubuntu`...
    pub id: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub pretty_name: Option<String>,
    #[serde(default)]
    pub codename: Option<String>,
    #[serde(default)]
    pub home_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Package {
    pub name: String,
    pub version: String,
    /// Syft's package type: `apk`, `deb`, `rpm`, `npm`, `python`, `dotnet`, `go-module`, `rust-crate`, `java-archive`...
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub licenses: Vec<String>,
    /// The file it was found in, such as `/lib/apk/db/installed` or a `package.json`.
    #[serde(default)]
    pub path: Option<String>,
    /// Which layer holds that file, counting from 1 at the bottom.
    #[serde(default)]
    pub layer: Option<usize>,
    #[serde(default)]
    pub purl: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PackageReport {
    pub image: String,
    pub image_id: String,
    pub engine: EngineKind,
    #[serde(default)]
    pub syft_version: Option<String>,
    pub generated_ms: u64,
    #[serde(default)]
    pub os: Option<OsRelease>,
    #[serde(default)]
    pub layers: usize,
    pub packages: Vec<Package>,
}

/// The SBOM formats Quayside saves for an image.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum SbomFormat {
    /// Syft's own JSON, which Grype reads best.
    Syft,
    CycloneDx,
    Spdx,
}

impl SbomFormat {
    const ALL: [SbomFormat; 3] = [Self::Syft, Self::CycloneDx, Self::Spdx];

    fn syft_name(self) -> &'static str {
        match self {
            Self::Syft => "syft-json",
            Self::CycloneDx => "cyclonedx-json",
            Self::Spdx => "spdx-json",
        }
    }

    fn suffix(self) -> &'static str {
        match self {
            Self::Syft => "syft.json",
            Self::CycloneDx => "cdx.json",
            Self::Spdx => "spdx.json",
        }
    }
}

// ───────────── Reading Syft's JSON ─────────────

#[derive(Deserialize)]
struct SyftDoc {
    #[serde(default)]
    artifacts: Vec<SyftArtifact>,
    #[serde(default)]
    source: Option<SyftSource>,
    #[serde(default)]
    distro: Option<SyftDistro>,
    #[serde(default)]
    descriptor: Option<SyftDescriptor>,
}

#[derive(Deserialize)]
struct SyftArtifact {
    name: String,
    #[serde(default)]
    version: String,
    #[serde(rename = "type", default)]
    kind: String,
    #[serde(default)]
    locations: Vec<SyftLocation>,
    #[serde(default)]
    licenses: Vec<SyftLicense>,
    #[serde(default)]
    purl: Option<String>,
}

#[derive(Deserialize)]
struct SyftLocation {
    #[serde(default)]
    path: String,
    #[serde(rename = "layerID", default)]
    layer_id: Option<String>,
    #[serde(default)]
    annotations: std::collections::HashMap<String, String>,
}

/// Older Syft wrote licenses as plain strings; newer versions as objects.
#[derive(Deserialize)]
#[serde(untagged)]
enum SyftLicense {
    Text(String),
    Object {
        #[serde(default)]
        value: String,
        #[serde(rename = "spdxExpression", default)]
        spdx: String,
    },
}

#[derive(Deserialize)]
struct SyftSource {
    #[serde(default)]
    metadata: Option<SyftSourceMetadata>,
}

#[derive(Deserialize)]
struct SyftSourceMetadata {
    #[serde(default)]
    layers: Vec<SyftLayer>,
}

#[derive(Deserialize)]
struct SyftLayer {
    digest: String,
}

#[derive(Deserialize)]
struct SyftDistro {
    #[serde(default)]
    id: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(rename = "versionID", default)]
    version_id: Option<String>,
    #[serde(rename = "prettyName", default)]
    pretty_name: Option<String>,
    #[serde(rename = "versionCodename", default)]
    codename: Option<String>,
    #[serde(rename = "homeURL", default)]
    home_url: Option<String>,
}

#[derive(Deserialize)]
struct SyftDescriptor {
    #[serde(default)]
    version: Option<String>,
}

/// The parts of a Syft JSON SBOM Quayside shows.
pub struct Parsed {
    pub os: Option<OsRelease>,
    pub layers: usize,
    pub packages: Vec<Package>,
    pub syft_version: Option<String>,
}

fn non_empty(s: Option<String>) -> Option<String> {
    s.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

pub fn parse_syft(json: &str) -> EngineResult<Parsed> {
    let doc: SyftDoc = serde_json::from_str(json).map_err(|e| EngineError::Command { message: "Syft's package list couldn't be read.".into(), detail: Some(e.to_string()) })?;
    let layers: Vec<String> = doc.source.and_then(|s| s.metadata).map(|m| m.layers.into_iter().map(|l| l.digest).collect()).unwrap_or_default();
    let os = doc.distro.filter(|d| !d.id.trim().is_empty()).map(|d| OsRelease {
        id: d.id,
        name: non_empty(d.name),
        version: non_empty(d.version_id),
        pretty_name: non_empty(d.pretty_name),
        codename: non_empty(d.codename),
        home_url: non_empty(d.home_url),
    });
    let mut packages: Vec<Package> = doc
        .artifacts
        .into_iter()
        .filter(|a| !a.name.trim().is_empty())
        .map(|a| {
            // The file that shows the package is there, rather than one that merely mentions it.
            let at = a.locations.iter().find(|l| l.annotations.get("evidence").is_some_and(|e| e == "primary")).or_else(|| a.locations.first());
            let mut licenses: Vec<String> = Vec::new();
            for l in a.licenses {
                let text = match l {
                    SyftLicense::Text(t) => t,
                    SyftLicense::Object { value, spdx } => if spdx.trim().is_empty() { value } else { spdx },
                };
                let text = text.trim().to_string();
                if !text.is_empty() && !licenses.contains(&text) {
                    licenses.push(text);
                }
            }
            Package {
                name: a.name,
                version: a.version,
                kind: a.kind,
                licenses,
                path: at.map(|l| l.path.clone()).filter(|p| !p.is_empty()),
                layer: at.and_then(|l| l.layer_id.as_ref()).and_then(|id| layers.iter().position(|d| d == id)).map(|i| i + 1),
                purl: non_empty(a.purl),
            }
        })
        .collect();
    packages.sort_by(|a, b| a.kind.cmp(&b.kind).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())).then_with(|| a.version.cmp(&b.version)).then_with(|| a.path.cmp(&b.path)));
    packages.dedup_by(|a, b| a.kind == b.kind && a.name == b.name && a.version == b.version && a.path == b.path);
    Ok(Parsed { os, layers: layers.len(), packages, syft_version: doc.descriptor.and_then(|d| non_empty(d.version)) })
}

// ───────────── SBOMs attached in a registry ─────────────

/// Syft's package type for a purl type, so registry SBOMs read like Syft's own lists.
fn purl_kind(purl: &str) -> Option<String> {
    let kind = purl.strip_prefix("pkg:")?.split('/').next()?.to_ascii_lowercase();
    Some(
        match kind.as_str() {
            "pypi" => "python",
            "nuget" => "dotnet",
            "golang" => "go-module",
            "cargo" => "rust-crate",
            "maven" => "java-archive",
            "composer" => "php-composer",
            "gem" => "gem",
            "hex" => "hex",
            "pub" => "dart-pub",
            other => return Some(other.to_string()),
        }
        .to_string(),
    )
}

fn os_from(name: &str, version: &str) -> OsRelease {
    OsRelease { id: name.to_ascii_lowercase(), name: Some(name.to_string()).filter(|n| !n.is_empty()), version: Some(version.to_string()).filter(|v| !v.is_empty()), ..Default::default() }
}

fn finish(mut packages: Vec<Package>, os: Option<OsRelease>, tool: Option<String>) -> Parsed {
    // SBOMs without an operating-system entry still name it in OS packages' purl qualifiers:
    // `distro=debian-12` (Syft, Trivy) or `os_name=alpine&os_version=3.21` (Docker Scout).
    let os = os.or_else(|| {
        packages.iter().filter(|p| matches!(p.kind.as_str(), "apk" | "deb" | "rpm")).find_map(|p| {
            let query = p.purl.as_deref()?.split_once('?')?.1;
            let qualifier = |name: &str| query.split('&').find_map(|q| q.strip_prefix(name).and_then(|v| v.strip_prefix('='))).map(str::to_string);
            if let Some(name) = qualifier("os_name") {
                return Some(os_from(&name, &qualifier("os_version").unwrap_or_default()));
            }
            let distro = qualifier("distro")?;
            let cut = distro.char_indices().find(|(i, c)| *c == '-' && distro[i + 1..].starts_with(|d: char| d.is_ascii_digit())).map(|(i, _)| i);
            Some(match cut {
                Some(i) => os_from(&distro[..i], &distro[i + 1..]),
                None => os_from(&distro, ""),
            })
        })
    });
    packages.sort_by(|a, b| a.kind.cmp(&b.kind).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())).then_with(|| a.version.cmp(&b.version)));
    packages.dedup_by(|a, b| a.kind == b.kind && a.name == b.name && a.version == b.version);
    Parsed { os, layers: 0, packages, syft_version: tool }
}

fn parse_spdx(doc: &serde_json::Value) -> Parsed {
    use serde_json::Value;
    let mut os = None;
    let packages = doc
        .get("packages")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|p| {
            let name = p.get("name").and_then(Value::as_str)?.trim().to_string();
            let version = p.get("versionInfo").and_then(Value::as_str).unwrap_or_default().to_string();
            if p.get("primaryPackagePurpose").and_then(Value::as_str) == Some("OPERATING-SYSTEM") {
                os = Some(os_from(&name, &version));
                return None;
            }
            let purl = p.get("externalRefs").and_then(Value::as_array).into_iter().flatten().find(|r| r.get("referenceType").and_then(Value::as_str) == Some("purl")).and_then(|r| r.get("referenceLocator")).and_then(Value::as_str)?;
            let license = ["licenseConcluded", "licenseDeclared"].iter().filter_map(|k| p.get(*k).and_then(Value::as_str)).find(|l| !matches!(*l, "NOASSERTION" | "NONE" | ""));
            Some(Package { name, version, kind: purl_kind(purl)?, licenses: license.map(|l| vec![l.to_string()]).unwrap_or_default(), path: None, layer: None, purl: Some(purl.to_string()) })
        })
        .collect();
    let tool = doc.pointer("/creationInfo/creators").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).find_map(|c| c.strip_prefix("Tool: ")).map(str::to_string);
    finish(packages, os, tool)
}

fn parse_cyclonedx(doc: &serde_json::Value) -> Parsed {
    use serde_json::Value;
    let mut os = None;
    let packages = doc
        .get("components")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|c| {
            let name = c.get("name").and_then(Value::as_str)?.trim().to_string();
            let version = c.get("version").and_then(Value::as_str).unwrap_or_default().to_string();
            if c.get("type").and_then(Value::as_str) == Some("operating-system") {
                os = Some(os_from(&name, &version));
                return None;
            }
            let purl = c.get("purl").and_then(Value::as_str)?;
            let licenses = c
                .get("licenses")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|l| l.get("expression").or_else(|| l.pointer("/license/id")).or_else(|| l.pointer("/license/name")).and_then(Value::as_str).map(str::to_string))
                .collect();
            Some(Package { name, version, kind: purl_kind(purl)?, licenses, path: None, layer: None, purl: Some(purl.to_string()) })
        })
        .collect();
    let tool = doc.pointer("/metadata/tools/components/0/name").or_else(|| doc.pointer("/metadata/tools/0/name")).and_then(Value::as_str).map(str::to_string);
    finish(packages, os, tool)
}

/// Packages from an SBOM a registry holds for an image: SPDX or CycloneDX JSON, on its own or as
/// an in-toto statement's predicate (BuildKit's and cosign's attestations).
pub fn parse_document(bytes: &[u8]) -> EngineResult<Parsed> {
    let doc = document_of(bytes)?;
    if doc.get("spdxVersion").is_some() {
        Ok(parse_spdx(&doc))
    } else {
        Ok(parse_cyclonedx(&doc))
    }
}

/// The SPDX or CycloneDX document in an SBOM a registry holds, unwrapped from its DSSE envelope
/// and in-toto statement when it has them, as scanners read it.
pub fn document_of(bytes: &[u8]) -> EngineResult<serde_json::Value> {
    let unreadable = |detail: String| EngineError::Command { message: "The image's SBOM couldn't be read.".into(), detail: Some(detail) };
    let mut doc: serde_json::Value = serde_json::from_slice(bytes).map_err(|e| unreadable(e.to_string()))?;
    // A DSSE envelope wraps the statement in base64.
    if let Some(payload) = doc.get("payload").and_then(serde_json::Value::as_str) {
        let decoded = crate::layers::remote::decode_base64(payload).ok_or_else(|| unreadable("Its envelope's payload isn't base64.".into()))?;
        doc = serde_json::from_slice(&decoded).map_err(|e| unreadable(e.to_string()))?;
    }
    if let Some(predicate) = doc.get("predicate").filter(|_| doc.get("predicateType").is_some()) {
        doc = predicate.clone();
    }
    if doc.get("spdxVersion").is_some() || doc.get("bomFormat").and_then(serde_json::Value::as_str) == Some("CycloneDX") {
        Ok(doc)
    } else {
        Err(unreadable("It's neither SPDX nor CycloneDX JSON.".into()))
    }
}

// ───────────── Syft itself ─────────────

pub async fn detect(data_dir: &Path) -> Option<Syft> {
    let (path, managed, version) = security::locate(data_dir, SYFT.exe).await?;
    Some(Syft { path: path.to_string_lossy().into_owned(), version, managed })
}

/// Downloads the pinned Syft release into Quayside's tools folder, verified against its checksum.
pub async fn install(data_dir: &Path, token: &CancellationToken, log: &mut (dyn FnMut(String) + Send)) -> EngineResult<()> {
    security::install_release(data_dir, &SYFT, token, log).await
}

pub fn uninstall(data_dir: &Path) -> EngineResult<()> {
    security::remove_tool(data_dir, SYFT.exe)
}

// ───────────── Saved package lists and SBOMs ─────────────

/// Kept with the rest of Quayside's bulky data, so it moves with the data folder.
pub fn sboms_dir(data_dir: &Path) -> PathBuf {
    crate::places::under(data_dir, "sboms")
}

fn engine_name(engine: EngineKind) -> &'static str {
    match engine {
        EngineKind::Wslc => "wslc",
        EngineKind::Docker => "docker",
        EngineKind::Podman => "podman",
        EngineKind::Apple => "apple",
    }
}

/// `wslc-<image id>`: IDs are hex, with or without `sha256:`, so they make safe file names.
fn stem(engine: EngineKind, image_id: &str) -> Option<String> {
    let id: String = image_id.trim().trim_start_matches("sha256:").chars().filter(char::is_ascii_alphanumeric).take(64).collect();
    (!id.is_empty()).then(|| format!("{}-{id}", engine_name(engine)))
}

fn report_path(dir: &Path, stem: &str) -> PathBuf {
    dir.join(format!("{stem}.packages.json"))
}

fn sbom_path(dir: &Path, stem: &str, format: SbomFormat) -> PathBuf {
    dir.join(format!("{stem}.{}", format.suffix()))
}

/// The saved package list for an image, if Syft has read it.
pub fn report(data_dir: &Path, engine: EngineKind, image_id: &str) -> Option<PackageReport> {
    let stem = stem(engine, image_id)?;
    persist::load_json(&report_path(&sboms_dir(data_dir), &stem))
}

/// A saved SBOM of the image in `format`, when there is one.
pub fn sbom_file(data_dir: &Path, engine: EngineKind, image_id: &str, format: SbomFormat) -> Option<PathBuf> {
    let stem = stem(engine, image_id)?;
    let dir = sboms_dir(data_dir);
    let path = sbom_path(&dir, &stem, format);
    (report_path(&dir, &stem).is_file() && path.is_file()).then_some(path)
}

/// The SBOM a scanner can read instead of the image. Grype finds exactly what it finds in the image
/// from Syft's JSON. Trivy matches OS advisories by source package, which it reads only from its
/// own properties, so it gets Syft's CycloneDX with those added (see [`for_trivy`]).
pub fn scan_input(data_dir: &Path, engine: EngineKind, image_id: &str, scanner: ScannerKind) -> Option<PathBuf> {
    match scanner {
        ScannerKind::Grype => sbom_file(data_dir, engine, image_id, SbomFormat::Syft),
        ScannerKind::Trivy => {
            let stem = stem(engine, image_id)?;
            let dir = sboms_dir(data_dir);
            let path = trivy_path(&dir, &stem);
            (report_path(&dir, &stem).is_file() && path.is_file()).then_some(path)
        }
    }
}

fn trivy_path(dir: &Path, stem: &str) -> PathBuf {
    dir.join(format!("{stem}.trivy.cdx.json"))
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match (bytes[i], bytes.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok())) {
            (b'%', Some(b)) => {
                out.push(b);
                i += 3;
            }
            (b, _) => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Syft's CycloneDX as Trivy needs it to find what it finds in the image. Trivy matches Debian,
/// Alpine and Red Hat advisories by source package (glibc, not libc6), and reads that only from its
/// own `aquasecurity:trivy:Src*` properties, not from Syft's purl `upstream` qualifier: on
/// python:3.12-slim it found 39 Debian vulnerabilities in Syft's SBOM and 211 in the image. This
/// adds the properties from what Syft recorded, and drops the packages Syft also read from ELF
/// binaries' package notes, which repeat ones the package database lists under their source name.
pub fn for_trivy(cdx: &[u8]) -> EngineResult<Vec<u8>> {
    use std::collections::HashSet;

    use serde_json::{Value, json};
    let unreadable = |e: serde_json::Error| EngineError::Command { message: "Syft's CycloneDX SBOM couldn't be read.".into(), detail: Some(e.to_string()) };
    let mut doc: Value = serde_json::from_slice(cdx).map_err(unreadable)?;
    let prop = |c: &Value, name: &str| -> Option<String> {
        c.get("properties")?.as_array()?.iter().find(|p| p.get("name").and_then(Value::as_str) == Some(name))?.get("value")?.as_str().map(str::to_string)
    };
    let qualifier = |purl: &str, name: &str| -> Option<String> {
        purl.split_once('?')?.1.split('&').find_map(|q| q.strip_prefix(name)?.strip_prefix('=').map(percent_decode))
    };
    let kind = |purl: &str| purl.strip_prefix("pkg:").and_then(|p| p.split('/').next()).unwrap_or_default().to_ascii_lowercase();
    // The source package and its version, as Syft recorded them: `glibc` and maybe `2.41-12`.
    let source = |c: &Value| -> Option<(String, Option<String>)> {
        let purl = c.get("purl")?.as_str()?;
        let upstream = qualifier(purl, "upstream");
        let (up_name, up_version) = match upstream.as_deref().and_then(|u| u.split_once('@')) {
            Some((n, v)) => (Some(n.to_string()), Some(v.to_string())),
            None => (upstream.clone(), None),
        };
        let name = prop(c, "syft:metadata:source").or_else(|| prop(c, "syft:metadata:originPackage")).or(up_name).or_else(|| c.get("name")?.as_str().map(str::to_string))?;
        Some((name, prop(c, "syft:metadata:sourceVersion").or(up_version)))
    };

    let Some(components) = doc.get_mut("components").and_then(Value::as_array_mut) else { return Ok(cdx.to_vec()) };
    // Trivy's Red Hat matching also needs content sets Syft doesn't record: those images get no
    // findings from any SBOM, so Trivy keeps reading them from the image.
    if components.iter().any(|c| c.get("purl").and_then(Value::as_str).is_some_and(|p| kind(p) == "rpm")) {
        return Err(EngineError::Unsupported("Trivy can't match Red Hat advisories from an SBOM.".into()));
    }
    let listed: HashSet<String> = components
        .iter()
        .filter(|c| prop(c, "syft:package:foundBy").is_some_and(|f| f.ends_with("-db-cataloger")))
        .filter_map(|c| source(c).map(|(name, _)| name))
        .collect();
    let mut dropped: HashSet<String> = HashSet::new();
    components.retain(|c| {
        let repeat = prop(c, "syft:package:foundBy").as_deref() == Some("elf-binary-package-cataloger") && c.get("name").and_then(Value::as_str).is_some_and(|n| listed.contains(n));
        if repeat && let Some(r) = c.get("bom-ref").and_then(Value::as_str) {
            dropped.insert(r.to_string());
        }
        !repeat
    });
    for c in components.iter_mut() {
        let Some(purl) = c.get("purl").and_then(Value::as_str).map(str::to_string) else { continue };
        let version = c.get("version").and_then(Value::as_str).unwrap_or_default().to_string();
        let Some((name, source_version)) = source(c) else { continue };
        let mut add: Vec<(&str, String)> = vec![("SrcName", name)];
        match kind(&purl).as_str() {
            // Debian: `[epoch:]upstream-revision`, split as Trivy stores it.
            "deb" => {
                let full = source_version.unwrap_or(version);
                let (epoch, rest) = match full.split_once(':') {
                    Some((e, r)) if e.chars().all(|d| d.is_ascii_digit()) => (Some(e.to_string()), r.to_string()),
                    _ => (None, full.clone()),
                };
                match rest.rsplit_once('-') {
                    Some((v, r)) => add.extend([("SrcVersion", v.to_string()), ("SrcRelease", r.to_string())]),
                    None => add.push(("SrcVersion", rest)),
                }
                add.extend(epoch.map(|e| ("SrcEpoch", e)));
            }
            // Alpine: the origin package at the package's own version.
            "apk" => add.push(("SrcVersion", source_version.unwrap_or(version))),
            _ => continue,
        }
        let Some(obj) = c.as_object_mut() else { continue };
        let props = obj.entry("properties").or_insert_with(|| json!([]));
        let Some(props) = props.as_array_mut() else { continue };
        for (key, value) in add {
            let name = format!("aquasecurity:trivy:{key}");
            if !props.iter().any(|p| p.get("name").and_then(Value::as_str) == Some(name.as_str())) {
                props.push(json!({ "name": name, "value": value }));
            }
        }
    }
    if !dropped.is_empty()
        && let Some(deps) = doc.get_mut("dependencies").and_then(Value::as_array_mut)
    {
        deps.retain(|d| !d.get("ref").and_then(Value::as_str).is_some_and(|r| dropped.contains(r)));
        for d in deps.iter_mut() {
            if let Some(on) = d.get_mut("dependsOn").and_then(Value::as_array_mut) {
                on.retain(|r| !r.as_str().is_some_and(|r| dropped.contains(r)));
            }
        }
    }
    serde_json::to_vec(&doc).map_err(unreadable)
}

/// Copies a saved SBOM to where the user chose to save it.
pub fn export(data_dir: &Path, engine: EngineKind, image_id: &str, format: SbomFormat, to: &Path) -> EngineResult<()> {
    if !to.extension().is_some_and(|e| e.eq_ignore_ascii_case("json")) {
        return Err(EngineError::InvalidInput("SBOMs are saved as .json files.".into()));
    }
    let from = sbom_file(data_dir, engine, image_id, format).ok_or_else(|| EngineError::InvalidInput("List this image's packages first; the SBOM comes from the same run.".into()))?;
    fs::copy(from, to).map_err(|e| EngineError::Io(format!("Couldn't save the SBOM: {e}")))?;
    Ok(())
}

/// Removes what's saved for older versions of `image` (the same reference, another ID).
fn forget_older(dir: &Path, engine: EngineKind, image: &str, keep: &str) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    let prefix = format!("{}-", engine_name(engine));
    for path in entries.flatten().map(|e| e.path()) {
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else { continue };
        let Some(stem) = name.strip_suffix(".packages.json").filter(|s| s.starts_with(&prefix) && *s != keep) else { continue };
        if persist::load_json::<PackageReport>(&path).is_some_and(|r| r.image == image) {
            for format in SbomFormat::ALL {
                let _ = fs::remove_file(sbom_path(dir, stem, format));
            }
            let _ = fs::remove_file(trivy_path(dir, stem));
            let _ = fs::remove_file(&path);
        }
    }
}

/// Syft's settings for Quayside's runs. Grype reads Go binaries' function symbols when it scans an
/// image itself, which rules out Go advisories for code a binary doesn't contain; the SBOM carries
/// the same symbols, so a scan of it finds exactly what a scan of the image would.
const SYFT_CONFIG: &str = "check-for-app-update: false\ngolang:\n  capture-symbols: all\n";

/// Syft's command line: one pass over the exported image writes all three SBOMs.
pub fn syft_args(tar: &Path, image: &str, config: &Path, outputs: &[(SbomFormat, PathBuf)]) -> Vec<String> {
    let mut args = vec!["scan".to_string(), format!("docker-archive:{}", tar.to_string_lossy()), "-c".into(), config.to_string_lossy().into_owned()];
    for (format, path) in outputs {
        args.extend(["-o".into(), format!("{}={}", format.syft_name(), path.to_string_lossy())]);
    }
    // Name the SBOM after the image, not the temporary file it was read from.
    let (name, version) = split_reference(image);
    args.extend(["--source-name".into(), name.to_string()]);
    if let Some(version) = version {
        args.extend(["--source-version".into(), version.to_string()]);
    }
    args.push("-q".into());
    args
}

/// `ghcr.io/a/b:1.2` → (`ghcr.io/a/b`, `1.2`); a digest or plain name has no tag.
fn split_reference(image: &str) -> (&str, Option<&str>) {
    let image = image.split('@').next().unwrap_or(image);
    match image.rsplit_once(':') {
        Some((name, tag)) if !tag.contains('/') => (name, Some(tag)),
        _ => (image, None),
    }
}

/// Exports the image, runs Syft over it, and saves the package list and SBOMs under its ID.
pub async fn generate(
    backend: &Backend,
    data_dir: &Path,
    syft: &Syft,
    image: &str,
    image_id: &str,
    token: &CancellationToken,
    log: &mut (dyn FnMut(String) + Send),
) -> EngineResult<PackageReport> {
    let stem = stem(backend.kind, image_id).ok_or_else(|| EngineError::InvalidInput("This image has no ID to save its packages under.".into()))?;
    let dir = sboms_dir(data_dir);
    fs::create_dir_all(&dir).map_err(|e| EngineError::Io(e.to_string()))?;
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let work = std::env::temp_dir().join(format!("quayside-sbom-{}-{}-{seq}", std::process::id(), now_ms()));
    fs::create_dir_all(&work).map_err(|e| EngineError::Io(e.to_string()))?;
    let tar = work.join("image.tar");
    // Written beside where they end up, then renamed into place once all three are there.
    let partial: Vec<(SbomFormat, PathBuf)> = SbomFormat::ALL.iter().map(|f| (*f, dir.join(format!(".{stem}.{}.partial", f.suffix())))).collect();
    let result = async {
        security::export_image(backend, image, &tar, token, log).await?;
        log("Listing packages with Syft…".into());
        let config = work.join("syft.yaml");
        fs::write(&config, SYFT_CONFIG).map_err(|e| EngineError::Io(e.to_string()))?;
        let args = syft_args(&tar, image, &config, &partial);
        let mut last_error = String::new();
        stream_lines(Path::new(&syft.path), &args, token.clone(), |signal| {
            if let Signal::Line { text, .. } = signal {
                let text = crate::engine::parse::strip_ansi(&text).trim().to_string();
                if text.to_ascii_lowercase().contains("error") {
                    last_error = text;
                }
            }
        })
        .await
        .map_err(|e| match e {
            EngineError::Command { detail, .. } if !last_error.is_empty() => EngineError::Command { message: last_error.clone(), detail },
            other => other,
        })?;
        let json = fs::read_to_string(&partial[0].1).map_err(|e| EngineError::Io(e.to_string()))?;
        let parsed = parse_syft(&json)?;
        for (format, path) in &partial {
            fs::rename(path, sbom_path(&dir, &stem, *format)).map_err(|e| EngineError::Io(format!("Couldn't save the SBOM: {e}")))?;
        }
        // Trivy reads its own copy; without one it exports the image again, as before.
        let trivy = fs::read(sbom_path(&dir, &stem, SbomFormat::CycloneDx)).ok().and_then(|cdx| for_trivy(&cdx).ok());
        match trivy {
            Some(bytes) => {
                let _ = fs::write(trivy_path(&dir, &stem), bytes);
            }
            None => {
                let _ = fs::remove_file(trivy_path(&dir, &stem));
            }
        }
        let report = PackageReport {
            image: image.to_string(),
            image_id: image_id.to_string(),
            engine: backend.kind,
            syft_version: parsed.syft_version.or_else(|| syft.version.clone()),
            generated_ms: now_ms(),
            os: parsed.os,
            layers: parsed.layers,
            packages: parsed.packages,
        };
        persist::write_json(&report_path(&dir, &stem), &report).map_err(|e| EngineError::Io(format!("Couldn't save the package list: {e}")))?;
        forget_older(&dir, backend.kind, image, &stem);
        log(format!("Found {} packages", report.packages.len()));
        Ok(report)
    }
    .await;
    for (_, path) in &partial {
        let _ = fs::remove_file(path);
    }
    let _ = fs::remove_dir_all(&work);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trivys_copy_names_each_os_packages_source_and_drops_elf_note_repeats() {
        let cdx = br#"{"bomFormat":"CycloneDX","components":[
            {"bom-ref":"a","name":"libc6","version":"2.41-12+deb13u6","purl":"pkg:deb/debian/libc6@2.41-12%2Bdeb13u6?arch=amd64&distro=debian-13.8&upstream=glibc",
             "properties":[{"name":"syft:package:foundBy","value":"dpkg-db-cataloger"},{"name":"syft:metadata:source","value":"glibc"}]},
            {"bom-ref":"b","name":"bsdutils","version":"1:2.41.5-0+deb13u1","purl":"pkg:deb/debian/bsdutils@1%3A2.41.5-0%2Bdeb13u1?arch=amd64&upstream=util-linux%402.41.5-0%2Bdeb13u1",
             "properties":[{"name":"syft:package:foundBy","value":"dpkg-db-cataloger"}]},
            {"bom-ref":"c","name":"util-linux","version":"2.41.5-0+deb13u1","purl":"pkg:deb/Debian/util-linux@2.41.5-0%2Bdeb13u1?distro=Debian",
             "properties":[{"name":"syft:package:foundBy","value":"elf-binary-package-cataloger"}]},
            {"bom-ref":"d","name":"libcrypto3","version":"3.3.7-r2","purl":"pkg:apk/alpine/libcrypto3@3.3.7-r2?upstream=openssl",
             "properties":[{"name":"syft:package:foundBy","value":"apk-db-cataloger"},{"name":"syft:metadata:originPackage","value":"openssl"}]},

            {"bom-ref":"f","name":"left-pad","version":"1.3.0","purl":"pkg:npm/left-pad@1.3.0"}],
            "dependencies":[{"ref":"a","dependsOn":["c"]},{"ref":"c","dependsOn":[]}]}"#;
        let out: serde_json::Value = serde_json::from_slice(&for_trivy(cdx).unwrap()).unwrap();
        let components = out["components"].as_array().unwrap();
        assert!(!components.iter().any(|c| c["bom-ref"] == "c"), "util-linux from ELF notes repeats what dpkg lists");
        assert_eq!(out["dependencies"], serde_json::json!([{ "ref": "a", "dependsOn": [] }]));
        let props = |r: &str| -> Vec<(String, String)> {
            let c = components.iter().find(|c| c["bom-ref"] == r).unwrap();
            c["properties"].as_array().map(|p| p.iter().filter_map(|p| Some((p["name"].as_str()?.strip_prefix("aquasecurity:trivy:")?.to_string(), p["value"].as_str()?.to_string()))).collect()).unwrap_or_default()
        };
        let pairs = |list: &[(&str, &str)]| list.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect::<Vec<_>>();
        assert_eq!(props("a"), pairs(&[("SrcName", "glibc"), ("SrcVersion", "2.41"), ("SrcRelease", "12+deb13u6")]));
        assert_eq!(props("b"), pairs(&[("SrcName", "util-linux"), ("SrcVersion", "2.41.5"), ("SrcRelease", "0+deb13u1")]), "the source's version, not the binary's epoch");
        assert_eq!(props("d"), pairs(&[("SrcName", "openssl"), ("SrcVersion", "3.3.7-r2")]));
        assert!(for_trivy(br#"{"components":[{"name":"openssl-libs","purl":"pkg:rpm/redhat/openssl-libs@3.2.2-6.el9_5"}]}"#).is_err(), "Red Hat images keep Trivy on the image");
        assert!(props("f").is_empty(), "language packages are matched by their own name");
    }

    #[test]
    fn registry_sboms_read_as_spdx_cyclonedx_or_in_toto_statements() {
        let spdx = r#"{"spdxVersion":"SPDX-2.3","creationInfo":{"creators":["Organization: Anchore, Inc","Tool: syft-v1.38.0"]},"packages":[
            {"name":"alpine","versionInfo":"3.21.3","primaryPackagePurpose":"OPERATING-SYSTEM"},
            {"name":"sha256:abc","versionInfo":"","primaryPackagePurpose":"CONTAINER"},
            {"name":"busybox","versionInfo":"1.37.0-r12","licenseConcluded":"NOASSERTION","licenseDeclared":"GPL-2.0-only",
             "externalRefs":[{"referenceCategory":"PACKAGE-MANAGER","referenceType":"purl","referenceLocator":"pkg:apk/alpine/busybox@1.37.0-r12?arch=x86_64&distro=alpine-3.21.3"}]},
            {"name":"requests","versionInfo":"2.32.3","externalRefs":[{"referenceType":"purl","referenceLocator":"pkg:pypi/requests@2.32.3"}]}]}"#;
        let statement = format!(r#"{{"_type":"https://in-toto.io/Statement/v0.1","predicateType":"https://spdx.dev/Document","subject":[],"predicate":{spdx}}}"#);
        let parsed = parse_document(statement.as_bytes()).unwrap();
        assert_eq!(parsed.os.as_ref().map(|o| (o.id.as_str(), o.version.as_deref())), Some(("alpine", Some("3.21.3"))));
        assert_eq!(parsed.packages.iter().map(|p| (p.kind.as_str(), p.name.as_str())).collect::<Vec<_>>(), [("apk", "busybox"), ("python", "requests")], "the image itself isn't a package");
        assert_eq!(parsed.packages[0].licenses, ["GPL-2.0-only"]);
        assert_eq!(parsed.syft_version.as_deref(), Some("syft-v1.38.0"));

        let cdx = r#"{"bomFormat":"CycloneDX","specVersion":"1.6","metadata":{"tools":{"components":[{"name":"trivy"}]}},"components":[
            {"type":"operating-system","name":"debian","version":"12.9"},
            {"type":"library","name":"libc6","version":"2.36-9+deb12u9","purl":"pkg:deb/debian/libc6@2.36-9+deb12u9?distro=debian-12.9","licenses":[{"license":{"id":"LGPL-2.1"}}]},
            {"type":"library","name":"left-pad","version":"1.3.0","purl":"pkg:npm/left-pad@1.3.0","licenses":[{"expression":"WTFPL"}]}]}"#;
        let envelope = format!(r#"{{"payloadType":"application/vnd.in-toto+json","payload":"{}","signatures":[]}}"#, b64(&format!(r#"{{"predicateType":"https://cyclonedx.org/bom","predicate":{cdx}}}"#)));
        let parsed = parse_document(envelope.as_bytes()).unwrap();
        assert_eq!(parsed.os.map(|o| o.id), Some("debian".to_string()));
        assert_eq!(parsed.packages.iter().map(|p| (p.kind.as_str(), p.licenses.join(","))).collect::<Vec<_>>(), [("deb", "LGPL-2.1".to_string()), ("npm", "WTFPL".to_string())]);
        assert_eq!(parsed.syft_version.as_deref(), Some("trivy"));

        assert!(parse_document(br#"{"predicateType":"https://slsa.dev/provenance/v0.2","predicate":{"builder":{}}}"#).is_err(), "provenance isn't an SBOM");
    }

    fn b64(text: &str) -> String {
        const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let bytes = text.as_bytes();
        let mut out = String::new();
        for chunk in bytes.chunks(3) {
            let n = (chunk[0] as u32) << 16 | (*chunk.get(1).unwrap_or(&0) as u32) << 8 | *chunk.get(2).unwrap_or(&0) as u32;
            for i in 0..4 {
                out.push(if i <= chunk.len() { T[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
            }
        }
        out
    }

    /// `cargo test --lib -- --ignored sbom::tests::live_registry_sbom`
    #[tokio::test]
    #[ignore = "reads alpine's SBOM attestation from Docker Hub"]
    async fn live_registry_sbom() {
        let found = crate::layers::oci::attached_sbom("alpine:3.21").await.unwrap().expect("Docker's official images carry an SBOM attestation");
        let parsed = parse_document(&found.document).unwrap();
        println!("{} packages, {:?}, {:?}", parsed.packages.len(), parsed.os, parsed.syft_version);
        assert!(parsed.packages.iter().any(|p| p.kind == "apk" && p.name == "busybox"));
        assert_eq!(parsed.os.map(|o| o.id), Some("alpine".into()));
    }

    const SAMPLE: &str = r#"{
      "artifacts": [
        {"name":"musl","version":"1.2.5-r10","type":"apk","locations":[{"path":"/lib/apk/db/installed","layerID":"sha256:l1","annotations":{"evidence":"primary"}}],
         "licenses":[{"value":"MIT","spdxExpression":"MIT","type":"declared"}],"purl":"pkg:apk/alpine/musl@1.2.5-r10"},
        {"name":"express","version":"4.21.2","type":"npm","locations":[{"path":"/app/node_modules/express/package.json","layerID":"sha256:l2"}],"licenses":["MIT"]},
        {"name":"Express","version":"4.21.2","type":"npm","locations":[{"path":"/app/node_modules/express/package.json","layerID":"sha256:l2"}],"licenses":[]},
        {"name":"busybox","version":"1.37.0-r18","type":"apk","locations":[{"path":"/lib/apk/db/installed","layerID":"sha256:l1","annotations":{"evidence":"primary"}}],"licenses":[{"value":"GPL-2.0-only","spdxExpression":""}]}
      ],
      "source": {"metadata": {"layers": [{"digest":"sha256:l1"},{"digest":"sha256:l2"}]}},
      "distro": {"prettyName":"Alpine Linux v3.22","name":"Alpine Linux","id":"alpine","versionID":"3.22.2","homeURL":"https://alpinelinux.org/"},
      "descriptor": {"name":"syft","version":"1.58.0"}
    }"#;

    #[test]
    fn reads_packages_os_release_and_layers_from_syft_json() {
        let p = parse_syft(SAMPLE).unwrap();
        let os = p.os.unwrap();
        assert_eq!((os.id.as_str(), os.version.as_deref(), os.pretty_name.as_deref()), ("alpine", Some("3.22.2"), Some("Alpine Linux v3.22")));
        assert_eq!((p.layers, p.syft_version.as_deref()), (2, Some("1.58.0")));
        let names: Vec<_> = p.packages.iter().map(|p| (p.kind.as_str(), p.name.as_str())).collect();
        assert_eq!(names, [("apk", "busybox"), ("apk", "musl"), ("npm", "express"), ("npm", "Express")]);
        assert_eq!(p.packages[0].licenses, ["GPL-2.0-only"], "the plain value when there's no SPDX expression");
        assert_eq!((p.packages[1].path.as_deref(), p.packages[1].layer), (Some("/lib/apk/db/installed"), Some(1)));
        assert_eq!((p.packages[2].licenses.as_slice(), p.packages[2].layer), (["MIT".to_string()].as_slice(), Some(2)), "older string licenses still read");
        assert!(parse_syft(r#"{"artifacts":[]}"#).unwrap().os.is_none());
    }

    #[test]
    fn reads_package_lists_as_shipped() {
        // Saved by the first version with package lists; a change that breaks it would lose them.
        let report: PackageReport = persist::fixtures::load("v0.3.0/packages.json");
        assert_eq!((report.engine, report.os.map(|o| o.id)), (EngineKind::Wslc, Some("alpine".to_string())));
        assert_eq!(report.packages.iter().filter(|p| p.kind == "npm").count(), 2);
        assert_eq!(report.packages[0].layer, Some(1));
    }

    #[test]
    fn syft_writes_every_format_in_one_pass_named_after_the_image() {
        let outputs: Vec<_> = SbomFormat::ALL.iter().map(|f| (*f, PathBuf::from(format!("out.{}", f.suffix())))).collect();
        let args = syft_args(Path::new("image.tar"), "ghcr.io/owner/app:1.2", Path::new("syft.yaml"), &outputs);
        assert_eq!(
            args,
            [
                "scan",
                "docker-archive:image.tar",
                "-c",
                "syft.yaml",
                "-o",
                "syft-json=out.syft.json",
                "-o",
                "cyclonedx-json=out.cdx.json",
                "-o",
                "spdx-json=out.spdx.json",
                "--source-name",
                "ghcr.io/owner/app",
                "--source-version",
                "1.2",
                "-q"
            ]
        );
        assert_eq!(split_reference("localhost:5000/app"), ("localhost:5000/app", None));
        assert_eq!(split_reference("nginx@sha256:abc"), ("nginx", None));
    }

    #[test]
    fn saved_sboms_are_found_by_image_id_and_exported_as_json_only() {
        let data = std::env::temp_dir().join(format!("quayside-sbom-{}", std::process::id()));
        let _ = fs::remove_dir_all(&data);
        let dir = sboms_dir(&data);
        let stem = stem(EngineKind::Wslc, "sha256:abc123").unwrap();
        assert_eq!(stem, "wslc-abc123");
        assert_eq!(scan_input(&data, EngineKind::Wslc, "abc123", ScannerKind::Grype), None, "nothing until Syft has run");
        let saved = PackageReport { image: "app:1".into(), image_id: "abc123".into(), engine: EngineKind::Wslc, syft_version: None, generated_ms: 1, os: None, layers: 0, packages: vec![] };
        persist::write_json(&report_path(&dir, &stem), &saved).unwrap();
        for f in SbomFormat::ALL {
            fs::write(sbom_path(&dir, &stem, f), f.suffix()).unwrap();
        }
        assert_eq!(scan_input(&data, EngineKind::Wslc, "sha256:abc123", ScannerKind::Grype), Some(dir.join("wslc-abc123.syft.json")));
        assert_eq!(scan_input(&data, EngineKind::Wslc, "abc123", ScannerKind::Trivy), None, "an SBOM saved before Trivy's copy existed: Trivy reads the image");
        fs::write(trivy_path(&dir, &stem), "{}").unwrap();
        assert_eq!(scan_input(&data, EngineKind::Wslc, "abc123", ScannerKind::Trivy), Some(dir.join("wslc-abc123.trivy.cdx.json")));
        assert_eq!(scan_input(&data, EngineKind::Docker, "abc123", ScannerKind::Grype), None, "each engine keeps its own");
        assert!(export(&data, EngineKind::Wslc, "abc123", SbomFormat::Spdx, &data.join("out.exe")).is_err());
        export(&data, EngineKind::Wslc, "abc123", SbomFormat::Spdx, &data.join("app.spdx.json")).unwrap();
        assert_eq!(fs::read_to_string(data.join("app.spdx.json")).unwrap(), "spdx.json");

        // A newer build of the same image replaces what was saved for the old one.
        forget_older(&dir, EngineKind::Wslc, "app:1", "wslc-def456");
        assert!(report(&data, EngineKind::Wslc, "abc123").is_none() && !sbom_path(&dir, &stem, SbomFormat::Syft).exists());
        let _ = fs::remove_dir_all(&data);
    }
}
