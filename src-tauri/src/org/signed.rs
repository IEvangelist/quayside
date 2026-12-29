//! Signed images (`registries.requireSigned`): before a container starts, cosign checks its image
//! against who the organization says may sign it. `true` takes any signature cosign can check
//! keyless (Sigstore's public services name the signer); a list names the signers, each a
//! certificate identity (`https://github.com/contoso/*`, `builds@contoso.com`) or a public key.
//!
//! The check runs on the image's digest in its registry, so an image built here or loaded from a
//! file has nothing to check and doesn't start. A digest verified once is remembered for a week in
//! `org-signatures.json`, so later starts don't wait on cosign; a change in the policy starts over.
//! cosign is fetched into Quayside's tools folder the first time a check needs it, from
//! `tools.mirror` when the policy names one.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex},
};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio_util::sync::CancellationToken;

use crate::{
    engine::{
        Backend, ObjectType,
        error::{EngineError, EngineResult},
    },
    layers::{remote::parse_reference, updates::trust},
    locks::LockExt,
    policy::Policy,
};

pub const KEY: &str = "registries.requireSigned";
pub const PEM_START: &str = "-----BEGIN PUBLIC KEY-----";
const PEM_END: &str = "-----END PUBLIC KEY-----";
const FILE: &str = "org-signatures.json";
/// How long a verified digest is trusted without asking cosign again.
const KEEP_MS: u64 = 7 * 24 * 60 * 60 * 1000;
const MAX_KEPT: usize = 1000;

/// One signer the policy names.
#[derive(Debug, Clone, PartialEq)]
pub enum Signer {
    /// A certificate identity; `*` matches any run of characters.
    Identity(String),
    Key(Key),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Key {
    Pem(String),
    File(PathBuf),
    Url(String),
}

fn key_name(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.ends_with(".pub") || lower.ends_with(".pem")
}

impl Signer {
    /// A signer as the policy writes it: PEM text, an `https://` URL or full path ending in `.pub`
    /// or `.pem`, or else a certificate identity.
    pub fn parse(text: &str) -> Result<Signer, String> {
        let t = text.trim();
        if t.contains(PEM_START) {
            if !t.contains(PEM_END) || t.len() > 8192 {
                return Err("A public key is PEM text from -----BEGIN PUBLIC KEY----- to -----END PUBLIC KEY-----.".into());
            }
            return Ok(Signer::Key(Key::Pem(t.to_string())));
        }
        let shown: String = t.chars().filter(|c| !c.is_control()).take(80).collect();
        if t.is_empty() || t.len() > 1024 || t.chars().any(char::is_control) || t.starts_with('-') {
            return Err(format!("{shown} isn't a signer identity or a public key."));
        }
        if t.starts_with("https://") && key_name(t) {
            return Ok(Signer::Key(Key::Url(t.to_string())));
        }
        if Path::new(t).is_absolute() && key_name(t) {
            return Ok(Signer::Key(Key::File(PathBuf::from(t))));
        }
        if t.starts_with("http://") && key_name(t) {
            return Err(format!("{shown}: a key's address starts with https://."));
        }
        if t.chars().any(char::is_whitespace) {
            return Err(format!("{shown} isn't a signer identity or a public key."));
        }
        Ok(Signer::Identity(t.to_string()))
    }

    /// The `cosign verify` arguments that check for this signer.
    fn args(&self, keys: &Path) -> EngineResult<Vec<String>> {
        Ok(match self {
            Signer::Identity(pattern) => {
                vec!["--certificate-identity-regexp".into(), identity_regex(pattern), "--certificate-oidc-issuer-regexp".into(), ".*".into()]
            }
            Signer::Key(key) => {
                let key = match key {
                    Key::Pem(pem) => {
                        std::fs::create_dir_all(keys)?;
                        let path = keys.join(format!("{}.pub", &fingerprint(pem)[..16]));
                        crate::persist::write_atomic(&path, pem.as_bytes())?;
                        path.to_string_lossy().into_owned()
                    }
                    Key::File(path) => path.to_string_lossy().into_owned(),
                    Key::Url(url) => url.clone(),
                };
                // The key is the trust: an organization that signs privately keeps its signatures
                // out of Sigstore's public log.
                vec!["--key".into(), key, "--insecure-ignore-tlog=true".into()]
            }
        })
    }

