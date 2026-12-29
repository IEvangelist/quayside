//! A registry on 127.0.0.1 for tests: manifests and blobs in memory, with enough of the
//! distribution API (uploads, mounts, tags, the referrers API) for cosign to sign and verify and
//! for Quayside to read images into bundles.

use std::{
    collections::HashMap,
    convert::Infallible,
    sync::{Arc, Mutex},
};

use bytes::Bytes;
use http::{Method, Request, Response, StatusCode, header};
use http_body_util::{BodyExt, Full};
use hyper::{body::Incoming, service::service_fn};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

#[derive(Default)]
struct State {
    blobs: HashMap<String, Vec<u8>>,
    /// By repository and tag or digest: the media type and the bytes.
    manifests: HashMap<(String, String), (String, Vec<u8>)>,
    uploads: HashMap<String, Vec<u8>>,
    next: u64,
}

pub struct Registry {
    /// `127.0.0.1:port`.
    pub host: String,
    state: Arc<Mutex<State>>,
}

fn digest_of(bytes: &[u8]) -> String {
    format!("sha256:{}", Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect::<String>())
}

fn reply(status: StatusCode, headers: &[(&str, String)], body: Vec<u8>) -> Response<Full<Bytes>> {
    let mut response = Response::new(Full::new(Bytes::from(body)));
    *response.status_mut() = status;
    for (k, v) in headers {
        response.headers_mut().insert(http::HeaderName::from_bytes(k.as_bytes()).unwrap(), v.parse().unwrap());
    }
    response
}

impl Registry {
    pub async fn start() -> Registry {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let host = listener.local_addr().unwrap().to_string();
        let state = Arc::new(Mutex::new(State::default()));
        let served = state.clone();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let state = served.clone();
                tokio::spawn(async move {
                    let service = service_fn(move |req| answer(state.clone(), req));
                    let _ = hyper::server::conn::http1::Builder::new().serve_connection(TokioIo::new(stream), service).await;
                });
            }
        });
        Registry { host, state }
    }

    fn blob(&self, bytes: &[u8]) -> (String, usize) {
        let digest = digest_of(bytes);
        self.state.lock().unwrap().blobs.insert(digest.clone(), bytes.to_vec());
        (digest, bytes.len())
    }

    /// Pushes a small image to `repository` as `latest`: `host/repository@sha256:…`.
    pub async fn push(&self, repository: &str) -> String {
        let (config, config_size) = self.blob(json!({ "architecture": "amd64", "os": "linux", "rootfs": { "type": "layers", "diff_ids": ["sha256:0000000000000000000000000000000000000000000000000000000000000000"] } }).to_string().as_bytes());
        let (layer, layer_size) = self.blob(format!("layer of {repository}").as_bytes());
        let manifest = json!({
            "schemaVersion": 2,
            "mediaType": "application/vnd.oci.image.manifest.v1+json",
            "config": { "mediaType": "application/vnd.oci.image.config.v1+json", "digest": config, "size": config_size },
            "layers": [{ "mediaType": "application/vnd.oci.image.layer.v1.tar+gzip", "digest": layer, "size": layer_size }]
        })
        .to_string()
        .into_bytes();
        let digest = digest_of(&manifest);
        let mut state = self.state.lock().unwrap();
        let media = "application/vnd.oci.image.manifest.v1+json".to_string();
        state.manifests.insert((repository.into(), "latest".into()), (media.clone(), manifest.clone()));
        state.manifests.insert((repository.into(), digest.clone()), (media, manifest));
        format!("{}/{repository}@{digest}", self.host)
    }
}

