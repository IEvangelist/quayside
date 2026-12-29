//! Who signed an image, checked with Sigstore's cosign. Signatures come two ways: keyless, where a
//! short-lived Fulcio certificate names who signed (a CI workflow, a service account) and Rekor
//! records it, and with a key the publisher holds. A few publishers say how theirs are made
//! (`known`), so Quayside checks against that rather than accepting any signer; for anyone else it
//! checks that the signature holds and shows who made it.
//!
//! Before cosign runs, the registry is asked what refers to the image (signatures, SBOMs,
//! attestations), which is quick and says whether there's anything to check. cosign is fetched
//! into Quayside's tools folder on request (`dockertools`), reads registries anonymously first,
//! keeps its Sigstore trust root there too, and contacts Sigstore's public services for keyless
//! signatures.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex},
    time::Duration,
};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::{State, ipc::Channel};
use tokio_util::sync::CancellationToken;

use super::{
    super::{
        oci::{self, Category, Found, Referrer},
        remote::{ImageRef, decode_base64, parse_reference},
    },
    Facts, now_ms,
};
use crate::{
    engine::{
        cli,
        error::{EngineError, EngineResult},
    },
    http::certs::tlv,
    locks::LockExt,
    state::AppState,
};

/// How long one cosign run may take: it fetches Sigstore's trust root the first time.
const COSIGN_TIMEOUT: Duration = Duration::from_secs(120);
/// Docker's published key for Docker Hardened Images.
pub const DHI_KEY: &str = "https://registry.scout.docker.com/keyring/dhi/latest.pub";
const NOTATION: &str = "application/vnd.cncf.notary.signature";

// ───────────── Whose signature to expect ─────────────

/// What a valid signature must be.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Expected {
    /// Keyless: a certificate for this identity (an email, or a workflow URL), from this issuer.
    Keyless { identity: String, issuer: String },
    /// Made with this public key: a file on this computer, or an https URL.
    Key {
        key: String,
        /// The signature isn't in Rekor, by the publisher's design (Docker Hardened Images).
        #[serde(default)]
        skip_log: bool,
        /// Where the publisher keeps signatures, when that's not beside the image.
        #[serde(default)]
        signatures: Option<String>,
    },
}

/// A publisher whose signing Quayside knows.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Publisher {
    pub name: String,
    pub expected: Expected,
    /// Set when the user said whose signature to expect, rather than Quayside's list.
    #[serde(default)]
    pub chosen: bool,
}

/// The publishers whose signing is documented: Chainguard's public images, the Kubernetes
/// project's, and Docker Hardened Images.
pub fn known(image: &ImageRef) -> Option<Publisher> {
    let publisher = |name: &str, expected| Some(Publisher { name: name.into(), expected, chosen: false });
    match image.registry.as_str() {
        "cgr.dev" if image.repository.starts_with("chainguard/") => publisher(
            "Chainguard",
            Expected::Keyless {
                identity: "https://github.com/chainguard-images/images/.github/workflows/release.yaml@refs/heads/main".into(),
                issuer: "https://token.actions.githubusercontent.com".into(),
            },
        ),
        "registry.k8s.io" => publisher(
            "Kubernetes",
            Expected::Keyless { identity: "krel-trust@k8s-releng-prod.iam.gserviceaccount.com".into(), issuer: "https://accounts.google.com".into() },
        ),
        "dhi.io" => publisher("Docker Hardened Images", Expected::Key { key: DHI_KEY.into(), skip_log: true, signatures: None }),
        // A Docker Hardened Image mirrored into an organization's Docker Hub namespace keeps its
        // signatures in Docker Scout's registry under the same name.
        "docker.io" if image.repository.split('/').nth(1).is_some_and(|name| name.starts_with("dhi-")) => publisher(
            "Docker Hardened Images",
            Expected::Key { key: DHI_KEY.into(), skip_log: true, signatures: Some(format!("registry.scout.docker.com/{}", image.repository)) },
        ),
        _ => None,
    }
}

/// Checks an expectation the window sent: an identity and an https issuer, or a key that's an
/// existing file or an https URL.
pub fn checked(expected: Expected) -> EngineResult<Expected> {
    let bad = |what: &str| EngineError::InvalidInput(what.to_string());
    let plain = |s: &str| !s.is_empty() && s.len() <= 1024 && !s.starts_with('-') && !s.chars().any(char::is_control);
    match expected {
        Expected::Keyless { identity, issuer } => {
            let (identity, issuer) = (identity.trim().to_string(), issuer.trim().to_string());
            if !plain(&identity) {
                return Err(bad("Enter the identity the certificate names, such as an email address or a workflow URL."));
            }
            if !plain(&issuer) || !issuer.starts_with("https://") {
                return Err(bad("Enter the issuer as an https URL, such as https://token.actions.githubusercontent.com."));
            }
            Ok(Expected::Keyless { identity, issuer })
        }
        Expected::Key { key, skip_log, .. } => {
            let key = key.trim().to_string();
            if !plain(&key) {
                return Err(bad("Choose a public key file, or enter an https URL for one."));
            }
            if key.starts_with("https://") {
                return Ok(Expected::Key { key, skip_log, signatures: None });
            }
            let path = std::fs::canonicalize(&key).map_err(|_| bad("Quayside can't find that key file."))?;
            if !path.is_file() {
                return Err(bad("Choose a public key file, or enter an https URL for one."));
            }
            Ok(Expected::Key { key: path.to_string_lossy().into_owned(), skip_log, signatures: None })
        }
    }
}

