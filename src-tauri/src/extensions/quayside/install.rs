//! Installing a Quayside extension: from a folder in dev mode (served from where it is) or from an
//! image labeled `dev.quayside.extension`, whose value is the folder in the image that holds the
//! extension. Its files are copied out of a created, never started, container. Either way the user
//! reviews what it asks for first ([`Review`]), and again when an update asks for more.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use super::{
    backend, display_path,
    manifest::{self, FILE, Manifest, Problem},
    now_ms,
    registry::{self, Installed, Source},
};
use crate::{
    engine::{
        ACTION_TIMEOUT, Backend, ObjectType,
        cli::operand,
        error::{EngineError, EngineResult},
    },
    extensions::{DockerCli, Permissions},
    layers::updates::trust::{self, TrustReport, Verdict},
};

/// The label that makes an image a Quayside extension. Its value is the folder in the image that
/// holds `quayside-extension.json`.
pub const LABEL: &str = "dev.quayside.extension";
/// The label Docker Desktop's extensions carry, so an image of one can be installed as one.
const DOCKER_LABEL: &str = "com.docker.desktop.extension.api.version";

type Log<'a> = &'a mut (dyn FnMut(String) + Send);

/// How long an install may take: pulling an image and starting a backend.
pub const INSTALL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(1800);

/// One permission as the review shows it.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Asked {
    pub permission: String,
    /// What kind of reach it is, which picks its icon: `read`, `act`, `network`, `local`, `agents`,
    /// `palette` or `notify`.
    pub kind: &'static str,
    pub text: String,
    /// It wasn't granted to the copy installed now.
    pub new: bool,
}

/// What installing an extension gives it, for the user to review first.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Review {
    pub manifest: Manifest,
    pub source: Source,
    pub permissions: Vec<Asked>,
    /// The version installed now, when this replaces it.
    pub replaces: Option<String>,
    /// Permissions it asks for beyond what the installed copy has.
    pub more: Vec<String>,
    /// What its backend's compose file asks of the engine.
    pub backend: Option<Permissions>,
    /// Who signed the image, for an image.
    pub signature: Option<TrustReport>,
    /// What its tools add to an agent's context, in bytes.
    pub tool_bytes: usize,
}

/// A prepared install: what it would get, or what's wrong with it.
#[derive(Serialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct Prepared {
    pub review: Option<Review>,
    pub problems: Vec<Problem>,
    /// The image is a Docker Desktop extension, which installs as one.
    pub docker_extension: bool,
}

/// What was reviewed, kept until it's installed or discarded.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Staged {
    pub manifest: Manifest,
    pub source: Source,
}

/// A loopback name or an address on a private network: something on this computer or this network.
fn local_host(host: &str) -> Option<&'static str> {
    if host == "localhost" || host.ends_with(".localhost") || host.starts_with("127.") {
        return Some("a service on this computer");
    }
    let octets: Vec<u8> = host.split('.').filter_map(|o| o.parse().ok()).collect();
    match octets.as_slice() {
        [10, ..] | [192, 168, ..] | [169, 254, ..] => Some("an address on your network"),
        [172, b, ..] if (16..=31).contains(b) => Some("an address on your network"),
        _ => None,
    }
}

fn plural(n: usize, one: &str, many: &str) -> String {
    if n == 1 { format!("1 {one}") } else { format!("{n} {many}") }
}