    fn describe(&self) -> String {
        match self {
            Signer::Identity(pattern) => pattern.clone(),
            Signer::Key(Key::Pem(pem)) => format!("the public key {}…", &fingerprint(pem)[..16]),
            Signer::Key(Key::File(path)) => format!("the key in {}", path.display()),
            Signer::Key(Key::Url(url)) => format!("the key at {url}"),
        }
    }
}

/// `https://github.com/contoso/*` as a whole-string regular expression.
fn identity_regex(pattern: &str) -> String {
    let mut out = String::from("^");
    for c in pattern.chars() {
        match c {
            '*' => out.push_str(".*"),
            c if "\\.+?()[]{}|^$".contains(c) => {
                out.push('\\');
                out.push(c);
            }
            c => out.push(c),
        }
    }
    out.push('$');
    out
}

/// The SHA-256 of a PEM key's body, in hex.
fn fingerprint(pem: &str) -> String {
    let body: String = pem.lines().filter(|l| !l.starts_with("-----")).collect::<String>().split_whitespace().collect();
    let der = crate::layers::remote::decode_base64(&body).unwrap_or_else(|| body.into_bytes());
    Sha256::digest(&der).iter().map(|b| format!("{b:02x}")).collect()
}

/// A signer as View Policy shows it: a PEM key by its fingerprint.
pub fn shown(item: &str) -> String {
    match Signer::parse(item) {
        Ok(Signer::Key(Key::Pem(pem))) => format!("Public key, SHA-256 {}…", &fingerprint(&pem)[..16]),
        _ => item.to_string(),
    }
}

/// What the policy asks of a container's image before it starts.
#[derive(Debug, Clone, PartialEq)]
pub enum Requirement {
    /// Any signature cosign can check keyless.
    Any,
    Signers(Vec<Signer>),
}

impl Requirement {
    /// Changes whenever the policy's value does, so what was verified under another one isn't kept.
    fn fingerprint(value: &Value) -> String {
        let text = value.to_string();
        Sha256::digest(text.as_bytes()).iter().take(8).map(|b| format!("{b:02x}")).collect()
    }
}

/// What `registries.requireSigned` asks, where it's set, and a fingerprint of it.
pub fn requirement(policy: &Policy) -> Option<(Requirement, String, String)> {
    let (value, source) = policy.value(KEY)?;
    let requirement = match value {
        Value::Bool(true) => Requirement::Any,
        Value::Array(items) => Requirement::Signers(items.iter().filter_map(Value::as_str).filter_map(|i| Signer::parse(i).ok()).collect()),
        _ => return None,
    };
    Some((requirement, source.to_string(), Requirement::fingerprint(value)))
}

// ───────────── What was verified ─────────────

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Verified {
    /// The image as it was asked for.
    pub reference: String,
    /// `registry/repository@sha256:…`, as cosign checked it.
    pub digest: String,
    /// Who signed: the certificate's identity, or which key.
    pub signer: String,
    pub checked_ms: u64,
    /// The policy it was checked under (`Requirement::fingerprint`).
    pub policy: String,
}

#[derive(Serialize, Deserialize, Default, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Store {
    #[serde(default)]
    pub verified: Vec<Verified>,
}

static STORE: LazyLock<Mutex<BTreeMap<PathBuf, Store>>> = LazyLock::new(Default::default);

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

fn with_store<T>(data_dir: &Path, f: impl FnOnce(&mut Store) -> T) -> T {
    let path = data_dir.join(FILE);
    let mut all = STORE.lock_safe();
    let store = all.entry(path.clone()).or_insert_with(|| crate::persist::load_json(&path).unwrap_or_default());
    f(store)
}

/// What was verified lately, newest first, for Settings > Organization and reports.
pub fn recent(data_dir: &Path) -> Vec<Verified> {
    let now = now_ms();
    let mut list: Vec<Verified> = with_store(data_dir, |s| s.verified.iter().filter(|v| now.saturating_sub(v.checked_ms) < KEEP_MS).cloned().collect());
    list.sort_by_key(|v| std::cmp::Reverse(v.checked_ms));
    list
}

fn recall(data_dir: &Path, digest: &str, policy: &str) -> Option<Verified> {
    let now = now_ms();
    with_store(data_dir, |s| s.verified.iter().find(|v| v.digest == digest && v.policy == policy && now.saturating_sub(v.checked_ms) < KEEP_MS).cloned())
}