// ───────────── What a check finds ─────────────

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Verdict {
    /// cosign checked the signature against the signer Quayside expected.
    Verified,
    /// The signature holds, but nobody said whose to expect; the signer is shown.
    Signed,
    /// No cosign or Sigstore signature.
    Unsigned,
    /// A signature is there, but it didn't hold or isn't from the expected signer.
    Failed,
    /// Only Notation signatures, which Quayside doesn't check.
    Notation,
    /// Signatures are there, but they weren't checked: no cosign, or a key Quayside doesn't have.
    NotChecked,
}

/// Who made a signature, as far as Quayside could read it.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Signer {
    /// The certificate's identity: an email address or a workflow URL. `None` for a key.
    pub identity: Option<String>,
    pub issuer: Option<String>,
    /// When it was signed: Rekor's time, or when the certificate was issued.
    pub signed_at: Option<String>,
    /// The Rekor log it's recorded in, and its entry.
    pub log: Option<String>,
    pub log_index: Option<u64>,
    /// A page showing the entry, for entries in Sigstore's public log.
    pub log_url: Option<String>,
    /// Facts a GitHub Actions certificate carries about the build.
    pub source_repository: Option<String>,
    pub source_commit: Option<String>,
    pub source_ref: Option<String>,
    pub run: Option<String>,
    /// Signed with a key rather than keyless.
    pub key: bool,
}

/// What built an image, from its SLSA provenance.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Provenance {
    pub predicate_type: String,
    pub builder: Option<String>,
    pub source_repository: Option<String>,
    pub commit: Option<String>,
    pub built: Option<String>,
    /// Checked by cosign as signed by the image's signer. BuildKit's provenance isn't signed.
    pub verified: bool,
}

/// Something attached to the image: an SBOM, provenance, a VEX document.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Attached {
    /// `sbom`, `provenance`, `vex`, `signature` or `other`.
    pub kind: String,
    pub predicate_type: Option<String>,
    /// Inside a Sigstore bundle or cosign's attestation tag, rather than unsigned beside the image.
    pub signed: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TrustReport {
    pub reference: String,
    pub digest: String,
    pub verdict: Verdict,
    /// One line for the panel's lamp.
    pub summary: String,
    pub reason: Option<String>,
    pub publisher: Option<Publisher>,
    pub signers: Vec<Signer>,
    pub provenance: Option<Provenance>,
    pub attached: Vec<Attached>,
    /// How many signatures the registry lists, checked or not.
    pub signatures: usize,
    pub checked_ms: u64,
}

// ───────────── Reading cosign's answers ─────────────

/// One verified signature from `cosign verify --output json`. Signatures stored the older way
/// (cosign's `.sig` tag) carry the signer and the Rekor entry; Sigstore bundles carry only their
/// annotations, so their signer is read from the bundle itself (`bundle_signer`).
pub fn parse_verified(stdout: &str) -> Vec<Signer> {
    let start = stdout.find('[').unwrap_or(0);
    let Ok(Value::Array(items)) = serde_json::from_str::<Value>(stdout[start..].trim()) else { return Vec::new() };
    items
        .iter()
        .map(|item| {
            let optional = &item["optional"];
            let text = |key: &str| optional.get(key).and_then(Value::as_str).map(str::to_string).filter(|s| !s.is_empty());
            let payload = &optional["Bundle"]["Payload"];
            let index = payload["logIndex"].as_u64();
            let time = payload["integratedTime"].as_i64().and_then(rfc3339);
            Signer {
                identity: text("Subject"),
                issuer: text("Issuer").or_else(|| text("1.3.6.1.4.1.57264.1.1")),
                signed_at: time,
                log: index.map(|_| "rekor.sigstore.dev".to_string()),
                log_index: index,
                log_url: index.map(search_url),
                source_repository: text("1.3.6.1.4.1.57264.1.5").map(|r| format!("https://github.com/{r}")),
                source_commit: text("1.3.6.1.4.1.57264.1.3"),
                source_ref: text("1.3.6.1.4.1.57264.1.6"),
                ..Default::default()
            }
        })
        .collect()
}

fn search_url(index: u64) -> String {
    format!("https://search.sigstore.dev/?logIndex={index}")
}

fn rfc3339(seconds: i64) -> Option<String> {
    let at = time::OffsetDateTime::from_unix_timestamp(seconds).ok()?;
    at.format(&time::format_description::well_known::Rfc3339).ok()
}

/// Why `cosign verify` failed, from what it wrote.
#[derive(Debug, Clone, PartialEq)]
pub enum Failure {
    /// The image carries no signature cosign could find.
    NoSignatures,
    /// Signatures are there, but none from the expected signer; who did sign, when cosign says.
    Mismatch {
        subjects: Vec<String>,
        issuer: Option<String>,
    },
    /// The registry refused cosign's request.
    Denied,
    Other(String),
}

pub fn parse_failure(stderr: &str) -> Failure {
    let line =
        stderr.lines().map(str::trim).find(|l| l.starts_with("Error:")).or_else(|| stderr.lines().map(str::trim).find(|l| !l.is_empty())).unwrap_or_default();
    let message = line.trim_start_matches("Error:").trim();
    let lower = message.to_ascii_lowercase();
    if lower.contains("no signatures found") {
        return Failure::NoSignatures;
    }
    if lower.contains("denied") || lower.contains("unauthorized") || lower.contains("authentication required") {
        return Failure::Denied;
    }
    if lower.contains("no matching signatures") {
        let subjects = message
            .split_once("got subjects [")
            .and_then(|(_, rest)| rest.split_once(']'))
            .map(|(list, _)| list.split([',', ' ']).filter(|s| !s.is_empty()).map(str::to_string).collect())
            .unwrap_or_default();
        let issuer = message.split_once("with issuer ").map(|(_, i)| i.trim().trim_end_matches('.').to_string()).filter(|i| !i.is_empty());
        return Failure::Mismatch { subjects, issuer };
    }
    Failure::Other(message.to_string())
}