/// A permission in words, and the kind of reach it is.
pub fn describe(permission: &str, m: &Manifest) -> (&'static str, String) {
    if let Some(host) = permission.strip_prefix(manifest::FETCH) {
        return match (host.strip_prefix("*."), local_host(host)) {
            (Some(domain), _) => ("network", format!("Connect to any address under {domain}")),
            (None, Some(what)) => ("local", format!("Connect to {host}, {what}")),
            (None, None) => ("network", format!("Connect to {host}")),
        };
    }
    match permission {
        manifest::CONTAINERS_READ => ("read", "See your containers: their names, states, images, ports and settings, with environment values hidden".into()),
        manifest::CONTAINERS_ACT => ("act", "Start, stop and restart your containers".into()),
        manifest::IMAGES_READ => ("read", "See your images and their details".into()),
        manifest::LOGS_READ => ("read", "Read your containers' logs, with secrets masked".into()),
        manifest::MCP_TOOLS => {
            let tools = &m.contributes.tools;
            let changing = tools.iter().filter(|t| t.effect != manifest::Effect::Read).count();
            let given = format!("Give agents {} through Quayside's MCP server", plural(tools.len(), "tool", "tools"));
            let text = match changing {
                0 => given,
                n if n == tools.len() && n == 1 => format!("{given}. It changes things, so Quayside asks you first"),
                n if n == tools.len() => format!("{given}. They change things, so Quayside asks you first"),
                1 => format!("{given}. Quayside asks you before it runs the one that changes things"),
                n => format!("{given}. Quayside asks you before it runs the {n} that change things"),
            };
            ("agents", text)
        }
        manifest::PALETTE_COMMANDS => ("palette", format!("Add {} to the command palette", plural(m.contributes.commands.len(), "command", "commands"))),
        manifest::NOTIFICATIONS => ("notify", "Show notifications".into()),
        other => ("read", other.to_string()),
    }
}

/// The review of a manifest against what's installed now.
pub fn review(data_dir: &Path, manifest: Manifest, source: Source, backend: Option<Permissions>, signature: Option<TrustReport>) -> Review {
    let installed = registry::find(data_dir, &manifest.id);
    let more = installed.as_ref().map(|i| i.more(&manifest)).unwrap_or_default();
    let permissions = manifest
        .permissions
        .iter()
        .map(|p| {
            let (kind, text) = describe(p, &manifest);
            Asked { permission: p.clone(), kind, text, new: installed.is_some() && more.contains(p) }
        })
        .collect();
    Review {
        tool_bytes: crate::mcp::tools::extensions::bytes(&manifest),
        replaces: installed.map(|i| i.manifest.version),
        more,
        permissions,
        backend,
        signature,
        source,
        manifest,
    }
}

// ───────────── Reading a folder ─────────────

/// Reads and checks the manifest in a folder, and that every file it names is there.
pub fn read_folder(folder: &Path) -> Result<Manifest, Vec<Problem>> {
    let problem = |message: String| vec![Problem { path: String::new(), message }];
    let bytes = match std::fs::read(folder.join(FILE)) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(problem(format!("This folder has no {FILE}."))),
        Err(e) => return Err(problem(format!("Quayside couldn't read {FILE}: {e}"))),
    };
    let manifest = manifest::parse(&String::from_utf8_lossy(&bytes))?;
    check_files(folder, &manifest)?;
    Ok(manifest)
}

/// Every file the manifest names is in the folder, and no link leads out of it.
fn check_files(folder: &Path, m: &Manifest) -> Result<(), Vec<Problem>> {
    let root = folder.canonicalize().map_err(|e| vec![Problem { path: String::new(), message: format!("Quayside couldn't read the folder: {e}") }])?;
    let mut problems = Vec::new();
    for (path, file) in m.files() {
        match root.join(file).canonicalize() {
            Ok(full) if full.starts_with(&root) && full.is_file() => {}
            Ok(full) if full.starts_with(&root) => problems.push(Problem { path, message: format!("{file} isn't a file.") }),
            Ok(_) => problems.push(Problem { path, message: format!("{file} leads outside the extension's folder.") }),
            Err(_) => problems.push(Problem { path, message: format!("{file} isn't in the extension's folder.") }),
        }
    }
    if problems.is_empty() { Ok(()) } else { Err(problems) }
}

