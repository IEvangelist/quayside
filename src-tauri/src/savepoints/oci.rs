//! Backups to a registry as an OCI artifact, and imports from one. The artifact has one layer, the
//! archive (`application/vnd.quayside.volume.v1.tar+zstd`, with `+age` when encrypted), the empty
//! config OCI 1.1 gives artifacts, and what the folder backup's manifest holds as annotations.
//! The archive streams into a chunked upload as it's made, so nothing is written to disk first.
//! Sign-ins come from where pulls find them: Docker's config and credential helpers, or the
//! provider's CLI. A registry on this computer speaks plain HTTP, as the engines assume.

use std::{
    collections::BTreeMap,
    io,
    path::Path,
    time::{Duration, Instant},
};

use reqwest::{Method, StatusCode, header};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::{
    backup::{self, Into, MEDIA_TYPE, MEDIA_TYPE_AGE, Passphrase, Report, Transfer},
    changed, copy, now_ms,
    pipeline::{self, ChannelReader, ChannelWriter, DEPTH},
    points::{self, Held},
    store::{self, Backup, Destination, Hold},
};
use crate::{
    engine::{
        Backend,
        error::{EngineError, EngineResult},
        parse::is_loopback_registry,
        volumes::volume_name,
    },
    layers::remote::{ImageRef, Registry, parse_reference},
    telemetry::TimedSend,
};

pub const MANIFEST_TYPE: &str = "application/vnd.oci.image.manifest.v1+json";
pub const EMPTY_TYPE: &str = "application/vnd.oci.empty.v1+json";
/// The digest of `{}`, the empty config.
pub const EMPTY_DIGEST: &str = "sha256:44136fa355b3678a1146ad16f7e8649e94fb4fc21fe77e8310c060f61caaff8a";
/// Upload chunks: big enough to keep requests few, small enough to resend.
const UPLOAD_CHUNK: usize = 8 << 20;
const MAX_MANIFEST: u64 = 4 << 20;

pub const ANNOTATION_VOLUME: &str = "dev.quayside.volume";
pub const ANNOTATION_TAR_BYTES: &str = "dev.quayside.volume.tar-bytes";
pub const ANNOTATION_LABELS: &str = "dev.quayside.volume.labels";
pub const ANNOTATION_KEY: &str = "dev.quayside.backup.key";
pub const ANNOTATION_CREATED: &str = "org.opencontainers.image.created";
pub const ANNOTATION_TITLE: &str = "org.opencontainers.image.title";

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Descriptor {
    pub media_type: String,
    pub digest: String,
    pub size: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub annotations: BTreeMap<String, String>,
}

/// An image manifest, as much of it as an artifact uses.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ArtifactManifest {
    pub schema_version: u32,
    #[serde(default)]
    pub media_type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact_type: Option<String>,
    pub config: Descriptor,
    pub layers: Vec<Descriptor>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub annotations: BTreeMap<String, String>,
}

/// The facts a folder backup's manifest holds, for the artifact.
pub struct Facts<'a> {
    pub volume: &'a str,
    pub created_ms: u64,
    pub tar_bytes: u64,
    pub labels: &'a BTreeMap<String, String>,
    pub key: Option<&'a str>,
}

/// The artifact's manifest for an archive with this digest and size.
pub fn manifest(digest: &str, size: u64, encrypted: bool, facts: &Facts<'_>) -> ArtifactManifest {
    let media_type = if encrypted { MEDIA_TYPE_AGE } else { MEDIA_TYPE };
    let ext = if encrypted { "tar.zst.age" } else { "tar.zst" };
    let mut annotations = BTreeMap::from([
        (ANNOTATION_VOLUME.to_string(), facts.volume.to_string()),
        (ANNOTATION_CREATED.to_string(), backup::rfc3339(facts.created_ms)),
        (ANNOTATION_TAR_BYTES.to_string(), facts.tar_bytes.to_string()),
    ]);
    if !facts.labels.is_empty() {
        annotations.insert(ANNOTATION_LABELS.into(), serde_json::to_string(facts.labels).unwrap_or_default());
    }
    if let Some(key) = facts.key {
        annotations.insert(ANNOTATION_KEY.into(), key.into());
    }
    ArtifactManifest {
        schema_version: 2,
        media_type: MANIFEST_TYPE.into(),
        artifact_type: Some(MEDIA_TYPE.into()),
        config: Descriptor { media_type: EMPTY_TYPE.into(), digest: EMPTY_DIGEST.into(), size: 2, data: Some("e30=".into()), annotations: BTreeMap::new() },
        layers: vec![Descriptor {
            media_type: media_type.into(),
            digest: digest.into(),
            size,
            data: None,
            annotations: BTreeMap::from([(ANNOTATION_TITLE.to_string(), format!("{}.{ext}", facts.volume))]),
        }],
        annotations,
    }
}