// ───────────── Reading a Sigstore bundle ─────────────

/// The Fulcio OID prefix, 1.3.6.1.4.1.57264.1, as DER.
const FULCIO: &[u8] = &[0x2b, 0x06, 0x01, 0x04, 0x01, 0x83, 0xbf, 0x30, 0x01];
const SAN: &[u8] = &[0x55, 0x1d, 0x11];

/// What a Fulcio certificate says about who signed.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CertFacts {
    pub identity: Option<String>,
    pub not_before_ms: Option<i64>,
    /// Fulcio's extensions, by the last arc of their OID (8 is the issuer, 12 the source repository).
    pub fulcio: BTreeMap<u8, String>,
}

/// Reads a certificate's subject alternative name, start of validity and Fulcio extensions.
pub fn cert_facts(der: &[u8]) -> Option<CertFacts> {
    let (0x30, cert, _, _) = tlv(der)? else { return None };
    let (0x30, tbs, _, _) = tlv(cert)? else { return None };
    let mut rest = tbs;
    if let Some((0xa0, _, after, _)) = tlv(rest) {
        rest = after;
    }
    let (0x02, _, after, _) = tlv(rest)? else { return None };
    let (0x30, _, after, _) = tlv(after)? else { return None };
    let (0x30, _, after, _) = tlv(after)? else { return None };
    let (0x30, validity, after, _) = tlv(after)? else { return None };
    let (0x30, _, after, _) = tlv(after)? else { return None };
    let (0x30, _, mut rest, _) = tlv(after)? else { return None };
    let mut facts = CertFacts::default();
    if let Some((tag, value, _, _)) = tlv(validity) {
        facts.not_before_ms = crate::http::certs::time(tag, value);
    }
    while let Some((tag, value, after, _)) = tlv(rest) {
        rest = after;
        if tag != 0xa3 {
            continue;
        }
        let Some((0x30, mut extensions, _, _)) = tlv(value) else { continue };
        while let Some((0x30, extension, next, _)) = tlv(extensions) {
            extensions = next;
            let Some((0x06, oid, after_oid, _)) = tlv(extension) else { continue };
            // An optional `critical` boolean sits between the OID and the value.
            let after_oid = match tlv(after_oid) {
                Some((0x01, _, after, _)) => after,
                _ => after_oid,
            };
            let Some((0x04, octets, _, _)) = tlv(after_oid) else { continue };
            if oid == SAN {
                facts.identity = san(octets);
            } else if let Some(arc) = oid.strip_prefix(FULCIO).filter(|a| a.len() == 1).map(|a| a[0]) {
                facts.fulcio.insert(arc, fulcio_text(octets));
            }
        }
    }
    Some(facts)
}

/// The first email, URI or DNS name in a subject alternative name.
fn san(octets: &[u8]) -> Option<String> {
    let (0x30, mut names, _, _) = tlv(octets)? else { return None };
    while let Some((tag, value, next, _)) = tlv(names) {
        if matches!(tag, 0x81 | 0x86 | 0x82) {
            return Some(String::from_utf8_lossy(value).into_owned());
        }
        names = next;
    }
    None
}

/// Fulcio's first extensions hold the text itself; later ones hold it as a DER UTF8String.
fn fulcio_text(octets: &[u8]) -> String {
    match tlv(octets) {
        Some((0x0c, text, [], _)) => String::from_utf8_lossy(text).into_owned(),
        _ => String::from_utf8_lossy(octets).into_owned(),
    }
}

/// Who signed, from a Sigstore bundle (v0.1 to v0.3): its certificate's identity and build facts,
/// or that a key signed it, and its Rekor entry.
pub fn bundle_signer(bundle: &str) -> Option<Signer> {
    let value: Value = serde_json::from_str(bundle).ok()?;
    let material = &value["verificationMaterial"];
    let cert = material["certificate"]["rawBytes"].as_str().or_else(|| material["x509CertificateChain"]["certificates"][0]["rawBytes"].as_str());
    let entry = &material["tlogEntries"][0];
    let log_index = entry["logIndex"].as_str().and_then(|i| i.parse().ok()).or_else(|| entry["logIndex"].as_u64());
    let integrated = entry["integratedTime"].as_str().and_then(|t| t.parse::<i64>().ok()).or_else(|| entry["integratedTime"].as_i64());
    // The checkpoint's first line names the log; Rekor v2 logs are shards like log2025-1.rekor.sigstore.dev.
    let log = entry["inclusionProof"]["checkpoint"]["envelope"]
        .as_str()
        .and_then(|e| e.lines().next())
        .map(|l| l.split(" - ").next().unwrap_or(l).trim().to_string())
        .filter(|l| !l.is_empty());
    let public_log = log.as_deref().is_none_or(|l| l == "rekor.sigstore.dev") && integrated.is_some();
    let mut signer = Signer {
        log: log.or_else(|| log_index.map(|_| "rekor.sigstore.dev".to_string())),
        log_index,
        log_url: log_index.filter(|_| public_log).map(search_url),
        signed_at: integrated.and_then(rfc3339),
        ..Default::default()
    };
    match cert.and_then(decode_base64).and_then(|der| cert_facts(&der)) {
        Some(facts) => {
            let text = |arc: u8| facts.fulcio.get(&arc).cloned().filter(|t| !t.is_empty());
            signer.identity = facts.identity;
            signer.issuer = text(8).or_else(|| text(1));
            signer.source_repository = text(12).or_else(|| text(5).map(|r| format!("https://github.com/{r}")));
            signer.source_commit = text(13).or_else(|| text(3));
            signer.source_ref = text(14).or_else(|| text(6));
            signer.run = text(21);
            if signer.signed_at.is_none() {
                signer.signed_at = facts.not_before_ms.and_then(|ms| rfc3339(ms / 1000));
            }
        }
        None if material.get("publicKey").is_some() => signer.key = true,
        None => return None,
    }
    Some(signer)
}