/// What a backend's compose file asks of the engine, refusing one that reads files on this PC.
fn backend_review(folder: &Path, m: &Manifest, image: &str) -> Result<Option<Permissions>, Vec<Problem>> {
    let Some(spec) = &m.backend else { return Ok(None) };
    let problem = |message: String| vec![Problem { path: "backend.compose".into(), message }];
    let text = std::fs::read_to_string(folder.join(&spec.compose)).map_err(|e| problem(format!("Quayside couldn't read {}: {e}", spec.compose)))?;
    crate::extensions::check_compose(&text, image).map_err(|e| problem(e.to_string()))?;
    let (services, mut permissions) = crate::extensions::permissions(&text, image);
    if services.is_empty() {
        return Err(problem(format!("{} has no services.", spec.compose)));
    }
    crate::extensions::override_compose(&services, spec.socket.as_deref()).map_err(|e| problem(e.to_string()))?;
    if spec.socket.is_some() {
        permissions.images.push(crate::extensions::BRIDGE_IMAGE.into());
    }
    Ok(Some(permissions))
}

fn stage(data_dir: &Path, review: &Review) -> EngineResult<()> {
    let staged = Staged { manifest: review.manifest.clone(), source: review.source.clone() };
    crate::persist::write_json(&registry::staged_record(data_dir, &review.manifest.id), &staged)
        .map_err(|e| EngineError::Io(format!("Quayside couldn't keep what it read: {e}")))
}

/// Reads a folder for a dev mode install: it'll be served from there, and read again when it changes.
pub fn prepare_folder(data_dir: &Path, path: &str) -> EngineResult<Prepared> {
    let given = PathBuf::from(path.trim());
    let folder = given.canonicalize().map_err(|_| EngineError::InvalidInput(format!("Quayside can't find the folder {}.", given.display())))?;
    if !folder.is_dir() {
        return Err(EngineError::InvalidInput(format!("Choose a folder that holds {FILE}.")));
    }
    let manifest = match read_folder(&folder) {
        Ok(m) => m,
        Err(problems) => return Ok(Prepared { problems, ..Prepared::default() }),
    };
    let backend = match backend_review(&folder, &manifest, "") {
        Ok(b) => b,
        Err(problems) => return Ok(Prepared { problems, ..Prepared::default() }),
    };
    let review = review(data_dir, manifest, Source::Folder { path: display_path(&folder) }, backend, None);
    stage(data_dir, &review)?;
    Ok(Prepared { review: Some(review), ..Prepared::default() })
}

/// The folder an image's label names: absolute inside the image, never climbing out of it.
pub fn image_folder(label: &str) -> EngineResult<String> {
    let trimmed = label.trim();
    let bad = || EngineError::InvalidInput(format!("The {LABEL} label names {trimmed}, which isn't a folder in the image. Use a path like /extension."));
    if !trimmed.starts_with('/') || trimmed.contains('\\') || trimmed.chars().any(char::is_control) {
        return Err(bad());
    }
    let parts: Vec<&str> = trimmed.split('/').filter(|p| !p.is_empty() && *p != ".").collect();
    if parts.contains(&"..") {
        return Err(bad());
    }
    Ok(format!("/{}", parts.join("/")))
}

/// The registry digest an image was pulled by, which signatures are made over.
pub fn repo_digest(info: &Value, image: &str) -> Option<String> {
    let repo = crate::extensions::id_for(image);
    let digests: Vec<&str> = info.get("RepoDigests").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).collect();
    let pick = digests.iter().find(|d| crate::extensions::id_for(d.split('@').next().unwrap_or_default()) == repo).or(digests.first())?;
    pick.split_once('@').map(|(_, digest)| digest.to_string()).filter(|d| d.starts_with("sha256:"))
}

/// What the review says about an image built on this computer, which has nothing to verify.
fn unsigned_here(image: &str) -> TrustReport {
    TrustReport {
        reference: image.to_string(),
        digest: String::new(),
        verdict: Verdict::NotChecked,
        summary: "Built on this computer".into(),
        reason: Some("It wasn't pulled from a registry, so there's no signature to check.".into()),
        publisher: None,
        signers: Vec::new(),
        provenance: None,
        attached: Vec::new(),
        signatures: 0,
        checked_ms: now_ms(),
    }
}