fn remember(data_dir: &Path, verified: &Verified) {
    let path = data_dir.join(FILE);
    let snapshot = with_store(data_dir, |s| {
        let now = now_ms();
        s.verified.retain(|v| v.digest != verified.digest && now.saturating_sub(v.checked_ms) < KEEP_MS);
        s.verified.push(verified.clone());
        if s.verified.len() > MAX_KEPT {
            let extra = s.verified.len() - MAX_KEPT;
            s.verified.drain(..extra);
        }
        s.clone()
    });
    let _ = crate::persist::write_json(&path, &snapshot);
}

// ───────────── Checking ─────────────

/// `registry/repository@digest` for cosign, from the image's repository digests: the one in the
/// repository it was asked for by, else the first.
pub fn pick_digest(reference: &str, repo_digests: &[String]) -> Option<String> {
    let wanted = crate::org::allow::origin(reference);
    let parsed: Vec<(Option<crate::org::allow::Origin>, &String)> = repo_digests.iter().map(|d| (crate::org::allow::origin(d), d)).collect();
    let pick = parsed.iter().find(|(o, _)| o.is_some() && *o == wanted).or_else(|| parsed.first()).map(|(_, d)| d.to_string())?;
    let image = parse_reference(&pick).ok()?;
    image.reference.starts_with("sha256:").then(|| format!("{}/{}@{}", image.registry, image.repository, image.reference))
}

fn loopback(digest: &str) -> bool {
    let host = digest.split('/').next().unwrap_or_default();
    let name = host.rsplit_once(':').map_or(host, |(n, _)| n);
    matches!(name, "localhost" | "127.0.0.1" | "[::1]")
}

/// Who cosign said signed, from its JSON, or what the check was for.
fn signer_of(stdout: &str, signer: Option<&Signer>) -> String {
    trust::parse_verified(stdout).into_iter().find_map(|s| s.identity).or_else(|| signer.map(Signer::describe)).unwrap_or_else(|| "a valid signature".into())
}

/// Checks `digest` (`registry/repository@sha256:…`) with cosign against the requirement.
pub async fn verify_digest(
    exe: &Path,
    data_dir: &Path,
    requirement: &Requirement,
    reference: &str,
    digest: &str,
    policy: &str,
    token: &CancellationToken,
) -> Result<Verified, String> {
    let keys = crate::dockertools::cosign_dir(data_dir).join("policy-keys");
    let attempts: Vec<Option<&Signer>> = match requirement {
        Requirement::Any => vec![None],
        Requirement::Signers(signers) if signers.is_empty() => {
            return Err("Your organization's list of signers is empty, so no image can be verified (registries.requireSigned).".into());
        }
        Requirement::Signers(signers) => signers.iter().map(Some).collect(),
    };
    let mut reasons: Vec<String> = Vec::new();
    for signer in attempts {
        let mut args: Vec<String> = vec!["verify".into(), "--output".into(), "json".into()];
        match signer {
            Some(s) => args.extend(s.args(&keys).map_err(|e| e.to_string())?),
            None => args.extend(["--certificate-identity-regexp".into(), ".*".into(), "--certificate-oidc-issuer-regexp".into(), ".*".into()]),
        }
        if loopback(digest) {
            args.push("--allow-http-registry=true".into());
        }
        args.push("--".into());
        args.push(digest.to_string());
        let ran = trust::run_signed_in_if_needed(exe, &args, data_dir, None, token).await.map_err(|e| e.to_string())?;
        if ran.ok {
            return Ok(Verified {
                reference: reference.to_string(),
                digest: digest.to_string(),
                signer: signer_of(&ran.stdout, signer),
                checked_ms: now_ms(),
                policy: policy.to_string(),
            });
        }
        reasons.push(match trust::parse_failure(&ran.stderr) {
            trust::Failure::NoSignatures => "it isn't signed".into(),
            trust::Failure::Mismatch { subjects, .. } if !subjects.is_empty() => format!("it's signed by {}", subjects.join(", ")),
            trust::Failure::Mismatch { .. } => "no signature is from a signer your organization names".into(),
            trust::Failure::Denied => "the registry refused cosign's request".into(),
            trust::Failure::Other(m) if m.is_empty() => "cosign couldn't check its signature".into(),
            trust::Failure::Other(m) => m.chars().take(200).collect(),
        });
    }
    reasons.dedup();
    let named = match requirement {
        Requirement::Any => "a signature cosign can check".to_string(),
        Requirement::Signers(s) if s.len() == 1 => s[0].describe(),
        Requirement::Signers(_) => "one of the signers it names".into(),
    };
    Err(format!("Your organization requires images signed by {named} ({KEY}), and cosign couldn't verify {reference}: {}.", reasons.join("; ")))
}

