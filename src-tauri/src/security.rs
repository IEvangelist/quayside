//! Image vulnerability scanning with Trivy or Grype. Images are exported with the engine's own
//! `save`, so scanning works the same on every engine, including WSL Containers; when Syft has
//! already made an SBOM of the image (`sbom.rs`), a Grype scan reads that instead. Reports are kept
//! per image so the fleet view can show what's known without rescanning.
//!
//! Quayside can also fetch Trivy, Grype and Syft for you: it downloads the official release into
//! its own data folder (nothing system-wide), verifies the SHA-256 from the release's checksum
//! file, and uses it from there.

use crate::locks::LockExt;
use crate::telemetry::TimedSend;
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    time::Duration,
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio_util::sync::CancellationToken;

use crate::{
    engine::{
        Backend,
        build::now_ms,
        cli::find_executable,
        error::{EngineError, EngineResult},
        images::ImageFileOp,
        model::EngineKind,
    },
    http::{json_capped, read_capped_with, text_capped},
    persist,
    streams::{Signal, stream_lines},
};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ScannerKind {
    Trivy,
    Grype,
}

impl ScannerKind {
    pub(crate) fn exe(self) -> &'static str {
        match self {
            Self::Trivy => "trivy",
            Self::Grype => "grype",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Trivy => "Trivy",
            Self::Grype => "Grype",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Scanner {
    pub kind: ScannerKind,
    pub path: String,
    pub version: Option<String>,
    /// Installed by Quayside into its data folder.
    pub managed: bool,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Critical,
    High,
    Medium,
    Low,
    Unknown,
}

impl Severity {
    fn parse(s: &str) -> Self {
        match s.to_ascii_lowercase().as_str() {
            "critical" => Self::Critical,
            "high" => Self::High,
            "medium" => Self::Medium,
            "low" | "negligible" => Self::Low,
            _ => Self::Unknown,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Vulnerability {
    pub id: String,
    pub severity: Severity,
    pub package: String,
    pub installed: String,
    pub fixed: Option<String>,
    pub title: Option<String>,
    pub url: Option<String>,
    /// Which scanners found it and how each rated it; `severity` is the most severe of these.
    /// Empty in reports saved before scans joined every installed scanner.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ratings: Vec<Rating>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct Rating {
    pub scanner: ScannerKind,
    pub severity: Severity,
}

/// One scanner's part in a scan: how many findings it reported, or why it couldn't run.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ScanRun {
    pub kind: ScannerKind,
    pub version: Option<String>,
    pub found: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Summary {
    pub critical: usize,
    pub high: usize,
    pub medium: usize,
    pub low: usize,
    pub unknown: usize,
    /// How many have a fixed version available.
    pub fixable: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanReport {
    pub image: String,
    pub image_id: Option<String>,
    pub engine: EngineKind,
    /// The first scanner that ran; `scanners` lists every one.
    pub scanner: ScannerKind,
    pub scanner_version: Option<String>,
    pub scanned_ms: u64,
    pub summary: Summary,
    pub vulnerabilities: Vec<Vulnerability>,
    /// Every scanner the scan used, including any that failed. Filled in from `scanner` for
    /// reports saved by 0.1.0, which ran one.
    #[serde(default)]
    pub scanners: Vec<ScanRun>,
}

impl ScanReport {
    fn backfill(mut self) -> Self {
        if self.scanners.is_empty() {
            let s = &self.summary;
            self.scanners.push(ScanRun {
                kind: self.scanner,
                version: self.scanner_version.clone(),
                found: s.critical + s.high + s.medium + s.low + s.unknown,
                error: None,
            });
        }
        self
    }
}

// ───────────── Parsing ─────────────

fn summarize(list: &[Vulnerability]) -> Summary {
    let mut s = Summary::default();
    for v in list {
        match v.severity {
            Severity::Critical => s.critical += 1,
            Severity::High => s.high += 1,
            Severity::Medium => s.medium += 1,
            Severity::Low => s.low += 1,
            Severity::Unknown => s.unknown += 1,
        }
        if v.fixed.is_some() {
            s.fixable += 1;
        }
    }
    s
}

/// Most severe first, fixable before unfixable, then by ID; duplicates (the same CVE in the same
/// package reported by several layers) collapse to one.
fn tidy(mut list: Vec<Vulnerability>) -> Vec<Vulnerability> {
    list.sort_by(|a, b| a.severity.cmp(&b.severity).then(b.fixed.is_some().cmp(&a.fixed.is_some())).then(a.id.cmp(&b.id)).then(a.package.cmp(&b.package)));
    list.dedup_by(|a, b| a.id == b.id && a.package == b.package && a.installed == b.installed);
    list
}

/// Joins each scanner's findings: the same ID in the same package version is one row, rated as
/// severely as any scanner rated it, with each scanner's own rating kept alongside.
pub fn merge(runs: Vec<(ScannerKind, Vec<Vulnerability>)>) -> Vec<Vulnerability> {
    let mut joined: Vec<Vulnerability> = Vec::new();
    let mut index: std::collections::HashMap<(String, String, String), usize> = std::collections::HashMap::new();
    for (scanner, list) in runs {
        for v in list {
            let rating = Rating { scanner, severity: v.severity };
            match index.get(&(v.id.clone(), v.package.clone(), v.installed.clone())) {
                Some(&i) => {
                    let row = &mut joined[i];
                    // Severity orders most severe first, with Unknown last.
                    row.severity = row.severity.min(v.severity);
                    row.fixed = row.fixed.take().or(v.fixed);
                    row.title = row.title.take().or(v.title);
                    row.url = row.url.take().or(v.url);
                    if !row.ratings.iter().any(|r| r.scanner == scanner) {
                        row.ratings.push(rating);
                    }
                }
                None => {
                    index.insert((v.id.clone(), v.package.clone(), v.installed.clone()), joined.len());
                    joined.push(Vulnerability { ratings: vec![rating], ..v });
                }
            }
        }
    }
    tidy(joined)
}

#[derive(Deserialize)]
struct TrivyReport {
    #[serde(rename = "Results", default)]
    results: Vec<TrivyResult>,
}

#[derive(Deserialize)]
struct TrivyResult {
    #[serde(rename = "Vulnerabilities", default)]
    vulnerabilities: Option<Vec<TrivyVuln>>,
}

#[derive(Deserialize)]
struct TrivyVuln {
    #[serde(rename = "VulnerabilityID")]
    id: String,
    #[serde(rename = "PkgName", default)]
    package: String,
    #[serde(rename = "InstalledVersion", default)]
    installed: String,
    #[serde(rename = "FixedVersion", default)]
    fixed: Option<String>,
    #[serde(rename = "Severity", default)]
    severity: String,
    #[serde(rename = "Title", default)]
    title: Option<String>,
    #[serde(rename = "PrimaryURL", default)]
    url: Option<String>,
}

pub fn parse_trivy(json: &str) -> EngineResult<Vec<Vulnerability>> {
    let report: TrivyReport = serde_json::from_str(json).map_err(|e| EngineError::Command { message: "Trivy's report couldn't be read.".into(), detail: Some(e.to_string()) })?;
    Ok(tidy(
        report
            .results
            .into_iter()
            .flat_map(|r| r.vulnerabilities.unwrap_or_default())
            .map(|v| Vulnerability {
                id: v.id,
                severity: Severity::parse(&v.severity),
                package: v.package,
                installed: v.installed,
                fixed: v.fixed.filter(|f| !f.trim().is_empty()),
                title: v.title.filter(|t| !t.trim().is_empty()),
                url: v.url,
                ratings: Vec::new(),
            })
            .collect(),
    ))
}

#[derive(Deserialize)]
struct GrypeReport {
    #[serde(default)]
    matches: Vec<GrypeMatch>,
}

#[derive(Deserialize)]
struct GrypeMatch {
    vulnerability: GrypeVuln,
    /// The same issue under other IDs; for language packages Grype leads with a GHSA and lists the CVE here.
    #[serde(rename = "relatedVulnerabilities", default)]
    related: Vec<GrypeRelated>,
    artifact: GrypeArtifact,
}

#[derive(Deserialize)]
struct GrypeVuln {
    id: String,
    #[serde(default)]
    severity: String,
    #[serde(rename = "dataSource", default)]
    data_source: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    fix: Option<GrypeFix>,
}

#[derive(Deserialize)]
struct GrypeRelated {
    id: String,
}

#[derive(Deserialize)]
struct GrypeFix {
    #[serde(default)]
    versions: Vec<String>,
}

#[derive(Deserialize)]
struct GrypeArtifact {
    name: String,
    #[serde(default)]
    version: String,
}

pub fn parse_grype(json: &str) -> EngineResult<Vec<Vulnerability>> {
    let report: GrypeReport = serde_json::from_str(json).map_err(|e| EngineError::Command { message: "Grype's report couldn't be read.".into(), detail: Some(e.to_string()) })?;
    Ok(tidy(
        report
            .matches
            .into_iter()
            .map(|m| Vulnerability {
                // Report the CVE when there is one, as Trivy does, so both scanners' findings line up.
                id: if m.vulnerability.id.starts_with("CVE-") {
                    m.vulnerability.id
                } else {
                    m.related.iter().find(|r| r.id.starts_with("CVE-")).map(|r| r.id.clone()).unwrap_or(m.vulnerability.id)
                },
                severity: Severity::parse(&m.vulnerability.severity),
                package: m.artifact.name,
                installed: m.artifact.version,
                fixed: m.vulnerability.fix.and_then(|f| f.versions.into_iter().next()),
                title: m.vulnerability.description.map(|d| d.lines().next().unwrap_or_default().chars().take(160).collect()),
                url: m.vulnerability.data_source,
                ratings: Vec::new(),
            })
            .collect(),
    ))
}

// ───────────── Scanners ─────────────

pub(crate) fn tools_dir(data_dir: &Path) -> PathBuf {
    crate::places::under(data_dir, "tools")
}

pub(crate) fn exe_name(name: &str) -> String {
    if cfg!(windows) { format!("{name}.exe") } else { name.to_string() }
}

/// `Version: 0.77.0` (Trivy) or `Version:  0.124.0` (Grype) → the number.
pub fn parse_version(output: &str) -> Option<String> {
    output
        .lines()
        .find_map(|l| l.trim().strip_prefix("Version:").map(|v| v.trim().to_string()))
        .or_else(|| output.split_whitespace().find(|w| w.chars().next().is_some_and(|c| c.is_ascii_digit()) && w.contains('.')).map(str::to_string))
        .map(|v| v.trim_start_matches('v').to_string())
}

/// A tool Quayside can run (`trivy`, `grype`, `syft`): its own copy first, then one on PATH or
/// from WinGet. The flag says whether it's Quayside's copy.
pub(crate) async fn locate(data_dir: &Path, exe: &str) -> Option<(PathBuf, bool, Option<String>)> {
    let managed = tools_dir(data_dir).join(exe_name(exe));
    let winget = std::env::var_os("LOCALAPPDATA").map(|l| PathBuf::from(l).join("Microsoft").join("WinGet").join("Links").join(exe_name(exe)));
    let fallbacks: Vec<String> = winget.iter().map(|p| p.to_string_lossy().into_owned()).collect();
    let name = exe.to_string();
    // Searching PATH touches the disk once per folder, some of which can be slow network shares.
    let (path, is_managed) = tokio::task::spawn_blocking(move || {
        let fallback_refs: Vec<&str> = fallbacks.iter().map(String::as_str).collect();
        if managed.is_file() { (Some(managed), true) } else { (find_executable(&name, &fallback_refs), false) }
    })
    .await
    .ok()?;
    let path = path?;
    let version = version_of(&path).await;
    Some((path, is_managed, version))
}

/// A tool's `--version` answer, for the copy at a path with this size and modified time.
type VersionSeen = (PathBuf, u64, Option<std::time::SystemTime>, Option<String>);

/// What `<tool> --version` said, by path, size and modified time. Starting a tool can take seconds
/// (Windows scans a new executable on its first run), and the scanner list is read on every visit
/// to Security, so each copy of a tool is asked once.
static VERSIONS: std::sync::Mutex<Vec<VersionSeen>> = std::sync::Mutex::new(Vec::new());

pub(crate) async fn version_of(path: &Path) -> Option<String> {
    let meta = fs::metadata(path).ok();
    let (len, modified) = (meta.as_ref().map_or(0, fs::Metadata::len), meta.and_then(|m| m.modified().ok()));
    if let Some((.., cached)) = VERSIONS.lock_safe().iter().find(|(p, l, m, _)| p == path && *l == len && *m == modified) {
        return cached.clone();
    }
    let version = crate::engine::cli::run(path, &["--version".to_string()], Duration::from_secs(20)).await.ok().and_then(|o| parse_version(&o));
    let mut cache = VERSIONS.lock_safe();
    cache.retain(|(p, ..)| p != path);
    cache.push((path.to_path_buf(), len, modified, version.clone()));
    version
}

/// Installed scanners, Quayside's own copy first.
pub async fn detect(data_dir: &Path) -> Vec<Scanner> {
    let (trivy, grype) = tokio::join!(locate(data_dir, ScannerKind::Trivy.exe()), locate(data_dir, ScannerKind::Grype.exe()));
    [(ScannerKind::Trivy, trivy), (ScannerKind::Grype, grype)]
        .into_iter()
        .filter_map(|(kind, found)| found.map(|(path, managed, version)| Scanner { kind, path: path.to_string_lossy().into_owned(), version, managed }))
        .collect()
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
}

/// Release metadata and checksum files are small; the limits only stop a broken or hostile server.
const MAX_RELEASE_JSON: u64 = 4 << 20;
const MAX_CHECKSUMS: u64 = 1 << 20;
/// Trivy's and Grype's Windows archives are well under this.
const MAX_ARCHIVE: u64 = 300 << 20;
/// The executable inside, which a malformed archive could claim is any size.
pub(crate) const MAX_EXECUTABLE: u64 = 1 << 30;

pub(crate) fn http() -> EngineResult<reqwest::Client> {
    crate::http::client(crate::http::Purpose::Download(Some(Duration::from_secs(600)))).map_err(|e| EngineError::Io(e.to_string()))
}

/// Where a tool's Windows build comes from, so one verified installer serves the scanners and Syft.
pub(crate) struct ReleaseSpec {
    pub name: &'static str,
    pub repo: &'static str,
    /// The executable's name without `.exe`.
    pub exe: &'static str,
    pub zip: fn(&str) -> String,
    pub checksums: fn(&str) -> String,
    /// A fixed release and the SHA-256 of its Windows archive, copied from that release's checksum
    /// file; without one, the latest release is checked against the checksum file it publishes.
    pub pinned: Option<Pinned>,
}

#[derive(Clone, Copy)]
pub(crate) struct Pinned {
    pub version: &'static str,
    pub sha256: &'static str,
}

/// The scanner releases Quayside downloads, and their Windows archives' SHA-256 from each release's
/// checksums. Offline bundles carry these and nothing else.
pub(crate) const TRIVY: Pinned = Pinned { version: "0.77.0", sha256: "a9edb7f1fa8cc1617368dc9012a949448f37e0649f3995028bf15d0915115ceb" };
pub(crate) const GRYPE: Pinned = Pinned { version: "0.124.0", sha256: "e9d699622f579ee1b0d59b2bac2a1acdde839a47f7fe38226310c694c278bcbb" };

pub(crate) fn release_spec(kind: ScannerKind) -> ReleaseSpec {
    match kind {
        ScannerKind::Trivy => ReleaseSpec {
            name: "Trivy",
            repo: "aquasecurity/trivy",
            exe: "trivy",
            zip: |v| format!("trivy_{v}_windows-64bit.zip"),
            checksums: |v| format!("trivy_{v}_checksums.txt"),
            pinned: Some(TRIVY),
        },
        ScannerKind::Grype => ReleaseSpec {
            name: "Grype",
            repo: "anchore/grype",
            exe: "grype",
            zip: |v| format!("grype_{v}_windows_amd64.zip"),
            checksums: |v| format!("grype_{v}_checksums.txt"),
            pinned: Some(GRYPE),
        },
    }
}

/// A scanner's pinned release.
pub(crate) fn pinned_scanner(kind: ScannerKind) -> Pinned {
    match kind {
        ScannerKind::Trivy => TRIVY,
        ScannerKind::Grype => GRYPE,
    }
}

/// The expected SHA-256 for `file` from a `checksums.txt` (`<hex>  <name>` per line).
pub fn expected_sha256(checksums: &str, file: &str) -> Option<String> {
    checksums.lines().find_map(|l| {
        let mut parts = l.split_whitespace();
        let (hash, name) = (parts.next()?, parts.next()?);
        (name.trim_start_matches('*') == file && hash.len() == 64).then(|| hash.to_ascii_lowercase())
    })
}

/// Downloads a scanner's pinned release into Quayside's tools folder, verified against its checksum.
pub async fn install(data_dir: &Path, kind: ScannerKind, token: &CancellationToken, log: &mut (dyn FnMut(String) + Send)) -> EngineResult<()> {
    install_release(data_dir, &release_spec(kind), token, log).await
}

/// The download URL for a pinned release's archive.
pub(crate) fn pinned_url(spec: &ReleaseSpec, pin: &Pinned) -> String {
    format!("https://github.com/{}/releases/download/v{}/{}", spec.repo, pin.version, (spec.zip)(pin.version))
}

/// Downloads a tool into Quayside's tools folder: the pinned release when the spec has one, else the
/// latest. Either way the archive must match its published SHA-256 before anything is unpacked.
pub(crate) async fn install_release(data_dir: &Path, spec: &ReleaseSpec, token: &CancellationToken, log: &mut (dyn FnMut(String) + Send)) -> EngineResult<()> {
    let name = spec.name;
    if !cfg!(windows) {
        return Err(EngineError::Unsupported(format!("Install {name} with your package manager, like `brew install {}`, then check again.", spec.exe)));
    }
    let (version, _, bytes) = fetch_release(spec, token, log).await?;
    let blocking = |e: tokio::task::JoinError| EngineError::Io(e.to_string());
    let exe = exe_name(spec.exe);
    let dir = tools_dir(data_dir);
    let installed = dir.join(&exe);
    tokio::task::spawn_blocking(move || unpack(bytes, name, &exe, &dir)).await.map_err(blocking)??;
    // A new executable's first start waits on the antivirus scan; that wait belongs to this job,
    // not to whoever next opens Security.
    log(format!("Checking {name} runs…"));
    let _ = version_of(&installed).await;
    log(format!("{name} {version} is ready"));
    Ok(())
}

/// Downloads a tool's Windows release archive, the pinned one or the latest, checked against its
/// published SHA-256: its version, the archive's file name and its bytes. Offline bundles carry it.
pub(crate) async fn fetch_release(
    spec: &ReleaseSpec,
    token: &CancellationToken,
    log: &mut (dyn FnMut(String) + Send),
) -> EngineResult<(String, String, Vec<u8>)> {
    let name = spec.name;
    let net = |e: &dyn std::fmt::Display| EngineError::Command { message: format!("Couldn't download {name}."), detail: Some(e.to_string()) };
    let client = http()?;
    let (version, zip_url, expected) = match spec.pinned {
        Some(pin) => (pin.version.to_string(), pinned_url(spec, &pin), pin.sha256.to_ascii_lowercase()),
        None => {
            log(format!("Finding the latest {name} release…"));
            let response = client
                .get(crate::org::mirror::url(&format!("https://api.github.com/repos/{}/releases/latest", spec.repo)))
                .header("Accept", "application/vnd.github+json")
                .send_timed()
                .await
                .and_then(reqwest::Response::error_for_status)
                .map_err(|e| net(&e))?;
            let release: Release = json_capped(response, MAX_RELEASE_JSON).await.map_err(|e| net(&e))?;
            let version = release.tag_name.trim_start_matches('v').to_string();
            let zip_name = (spec.zip)(&version);
            let sums_name = (spec.checksums)(&version);
            let url = |file: &str| release.assets.iter().find(|a| a.name == file).map(|a| a.browser_download_url.clone());
            let (Some(zip_url), Some(sums_url)) = (url(&zip_name), url(&sums_name)) else {
                return Err(EngineError::Command { message: format!("{name} {version} has no Windows download."), detail: None });
            };
            let response =
                client.get(crate::org::mirror::url(&sums_url)).send_timed().await.and_then(reqwest::Response::error_for_status).map_err(|e| net(&e))?;
            let sums = text_capped(response, MAX_CHECKSUMS).await.map_err(|e| net(&e))?;
            let expected = expected_sha256(&sums, &zip_name).ok_or_else(|| EngineError::Command { message: format!("{name}'s checksum file doesn't list the download."), detail: None })?;
            (version, zip_url, expected)
        }
    };

    log(format!("Downloading {name} {version}…"));
    let response = client.get(crate::org::mirror::url(&zip_url)).send_timed().await.and_then(reqwest::Response::error_for_status).map_err(|e| net(&e))?;
    let mut last_tenth = 0;
    let download = read_capped_with(response, MAX_ARCHIVE, |received, total| {
        if let Some(total) = total.filter(|t| *t > 0) {
            let tenth = received * 10 / total;
            if tenth > last_tenth {
                last_tenth = tenth;
                log(format!("Downloaded {}%", tenth * 10));
            }
        }
    });
    let bytes = tokio::select! {
        bytes = download => bytes.map_err(|e| net(&e))?,
        () = token.cancelled() => return Err(EngineError::Cancelled),
    };

    // Hashing and unpacking a 100 MB archive takes seconds; it runs on the blocking pool so the
    // async workers stay free for everything else the window asks for meanwhile.
    let blocking = |e: tokio::task::JoinError| EngineError::Io(e.to_string());
    let (bytes, actual) = tokio::task::spawn_blocking(move || {
        let actual = sha256_hex(&bytes);
        (bytes, actual)
    })
    .await
    .map_err(blocking)?;
    if actual != expected {
        return Err(EngineError::Command { message: format!("The {name} download didn't match its published checksum, so Quayside discarded it."), detail: Some(format!("expected {expected}, got {actual}")) });
    }
    log("Checksum verified".into());
    let file = zip_url.rsplit('/').next().unwrap_or_default().to_string();
    Ok((version, file, bytes))
}

/// Copies the executable out of a verified archive into the tools folder.
pub(crate) fn unpack(bytes: Vec<u8>, name: &str, exe: &str, dir: &Path) -> EngineResult<()> {
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| EngineError::Io(e.to_string()))?;
    let entry = archive.by_name(exe).map_err(|_| EngineError::Command { message: format!("The {name} download didn't contain {exe}."), detail: None })?;
    let too_large = || EngineError::Command { message: format!("{exe} in the {name} download is larger than Quayside allows."), detail: None };
    if entry.size() > MAX_EXECUTABLE {
        return Err(too_large());
    }
    fs::create_dir_all(dir).map_err(|e| EngineError::Io(e.to_string()))?;
    let tmp = dir.join(format!("{exe}.download"));
    // The declared size can lie, so the copy itself is capped too.
    let written = fs::File::create(&tmp).and_then(|mut out| {
        let copied = std::io::copy(&mut entry.take(MAX_EXECUTABLE + 1), &mut out)?;
        out.sync_all()?;
        Ok(copied)
    });
    let result = match written {
        Ok(n) if n > MAX_EXECUTABLE => Err(too_large()),
        Ok(_) => {
            let installed = dir.join(exe);
            fs::rename(&tmp, &installed).map_err(|e| EngineError::Io(e.to_string()))?;
            // What `programs` checks it against when another account could have changed it.
            let sha256 = crate::programs::sha256_file(&installed).map_err(|e| EngineError::Io(e.to_string()))?;
            crate::programs::record(&installed, &sha256);
            Ok(())
        }
        Err(e) => Err(EngineError::Io(e.to_string())),
    };
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

/// Removes Quayside's own copy of a scanner (never one installed another way).
pub fn uninstall(data_dir: &Path, kind: ScannerKind) -> EngineResult<()> {
    remove_tool(data_dir, kind.exe())
}

/// Removes Quayside's own copy of a tool (never one installed another way).
pub(crate) fn remove_tool(data_dir: &Path, exe: &str) -> EngineResult<()> {
    let path = tools_dir(data_dir).join(exe_name(exe));
    if path.is_file() {
        fs::remove_file(path).map_err(|e| EngineError::Io(e.to_string()))?;
    }
    Ok(())
}

// ───────────── Scanning and reports ─────────────

pub fn reports_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("scans")
}

/// How an engine's saved scans begin their file names: `docker-ghcr.io_a_b_1.json`.
fn file_tag(engine: EngineKind) -> &'static str {
    match engine {
        EngineKind::Wslc => "wslc",
        EngineKind::Docker => "docker",
        EngineKind::Podman => "podman",
        EngineKind::Apple => "apple",
        EngineKind::WindowsContainers => "windows",
    }
}

/// A file name for an image reference: `ghcr.io/a/b:1` → `ghcr.io_a_b_1`.
fn report_file(data_dir: &Path, engine: EngineKind, image: &str) -> PathBuf {
    let safe: String = image.chars().map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '-' { c } else { '_' }).collect();
    reports_dir(data_dir).join(format!("{}-{safe}.json", file_tag(engine)))
}

pub fn report(data_dir: &Path, engine: EngineKind, image: &str) -> Option<ScanReport> {
    persist::load_json::<ScanReport>(&report_file(data_dir, engine, image)).map(ScanReport::backfill)
}

/// What the list of saved scans needs from one: everything but its findings, the bulk of the file,
/// which are skipped unread.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Totals {
    image: String,
    image_id: Option<String>,
    engine: EngineKind,
    scanner: ScannerKind,
    scanner_version: Option<String>,
    scanned_ms: u64,
    summary: Summary,
    #[serde(default)]
    scanners: Vec<ScanRun>,
}

impl From<Totals> for ScanReport {
    fn from(t: Totals) -> Self {
        let Totals { image, image_id, engine, scanner, scanner_version, scanned_ms, summary, scanners } = t;
        ScanReport { image, image_id, engine, scanner, scanner_version, scanned_ms, summary, vulnerabilities: Vec::new(), scanners }.backfill()
    }
}

/// Each saved scan's totals as last read, by file, with the modified time and size they were read
/// at. A file that didn't read is kept as None, so it isn't parsed again until it changes.
type TotalsSeen = (Option<std::time::SystemTime>, u64, Option<ScanReport>);
static TOTALS: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<PathBuf, TotalsSeen>>> = std::sync::LazyLock::new(Default::default);
/// A file written this recently may be written again without its time moving, so it's read each time.
const SETTLED: Duration = Duration::from_secs(2);

/// Every saved report for an engine, without the full vulnerability lists. Only that engine's files
/// are opened, and each is read again only once it changes.
pub fn reports(data_dir: &Path, engine: EngineKind) -> Vec<ScanReport> {
    let dir = reports_dir(data_dir);
    let Ok(entries) = fs::read_dir(&dir) else { return Vec::new() };
    let tag = format!("{}-", file_tag(engine));
    let now = std::time::SystemTime::now();
    let mut seen = TOTALS.lock_safe();
    let mut listed = std::collections::HashSet::new();
    let mut list = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !name.starts_with(&tag) || !name.ends_with(".json") {
            continue;
        }
        let (path, meta) = (entry.path(), entry.metadata().ok());
        let (modified, len) = (meta.as_ref().and_then(|m| m.modified().ok()), meta.as_ref().map_or(0, |m| m.len()));
        let report = match seen.get(&path) {
            Some((m, l, report)) if *m == modified && *l == len => report.clone(),
            _ => {
                let report = persist::load_json::<Totals>(&path).map(ScanReport::from);
                if modified.is_some_and(|m| m + SETTLED <= now) {
                    seen.insert(path.clone(), (modified, len, report.clone()));
                }
                report
            }
        };
        list.extend(report.filter(|r| r.engine == engine));
        listed.insert(path);
    }
    // Scans removed since go too.
    seen.retain(|path, _| {
        path.parent() != Some(dir.as_path()) || !path.file_name().is_some_and(|n| n.to_string_lossy().starts_with(&tag)) || listed.contains(path)
    });
    list
}

/// What a scanner reads: the image exported with the engine's `save`, or an SBOM Syft already made
/// of it, which skips exporting the image again (see `sbom::scan_input` for when that's used).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScanInput<'a> {
    Archive(&'a Path),
    Sbom(&'a Path),
}

/// The scanner's command line for `input`, writing its JSON report to `out`.
pub fn scan_args(kind: ScannerKind, input: ScanInput, out: &Path, trivy_cache: Option<&Path>) -> Vec<String> {
    let out = out.to_string_lossy().into_owned();
    let mut args: Vec<String> = match (kind, input) {
        // The first run downloads Trivy's vulnerability database into its cache.
        (ScannerKind::Trivy, ScanInput::Archive(tar)) => vec!["image".into(), "--input".into(), tar.to_string_lossy().into_owned()],
        (ScannerKind::Trivy, ScanInput::Sbom(sbom)) => vec!["sbom".into(), sbom.to_string_lossy().into_owned()],
        (ScannerKind::Grype, ScanInput::Archive(tar)) => vec![format!("docker-archive:{}", tar.to_string_lossy())],
        (ScannerKind::Grype, ScanInput::Sbom(sbom)) => vec![format!("sbom:{}", sbom.to_string_lossy())],
    };
    match kind {
        ScannerKind::Trivy => {
            args.extend(["--scanners".into(), "vuln".into(), "--format".into(), "json".into(), "--output".into(), out, "--quiet".into()]);
            if let Some(cache) = trivy_cache {
                args.extend(["--cache-dir".into(), cache.to_string_lossy().into_owned()]);
            }
        }
        ScannerKind::Grype => args.extend(["-o".into(), "json".into(), "--file".into(), out, "-q".into()]),
    }
    args
}

/// Exports `image` with the engine's own `save`, the way every engine can, to `tar`.
pub(crate) async fn export_image(backend: &Backend, image: &str, tar: &Path, token: &CancellationToken, log: &mut (dyn FnMut(String) + Send)) -> EngineResult<()> {
    log(format!("Exporting {image}…"));
    let save = backend.args_file_op(&ImageFileOp::Save { references: vec![image.to_string()], path: tar.to_string_lossy().into_owned() })?;
    stream_lines(&backend.exe, &save, token.clone(), |_| {}).await
}

/// Runs one scanner on `input` and reads its findings.
pub(crate) async fn run_scanner(
    scanner: &Scanner,
    input: ScanInput<'_>,
    work: &Path,
    token: &CancellationToken,
    log: &mut (dyn FnMut(String) + Send),
) -> EngineResult<Vec<Vulnerability>> {
    log(format!("Scanning with {}…", scanner.kind.name()));
    let out = work.join(format!("{}.json", scanner.kind.exe()));
    // With a data folder chosen, Trivy's vulnerability database lives there too. An offline
    // bundle's databases come first, and the scanners don't try to update them.
    let offline = crate::org::bundle::databases();
    let trivy_cache = offline.trivy.clone().or_else(|| crate::places::folder().map(|folder| folder.join("tools").join("trivy-cache")));
    let mut args = scan_args(scanner.kind, input, &out, trivy_cache.as_deref());
    args.extend(crate::org::bundle::scanner_args(scanner.kind, &offline));
    let mut last_error = String::new();
    stream_lines(Path::new(&scanner.path), &args, token.clone(), |signal| {
        if let Signal::Line { text, .. } = signal {
            let text = crate::engine::parse::strip_ansi(&text).trim().to_string();
            if text.is_empty() {
                return;
            }
            if text.contains("Downloading") || text.contains("DB") {
                log("Updating the vulnerability database…".into());
            }
            if text.to_ascii_lowercase().contains("error") || text.contains("FATAL") {
                last_error = text;
            }
        }
    })
    .await
    .map_err(|e| match e {
        EngineError::Command { detail, .. } if !last_error.is_empty() => EngineError::Command { message: last_error.clone(), detail },
        other => other,
    })?;
    let json = fs::read_to_string(&out).map_err(|e| EngineError::Io(e.to_string()))?;
    match scanner.kind {
        ScannerKind::Trivy => parse_trivy(&json),
        ScannerKind::Grype => parse_grype(&json),
    }
}

/// What each scanner found, joined: the runs (with any errors) and the merged findings. Fails
/// only when no scanner finished, with the first scanner's error.
fn join_results(results: Vec<(&Scanner, EngineResult<Vec<Vulnerability>>)>) -> EngineResult<(Vec<ScanRun>, Vec<Vulnerability>)> {
    let mut runs = Vec::new();
    let mut found = Vec::new();
    let mut first_error = None;
    for (scanner, result) in results {
        match result {
            Ok(list) => {
                runs.push(ScanRun { kind: scanner.kind, version: scanner.version.clone(), found: list.len(), error: None });
                found.push((scanner.kind, list));
            }
            Err(e) => {
                runs.push(ScanRun { kind: scanner.kind, version: scanner.version.clone(), found: 0, error: Some(e.to_string()) });
                first_error.get_or_insert(e);
            }
        }
    }
    if found.is_empty() {
        return Err(first_error.unwrap_or_else(|| EngineError::InvalidInput("Install Trivy or Grype to scan images.".into())));
    }
    Ok((runs, merge(found)))
}

/// The scanners a scan uses: just the one asked for when it's installed, otherwise every installed one.
pub fn choose(found: Vec<Scanner>, wanted: Option<ScannerKind>) -> Vec<Scanner> {
    match wanted.and_then(|k| found.iter().find(|s| s.kind == k)) {
        Some(one) => vec![one.clone()],
        None => found,
    }
}

/// Scans `image` with every scanner in `scanners`, one after another, and saves the joined
/// report. The image is exported at most once; a scanner with a saved SBOM reads that instead.
pub async fn scan(
    backend: &Backend,
    data_dir: &Path,
    scanners: &[Scanner],
    image: &str,
    image_id: Option<String>,
    token: &CancellationToken,
    log: &mut (dyn FnMut(String) + Send),
) -> EngineResult<ScanReport> {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let work = std::env::temp_dir().join(format!("quayside-scan-{}-{}-{seq}", std::process::id(), now_ms()));
    fs::create_dir_all(&work).map_err(|e| EngineError::Io(e.to_string()))?;
    let tar = work.join("image.tar");
    let result = async {
        let mut exported = false;
        let mut results = Vec::new();
        for scanner in scanners {
            let sbom = image_id.as_deref().and_then(|id| crate::sbom::scan_input(data_dir, backend.kind, id, scanner.kind));
            let input = match &sbom {
                Some(path) => {
                    log(format!("Using the SBOM saved for {image}…"));
                    ScanInput::Sbom(path)
                }
                None => {
                    if !exported {
                        export_image(backend, image, &tar, token, log).await?;
                        exported = true;
                    }
                    ScanInput::Archive(&tar)
                }
            };
            let result = run_scanner(scanner, input, &work, token, log).await;
            if token.is_cancelled() || matches!(result, Err(EngineError::Cancelled)) {
                return Err(EngineError::Cancelled);
            }
            if let Err(e) = &result {
                log(format!("{} couldn't finish: {e}", scanner.kind.name()));
            }
            results.push((scanner, result));
        }
        let (runs, vulnerabilities) = join_results(results)?;
        let first = runs.iter().find(|r| r.error.is_none()).cloned().unwrap_or_else(|| runs[0].clone());
        let report = ScanReport {
            image: image.to_string(),
            image_id,
            engine: backend.kind,
            scanner: first.kind,
            scanner_version: first.version,
            scanned_ms: now_ms(),
            summary: summarize(&vulnerabilities),
            vulnerabilities,
            scanners: runs,
        };
        let json = serde_json::to_vec(&report).map_err(|e| EngineError::Io(e.to_string()))?;
        persist::write_atomic(&report_file(data_dir, backend.kind, image), &json).map_err(|e| EngineError::Io(format!("Couldn't save the scan report: {e}")))?;
        let s = &report.summary;
        log(format!("{} critical, {} high, {} medium, {} low", s.critical, s.high, s.medium, s.low));
        Ok(report)
    }
    .await;
    let _ = fs::remove_dir_all(&work);
    result
}

/// Lowercase hex SHA-256, the form scanner releases publish their checksums in.
pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_tool_is_asked_its_version_once_until_it_changes() {
        let dir = std::env::temp_dir().join(format!("quayside-version-{}-{}", std::process::id(), now_ms()));
        fs::create_dir_all(&dir).unwrap();
        // Not a program: asking it anything fails, so a version can only come from the cache.
        let tool = dir.join(exe_name("not-a-tool"));
        fs::write(&tool, "x").unwrap();
        let meta = fs::metadata(&tool).unwrap();
        VERSIONS.lock_safe().push((tool.clone(), meta.len(), meta.modified().ok(), Some("9.9.9".into())));
        assert_eq!(version_of(&tool).await.as_deref(), Some("9.9.9"));

        fs::write(&tool, "a new copy").unwrap();
        assert_eq!(version_of(&tool).await, None, "a replaced file is asked again");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn reads_scan_reports_written_by_0_1_0() {
        let report: ScanReport = serde_json::from_str(include_str!("../tests/fixtures/v0.1.0/scan.json")).unwrap();
        assert_eq!((report.summary.high, report.vulnerabilities.len()), (2, 2));
        let report = report.backfill();
        assert_eq!(report.scanners, [ScanRun { kind: ScannerKind::Trivy, version: Some("0.77.0".into()), found: 2, error: None }]);
    }

    #[test]
    fn reads_joined_scan_reports_written_by_0_11_0() {
        let report: ScanReport = serde_json::from_str(include_str!("../tests/fixtures/v0.11.0/scan.json")).unwrap();
        let report = report.backfill();
        assert_eq!(report.scanners.iter().map(|r| r.kind).collect::<Vec<_>>(), [ScannerKind::Trivy, ScannerKind::Grype]);
        assert_eq!(report.vulnerabilities[0].ratings.len(), 2);
    }

    /// Writes `bytes` with a modified time `ago` seconds back, as a scan saved a while ago.
    fn saved_scan(path: &Path, bytes: &[u8], ago: u64) {
        fs::write(path, bytes).unwrap();
        let ago = std::time::SystemTime::now() - Duration::from_secs(ago);
        fs::File::options().write(true).open(path).unwrap().set_modified(ago).unwrap();
    }

    #[test]
    fn the_scan_list_reads_totals_from_this_engines_files_and_each_file_once_until_it_changes() {
        let data = std::env::temp_dir().join(format!("quayside-scan-totals-{}", std::process::id()));
        let _ = fs::remove_dir_all(&data);
        let dir = reports_dir(&data);
        fs::create_dir_all(&dir).unwrap();
        let (joined, single) = (include_bytes!("../tests/fixtures/v0.11.0/scan.json"), include_bytes!("../tests/fixtures/v0.1.0/scan.json"));
        let docker = dir.join("docker-alpine_3.20.json");
        saved_scan(&docker, joined, 60);
        saved_scan(&dir.join("wslc-alpine_3.20.json"), single, 60);
        // Named for WSL Containers, so Docker Engine's list never opens it, whatever it says inside.
        saved_scan(&dir.join("wslc-stray.json"), joined, 60);

        let listed = reports(&data, EngineKind::Docker);
        assert_eq!(listed.len(), 1, "{listed:?}");
        let report = &listed[0];
        assert_eq!((report.image.as_str(), report.summary.high, report.summary.medium), ("alpine:3.20", 1, 1));
        assert!(report.vulnerabilities.is_empty(), "the findings stay in the file");
        assert_eq!(report.scanners.iter().map(|r| r.kind).collect::<Vec<_>>(), [ScannerKind::Trivy, ScannerKind::Grype]);
        let wslc = reports(&data, EngineKind::Wslc);
        assert_eq!(
            wslc.iter().map(|r| (r.engine, r.summary.high, r.scanners.len())).collect::<Vec<_>>(),
            [(EngineKind::Wslc, 2, 1)],
            "0.1.0's scan, filled in"
        );

        // The same size and time: the totals read before answer, without reading it again.
        let was = fs::metadata(&docker).unwrap().modified().unwrap();
        fs::write(&docker, vec![b'x'; joined.len()]).unwrap();
        fs::File::options().write(true).open(&docker).unwrap().set_modified(was).unwrap();
        assert_eq!(reports(&data, EngineKind::Docker).len(), 1);
        saved_scan(&docker, &vec![b'x'; joined.len()], 30);
        assert!(reports(&data, EngineKind::Docker).is_empty(), "a file that changed is read again");
        fs::remove_file(dir.join("wslc-alpine_3.20.json")).unwrap();
        assert!(reports(&data, EngineKind::Wslc).is_empty(), "a scan removed since leaves the list");
        let _ = fs::remove_dir_all(&data);
    }

    fn finding(id: &str, package: &str, severity: Severity, fixed: Option<&str>) -> Vulnerability {
        Vulnerability { id: id.into(), severity, package: package.into(), installed: "1.0".into(), fixed: fixed.map(str::to_string), title: None, url: None, ratings: Vec::new() }
    }

    #[test]
    fn joins_findings_from_every_scanner() {
        let trivy = vec![finding("CVE-1", "openssl", Severity::Medium, None), finding("CVE-2", "zlib", Severity::Low, None)];
        let grype = vec![finding("CVE-1", "openssl", Severity::High, Some("1.1")), finding("CVE-3", "curl", Severity::Unknown, None)];
        let joined = merge(vec![(ScannerKind::Trivy, trivy), (ScannerKind::Grype, grype)]);
        assert_eq!(joined.iter().map(|v| v.id.as_str()).collect::<Vec<_>>(), ["CVE-1", "CVE-2", "CVE-3"]);
        let both = &joined[0];
        assert_eq!((both.severity, both.fixed.as_deref()), (Severity::High, Some("1.1")));
        assert_eq!(both.ratings, [Rating { scanner: ScannerKind::Trivy, severity: Severity::Medium }, Rating { scanner: ScannerKind::Grype, severity: Severity::High }]);
        assert_eq!(joined[2].ratings, [Rating { scanner: ScannerKind::Grype, severity: Severity::Unknown }]);
    }

    #[test]
    fn a_known_rating_beats_unknown() {
        let joined = merge(vec![(ScannerKind::Trivy, vec![finding("CVE-1", "x", Severity::Unknown, None)]), (ScannerKind::Grype, vec![finding("CVE-1", "x", Severity::Low, None)])]);
        assert_eq!(joined[0].severity, Severity::Low);
    }

    #[test]
    fn one_failed_scanner_keeps_the_others_findings() {
        let scanner = |kind| Scanner { kind, path: String::new(), version: Some("1".into()), managed: false };
        let (trivy, grype) = (scanner(ScannerKind::Trivy), scanner(ScannerKind::Grype));
        let failed = || Err(EngineError::Command { message: "Grype's report couldn't be read.".into(), detail: None });
        let (runs, found) = join_results(vec![(&trivy, Ok(vec![finding("CVE-1", "x", Severity::High, None)])), (&grype, failed())]).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!((runs[0].found, runs[1].error.as_deref()), (1, Some("Grype's report couldn't be read.")));
        let err = join_results(vec![(&grype, failed())]).unwrap_err();
        assert_eq!(err.to_string(), "Grype's report couldn't be read.");
    }

    #[test]
    fn scans_use_the_scanner_asked_for_or_every_one() {
        let scanner = |kind| Scanner { kind, path: String::new(), version: None, managed: false };
        let kinds = |list: Vec<Scanner>| list.into_iter().map(|s| s.kind).collect::<Vec<_>>();
        let both = || vec![scanner(ScannerKind::Trivy), scanner(ScannerKind::Grype)];
        assert_eq!(kinds(choose(both(), None)), [ScannerKind::Trivy, ScannerKind::Grype]);
        assert_eq!(kinds(choose(both(), Some(ScannerKind::Grype))), [ScannerKind::Grype]);
        assert_eq!(kinds(choose(vec![scanner(ScannerKind::Trivy)], Some(ScannerKind::Grype))), [ScannerKind::Trivy]);
    }

    #[test]
    fn checksums_match_the_published_format() {
        assert_eq!(sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    #[test]
    fn parses_trivy() {
        let json = r#"{"Results":[{"Target":"alpine","Vulnerabilities":[
            {"VulnerabilityID":"CVE-2",  "PkgName":"musl","InstalledVersion":"1.2","FixedVersion":"","Severity":"LOW"},
            {"VulnerabilityID":"CVE-1","PkgName":"openssl","InstalledVersion":"3.0","FixedVersion":"3.1","Severity":"CRITICAL","Title":"Bad","PrimaryURL":"https://x"},
            {"VulnerabilityID":"CVE-1","PkgName":"openssl","InstalledVersion":"3.0","FixedVersion":"3.1","Severity":"CRITICAL"}
        ]},{"Target":"node","Vulnerabilities":null}]}"#;
        let v = parse_trivy(json).unwrap();
        assert_eq!(v.len(), 2);
        assert_eq!((v[0].id.as_str(), v[0].severity, v[0].fixed.as_deref()), ("CVE-1", Severity::Critical, Some("3.1")));
        assert_eq!(v[1].fixed, None);
        let s = summarize(&v);
        assert_eq!((s.critical, s.low, s.fixable), (1, 1, 1));
    }