/// Pulls an image, copies the extension out of it, reads it, and checks who signed the image.
pub async fn prepare_image(backend: &Backend, data_dir: &Path, image: &str, token: &CancellationToken, log: Log<'_>) -> EngineResult<Prepared> {
    let image = crate::extensions::with_tag(&operand(image.trim(), "image")?);
    if crate::extensions::id_for(&image).is_empty() {
        return Err(EngineError::InvalidInput("That isn't an image name.".into()));
    }
    // An organization's allowed registries hold for extensions as they do for pulls and runs.
    crate::org::allow::enforce(backend.kind, &image)?;
    // An image built on this computer isn't in a registry: it's used as it is.
    let pulled = match crate::extensions::pull(backend, &image, token, log).await {
        Ok(()) => true,
        Err(e) => {
            if matches!(e, EngineError::Cancelled) || backend.inspect(ObjectType::Image, &image).await.is_err() {
                return Err(e);
            }
            log(format!("Using {image} as it is on {}: it couldn't be pulled ({e}).", backend.kind.display_name()));
            false
        }
    };
    let info = backend.inspect(ObjectType::Image, &image).await?;
    let labels = info.pointer("/Config/Labels").cloned().unwrap_or(Value::Null);
    let Some(label) = labels.get(LABEL).and_then(Value::as_str) else {
        if labels.get(DOCKER_LABEL).is_some() {
            return Ok(Prepared { docker_extension: true, ..Prepared::default() });
        }
        return Err(EngineError::InvalidInput(format!("{image} isn't a Quayside extension: it has no {LABEL} label.")));
    };
    let inside = image_folder(label)?;
    // So does its requirement for signed images: nothing is copied out of an image it refuses, and
    // a verified one shares the record containers' checks keep.
    crate::org::signed::check(data_dir, &image, &crate::org::signed::repo_digests(&info), token).await?;
    // One that couldn't be pulled has no registry copy to verify, though the containerd image
    // store lists a digest for a build too.
    let digest = if pulled { repo_digest(&info, &image) } else { None };
    let work = registry::root(data_dir).join(".staging").join(format!("image-{}", crate::extensions::id_for(&image)));
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work)?;
    let container = format!("quayside-qx-extract-{}", crate::telemetry::random_u64() & 0xffff_ffff);
    backend
        .run(vec!["create".into(), "--name".into(), container.clone(), "--entrypoint".into(), "/quayside-none".into(), image.clone()], ACTION_TIMEOUT)
        .await?;
    log(format!("Copying {inside} out of the image…"));
    let copied = crate::extensions::take(backend, &container, &inside, &work.join("files"), true).await;
    crate::extensions::discard_container(backend, &container).await;
    let cleanup = |work: &Path| {
        let _ = std::fs::remove_dir_all(work);
    };
    if let Err(e) = copied {
        cleanup(&work);
        return Err(EngineError::InvalidInput(format!("Quayside couldn't copy {inside} out of {image}: {e}")));
    }
    let files = work.join("files");
    let read = read_folder(&files).and_then(|m| backend_review(&files, &m, &image).map(|b| (m, b)));
    let (manifest, backend_permissions) = match read {
        Ok(found) => found,
        Err(problems) => {
            cleanup(&work);
            return Ok(Prepared { problems, ..Prepared::default() });
        }
    };
    let stage_dir = registry::staging(data_dir, &manifest.id);
    let _ = std::fs::remove_dir_all(&stage_dir);
    std::fs::rename(&files, &stage_dir)?;
    cleanup(&work);
    let signature = match &digest {
        Some(digest) => {
            log("Checking who signed the image…".into());
            match crate::telemetry::work("extension.verify", &image, trust::verify(data_dir, &image, digest, None, token)).await {
                Ok(report) => Some(report),
                Err(EngineError::Cancelled) => return Err(EngineError::Cancelled),
                Err(e) => {
                    log(format!("Couldn't check its signature: {e}"));
                    None
                }
            }
        }
        None => Some(unsigned_here(&image)),
    };
    let review = review(data_dir, manifest, Source::Image { image, digest }, backend_permissions, signature);
    stage(data_dir, &review)?;
    log(format!("{} is ready to review", review.manifest.name));
    Ok(Prepared { review: Some(review), ..Prepared::default() })
}