/// Quayside's cosign, fetched (and checked against its pinned SHA-256) when there's none.
async fn cosign_exe(data_dir: &Path, token: &CancellationToken) -> EngineResult<PathBuf> {
    if let Some(exe) = trust::cosign(data_dir) {
        return Ok(exe);
    }
    crate::dockertools::download_cosign(data_dir, token, &mut |_| {}).await?;
    trust::cosign(data_dir).ok_or_else(|| EngineError::Io("Quayside couldn't find cosign after fetching it.".into()))
}

/// The repository digests an engine's `inspect` lists for an image.
pub fn repo_digests(inspect: &Value) -> Vec<String> {
    inspect["RepoDigests"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect()
}

/// Checks an image before a container starts from it: nothing without the policy; with it, the
/// digest is verified (or recalled from a recent check) or the start is refused with the reason.
pub async fn check(data_dir: &Path, reference: &str, digests: &[String], token: &CancellationToken) -> EngineResult<()> {
    let Some((requirement, _, policy)) = requirement(&crate::policy::current()) else { return Ok(()) };
    let Some(digest) = pick_digest(reference, digests) else {
        return Err(EngineError::Blocked(format!(
            "Your organization requires signed images ({KEY}), and {reference} was built here or loaded from a file, so it has no registry signature to check."
        )));
    };
    if recall(data_dir, &digest, &policy).is_some() {
        return Ok(());
    }
    let exe = cosign_exe(data_dir, token).await?;
    let verified = verify_digest(&exe, data_dir, &requirement, reference, &digest, &policy, token).await.map_err(EngineError::Blocked)?;
    crate::telemetry::event(
        crate::telemetry::Level::Info,
        "image.signature_verified",
        format_args!("Verified {} for your organization: signed by {}", verified.digest, verified.signer),
        &[("image.digest", verified.digest.clone())],
    );
    remember(data_dir, &verified);
    Ok(())
}

fn data_dir() -> EngineResult<PathBuf> {
    crate::home::dir().ok_or_else(|| EngineError::Io("Quayside has no data folder to keep cosign in.".into()))
}

/// Whether the policy requires signed images, so a start checks the image's signature first.
pub fn required() -> bool {
    requirement(&crate::policy::current()).is_some()
}

/// Refuses to start a container from `image` on `backend` unless its signature checks out.
pub async fn before_start(backend: &Backend, image: &str) -> EngineResult<()> {
    if requirement(&crate::policy::current()).is_none() {
        return Ok(());
    }
    let info = backend.inspect(ObjectType::Image, image).await?;
    check(&data_dir()?, image, &repo_digests(&info), &CancellationToken::new()).await
}

/// Refuses to start the container `id` unless its image's signature checks out.
pub async fn before_start_container(backend: &Backend, id: &str) -> EngineResult<()> {
    if requirement(&crate::policy::current()).is_none() {
        return Ok(());
    }
    let info = backend.inspect(ObjectType::Container, id).await?;
    let image = info["Image"].as_str().or_else(|| info["Config"]["Image"].as_str()).unwrap_or_default().to_string();
    let shown = info["Config"]["Image"].as_str().unwrap_or(&image).to_string();
    let image_info = backend.inspect(ObjectType::Image, &image).await?;
    check(&data_dir()?, &shown, &repo_digests(&image_info), &CancellationToken::new()).await
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::persist::fixtures;

    const PEM: &str = "-----BEGIN PUBLIC KEY-----\nMFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAEo1wYc/sJ3IFbDb0Bxa3j2fjvzrXg\nXo5JcZBzK0B9rZpV5mH3Lw3p3P8r4Qxr8b1cL2LwV6O2d5JQx0Uq8k8Tww==\n-----END PUBLIC KEY-----";

    #[test]
    fn the_policy_names_identities_and_keys() {
        assert_eq!(Signer::parse("https://github.com/contoso/*").unwrap(), Signer::Identity("https://github.com/contoso/*".into()));
        assert_eq!(Signer::parse("builds@contoso.com").unwrap(), Signer::Identity("builds@contoso.com".into()));
        assert_eq!(Signer::parse("https://keys.contoso.com/cosign.pub").unwrap(), Signer::Key(Key::Url("https://keys.contoso.com/cosign.pub".into())));
        assert!(matches!(Signer::parse(PEM).unwrap(), Signer::Key(Key::Pem(_))));
        let file = if cfg!(windows) { r"C:\Program Files\Contoso\cosign.pub" } else { "/etc/contoso/cosign.pub" };
        assert_eq!(Signer::parse(file).unwrap(), Signer::Key(Key::File(file.into())), "a path may have spaces");
        for bad in ["", "-x", "http://keys.contoso.com/cosign.pub", "two words", "-----BEGIN PUBLIC KEY-----\nnope"] {
            assert!(Signer::parse(bad).is_err(), "{bad}");
        }
        assert_eq!(identity_regex("https://github.com/contoso/*"), r"^https://github\.com/contoso/.*$");
    }

    #[test]
    fn the_policy_key_reads_true_a_list_or_one_string_and_view_policy_shows_keys_by_fingerprint() {
        let policy = crate::policy::from_value("p", json!({ "registries": { "requireSigned": ["https://github.com/contoso/*", PEM] } }));
        assert!(policy.view().issues.is_empty(), "{:?}", policy.view().issues);
        let (req, source, _) = requirement(&policy).unwrap();
        assert_eq!(source, "p");
        assert!(matches!(&req, Requirement::Signers(s) if s.len() == 2));
        let shown = policy.view().entries.into_iter().find(|e| e.key == KEY).unwrap().value;
        assert!(shown[1].as_str().unwrap().starts_with("Public key, SHA-256 "), "{shown}");
        assert_eq!(requirement(&crate::policy::from_value("p", json!({ "registries": { "requireSigned": 1 } }))).map(|r| r.0), Some(Requirement::Any));
        assert!(requirement(&crate::policy::from_value("p", json!({ "registries": { "requireSigned": "false" } }))).is_none());
        let one = crate::policy::from_value("p", json!({ "registries": { "requireSigned": "builds@contoso.com" } }));
        assert!(matches!(requirement(&one).map(|r| r.0), Some(Requirement::Signers(s)) if s == vec![Signer::Identity("builds@contoso.com".into())]));
        let bad = crate::policy::from_value("p", json!({ "registries": { "requireSigned": ["two words"] } }));
        assert!(bad.view().issues.iter().any(|i| i.key == KEY), "an unusable signer skips the key, with the reason");
    }

    #[test]
    fn the_digest_checked_is_the_one_in_the_repository_asked_for() {
        let digests = vec![
            "docker.io/library/redis@sha256:aaaa000000000000000000000000000000000000000000000000000000000000".to_string(),
            "ghcr.io/contoso/redis@sha256:bbbb000000000000000000000000000000000000000000000000000000000000".to_string(),
        ];
        assert_eq!(pick_digest("ghcr.io/contoso/redis:7", &digests).unwrap(), digests[1]);
        assert_eq!(pick_digest("redis:7", &digests).unwrap(), digests[0]);
        assert_eq!(pick_digest("shop-api:dev", &[]), None, "an image built here has no digest in a registry");
        assert!(loopback("127.0.0.1:5000/test/app@sha256:aa") && !loopback("ghcr.io/x@sha256:aa"));
    }

    #[tokio::test]
    async fn an_image_built_here_is_refused_when_the_policy_requires_signatures() {
        let _policy = crate::policy::testing::value(json!({ "registries": { "requireSigned": true } }));
        let dir = std::env::temp_dir().join(format!("quayside-signed-{}", std::process::id()));
        let err = check(&dir, "shop-api:dev", &[], &CancellationToken::new()).await.unwrap_err();
        assert_eq!(err.code(), "blocked");
        assert!(err.to_string().contains("registries.requireSigned") && err.to_string().contains("shop-api:dev"), "{err}");
        drop(_policy);
        assert!(check(&dir, "shop-api:dev", &[], &CancellationToken::new()).await.is_ok(), "nothing is checked without the policy");
    }

    #[test]
    fn a_verified_digest_is_remembered_under_its_policy_for_a_week() {
        let dir = std::env::temp_dir().join(format!("quayside-signed-store-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let fresh = Verified { reference: "r".into(), digest: "ghcr.io/x@sha256:1".into(), signer: "s".into(), checked_ms: now_ms(), policy: "p1".into() };
        remember(&dir, &fresh);
        assert!(recall(&dir, "ghcr.io/x@sha256:1", "p1").is_some());
        assert!(recall(&dir, "ghcr.io/x@sha256:1", "p2").is_none(), "a changed policy checks again");
        let old = Verified { digest: "ghcr.io/x@sha256:2".into(), checked_ms: now_ms() - KEEP_MS - 1, ..fresh };
        remember(&dir, &old);
        assert!(recall(&dir, "ghcr.io/x@sha256:2", "p1").is_none());
        let shipped: Store = crate::persist::load_json(&fixtures::path("v0.12.0/org-signatures.json")).unwrap();
        assert_eq!(shipped.verified[0].signer, "https://github.com/contoso/web/.github/workflows/release.yml@refs/heads/main");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Signing with a throwaway key and checking it against a registry on 127.0.0.1, with Quayside's
/// cosign (`QUAYSIDE_COSIGN` names another): `cargo test --lib -- --ignored org::signed::live`.
#[cfg(test)]
mod live {
    use serde_json::json;

    use super::*;

    fn cosign() -> Option<PathBuf> {
        std::env::var_os("QUAYSIDE_COSIGN").map(PathBuf::from).or_else(|| crate::home::dir().and_then(|d| trust::cosign(&d)))
    }

    /// Runs cosign without holding the test's thread, which also serves the registry.
    async fn run(exe: &Path, dir: &Path, args: &[&str]) -> std::process::Output {
        tokio::process::Command::new(exe)
            .args(args)
            .current_dir(dir)
            .env("COSIGN_PASSWORD", "")
            .env("TUF_ROOT", dir.join("tuf"))
            .env("DOCKER_CONFIG", dir.join("docker"))
            .output()
            .await
            .unwrap()
    }

    #[tokio::test(flavor = "current_thread")]
    #[ignore = "needs cosign"]
    async fn a_throwaway_key_signs_an_image_and_only_that_key_verifies_it() {
        let Some(exe) = cosign() else {
            eprintln!("No cosign: set QUAYSIDE_COSIGN or get cosign in Quayside first.");
            return;
        };
        let dir = std::env::temp_dir().join(format!("quayside-cosign-live-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("docker")).unwrap();
        let registry = crate::org::testing::Registry::start().await;
        let (signed, unsigned) = (registry.push("test/signed").await, registry.push("test/unsigned").await);

        for name in ["a", "b"] {
            let out = run(&exe, &dir, &["generate-key-pair", "--output-key-prefix", name]).await;
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        }
        let out =
            run(&exe, &dir, &["sign", "--yes", "--key", "a.key", "--tlog-upload=false", "--allow-http-registry=true", "--use-signing-config=false", &signed])
                .await;
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));

        let token = CancellationToken::new();
        let key_a = std::fs::read_to_string(dir.join("a.pub")).unwrap();
        let only_a = Requirement::Signers(vec![Signer::parse(&key_a).unwrap()]);
        let verified = verify_digest(&exe, &dir, &only_a, "test/signed", &signed, "p", &token).await.unwrap();
        assert!(verified.signer.contains("public key"), "{}", verified.signer);

        let only_b = Requirement::Signers(vec![Signer::parse(dir.join("b.pub").to_str().unwrap()).unwrap()]);
        let refused = verify_digest(&exe, &dir, &only_b, "test/signed", &signed, "p", &token).await.unwrap_err();
        assert!(refused.contains(KEY) && refused.contains("test/signed"), "{refused}");
        let unsigned_refused = verify_digest(&exe, &dir, &only_a, "test/unsigned", &unsigned, "p", &token).await.unwrap_err();
        assert!(unsigned_refused.contains(KEY), "{unsigned_refused}");

        // The same through the policy and the digest list an engine's inspect gives.
        let _policy = crate::policy::testing::value(json!({ "registries": { "requireSigned": [key_a] } }));
        std::fs::create_dir_all(crate::dockertools::cosign_dir(&dir)).unwrap();
        std::fs::copy(&exe, crate::dockertools::cosign_dir(&dir).join(crate::security::exe_name("cosign"))).unwrap();
        check(&dir, "test/signed", std::slice::from_ref(&signed), &token).await.unwrap();
        assert!(recent(&dir).iter().any(|v| v.digest == signed), "the verified digest is remembered");
        let err = check(&dir, "test/unsigned", std::slice::from_ref(&unsigned), &token).await.unwrap_err();
        assert_eq!(err.code(), "blocked");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