    #[test]
    fn parses_grype() {
        let json = r#"{"matches":[{"vulnerability":{"id":"GHSA-1","severity":"Negligible","fix":{"versions":[],"state":"not-fixed"}},"artifact":{"name":"zlib","version":"1"}},
            {"vulnerability":{"id":"CVE-9","severity":"High","dataSource":"https://nvd","description":"Overflow in parser.\nMore.","fix":{"versions":["2.0"]}},"artifact":{"name":"libx","version":"1.9"}}]}"#;
        let v = parse_grype(json).unwrap();
        assert_eq!((v[0].id.as_str(), v[0].severity, v[0].fixed.as_deref(), v[0].title.as_deref()), ("CVE-9", Severity::High, Some("2.0"), Some("Overflow in parser.")));
        assert_eq!(v[1].severity, Severity::Low);
    }
    #[test]
    fn grype_reports_the_cve_for_advisories() {
        let json = r#"{"matches":[{"vulnerability":{"id":"GHSA-xxxx-yyyy-zzzz","severity":"High"},"relatedVulnerabilities":[{"id":"CVE-2026-1234"}],"artifact":{"name":"tar","version":"6.1.0"}},{"vulnerability":{"id":"GHSA-only","severity":"Low"},"artifact":{"name":"x","version":"1"}}]}"#;
        let ids: Vec<_> = parse_grype(json).unwrap().into_iter().map(|v| v.id).collect();
        assert!(ids.contains(&"CVE-2026-1234".to_string()));
        assert!(ids.contains(&"GHSA-only".to_string()));
    }


    #[test]
    fn scans_read_a_saved_sbom_instead_of_the_image() {
        let (tar, sbom, out) = (Path::new("w/image.tar"), Path::new("s/wslc-abc.syft.json"), Path::new("w/report.json"));
        assert_eq!(scan_args(ScannerKind::Grype, ScanInput::Archive(tar), out, None), ["docker-archive:w/image.tar", "-o", "json", "--file", "w/report.json", "-q"]);
        assert_eq!(scan_args(ScannerKind::Grype, ScanInput::Sbom(sbom), out, None), ["sbom:s/wslc-abc.syft.json", "-o", "json", "--file", "w/report.json", "-q"]);
        let tail = ["--scanners", "vuln", "--format", "json", "--output", "w/report.json", "--quiet"];
        assert_eq!(scan_args(ScannerKind::Trivy, ScanInput::Archive(tar), out, None), [&["image", "--input", "w/image.tar"][..], &tail].concat());
        let cdx = Path::new("s/wslc-abc.cdx.json");
        assert_eq!(scan_args(ScannerKind::Trivy, ScanInput::Sbom(cdx), out, Some(Path::new("D/trivy-cache"))), [&["sbom", "s/wslc-abc.cdx.json"][..], &tail, &["--cache-dir", "D/trivy-cache"]].concat());
    }

    #[test]
    fn pinned_releases_download_from_their_tag() {
        let syft = &crate::sbom::SYFT;
        let pin = syft.pinned.unwrap();
        assert_eq!(pinned_url(syft, &pin), format!("https://github.com/anchore/syft/releases/download/v{0}/syft_{0}_windows_amd64.zip", crate::sbom::SYFT_VERSION));
        assert!(pin.sha256.len() == 64 && pin.sha256.chars().all(|c| c.is_ascii_hexdigit()));
        let trivy = release_spec(ScannerKind::Trivy);
        assert_eq!(
            pinned_url(&trivy, &trivy.pinned.expect("scanners are pinned as the other tools are")),
            format!("https://github.com/aquasecurity/trivy/releases/download/v{0}/trivy_{0}_windows-64bit.zip", TRIVY.version)
        );
        assert!([TRIVY, GRYPE].iter().all(|p| p.sha256.len() == 64 && p.sha256.chars().all(|c| c.is_ascii_hexdigit())));
    }

    #[test]
    fn versions_and_checksums() {
        assert_eq!(parse_version("Version: 0.77.0\nVulnerability DB:\n").as_deref(), Some("0.77.0"));
        assert_eq!(parse_version("Application: grype\nVersion:    0.124.0\n").as_deref(), Some("0.124.0"));
        assert_eq!(parse_version("syft 1.58.0\n").as_deref(), Some("1.58.0"));
        let sums = format!("{}  trivy_0.77.0_windows-64bit.zip\n{}  other.zip\n", "a".repeat(64), "b".repeat(64));
        assert_eq!(expected_sha256(&sums, "trivy_0.77.0_windows-64bit.zip"), Some("a".repeat(64)));
        assert_eq!(expected_sha256(&sums, "missing.zip"), None);
    }
}