// ───────────── Provenance ─────────────

/// What built the image, from an in-toto statement with SLSA provenance (v1 or v0.2).
pub fn parse_provenance(statement: &Value, verified: bool) -> Option<Provenance> {
    let predicate_type = statement["predicateType"].as_str()?.to_string();
    if !predicate_type.contains("slsa.dev/provenance") {
        return None;
    }
    let p = &statement["predicate"];
    let text = |v: &Value| v.as_str().map(str::to_string).filter(|s| !s.is_empty());
    let mut found = Provenance { predicate_type, verified, ..Default::default() };
    if p.get("runDetails").is_some() || p.get("buildDefinition").is_some() {
        found.builder = text(&p["runDetails"]["builder"]["id"]);
        found.built = text(&p["runDetails"]["metadata"]["startedOn"]).or_else(|| text(&p["runDetails"]["metadata"]["finishedOn"]));
        let external = &p["buildDefinition"]["externalParameters"];
        found.source_repository = text(&external["workflow"]["repository"]).or_else(|| text(&external["source"]["uri"]));
        if let Some(deps) = p["buildDefinition"]["resolvedDependencies"].as_array()
            && let Some(git) = deps.iter().find(|d| d["digest"]["gitCommit"].is_string() || d["uri"].as_str().is_some_and(|u| u.starts_with("git+")))
        {
            found.commit = text(&git["digest"]["gitCommit"]).or_else(|| text(&git["digest"]["sha1"]));
            found.source_repository =
                found.source_repository.or_else(|| git["uri"].as_str().map(|u| u.trim_start_matches("git+").split('@').next().unwrap_or(u).to_string()));
        }
    } else {
        found.builder = text(&p["builder"]["id"]);
        found.built = text(&p["metadata"]["buildStartedOn"]).or_else(|| text(&p["metadata"]["buildFinishedOn"]));
        // BuildKit writes the source as `https://github.com/o/r.git#<commit>:<folder>`.
        if let Some(uri) = text(&p["invocation"]["configSource"]["uri"]) {
            let (repo, rest) = uri.split_once('#').unwrap_or((&uri, ""));
            found.source_repository = Some(repo.trim_end_matches(".git").to_string());
            let commit = rest.split(':').next().unwrap_or_default();
            found.commit = Some(commit.to_string()).filter(|c| c.len() >= 7 && c.chars().all(|ch| ch.is_ascii_hexdigit()));
        }
        found.commit = found.commit.or_else(|| text(&p["invocation"]["configSource"]["digest"]["sha1"]));
    }
    Some(found)
}

/// The in-toto statement inside a line of `cosign verify-attestation` output (a DSSE envelope).
pub fn attestation_statement(line: &str) -> Option<Value> {
    let envelope: Value = serde_json::from_str(line.trim()).ok()?;
    let payload = decode_base64(envelope["payload"].as_str()?)?;
    serde_json::from_slice(&payload).ok()
}

// ───────────── What's attached ─────────────

fn attached_kind(predicate: &str) -> &'static str {
    let p = predicate.to_ascii_lowercase();
    if p.contains("spdx") || p.contains("cyclonedx") || p.contains("sbom") {
        "sbom"
    } else if p.contains("provenance") {
        "provenance"
    } else if p.contains("openvex") || p.contains("vex") {
        "vex"
    } else if p.contains("cosign/sign") {
        "signature"
    } else {
        "other"
    }
}

/// What the registry lists for an image, sorted for the Trust panel: signatures counted (and
/// whether any are Notation's), everything else as attached documents.
pub fn sort_referrers(items: &[Referrer]) -> (usize, bool, Vec<Attached>) {
    let mut signatures = 0;
    let mut notation = false;
    let mut attached = Vec::new();
    for r in items {
        let predicate = r.entry.annotations.get("dev.sigstore.bundle.predicateType").or_else(|| r.entry.annotations.get("in-toto.io/predicate-type")).cloned();
        let artifact = r.entry.artifact_type.as_deref().unwrap_or_default();
        if artifact == NOTATION {
            notation = true;
            signatures += 1;
            continue;
        }
        match (r.category, predicate.as_deref().map(attached_kind)) {
            (Category::Signature, _) | (_, Some("signature")) => signatures += 1,
            (_, Some(kind)) => attached.push(Attached { kind: kind.into(), predicate_type: predicate.clone(), signed: r.found != Found::Index }),
            (Category::Sbom, None) => attached.push(Attached { kind: "sbom".into(), predicate_type: None, signed: r.found != Found::Index }),
            // cosign's `.att` tag holds signed attestations of kinds only reading it would tell.
            (Category::Attestation, None) if r.found == Found::CosignTag => {
                attached.push(Attached { kind: "other".into(), predicate_type: None, signed: true })
            }
            (Category::Attestation, None) => {}
            (Category::Other, None) => {
                attached.push(Attached { kind: "other".into(), predicate_type: Some(artifact.to_string()).filter(|a| !a.is_empty()), signed: false })
            }
        }
    }
    (signatures, notation, attached)
}

// ───────────── Running cosign ─────────────

/// The cosign Quayside uses: its own copy, else one on `PATH`.
pub fn cosign(data_dir: &Path) -> Option<PathBuf> {
    crate::dockertools::cosign_installed(data_dir).or_else(|| cli::find_executable("cosign", &[]))
}