/// The reference a backup goes to. A repository without a tag gets one from the volume and time.
pub fn target(reference: &str, volume: &str, at_ms: u64) -> EngineResult<ImageRef> {
    let reference = reference.trim();
    let tagged = {
        let slash = reference.rfind('/').map_or(0, |i| i + 1);
        reference[slash..].contains(':') || reference.contains('@')
    };
    let full = if tagged { reference.to_string() } else { format!("{reference}:{}", copy::name_for(volume, at_ms, 0).trim_start_matches(copy::PREFIX)) };
    let image = parse_reference(&full)?;
    if image.reference.starts_with("sha256:") {
        return Err(EngineError::InvalidInput("Back up to a tag, like registry.example.com/backups/data:nightly, not a digest.".into()));
    }
    Ok(image)
}

fn base(image: &ImageRef) -> String {
    let scheme = if is_loopback_registry(&image.api) { "http" } else { "https" };
    format!("{scheme}://{}/v2/{}", image.api, image.repository)
}

/// The reference as people write it: `ghcr.io/me/backups:tag`.
pub fn display(image: &ImageRef) -> String {
    let repository = if image.registry == "docker.io" { image.repository.trim_start_matches("library/").to_string() } else { image.repository.clone() };
    let name = if image.registry == "docker.io" { repository } else { format!("{}/{repository}", image.registry) };
    if image.reference.starts_with("sha256:") { format!("{name}@{}", image.reference) } else { format!("{name}:{}", image.reference) }
}

fn unreachable(registry: &str, e: impl std::fmt::Display) -> EngineError {
    EngineError::Command { message: format!("Couldn't reach {registry}."), detail: Some(e.to_string()) }
}

/// Where an upload continues: a Location on the registry itself, relative or absolute. Every
/// request carries the registry's credentials, so one that points anywhere else, or from HTTPS to
/// HTTP, ends the upload.
fn continue_at(base: &str, registry: &str, location: Option<&str>) -> EngineResult<String> {
    let location = location.ok_or_else(|| EngineError::Command { message: format!("{registry} didn't say where to upload."), detail: None })?;
    let origin = base.split("/v2/").next().unwrap_or_default();
    if !(location.starts_with("http://") || location.starts_with("https://")) {
        return Ok(format!("{origin}{}{location}", if location.starts_with('/') { "" } else { "/" }));
    }
    if location.strip_prefix(origin).is_some_and(|rest| rest.starts_with('/')) {
        return Ok(location.to_string());
    }
    Err(EngineError::Command {
        message: format!("{registry} said to go on uploading at another address, so Quayside stopped rather than send it your sign-in."),
        detail: None,
    })
}

/// Talks to one repository for a push, signing in when the registry asks.
struct Pusher {
    http: reqwest::Client,
    image: ImageRef,
    token: Option<String>,
    basic: Option<(String, String)>,
    credentials: Option<Option<(String, String)>>,
}

#[derive(Deserialize)]
struct Token {
    #[serde(default)]
    token: Option<String>,
    #[serde(default)]
    access_token: Option<String>,
}

impl Pusher {
    fn new(image: ImageRef) -> EngineResult<Self> {
        let http = crate::http::client(crate::http::Purpose::Registry).map_err(|e| EngineError::Io(e.to_string()))?;
        Ok(Self { http, image, token: None, basic: None, credentials: None })
    }

    async fn credentials(&mut self) -> Option<(String, String)> {
        if self.credentials.is_none() {
            self.credentials = Some(crate::layers::remote::credentials(&self.image.registry).await);
        }
        self.credentials.clone().flatten()
    }