async fn answer(state: Arc<Mutex<State>>, req: Request<Incoming>) -> Result<Response<Full<Bytes>>, Infallible> {
    let method = req.method().clone();
    let path = req.uri().path().to_string();
    let query: HashMap<String, String> =
        req.uri().query().unwrap_or_default().split('&').filter_map(|p| p.split_once('=')).map(|(k, v)| (k.to_string(), v.replace("%3A", ":"))).collect();
    let content_type = req.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or_default().to_string();
    let body = req.into_body().collect().await.map(|b| b.to_bytes().to_vec()).unwrap_or_default();
    let Some(rest) = path.strip_prefix("/v2/") else { return Ok(reply(StatusCode::NOT_FOUND, &[], Vec::new())) };
    if rest.is_empty() {
        return Ok(reply(StatusCode::OK, &[("Content-Type", "application/json".into())], b"{}".to_vec()));
    }
    let mut state = state.lock().unwrap();
    let found = |marker: &str| rest.rfind(marker).map(|i| (rest[..i].to_string(), rest[i + marker.len()..].to_string()));
    if let Some((repo, reference)) = found("/manifests/") {
        match method {
            Method::PUT => {
                let digest = digest_of(&body);
                let media = serde_json::from_slice::<Value>(&body).ok().and_then(|v| v["mediaType"].as_str().map(str::to_string)).unwrap_or(content_type);
                let subject = serde_json::from_slice::<Value>(&body).ok().and_then(|v| v["subject"]["digest"].as_str().map(str::to_string));
                state.manifests.insert((repo.clone(), reference), (media.clone(), body.clone()));
                state.manifests.insert((repo.clone(), digest.clone()), (media, body));
                let mut headers = vec![("Docker-Content-Digest", digest.clone()), ("Location", format!("/v2/{repo}/manifests/{digest}"))];
                if let Some(subject) = subject {
                    headers.push(("OCI-Subject", subject));
                }
                return Ok(reply(StatusCode::CREATED, &headers, Vec::new()));
            }
            Method::GET | Method::HEAD => {
                return Ok(match state.manifests.get(&(repo, reference)) {
                    Some((media, bytes)) => {
                        let headers =
                            [("Content-Type", media.clone()), ("Docker-Content-Digest", digest_of(bytes)), ("Content-Length", bytes.len().to_string())];
                        reply(StatusCode::OK, &headers, if method == Method::HEAD { Vec::new() } else { bytes.clone() })
                    }
                    None => {
                        reply(StatusCode::NOT_FOUND, &[("Content-Type", "application/json".into())], br#"{"errors":[{"code":"MANIFEST_UNKNOWN"}]}"#.to_vec())
                    }
                });
            }
            _ => {}
        }
    }
    if let Some((repo, subject)) = found("/referrers/") {
        let artifact = query.get("artifactType").cloned();
        let manifests: Vec<Value> = state
            .manifests
            .iter()
            .filter(|((r, key), _)| *r == repo && key.starts_with("sha256:"))
            .filter_map(|(_, (media, bytes))| {
                let v: Value = serde_json::from_slice(bytes).ok()?;
                (v["subject"]["digest"].as_str() == Some(subject.as_str())).then(|| {
                    let kind = v["artifactType"].as_str().or(v["config"]["mediaType"].as_str()).unwrap_or_default().to_string();
                    json!({ "mediaType": media, "digest": digest_of(bytes), "size": bytes.len(), "artifactType": kind, "annotations": v["annotations"] })
                })
            })
            .filter(|d| artifact.as_ref().is_none_or(|a| d["artifactType"] == *a))
            .collect();
        let index = json!({ "schemaVersion": 2, "mediaType": "application/vnd.oci.image.index.v1+json", "manifests": manifests });
        return Ok(reply(StatusCode::OK, &[("Content-Type", "application/vnd.oci.image.index.v1+json".into())], index.to_string().into_bytes()));
    }
    if let Some((repo, upload)) = found("/blobs/uploads/") {
        match method {
            Method::POST => {
                if let Some(mounted) = query.get("mount").filter(|d| state.blobs.contains_key(*d)) {
                    return Ok(reply(
                        StatusCode::CREATED,
                        &[("Location", format!("/v2/{repo}/blobs/{mounted}")), ("Docker-Content-Digest", mounted.clone())],
                        Vec::new(),
                    ));
                }
                if let Some(digest) = query.get("digest") {
                    state.blobs.insert(digest.clone(), body);
                    return Ok(reply(
                        StatusCode::CREATED,
                        &[("Location", format!("/v2/{repo}/blobs/{digest}")), ("Docker-Content-Digest", digest.clone())],
                        Vec::new(),
                    ));
                }
                state.next += 1;
                let id = format!("u{}", state.next);
                state.uploads.insert(id.clone(), Vec::new());
                return Ok(reply(
                    StatusCode::ACCEPTED,
                    &[("Location", format!("/v2/{repo}/blobs/uploads/{id}")), ("Range", "0-0".into()), ("Docker-Upload-UUID", id)],
                    Vec::new(),
                ));
            }
            Method::PATCH => {
                let data = state.uploads.entry(upload.clone()).or_default();
                data.extend_from_slice(&body);
                let end = data.len().saturating_sub(1);
                return Ok(reply(
                    StatusCode::ACCEPTED,
                    &[("Location", format!("/v2/{repo}/blobs/uploads/{upload}")), ("Range", format!("0-{end}"))],
                    Vec::new(),
                ));
            }
            Method::PUT => {
                let mut data = state.uploads.remove(&upload).unwrap_or_default();
                data.extend_from_slice(&body);
                let digest = query.get("digest").cloned().unwrap_or_else(|| digest_of(&data));
                if digest != digest_of(&data) {
                    return Ok(reply(StatusCode::BAD_REQUEST, &[], br#"{"errors":[{"code":"DIGEST_INVALID"}]}"#.to_vec()));
                }
                state.blobs.insert(digest.clone(), data);
                return Ok(reply(StatusCode::CREATED, &[("Location", format!("/v2/{repo}/blobs/{digest}")), ("Docker-Content-Digest", digest)], Vec::new()));
            }
            _ => {}
        }
    }
    if let Some((_, digest)) = found("/blobs/") {
        return Ok(match state.blobs.get(&digest) {
            Some(bytes) => reply(
                StatusCode::OK,
                &[("Content-Length", bytes.len().to_string()), ("Docker-Content-Digest", digest.clone()), ("Content-Type", "application/octet-stream".into())],
                if method == Method::HEAD { Vec::new() } else { bytes.clone() },
            ),
            None => reply(StatusCode::NOT_FOUND, &[], br#"{"errors":[{"code":"BLOB_UNKNOWN"}]}"#.to_vec()),
        });
    }
    if let Some((repo, _)) = found("/tags/list") {
        let tags: Vec<String> = state.manifests.keys().filter(|(r, t)| *r == repo && !t.starts_with("sha256:")).map(|(_, t)| t.clone()).collect();
        return Ok(reply(StatusCode::OK, &[("Content-Type", "application/json".into())], json!({ "name": repo, "tags": tags }).to_string().into_bytes()));
    }
    Ok(reply(StatusCode::NOT_FOUND, &[], Vec::new()))
}