fn identity_args(expected: Option<&Expected>) -> Vec<String> {
    match expected {
        Some(Expected::Keyless { identity, issuer }) => {
            vec!["--certificate-identity".into(), identity.clone(), "--certificate-oidc-issuer".into(), issuer.clone()]
        }
        Some(Expected::Key { key, skip_log, .. }) => {
            let mut args = vec!["--key".into(), key.clone()];
            if *skip_log {
                args.push("--insecure-ignore-tlog=true".into());
            }
            args
        }
        None => vec!["--certificate-identity-regexp".into(), ".*".into(), "--certificate-oidc-issuer-regexp".into(), ".*".into()],
    }
}

/// `cosign verify` (or `verify-attestation`) arguments for `image@digest`.
pub fn verify_args(command: &[&str], image: &ImageRef, digest: &str, expected: Option<&Expected>) -> Vec<String> {
    let mut args: Vec<String> = command.iter().map(|s| s.to_string()).collect();
    args.extend(["--output".into(), "json".into()]);
    args.extend(identity_args(expected));
    args.push("--".into());
    args.push(format!("{}/{}@{digest}", image.registry, image.repository));
    args
}

pub(crate) struct Ran {
    pub ok: bool,
    pub stdout: String,
    pub stderr: String,
}

/// Runs cosign with its trust root in Quayside's tools folder. `anonymous` hides your saved
/// registry sign-ins from it, as Quayside's own reads start; `signatures` says where to look.
async fn run(exe: &Path, args: &[String], data_dir: &Path, anonymous: bool, signatures: Option<&str>, token: &CancellationToken) -> EngineResult<Ran> {
    let home = crate::dockertools::cosign_dir(data_dir);
    let mut cmd = cli::command(exe, args);
    cmd.env("TUF_ROOT", home.join("tuf"));
    if anonymous {
        let empty = home.join("anonymous");
        std::fs::create_dir_all(&empty)?;
        cmd.env("DOCKER_CONFIG", empty);
    }
    if let Some(repository) = signatures {
        cmd.env("COSIGN_REPOSITORY", repository);
    }
    let child = cmd.spawn().map_err(|e| EngineError::Io(format!("Couldn't start cosign: {e}")))?;
    let output = tokio::select! {
        out = cli::finish(child, COSIGN_TIMEOUT, None) => out?,
        () = token.cancelled() => return Err(EngineError::Cancelled),
    };
    Ok(Ran {
        ok: output.status.success(),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    })
}

/// Runs cosign anonymously, then with your saved sign-ins when the registry wanted one.
pub(crate) async fn run_signed_in_if_needed(
    exe: &Path,
    args: &[String],
    data_dir: &Path,
    signatures: Option<&str>,
    token: &CancellationToken,
) -> EngineResult<Ran> {
    let ran = run(exe, args, data_dir, true, signatures, token).await?;
    if !ran.ok && parse_failure(&ran.stderr) == Failure::Denied {
        return run(exe, args, data_dir, false, signatures, token).await;
    }
    Ok(ran)
}

// ───────────── Checking ─────────────

/// Signers read from the registry's Sigstore bundles for `digest`, for signatures cosign verified
/// without saying who made them.
async fn bundle_signers(image: &ImageRef, items: &[Referrer]) -> Vec<Signer> {
    let name = format!("{}/{}", image.registry, image.repository);
    let mut signers = Vec::new();
    for r in items.iter().filter(|r| r.entry.artifact_type.as_deref().is_some_and(|a| a.starts_with("application/vnd.dev.sigstore.bundle"))) {
        let Ok(manifest) = oci::manifest(&format!("{name}@{}", r.entry.digest)).await else { continue };
        let Some(layer) = manifest.described.layers.first() else { continue };
        let Ok(blob) = oci::blob(&format!("{name}@{}", layer.digest)).await else { continue };
        if let Some(signer) = blob.text.as_deref().and_then(bundle_signer) {
            signers.push(signer);
        }
    }
    signers
}

/// BuildKit's provenance for this computer's platform, from the attestation beside it in the index.
async fn buildkit_provenance(image: &ImageRef, digest: &str) -> Option<Provenance> {
    let name = format!("{}/{}", image.registry, image.repository);
    let index = oci::manifest(&format!("{name}@{digest}")).await.ok()?;
    let platforms: Vec<&oci::Entry> = index.described.manifests.iter().filter(|e| e.describes.is_none()).collect();
    let here = match std::env::consts::ARCH {
        "aarch64" => "linux/arm64",
        _ => "linux/amd64",
    };
    let platform = platforms.iter().find(|e| e.platform.as_deref().is_some_and(|p| p.starts_with(here))).or_else(|| platforms.first())?;
    let attestation = index.described.manifests.iter().find(|e| e.describes.as_deref() == Some(platform.digest.as_str()))?;
    let described = oci::manifest(&format!("{name}@{}", attestation.digest)).await.ok()?;
    let layer = described.described.layers.iter().find(|l| l.annotations.get("in-toto.io/predicate-type").is_some_and(|p| p.contains("provenance")))?;
    let blob = oci::blob(&format!("{name}@{}", layer.digest)).await.ok()?;
    parse_provenance(&serde_json::from_str(blob.text.as_deref()?).ok()?, false)
}