    async fn authenticate(&mut self, challenge: &str) -> EngineResult<bool> {
        let credentials = self.credentials().await;
        if challenge.trim_start().to_ascii_lowercase().starts_with("basic") {
            self.token = None;
            self.basic = credentials;
            return Ok(self.basic.is_some());
        }
        let Some(url) = crate::hub::token_url(challenge) else { return Ok(false) };
        let mut request = self.http.get(&url);
        if let Some((user, pass)) = &credentials {
            request = request.basic_auth(user, Some(pass));
        }
        let reply = request.send_timed().await.map_err(|e| unreachable(&self.image.registry, e))?;
        if !reply.status().is_success() {
            return Ok(false);
        }
        let bytes = crate::http::read_capped(reply, 1 << 20).await.map_err(|e| unreachable(&self.image.registry, e))?;
        let token: Token = serde_json::from_slice(&bytes).map_err(|e| unreachable(&self.image.registry, e))?;
        self.token = token.token.or(token.access_token);
        self.basic = None;
        Ok(self.token.is_some())
    }

    /// Sends a request, answering one sign-in challenge on the way.
    async fn send(
        &mut self,
        method: Method,
        url: &str,
        content_type: Option<&str>,
        extra: &[(&str, String)],
        body: Option<&[u8]>,
    ) -> EngineResult<reqwest::Response> {
        for attempt in 0..2 {
            let mut request = self.http.request(method.clone(), url);
            if let Some(ct) = content_type {
                request = request.header(header::CONTENT_TYPE, ct);
            }
            for (name, value) in extra {
                request = request.header(*name, value);
            }
            request = match (&self.token, &self.basic) {
                (Some(token), _) => request.bearer_auth(token),
                (None, Some((user, pass))) => request.basic_auth(user, Some(pass)),
                _ => request,
            };
            request = request.body(body.map(<[u8]>::to_vec).unwrap_or_default());
            let response = request.send_timed().await.map_err(|e| unreachable(&self.image.registry, e))?;
            if response.status() != StatusCode::UNAUTHORIZED || attempt == 1 {
                return Ok(response);
            }
            let challenge = response.headers().get(header::WWW_AUTHENTICATE).and_then(|h| h.to_str().ok()).unwrap_or_default().to_string();
            if !self.authenticate(&challenge).await? {
                return Ok(response);
            }
        }
        unreachable!("the loop returns on its second attempt")
    }

    fn check(&self, response: &reqwest::Response, what: &str) -> EngineResult<()> {
        let status = response.status();
        match status {
            s if s.is_success() => Ok(()),
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => Err(EngineError::InvalidInput(format!(
                "{} didn't let Quayside push to {}. Sign in with an account that can write to it, in Settings > Registries or with `docker login`.",
                self.image.registry, self.image.repository
            ))),
            s => Err(EngineError::Command { message: format!("{} refused the {what} ({s}).", self.image.registry), detail: None }),
        }
    }

    /// Where an upload continues, from a response's Location.
    fn location(&self, response: &reqwest::Response) -> EngineResult<String> {
        let header = response.headers().get(header::LOCATION).and_then(|h| h.to_str().ok());
        continue_at(&base(&self.image), &self.image.registry, header)
    }

    async fn start_upload(&mut self) -> EngineResult<String> {
        let url = format!("{}/blobs/uploads/", base(&self.image));
        let response = self.send(Method::POST, &url, None, &[], None).await?;
        self.check(&response, "upload")?;
        self.location(&response)
    }

    /// Sends one chunk of an upload, returning where it continues.
    async fn patch(&mut self, location: &str, offset: u64, chunk: &[u8]) -> EngineResult<String> {
        let range = format!("{offset}-{}", offset + chunk.len() as u64 - 1);
        let response = self.send(Method::PATCH, location, Some("application/octet-stream"), &[("Content-Range", range)], Some(chunk)).await?;
        self.check(&response, "upload")?;
        self.location(&response)
    }

    /// Ends an upload with its last bytes and digest.
    async fn finish(&mut self, location: &str, last: &[u8], digest: &str) -> EngineResult<()> {
        let url = format!("{location}{}digest={digest}", if location.contains('?') { '&' } else { '?' });
        let response = self.send(Method::PUT, &url, Some("application/octet-stream"), &[], Some(last)).await?;
        self.check(&response, "upload")
    }

    async fn has_blob(&mut self, digest: &str) -> EngineResult<bool> {
        let url = format!("{}/blobs/{digest}", base(&self.image));
        Ok(self.send(Method::HEAD, &url, None, &[], None).await?.status().is_success())
    }