fn valid(id: &str) -> EngineResult<&str> {
    if manifest::valid_id(id) { Ok(id) } else { Err(EngineError::InvalidInput(format!("{} isn't an extension's id.", super::shown(id)))) }
}

/// Deletes what was copied for a review that won't be installed.
pub fn discard(data_dir: &Path, id: &str) -> EngineResult<()> {
    let id = valid(id)?;
    let _ = std::fs::remove_dir_all(registry::staging(data_dir, id));
    let _ = std::fs::remove_file(registry::staged_record(data_dir, id));
    Ok(())
}

/// Installs what the user reviewed: the folder's manifest, or the files copied out of the image.
pub async fn commit(
    data_dir: &Path,
    id: &str,
    docker: impl FnOnce() -> EngineResult<DockerCli>,
    token: &CancellationToken,
    log: Log<'_>,
) -> EngineResult<Installed> {
    let id = valid(id)?;
    let staged: Staged = crate::persist::load_json(&registry::staged_record(data_dir, id))
        .ok_or_else(|| EngineError::InvalidInput("Review the extension again: what was reviewed is gone.".into()))?;
    if let Source::Folder { path } = &staged.source {
        let now = read_folder(Path::new(path)).map_err(|p| EngineError::InvalidInput(manifest::summary(&p)))?;
        if now != staged.manifest {
            return Err(EngineError::InvalidInput("Its folder changed after you reviewed it. Review it again.".into()));
        }
    }
    let old = registry::find(data_dir, id);
    let needs_docker = staged.manifest.backend.is_some() || old.as_ref().is_some_and(|o| o.manifest.backend.is_some());
    let docker = if needs_docker { Some(docker()?) } else { None };
    if let (Some(old), Some(docker)) = (&old, &docker)
        && old.manifest.backend.is_some()
    {
        log(format!("Stopping {}'s backend…", old.manifest.name));
        let _ = backend::stop(docker, data_dir, old, false, log).await;
    }
    if matches!(staged.source, Source::Image { .. }) {
        let target = registry::files(data_dir, id);
        let _ = std::fs::remove_dir_all(&target);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::rename(registry::staging(data_dir, id), &target)
            .map_err(|e| EngineError::Io(format!("Quayside couldn't put the extension's files in place: {e}")))?;
    }
    let now = now_ms();
    let installed = Installed {
        granted: staged.manifest.permissions.clone(),
        enabled: old.as_ref().is_none_or(|o| o.enabled),
        installed_ms: old.as_ref().map_or(now, |o| o.installed_ms),
        updated_ms: now,
        pending: None,
        manifest: staged.manifest,
        source: staged.source,
    };
    registry::change(data_dir, |r| {
        r.put(installed.clone());
        Ok(())
    })?;
    let _ = std::fs::remove_file(registry::staged_record(data_dir, id));
    registry::set_problems(id, Vec::new());
    if let Some(docker) = &docker
        && installed.manifest.backend.is_some()
        && installed.enabled
    {
        backend::start(docker, data_dir, &installed, token, log).await?;
    }
    log(format!("Installed {} {}", installed.manifest.name, installed.manifest.version));
    Ok(installed)
}