/// Checks who signed `reference` at `digest`, against `expected`, the publisher Quayside knows, or
/// anyone. Never fails for a missing signature or cosign: the report says so.
pub async fn verify(data_dir: &Path, reference: &str, digest: &str, expected: Option<Expected>, token: &CancellationToken) -> EngineResult<TrustReport> {
    let image = parse_reference(reference)?;
    super::super::cache::digest_hex(digest).map_err(|_| EngineError::InvalidInput("That isn't a sha256 digest.".into()))?;
    let name = format!("{}/{}", image.registry, image.repository);
    let publisher = match expected {
        Some(expected) => Some(Publisher { name: "You".into(), expected: checked(expected)?, chosen: true }),
        None => chosen(data_dir, &image).or_else(|| known(&image)),
    };
    let referrers = oci::referrers(&format!("{name}@{digest}"), None).await.map(|r| r.items).unwrap_or_default();
    let (mut signatures, notation, mut attached) = sort_referrers(&referrers);
    let mut report = TrustReport {
        reference: reference.to_string(),
        digest: digest.to_string(),
        verdict: Verdict::Unsigned,
        summary: String::new(),
        reason: None,
        publisher: publisher.clone(),
        signers: Vec::new(),
        provenance: None,
        attached: Vec::new(),
        signatures,
        checked_ms: now_ms(),
    };
    let external = matches!(publisher.as_ref().map(|p| &p.expected), Some(Expected::Key { signatures: Some(_), .. }));
    let sigstore = signatures > usize::from(notation);
    if !sigstore && !external {
        report.verdict = if notation { Verdict::Notation } else { Verdict::Unsigned };
        report.summary = if notation { "Signed with Notation, not checked".into() } else { "Not signed".into() };
        report.provenance = buildkit_provenance(&image, digest).await;
        report.attached = attached;
        return Ok(report);
    }
    let Some(exe) = cosign(data_dir) else {
        report.verdict = Verdict::NotChecked;
        report.summary = "Signed, not checked yet".into();
        report.reason = Some("Get cosign to check who signed it.".into());
        report.attached = attached;
        return Ok(report);
    };
    let signatures_repo = match publisher.as_ref().map(|p| &p.expected) {
        Some(Expected::Key { signatures, .. }) => signatures.clone(),
        _ => None,
    };
    let expected = publisher.as_ref().map(|p| &p.expected);
    let args = verify_args(&["verify"], &image, digest, expected);
    let ran = run_signed_in_if_needed(&exe, &args, data_dir, signatures_repo.as_deref(), token).await?;
    if ran.ok {
        let mut signers = parse_verified(&ran.stdout);
        if signers.iter().all(|s| s.identity.is_none() && !s.key) {
            // A Sigstore bundle's signer is in its certificate, which cosign's answer leaves out, and
            // anyone who can push can attach a bundle naming someone else: only a signer cosign
            // verified by name is shown.
            let read = bundle_signers(&image, &referrers).await;
            signers = match expected {
                Some(Expected::Keyless { identity, issuer }) => {
                    agreed(read.into_iter().filter(|s| s.identity.as_ref() == Some(identity) && s.issuer.as_ref() == Some(issuer)).collect())
                }
                Some(Expected::Key { .. }) => agreed(read.into_iter().filter(|s| s.key).collect()),
                None => {
                    let (exe, image, digest, data_dir, token) = (exe.clone(), image.clone(), digest.to_string(), data_dir.to_path_buf(), token.clone());
                    confirmed(read, move |by: Expected| {
                        let (exe, data_dir, token) = (exe.clone(), data_dir.clone(), token.clone());
                        let args = verify_args(&["verify"], &image, &digest, Some(&by));
                        async move { run_signed_in_if_needed(&exe, &args, &data_dir, None, &token).await.is_ok_and(|r| r.ok) }
                    })
                    .await
                }
            }
            .into_iter()
            .collect();
        }
        // Provenance is checked as signed by the signer shown, when there's one.
        let signer =
            expected.cloned().or_else(|| signers.first().and_then(|s| Some(Expected::Keyless { identity: s.identity.clone()?, issuer: s.issuer.clone()? })));
        signatures = signatures.max(signers.len());
        report.signatures = signatures;
        report.verdict = if publisher.is_some() { Verdict::Verified } else { Verdict::Signed };
        report.summary = summary_of(&signers, publisher.as_ref());
        if publisher.is_none() && signers.iter().all(|s| s.identity.is_none() && !s.key) {
            report.reason =
                Some("cosign verified the signature, but no signer it could confirm by name. Choose Expect a Signer… to check for the one you trust.".into());
        }
        report.signers = signers;
        report.provenance = verified_provenance(&exe, &image, digest, signer.as_ref(), data_dir, signatures_repo.as_deref(), &referrers, token).await;
        if signer.is_none()
            && let Some(p) = report.provenance.as_mut()
        {
            p.verified = false;
        }
    } else {
        let failure = parse_failure(&ran.stderr);
        let key_only = referrers.iter().all(|r| r.category != Category::Signature || r.found == Found::CosignTag) && publisher.is_none();
        match failure {
            Failure::NoSignatures if !sigstore => {
                report.verdict = Verdict::Failed;
                report.summary = "Signature not found".into();
                report.reason = Some(match publisher.as_ref() {
                    Some(p) if external => format!(
                        "cosign found no signature where {} keeps them. Sign in to registry.scout.docker.com under Settings > Registries, then check again.",
                        p.name
                    ),
                    _ => "cosign found no signature for this image.".into(),
                });
            }
            Failure::NoSignatures => {
                report.verdict = Verdict::Unsigned;
                report.summary = "Not signed".into();
            }
            Failure::Mismatch { subjects, issuer } => {
                report.verdict = if publisher.is_none() && key_only { Verdict::NotChecked } else { Verdict::Failed };
                report.summary = if report.verdict == Verdict::NotChecked { "Signed with a key".into() } else { "Not signed by the expected signer".into() };
                report.reason = Some(match (publisher.as_ref(), subjects.first()) {
                    (Some(p), Some(_)) => format!(
                        "It's signed by {}{}, not {}.",
                        subjects.join(", "),
                        issuer.as_deref().map(|i| format!(" ({i})")).unwrap_or_default(),
                        expected_text(&p.expected)
                    ),
                    (Some(p), None) => format!("No signature is from {}.", expected_text(&p.expected)),
                    (None, _) => "It's signed with a key rather than keyless. Check it with the publisher's public key.".into(),
                });
                report.signers = subjects.into_iter().map(|s| Signer { identity: Some(s), issuer: issuer.clone(), ..Default::default() }).collect();
            }
            Failure::Denied => {
                report.verdict = Verdict::Failed;
                report.summary = "Couldn't read its signatures".into();
                report.reason = Some(format!("{} refused cosign's request. Sign in under Settings > Registries, then check again.", image.registry));
            }
            Failure::Other(message) => {
                report.verdict = Verdict::Failed;
                report.summary = "Signature didn't check out".into();
                report.reason = Some(if message.is_empty() { "cosign couldn't check the signature.".into() } else { message });
            }
        }
        report.provenance = buildkit_provenance(&image, digest).await;
    }
    attached.retain(|a| a.kind != "signature");
    report.attached = attached;
    Ok(report)
}