    async fn put_blob(&mut self, bytes: &[u8], digest: &str) -> EngineResult<()> {
        if self.has_blob(digest).await? {
            return Ok(());
        }
        let location = self.start_upload().await?;
        self.finish(&location, bytes, digest).await
    }

    async fn put_manifest(&mut self, manifest: &[u8]) -> EngineResult<String> {
        let url = format!("{}/manifests/{}", base(&self.image), self.image.reference);
        let response = self.send(Method::PUT, &url, Some(MANIFEST_TYPE), &[], Some(manifest)).await?;
        self.check(&response, "manifest")?;
        Ok(format!("sha256:{}", pipeline::hex(&Sha256::digest(manifest))))
    }
}

/// What an upload task did: the session it ended on, where to finish it, how much it sent, and
/// the bytes still to send with the digest.
type Uploaded = (Pusher, String, u64, Vec<u8>);

/// Uploads what arrives on `rx` in chunks, until the sender is dropped.
async fn upload(mut pusher: Pusher, mut location: String, mut rx: mpsc::Receiver<Vec<u8>>) -> EngineResult<Uploaded> {
    let (mut pending, mut offset) = (Vec::with_capacity(UPLOAD_CHUNK), 0u64);
    while let Some(chunk) = rx.recv().await {
        pending.extend_from_slice(&chunk);
        if pending.len() >= UPLOAD_CHUNK {
            location = pusher.patch(&location, offset, &pending).await?;
            offset += pending.len() as u64;
            pending.clear();
        }
    }
    Ok((pusher, location, offset, pending))
}

/// Backs `volume` up to a registry.
#[allow(clippy::too_many_arguments)]
pub async fn push(
    backend: &Backend,
    data_dir: &Path,
    volume: &str,
    reference: &str,
    passphrase: Option<Passphrase>,
    stop: bool,
    token: &CancellationToken,
    report: Report<'_>,
) -> EngineResult<Backup> {
    let volume = volume_name(volume)?;
    let at = now_ms();
    let image = target(reference, &volume, at)?;
    let labels = copy::labels(backend, &volume).await?.ok_or_else(|| EngineError::InvalidInput(format!("There's no volume named {volume}.")))?;
    copy::helper_image(backend, token, &mut |line| report(Transfer { step: line, ..Default::default() })).await?;
    report(Transfer { step: format!("Measuring {volume}"), ..Default::default() });
    let total = copy::measure(backend, &volume, token).await.ok().map(|m| m.bytes);
    let mut pusher = Pusher::new(image.clone())?;
    report(Transfer { step: format!("Connecting to {}", image.registry), ..Default::default() });
    let location = pusher.start_upload().await?;
    let held =
        Held::take(backend, if stop { Hold::Stopped } else { Hold::Running }, points::users(backend, std::slice::from_ref(&volume)).await?, &mut |step| {
            report(Transfer { step, ..Default::default() })
        })
        .await?;
    let started = Instant::now();
    let (tx, rx) = mpsc::channel::<Vec<u8>>(DEPTH);
    let uploader = tokio::spawn(crate::telemetry::propagate(upload(pusher, location, rx)));
    let step = format!("Sending {volume} to {}", image.registry);
    let encrypted = passphrase.is_some();
    let (key, secret) = passphrase.map(|p| (p.key, Some(p.secret))).unwrap_or((None, None));
    let read = backup::read_volume(backend, &volume, ChannelWriter::new(tx), secret, token, &mut |done| {
        report(Transfer { step: step.clone(), done_bytes: done, total_bytes: total })
    })
    .await
    .map(|(encoded, writer)| {
        drop(writer);
        encoded
    });
    held.release(&mut |step| report(Transfer { step, ..Default::default() })).await;
    let uploaded = uploader.await.map_err(|e| EngineError::Io(e.to_string()))?;
    // The upload's own error says more than the stream it cut short.
    let (mut pusher, location, _, last) = uploaded?;
    let encoded = read?;
    report(Transfer { step: format!("Finishing the upload to {}", image.registry), done_bytes: encoded.tar_bytes, total_bytes: total });
    pusher.finish(&location, &last, &encoded.sha256).await?;
    pusher.put_blob(b"{}", EMPTY_DIGEST).await?;
    let facts = Facts { volume: &volume, created_ms: at, tar_bytes: encoded.tar_bytes, labels: &labels, key: key.as_deref() };
    let manifest = serde_json::to_vec(&manifest(&encoded.sha256, encoded.bytes, encrypted, &facts)).map_err(|e| EngineError::Io(e.to_string()))?;
    let digest = pusher.put_manifest(&manifest).await?;
    let backup = Backup {
        id: format!("{}@{digest}", display(&image)),
        engine: backend.kind,
        volume,
        created_ms: at,
        destination: Destination::Registry { reference: display(&image), digest },
        bytes: encoded.bytes,
        tar_bytes: encoded.tar_bytes,
        encrypted,
        schedule: None,
        took_ms: started.elapsed().as_millis() as u64,
    };
    store::update(data_dir, |s| s.backups.push(backup.clone()))?;
    changed(backend.kind);
    Ok(backup)
}