/// Stops its backend and deletes its volumes, deletes its copied files and its image, and forgets
/// it. A dev folder is left as it is.
pub async fn remove(data_dir: &Path, id: &str, docker: impl FnOnce() -> EngineResult<DockerCli>, engine: Option<&Backend>, log: Log<'_>) -> EngineResult<()> {
    let id = valid(id)?;
    let ext = registry::find(data_dir, id).ok_or_else(|| EngineError::InvalidInput(format!("No extension named {id} is installed.")))?;
    if ext.manifest.backend.is_some() {
        // A backend left running would hold its ports and volumes with nothing to remove it.
        backend::stop(&docker()?, data_dir, &ext, true, log).await?;
    }
    if let Source::Image { image, .. } = &ext.source {
        let _ = std::fs::remove_dir_all(registry::files(data_dir, id));
        match engine {
            Some(b) => {
                if let Err(e) = b.remove(ObjectType::Image, image, false).await {
                    log(format!("Kept the image {image}: {e}"));
                }
            }
            None => log(format!("Kept the image {image}: no engine is running.")),
        }
    }
    let _ = std::fs::remove_dir_all(registry::backend_dir(data_dir, id));
    registry::change(data_dir, |r| Ok(r.remove(id).map(|_| ())))?;
    registry::set_problems(id, Vec::new());
    log(format!("Removed {}", ext.manifest.name));
    Ok(())
}

/// Turns an extension on or off, starting or stopping its backend with it.
pub async fn set_enabled(data_dir: &Path, id: &str, enabled: bool, docker: impl FnOnce() -> EngineResult<DockerCli>) -> EngineResult<Installed> {
    let id = valid(id)?;
    let ext = registry::find(data_dir, id).ok_or_else(|| EngineError::InvalidInput(format!("No extension named {id} is installed.")))?;
    if ext.manifest.backend.is_some() && ext.enabled != enabled {
        let docker = docker()?;
        let mut quiet = |_: String| {};
        if enabled {
            backend::start(&docker, data_dir, &ext, &CancellationToken::new(), &mut quiet).await?;
        } else {
            let _ = backend::stop(&docker, data_dir, &ext, false, &mut quiet).await;
        }
    }
    registry::change(data_dir, |r| {
        let e = r.get_mut(id).ok_or_else(|| EngineError::InvalidInput(format!("No extension named {id} is installed.")))?;
        e.enabled = enabled;
        Ok(e.clone())
    })
}

/// The review of a dev folder's update that asks for more than it has.
pub fn review_pending(data_dir: &Path, id: &str) -> EngineResult<Review> {
    let id = valid(id)?;
    let ext = registry::find(data_dir, id).ok_or_else(|| EngineError::InvalidInput(format!("No extension named {id} is installed.")))?;
    let pending = ext.pending.clone().ok_or_else(|| EngineError::InvalidInput(format!("{} has no update waiting for review.", ext.manifest.name)))?;
    let backend = backend_review(&ext.root(data_dir), &pending, "").map_err(|p| EngineError::InvalidInput(manifest::summary(&p)))?;
    Ok(review(data_dir, pending, ext.source, backend, None))
}