fn expected_text(expected: &Expected) -> String {
    match expected {
        Expected::Keyless { identity, .. } => identity.clone(),
        Expected::Key { .. } => "the publisher's key".into(),
    }
}

/// One line saying who signed.
pub(super) fn summary_of(signers: &[Signer], publisher: Option<&Publisher>) -> String {
    let who = signers.iter().find_map(|s| s.identity.clone());
    match (who, publisher) {
        (Some(identity), _) => format!("Signed by {identity}"),
        (None, Some(p)) if matches!(p.expected, Expected::Key { .. }) => format!("Signed with {}'s key", p.name),
        (None, Some(p)) => format!("Signed by {}", p.name),
        (None, None) if signers.iter().any(|s| s.key) => "Signed with a key".into(),
        (None, None) => "Signed (signer not verified)".into(),
    }
}

/// One signer from bundles that name the same one, with each detail they all agree on: cosign
/// verified at least one of them, and the others may say anything.
pub(super) fn agreed(candidates: Vec<Signer>) -> Option<Signer> {
    let mut rest = candidates.into_iter();
    let mut out = rest.next()?;
    for other in rest {
        fn keep<T: PartialEq>(mine: &mut Option<T>, theirs: Option<T>) {
            if *mine != theirs {
                *mine = None;
            }
        }
        keep(&mut out.identity, other.identity);
        keep(&mut out.issuer, other.issuer);
        keep(&mut out.signed_at, other.signed_at);
        keep(&mut out.log, other.log);
        keep(&mut out.log_index, other.log_index);
        keep(&mut out.log_url, other.log_url);
        keep(&mut out.source_repository, other.source_repository);
        keep(&mut out.source_commit, other.source_commit);
        keep(&mut out.source_ref, other.source_ref);
        keep(&mut out.run, other.run);
        out.key &= other.key;
    }
    Some(out)
}

/// The most identities a check asks cosign to confirm one at a time.
pub(super) const MAX_CONFIRMED: usize = 3;

/// The signer cosign confirms by name, from bundles read without verifying them: each identity
/// they claim (up to `MAX_CONFIRMED`) is checked with `check`, which runs cosign with that
/// identity and issuer exactly, and the first that holds is the one shown.
pub(super) async fn confirmed<F, Fut>(read: Vec<Signer>, mut check: F) -> Option<Signer>
where
    F: FnMut(Expected) -> Fut,
    Fut: std::future::Future<Output = bool>,
{
    let mut tried: Vec<(String, String)> = Vec::new();
    for s in &read {
        let (Some(identity), Some(issuer)) = (s.identity.clone(), s.issuer.clone()) else { continue };
        if tried.iter().any(|(i, o)| *i == identity && *o == issuer) {
            continue;
        }
        if tried.len() == MAX_CONFIRMED {
            break;
        }
        tried.push((identity.clone(), issuer.clone()));
        if check(Expected::Keyless { identity: identity.clone(), issuer: issuer.clone() }).await {
            return agreed(read.into_iter().filter(|c| c.identity.as_ref() == Some(&identity) && c.issuer.as_ref() == Some(&issuer)).collect());
        }
    }
    None
}

/// SLSA provenance cosign verified as signed by the same signer, when the image carries some.
#[allow(clippy::too_many_arguments)]
async fn verified_provenance(
    exe: &Path,
    image: &ImageRef,
    digest: &str,
    expected: Option<&Expected>,
    data_dir: &Path,
    signatures: Option<&str>,
    referrers: &[Referrer],
    token: &CancellationToken,
) -> Option<Provenance> {
    let attested = referrers.iter().any(|r| {
        r.found == Found::CosignTag && r.category == Category::Attestation
            || r.entry.annotations.get("dev.sigstore.bundle.predicateType").is_some_and(|p| p.contains("provenance"))
    });
    if attested || signatures.is_some() {
        for kind in ["slsaprovenance1", "slsaprovenance"] {
            let args = verify_args(&["verify-attestation", "--type", kind], image, digest, expected);
            let Ok(ran) = run_signed_in_if_needed(exe, &args, data_dir, signatures, token).await else { break };
            if !ran.ok {
                continue;
            }
            if let Some(found) = ran.stdout.lines().filter_map(attestation_statement).find_map(|s| parse_provenance(&s, true)) {
                return Some(found);
            }
        }
    }
    buildkit_provenance(image, digest).await
}

// ───────────── Whose signature you expect ─────────────

/// Signers people chose for their own images, by `registry/repository`.
static CHOSEN: LazyLock<Mutex<BTreeMap<PathBuf, BTreeMap<String, Expected>>>> = LazyLock::new(Default::default);
const CHOSEN_FILE: &str = "image-signers.json";

fn chosen_all(data_dir: &Path) -> BTreeMap<String, Expected> {
    let path = data_dir.join(CHOSEN_FILE);
    CHOSEN.lock_safe().entry(path.clone()).or_insert_with(|| crate::persist::load_json(&path).unwrap_or_default()).clone()
}