/// A backup in a registry, as the Import dialog shows it.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Remote {
    pub reference: String,
    pub digest: String,
    pub volume: Option<String>,
    pub created: Option<String>,
    pub bytes: u64,
    pub tar_bytes: Option<u64>,
    pub encrypted: bool,
    pub key_known: bool,
    #[serde(skip)]
    pub layer: Option<Descriptor>,
    #[serde(skip)]
    pub labels: BTreeMap<String, String>,
    #[serde(skip)]
    pub key: Option<String>,
}

/// Reads a backup's manifest from its registry.
pub async fn inspect(vault: &dyn super::keys::Vault, reference: &str) -> EngineResult<Remote> {
    let image = parse_reference(reference)?;
    let mut registry = Registry::new(image.clone())?;
    let response = registry.request(Method::GET, &format!("manifests/{}", image.reference), Some(MANIFEST_TYPE)).await?;
    registry.check(response.status(), &format!("tag {}", image.reference))?;
    let bytes = crate::http::read_capped(response, MAX_MANIFEST).await.map_err(|e| unreachable(&image.registry, e))?;
    let manifest: ArtifactManifest = serde_json::from_slice(&bytes)
        .map_err(|_| EngineError::InvalidInput(format!("{} isn't a volume backup: it's not an artifact Quayside reads.", display(&image))))?;
    let layer = manifest
        .layers
        .iter()
        .find(|l| l.media_type == MEDIA_TYPE || l.media_type == MEDIA_TYPE_AGE)
        .cloned()
        .ok_or_else(|| EngineError::InvalidInput(format!("{} isn't a volume backup: it has no {MEDIA_TYPE} layer.", display(&image))))?;
    let key = manifest.annotations.get(ANNOTATION_KEY).cloned();
    Ok(Remote {
        reference: display(&image),
        digest: format!("sha256:{}", pipeline::hex(&Sha256::digest(&bytes))),
        volume: manifest.annotations.get(ANNOTATION_VOLUME).cloned().filter(|v| volume_name(v).is_ok()),
        created: manifest.annotations.get(ANNOTATION_CREATED).cloned(),
        bytes: layer.size,
        tar_bytes: manifest.annotations.get(ANNOTATION_TAR_BYTES).and_then(|t| t.parse().ok()),
        encrypted: layer.media_type == MEDIA_TYPE_AGE,
        key_known: key.as_deref().is_some_and(|k| super::keys::passphrase(vault, k).ok().flatten().is_some()),
        labels: manifest.annotations.get(ANNOTATION_LABELS).and_then(|l| serde_json::from_str(l).ok()).unwrap_or_default(),
        layer: Some(layer),
        key,
    })
}