/// Grants a reviewed update what it asks for, and applies it.
pub fn accept(data_dir: &Path, id: &str) -> EngineResult<Installed> {
    let id = valid(id)?;
    registry::change(data_dir, |r| {
        let e = r.get_mut(id).ok_or_else(|| EngineError::InvalidInput(format!("No extension named {id} is installed.")))?;
        let pending = e.pending.take().ok_or_else(|| EngineError::InvalidInput(format!("{} has no update waiting for review.", e.manifest.name)))?;
        e.granted = pending.permissions.clone();
        e.manifest = pending;
        e.updated_ms = now_ms();
        Ok(e.clone())
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("quayside-qext-install-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn folder(name: &str, manifest: Value, files: &[&str]) -> PathBuf {
        let dir = temp(name).join("ext");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(FILE), manifest.to_string()).unwrap();
        for f in files {
            let path = dir.join(f);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "x").unwrap();
        }
        dir
    }

    fn hello(version: &str, permissions: &[&str]) -> Value {
        json!({ "manifestVersion": 1, "id": "hello-test", "name": "Hello", "version": version, "publisher": "Quayside tests",
            "ui": { "entry": "index.html" }, "icon": "icon.svg", "permissions": permissions })
    }

    #[test]
    fn permissions_read_as_sentences() {
        let m: Manifest = serde_json::from_value(
            json!({ "manifestVersion": 1, "id": "x", "name": "X", "version": "1.0.0", "publisher": "p", "ui": { "entry": "index.html" },
            "contributes": { "commands": [{ "id": "a", "title": "A" }], "tools": [
                { "name": "a", "title": "A", "description": "d", "effect": "read", "input": {} },
                { "name": "b", "title": "B", "description": "d", "effect": "change", "input": {} } ] } }),
        )
        .unwrap();
        assert_eq!(describe("containers:act", &m), ("act", "Start, stop and restart your containers".into()));
        assert_eq!(describe("network:fetch:api.github.com", &m), ("network", "Connect to api.github.com".into()));
        assert_eq!(describe("network:fetch:*.example.com", &m), ("network", "Connect to any address under example.com".into()));
        assert_eq!(describe("network:fetch:localhost", &m), ("local", "Connect to localhost, a service on this computer".into()));
        assert_eq!(describe("network:fetch:192.168.1.10", &m), ("local", "Connect to 192.168.1.10, an address on your network".into()));
        assert_eq!(describe("network:fetch:172.20.0.2", &m).0, "local");
        assert_eq!(describe("network:fetch:172.32.0.2", &m).0, "network");
        assert_eq!(
            describe("mcp:tools", &m).1,
            "Give agents 2 tools through Quayside's MCP server. Quayside asks you before it runs the one that changes things"
        );
        assert_eq!(describe("palette:commands", &m).1, "Add 1 command to the command palette");
    }

    #[test]
    fn a_folder_reads_or_says_what_is_missing() {
        let data = temp("data-a");
        let dir = folder("a", hello("1.0.0", &["containers:read"]), &["index.html"]);
        let prepared = prepare_folder(&data, &dir.display().to_string()).unwrap();
        assert!(prepared.review.is_none());
        assert_eq!(prepared.problems, [Problem { path: "icon".into(), message: "icon.svg isn't in the extension's folder.".into() }]);
        std::fs::write(dir.join("icon.svg"), "<svg/>").unwrap();
        let review = prepare_folder(&data, &dir.display().to_string()).unwrap().review.unwrap();
        assert_eq!(review.permissions[0].text, "See your containers: their names, states, images, ports and settings, with environment values hidden");
        assert!(review.replaces.is_none() && review.more.is_empty() && !review.permissions[0].new);
        assert!(matches!(&review.source, Source::Folder { path } if !path.starts_with(r"\\?\")));
        assert!(prepare_folder(&data, &data.join("nope").display().to_string()).is_err());
        let empty = temp("empty");
        assert_eq!(prepare_folder(&data, &empty.display().to_string()).unwrap().problems[0].message, "This folder has no quayside-extension.json.");
    }

    #[test]
    fn a_folder_installs_and_an_update_that_asks_for_more_says_what() {
        let data = temp("data-b");
        let dir = folder("b", hello("1.0.0", &["containers:read"]), &["index.html", "icon.svg"]);
        prepare_folder(&data, &dir.display().to_string()).unwrap();
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let mut quiet = |_: String| {};
        let no_docker = || Err(EngineError::Unsupported("no docker".into()));
        let installed = rt.block_on(commit(&data, "hello-test", no_docker, &CancellationToken::new(), &mut quiet)).unwrap();
        assert!(installed.enabled && installed.dev() && installed.granted == ["containers:read"]);
        assert!(!registry::staged_record(&data, "hello-test").exists(), "the review record goes once it's installed");

        std::fs::write(dir.join(FILE), hello("1.1.0", &["containers:read", "containers:act"]).to_string()).unwrap();
        let review = prepare_folder(&data, &dir.display().to_string()).unwrap().review.unwrap();
        assert_eq!(review.replaces.as_deref(), Some("1.0.0"));
        assert_eq!(review.more, ["containers:act"]);
        assert!(review.permissions.iter().any(|p| p.permission == "containers:act" && p.new));
        assert!(review.permissions.iter().any(|p| p.permission == "containers:read" && !p.new));

        std::fs::write(dir.join(FILE), hello("1.2.0", &["containers:read"]).to_string()).unwrap();
        let changed = rt.block_on(commit(&data, "hello-test", no_docker, &CancellationToken::new(), &mut quiet)).unwrap_err();
        assert!(changed.to_string().contains("changed after you reviewed it"), "{changed}");

        rt.block_on(remove(&data, "hello-test", no_docker, None, &mut quiet)).unwrap();
        assert!(registry::find(&data, "hello-test").is_none());
        assert!(dir.join(FILE).exists(), "removing a dev install leaves its folder");
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn a_pending_update_is_reviewed_then_granted() {
        let data = temp("data-c");
        let dir = folder("c", hello("1.0.0", &["containers:read"]), &["index.html", "icon.svg"]);
        let mut first = registry::Installed {
            manifest: read_folder(&dir).unwrap(),
            source: Source::Folder { path: display_path(&dir) },
            granted: vec!["containers:read".into()],
            enabled: true,
            installed_ms: 1,
            updated_ms: 1,
            pending: None,
        };
        let pending = serde_json::from_value::<Manifest>(
            json!({ "manifestVersion": 1, "id": "hello-test", "name": "Hello", "version": "1.1.0", "publisher": "Quayside tests",
            "ui": { "entry": "index.html" }, "icon": "icon.svg", "permissions": ["containers:act", "containers:read"] }),
        )
        .unwrap();
        first.pending = Some(pending);
        registry::put(&data, first.clone());
        let review = review_pending(&data, "hello-test").unwrap();
        assert_eq!((review.manifest.version.as_str(), review.more.clone()), ("1.1.0", vec!["containers:act".to_string()]));
        let accepted = accept(&data, "hello-test").unwrap();
        assert!(accepted.pending.is_none() && accepted.has("containers:act") && accepted.manifest.version == "1.1.0");
        assert!(accept(&data, "hello-test").is_err(), "nothing is waiting now");
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn image_labels_name_a_folder_in_the_image() {
        assert_eq!(image_folder("/extension").unwrap(), "/extension");
        assert_eq!(image_folder("/opt//ext/./ui/").unwrap(), "/opt/ext/ui");
        for bad in ["extension", "/a/../../etc", "C:\\ext", "/x\ny"] {
            assert!(image_folder(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_digest_comes_from_the_images_own_repository() {
        let info = json!({ "RepoDigests": ["mirror.example.com/other@sha256:aaa", "ghcr.io/quayside-samples/log-lens@sha256:bbb"] });
        assert_eq!(repo_digest(&info, "ghcr.io/quayside-samples/log-lens:1.2.0").as_deref(), Some("sha256:bbb"));
        assert_eq!(repo_digest(&json!({ "RepoDigests": [] }), "hello:dev"), None, "built here, nothing to verify");
        assert_eq!(repo_digest(&json!({}), "hello:dev"), None);
        assert_eq!(unsigned_here("hello:dev").verdict, Verdict::NotChecked);
    }

    #[tokio::test]
    async fn an_organizations_allowed_registries_hold_for_extension_images() {
        let _policy = crate::policy::testing::value(json!({ "registries": { "allow": ["mcr.microsoft.com"] } }));
        let _windows = crate::org::allow::testing::set(None);
        let data = temp("allowed");
        // The engine's CLI is missing, so the refusal comes before Quayside runs anything.
        let backend = Backend { kind: crate::engine::model::EngineKind::Docker, exe: "no-such-engine.exe".into(), prefix: Vec::new() };
        let mut lines = Vec::new();
        let refused = prepare_image(&backend, &data, "ghcr.io/acme/port-notes:1.2.0", &CancellationToken::new(), &mut |l| lines.push(l)).await.unwrap_err();
        assert!(matches!(&refused, EngineError::Blocked(m) if m.contains("ghcr.io") && m.contains("registries.allow")), "{refused:?}");
        assert!(lines.is_empty(), "nothing was pulled: {lines:?}");
        let _ = std::fs::remove_dir_all(&data);
    }
}