fn chosen(data_dir: &Path, image: &ImageRef) -> Option<Publisher> {
    let key = format!("{}/{}", image.registry, image.repository);
    chosen_all(data_dir).remove(&key).map(|expected| Publisher { name: "You".into(), expected, chosen: true })
}

/// Remembers whose signature to expect for a repository, or forgets it with `None`.
pub fn choose(data_dir: &Path, reference: &str, expected: Option<Expected>) -> EngineResult<()> {
    let image = parse_reference(reference)?;
    let key = format!("{}/{}", image.registry, image.repository);
    let expected = expected.map(checked).transpose()?;
    let path = data_dir.join(CHOSEN_FILE);
    let mut all = CHOSEN.lock_safe();
    let map = all.entry(path.clone()).or_insert_with(|| crate::persist::load_json(&path).unwrap_or_default());
    match expected {
        Some(e) => map.insert(key, e),
        None => map.remove(&key),
    };
    crate::persist::write_json(&path, map).map_err(|e| EngineError::Io(format!("Couldn't save the signer: {e}")))
}

// ───────────── Remembering what was found ─────────────

/// Trust reports by digest, for the session: a digest's signatures don't change.
static REPORTS: LazyLock<Mutex<BTreeMap<String, TrustReport>>> = LazyLock::new(Default::default);

fn remember(report: &TrustReport) {
    let mut reports = REPORTS.lock_safe();
    if reports.len() > 256 {
        reports.clear();
    }
    reports.insert(report.digest.clone(), report.clone());
}

/// The last report for a digest this session, if Quayside checked it.
pub fn recalled(digest: &str) -> Option<TrustReport> {
    REPORTS.lock_safe().get(digest).cloned()
}

/// Notes whether `latest` is signed, beside the update's other facts, for insights.
fn note(data_dir: &Path, report: &TrustReport, current: Option<&str>) {
    let signed = matches!(report.verdict, Verdict::Verified | Verdict::Signed | Verdict::NotChecked | Verdict::Notation);
    super::change(data_dir, |store| {
        if let Some(current) = current {
            let facts = store.facts.entry(report.digest.clone()).or_insert_with(|| Facts { current: current.to_string(), ..Default::default() });
            facts.signed = Some(signed);
            facts.at_ms = now_ms();
        }
        for facts in store.facts.values_mut().filter(|f| f.current == report.digest) {
            facts.current_signed = Some(signed);
        }
    });
}

// ───────────── Commands ─────────────

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CosignStatus {
    /// The cosign Quayside would run, if any.
    pub path: Option<String>,
    /// It's Quayside's own copy.
    pub managed: bool,
    /// The version Quayside fetches for this computer, when it has one to fetch.
    pub pinned: Option<String>,
}

pub fn status(data_dir: &Path) -> CosignStatus {
    let managed = crate::dockertools::cosign_installed(data_dir);
    CosignStatus {
        path: managed.clone().or_else(|| cli::find_executable("cosign", &[])).map(|p| p.to_string_lossy().into_owned()),
        managed: managed.is_some(),
        pinned: crate::dockertools::cosign_pinned().map(str::to_string),
    }
}

#[crate::telemetry::command]
pub fn cosign_status(state: State<'_, AppState>) -> CosignStatus {
    status(&state.data_dir())
}

/// Fetches the pinned cosign into Quayside's tools folder, checked against its SHA-256.
#[crate::telemetry::command]
pub async fn cosign_install(state: State<'_, AppState>, job_id: String, on_output: Channel<String>) -> EngineResult<CosignStatus> {
    let token = state.start_job(&job_id)?;
    let mut log = |line: String| {
        let _ = on_output.send(line);
    };
    let result = crate::dockertools::download_cosign(&state.data_dir(), &token, &mut log).await;
    state.finish_job(&job_id);
    crate::telemetry::outcome("cosign.installed", "Get cosign", &[], &result);
    result.map(|()| status(&state.data_dir()))
}

#[crate::telemetry::command]
pub fn cosign_uninstall(state: State<'_, AppState>) -> EngineResult<CosignStatus> {
    crate::dockertools::remove_cosign(&state.data_dir())?;
    Ok(status(&state.data_dir()))
}

/// Checks who signed `reference` at `digest` and remembers the answer: for the session, and as a
/// fact for insights when `current` names the digest it would replace.
pub async fn check(data_dir: &Path, reference: &str, digest: &str, current: Option<&str>, token: &CancellationToken) -> EngineResult<TrustReport> {
    let report = crate::telemetry::work("image.verify", reference, verify(data_dir, reference, digest, None, token)).await?;
    remember(&report);
    note(data_dir, &report, current);
    Ok(report)
}

/// Checks who signed `reference` at `digest`. `expected`, when given, is remembered for the
/// repository; `current` names the digest it would replace, so insights can compare the two.
#[crate::telemetry::command]
pub async fn image_verify(
    state: State<'_, AppState>,
    reference: String,
    digest: String,
    expected: Option<Expected>,
    current: Option<String>,
    job_id: String,
) -> EngineResult<TrustReport> {
    let data_dir = state.data_dir();
    if let Some(e) = &expected {
        choose(&data_dir, &reference, Some(e.clone()))?;
    }
    let token = state.start_job(&job_id)?;
    let result = check(&data_dir, &reference, &digest, current.as_deref(), &token).await;
    state.finish_job(&job_id);
    result
}

/// Forgets whose signature you expect for a repository, going back to Quayside's list.
#[crate::telemetry::command]
pub fn image_signer_forget(state: State<'_, AppState>, reference: String) -> EngineResult<()> {
    choose(&state.data_dir(), &reference, None)
}