/// Reads a backup from a registry into a volume, checking the layer against its digest.
#[allow(clippy::too_many_arguments)]
pub async fn import(
    backend: &Backend,
    data_dir: &Path,
    vault: &dyn super::keys::Vault,
    reference: &str,
    into: &Into,
    passphrase: Option<age::secrecy::SecretString>,
    token: &CancellationToken,
    report: Report<'_>,
) -> EngineResult<backup::Imported> {
    let remote = inspect(vault, reference).await?;
    let layer = remote.layer.clone().ok_or_else(|| EngineError::InvalidInput("That backup has no archive.".into()))?;
    let secret = match (remote.encrypted, passphrase) {
        (false, _) => None,
        (true, Some(typed)) => Some(typed),
        (true, None) => match remote.key.as_deref() {
            Some(key) => super::keys::passphrase(vault, key)?,
            None => None,
        },
    };
    if remote.encrypted && secret.is_none() {
        return Err(EngineError::InvalidInput("This backup is encrypted. Enter its passphrase.".into()));
    }
    let prepared = backup::prepare(backend, data_dir, into, &remote.labels, remote.volume.as_deref(), &remote.reference, token, &mut |step| {
        report(Transfer { step, ..Default::default() })
    })
    .await?;
    let image = parse_reference(reference)?;
    let mut registry = Registry::new(image.clone())?;
    let result = async {
        let mut response = registry.request(Method::GET, &format!("blobs/{}", layer.digest), None).await?;
        registry.check(response.status(), "backup")?;
        let (tx, rx) = mpsc::channel::<io::Result<Vec<u8>>>(DEPTH);
        let step = format!("Reading {} into {}", remote.reference, prepared.volume);
        let total = remote.tar_bytes;
        let mut on_bytes = |done| report(Transfer { step: step.clone(), done_bytes: done, total_bytes: total });
        let write = backup::write_volume(backend, &prepared.volume, ChannelReader::new(rx), secret, token, &mut on_bytes);
        let feed = async move {
            let mut received = 0u64;
            loop {
                match response.chunk().await {
                    Ok(Some(chunk)) => {
                        received += chunk.len() as u64;
                        if received > layer.size {
                            let _ = tx.send(Err(io::Error::new(io::ErrorKind::InvalidData, "The registry sent more than the backup's size."))).await;
                            return;
                        }
                        if tx.send(Ok(chunk.to_vec())).await.is_err() {
                            return;
                        }
                    }
                    Ok(None) => return,
                    Err(e) => {
                        let _ = tx.send(Err(io::Error::other(e.to_string()))).await;
                        return;
                    }
                }
            }
        };
        let (decoded, ()) = tokio::join!(write, feed);
        let decoded = decoded?;
        if decoded.sha256 != layer.digest || decoded.bytes != layer.size {
            return Err(EngineError::InvalidInput(format!("The backup from {} didn't match its digest, so it may be damaged.", image.registry)));
        }
        Ok(decoded)
    }
    .await;
    let (volume, kept) = (prepared.volume.clone(), prepared.kept.clone());
    let note = prepared.finish(backend, result.is_err(), token, &mut |step| report(Transfer { step, ..Default::default() })).await;
    changed(backend.kind);
    match result {
        Ok(decoded) => Ok(backup::Imported { volume, tar_bytes: decoded.tar_bytes, verified: true, kept }),
        Err(e) => Err(backup::with_note(e, note)),
    }
}

/// How long a push may wait on its first answer, for the check before Back Up.
pub const PROBE_TIMEOUT: Duration = Duration::from_secs(20);

/// Whether Quayside can write to a repository, by starting an upload and cancelling it.
pub async fn probe(reference: &str, volume: &str) -> EngineResult<String> {
    let image = target(reference, volume, now_ms())?;
    let mut pusher = Pusher::new(image.clone())?;
    let location = tokio::time::timeout(PROBE_TIMEOUT, pusher.start_upload()).await.map_err(|_| EngineError::Timeout(PROBE_TIMEOUT.as_secs()))??;
    let _ = pusher.send(Method::DELETE, &location, None, &[], None).await;
    Ok(format!("{} lets Quayside write to {}.", image.registry, image.repository))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_upload_goes_on_only_at_the_registry_itself() {
        let base = "https://registry.example.com/v2/backups/data";
        let at = |location: &str| continue_at(base, "registry.example.com", Some(location));
        assert_eq!(at("/v2/backups/data/blobs/uploads/1?_state=x").unwrap(), "https://registry.example.com/v2/backups/data/blobs/uploads/1?_state=x");
        assert_eq!(at("https://registry.example.com/v2/u/2").unwrap(), "https://registry.example.com/v2/u/2");
        for away in ["https://registry.example.com.evil.io/v2/u/3", "https://evil.io/v2/u/3", "http://registry.example.com/v2/u/3"] {
            assert!(at(away).is_err(), "{away} would get the registry's credentials");
        }
        assert!(continue_at(base, "registry.example.com", None).is_err());
    }
}
