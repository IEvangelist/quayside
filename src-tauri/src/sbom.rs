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
/// from Syft's JSON. Trivy doesn't: Syft's CycloneDX lacks the source-package details Trivy matches
/// Debian and Alpine advisories by (python:3.12-slim gave 45 findings from it, 208 from the image),
/// so Trivy always reads the image.
pub fn scan_input(data_dir: &Path, engine: EngineKind, image_id: &str, scanner: ScannerKind) -> Option<PathBuf> {
    match scanner {
        ScannerKind::Grype => sbom_file(data_dir, engine, image_id, SbomFormat::Syft),
        ScannerKind::Trivy => None,
    }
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
    let work = std::env::temp_dir().join(format!("quayside-sbom-{}", now_ms()));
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
        assert_eq!(scan_input(&data, EngineKind::Wslc, "abc123", ScannerKind::Trivy), None, "Trivy misses findings in Syft's SBOMs");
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
