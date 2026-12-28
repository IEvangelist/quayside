use std::collections::HashMap;

use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};

use super::*;

macro_rules! fixture {
    ($name:literal) => {
        include_bytes!(concat!("../../../tests/fixtures/registry/", $name)).as_slice()
    };
}

const ALPINE_INDEX: &str = "sha256:d9e853e87e55526f6b2917df91a2115c36dd7c696a35be12163d44e6e2a4b6bc";
const ALPINE_AMD64: &str = "sha256:c64c687cbea9300178b30c95835354e34c4e4febc4badfe27102879de0483b5e";
const ALPINE_CONFIG: &str = "sha256:bf8527eb54c3680e728d5b4b383a8ba730d72dae7236fbc8dff97ed6b224a731";
const ALPINE_ATTESTATION: &str = "sha256:6243dec9286873e0392f0527f96c394684dc6fa12661f0bd19253dcd5561e70a";
const DOTNET_LIST: &str = "sha256:aa21f09894760dc31b207e29256fcf9a74fb14da4384b81ba49b1f038604087f";
const DOTNET_AMD64: &str = "sha256:e06da7bd10651e3f4b7b8f07e7c97e3bb40ecac8931d75ed5f1cf40e4a942ed7";
const NOTARY_SIGNATURE: &str = "sha256:00747567c4d9f03aa977d3c405b4134078fa28d51d09c31bd4817dbc7a245c7f";

#[test]
fn media_types_name_what_a_document_is() {
    assert_eq!(kind_of("application/vnd.oci.image.index.v1+json"), Kind::Index);
    assert_eq!(kind_of("application/vnd.docker.distribution.manifest.list.v2+json"), Kind::Index);
    assert_eq!(kind_of("application/vnd.oci.image.manifest.v1+json"), Kind::Manifest);
    assert_eq!(kind_of("Application/VND.docker.distribution.manifest.v2+json; charset=utf-8"), Kind::Manifest);
    assert_eq!(kind_of("application/vnd.docker.distribution.manifest.v1+prettyjws"), Kind::Legacy);
    assert_eq!(kind_of("application/vnd.oci.image.config.v1+json"), Kind::Config);
    assert_eq!(kind_of("application/vnd.docker.container.image.v1+json"), Kind::Config);
    for layer in [
        "application/vnd.oci.image.layer.v1.tar+gzip",
        "application/vnd.oci.image.layer.v1.tar+zstd",
        "application/vnd.docker.image.rootfs.diff.tar.gzip",
        "application/vnd.docker.image.rootfs.foreign.diff.tar.gzip",
    ] {
        assert_eq!(kind_of(layer), Kind::Layer, "{layer}");
    }
    assert_eq!(kind_of("application/vnd.oci.empty.v1+json"), Kind::Empty);
    assert_eq!(kind_of("application/vnd.in-toto+json"), Kind::Blob);
    assert_eq!(kind_of(""), Kind::Blob);
}

#[test]
fn oci_indexes_list_platforms_and_buildkit_attestations() {
    let index = describe(fixture!("alpine-index.json"), None).unwrap();
    assert_eq!((index.kind, index.media_type.as_str()), (Kind::Index, "application/vnd.oci.image.index.v1+json"));
    let images: Vec<_> = index.manifests.iter().filter(|e| e.describes.is_none()).map(|e| e.platform.clone().unwrap()).collect();
    assert_eq!(images, ["linux/amd64", "linux/arm/v6", "linux/arm/v7", "linux/arm64/v8", "linux/386", "linux/ppc64le", "linux/riscv64", "linux/s390x"]);
    let attestation = index.manifests.iter().find(|e| e.digest == ALPINE_ATTESTATION).unwrap();
    assert_eq!((attestation.describes.as_deref(), attestation.platform.as_deref()), (Some(ALPINE_AMD64), None));
    assert!(index.manifests.iter().all(|e| e.kind == Kind::Manifest));
}

#[test]
fn docker_manifest_lists_and_v2_manifests_read_like_oci() {
    let list = describe(fixture!("dotnet-runtime-list.json"), Some("application/vnd.docker.distribution.manifest.list.v2+json")).unwrap();
    assert_eq!(list.kind, Kind::Index);
    assert_eq!(list.manifests.iter().map(|e| e.platform.as_deref().unwrap()).collect::<Vec<_>>(), ["linux/amd64", "linux/arm/v7", "linux/arm64"]);
    let manifest = describe(fixture!("dotnet-runtime-amd64-manifest.json"), None).unwrap();
    assert_eq!((manifest.kind, manifest.media_type.as_str()), (Kind::Manifest, "application/vnd.docker.distribution.manifest.v2+json"));
    assert_eq!(manifest.config.as_ref().map(|c| c.kind), Some(Kind::Config));
    assert!(manifest.layers.iter().all(|l| l.kind == Kind::Layer));
    assert_eq!(manifest.layers_size, 28_247_982 + 19_180_541 + 3_364 + 35_493_903 + 171);
}

#[test]
fn artifacts_keep_their_type_subject_and_payload() {
    let signature = describe(fixture!("mcr-notary-signature.json"), None).unwrap();
    assert_eq!(signature.artifact_type.as_deref(), Some("application/vnd.cncf.notary.signature"));
    assert_eq!(signature.config.as_ref().map(|c| c.kind), Some(Kind::Empty));
    assert_eq!((signature.layers[0].kind, signature.layers[0].media_type.as_str()), (Kind::Blob, "application/cose"));
    assert_eq!(signature.subject.as_ref().map(|s| s.digest.as_str()), Some(DOTNET_AMD64));
    let attestation = describe(fixture!("alpine-attestation-manifest.json"), None).unwrap();
    assert_eq!(attestation.layers[0].annotations["in-toto.io/predicate-type"], "https://spdx.dev/Document");
}

#[test]
fn documents_without_a_media_type_are_read_by_shape() {
    let index = describe(br#"{"schemaVersion":2,"manifests":[]}"#, None).unwrap();
    assert_eq!(index.kind, Kind::Index);
    let manifest = describe(
        br#"{"schemaVersion":2,"config":{"mediaType":"application/vnd.oci.image.config.v1+json","digest":"sha256:x","size":2},"layers":[]}"#,
        Some("application/json"),
    )
    .unwrap();
    assert_eq!(manifest.kind, Kind::Manifest);
    assert!(matches!(describe(br#"{"schemaVersion":1,"fsLayers":[]}"#, None), Err(EngineError::Unsupported(_))));
    assert!(describe(br#"{"architecture":"amd64"}"#, Some("application/vnd.oci.image.config.v1+json")).is_err());
    assert!(describe(b"not json", None).is_err());
}

#[test]
fn digests_are_verified_against_the_exact_bytes() {
    for (bytes, digest) in [
        (fixture!("alpine-index.json"), ALPINE_INDEX),
        (fixture!("alpine-amd64-manifest.json"), ALPINE_AMD64),
        (fixture!("alpine-amd64-config.json"), ALPINE_CONFIG),
        (fixture!("dotnet-runtime-list.json"), DOTNET_LIST),
        (fixture!("mcr-notary-signature.json"), NOTARY_SIGNATURE),
    ] {
        assert!(verify(bytes, digest), "{digest}");
        let mut tampered = bytes.to_vec();
        tampered[10] ^= 1;
        assert!(!verify(&tampered, digest), "a changed byte fails {digest}");
    }
    assert!(!verify(fixture!("alpine-index.json"), &ALPINE_INDEX.to_uppercase()), "only lowercase sha256 digests");
    assert!(!verify(
        b"",
        "sha512:cf83e1357eefb8bdf1542850d66d8007d620e4050b5715dc83f4a921d36ce9ce47d0d13c5d85f2b0ff8318d2877eec2f63b931bd47417a81a538327af927da3e"
    ));
}

#[test]
fn sizes_sum_the_layers_and_dates_come_from_the_config() {
    let (size, created, _) = size_created_reproducible(fixture!("alpine-amd64-manifest.json"), Some(fixture!("alpine-amd64-config.json")));
    assert_eq!((size, created.as_deref()), (Some(3_630_321), Some("2026-04-16T23:53:26.803599608Z")));
    let (size, created, _) = size_created_reproducible(fixture!("dotnet-runtime-amd64-manifest.json"), None);
    assert_eq!((size, created), (Some(82_925_961), None));
    for placeholder in ["0001-01-01T00:00:00Z", "1970-01-01T00:00:00Z"] {
        let config = format!(r#"{{"created":"{placeholder}"}}"#);
        assert_eq!(size_created_reproducible(br#"{"layers":[]}"#, Some(config.as_bytes())).1, None, "{placeholder} means unknown");
    }
    assert!(size_created_reproducible(br#"{"layers":[]}"#, Some(br#"{"created":"1970-01-01T00:00:00Z"}"#)).2, "the epoch is a reproducible build's date");
    assert!(!size_created_reproducible(br#"{"layers":[]}"#, Some(br#"{"created":"0001-01-01T00:00:00Z"}"#)).2, "Go's zero time is just missing");
}

#[test]
fn referrers_are_sorted_into_signatures_sboms_and_attestations() {
    let mcr = referrers_in(fixture!("mcr-referrers.json"), Found::Api).unwrap();
    assert_eq!((mcr.len(), mcr[0].category, mcr[0].created.as_deref()), (1, Category::Signature, Some("2026-11-10T17:00:56.2561087Z")));
    let cosign = referrers_in(fixture!("cosign-referrers-tag.json"), Found::TagSchema).unwrap();
    assert!(
        cosign.len() == 2 && cosign.iter().all(|r| r.category == Category::Signature && r.found == Found::TagSchema),
        "sigstore bundles of cosign signatures"
    );
    let built = attestations_in(fixture!("alpine-index.json"), ALPINE_AMD64);
    assert_eq!(built.iter().map(|r| (r.entry.digest.as_str(), r.category)).collect::<Vec<_>>(), [(ALPINE_ATTESTATION, Category::Attestation)]);
    let none = BTreeMap::new();
    let predicate = |p: &str| BTreeMap::from([("in-toto.io/predicate-type".to_string(), p.to_string())]);
    assert_eq!(category(Some("application/spdx+json"), "", &none), Category::Sbom);
    assert_eq!(category(Some("application/vnd.cyclonedx+json"), "", &none), Category::Sbom);
    assert_eq!(category(Some("application/vnd.dev.cosign.artifact.sig.v1+json"), "", &none), Category::Signature);
    assert_eq!(category(None, "application/vnd.in-toto+json", &predicate("https://slsa.dev/provenance/v1")), Category::Attestation);
    assert_eq!(category(Some("application/vnd.dev.sigstore.bundle.v0.3+json"), "", &predicate("https://spdx.dev/Document")), Category::Sbom);
    assert_eq!(category(Some("application/vnd.example.thing"), "", &none), Category::Other);
}

#[test]
fn missing_referrers_apis_are_recognized() {
    assert_eq!(referrers_tag(DOTNET_AMD64), "sha256-e06da7bd10651e3f4b7b8f07e7c97e3bb40ecac8931d75ed5f1cf40e4a942ed7");
    for status in [StatusCode::NOT_FOUND, StatusCode::METHOD_NOT_ALLOWED, StatusCode::NOT_IMPLEMENTED] {
        assert!(referrers_unsupported(status), "{status}");
    }
    for status in [StatusCode::UNAUTHORIZED, StatusCode::TOO_MANY_REQUESTS, StatusCode::INTERNAL_SERVER_ERROR] {
        assert!(!referrers_unsupported(status), "{status}");
    }
}

// ───────────── Against a registry on this computer ─────────────

pub(crate) type Route = (u16, Vec<(&'static str, String)>, Vec<u8>);

/// A registry that answers fixed routes (`"GET /v2/…"`, `"HEAD /v2/…"`) over plain HTTP, as
/// registries on this computer do.
pub(crate) async fn serve(routes: HashMap<String, Route>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else { return };
            let routes = routes.clone();
            tokio::spawn(async move {
                let mut request = Vec::new();
                let mut buf = [0u8; 4096];
                while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                    match socket.read(&mut buf).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => request.extend_from_slice(&buf[..n]),
                    }
                }
                let line = String::from_utf8_lossy(&request).lines().next().unwrap_or_default().to_string();
                let mut parts = line.split(' ');
                let (method, path) = (parts.next().unwrap_or_default(), parts.next().unwrap_or_default());
                let (status, headers, body) = routes.get(&format!("{method} {path}")).cloned().unwrap_or((404, Vec::new(), b"{}".to_vec()));
                let mut head = format!("HTTP/1.1 {status} X\r\ncontent-length: {}\r\nconnection: close\r\n", body.len());
                for (k, v) in headers {
                    head.push_str(&format!("{k}: {v}\r\n"));
                }
                head.push_str("\r\n");
                let _ = socket.write_all(head.as_bytes()).await;
                if method != "HEAD" {
                    let _ = socket.write_all(&body).await;
                }
                let _ = socket.shutdown().await;
            });
        }
    });
    address.to_string()
}

pub(crate) fn document(bytes: &[u8], media_type: &str, digest: &str) -> Route {
    (200, vec![("content-type", media_type.to_string()), ("docker-content-digest", digest.to_string())], bytes.to_vec())
}

#[tokio::test]
async fn referrers_fall_back_to_the_tag_schema_when_the_api_is_missing() {
    let subject = format!("sha256:{}", "1".repeat(64));
    let index = fixture!("cosign-referrers-tag.json");
    let index_digest = sha256(index);
    let tag = referrers_tag(&subject);
    let routes = HashMap::from([
        (format!("GET /v2/app/referrers/{subject}"), (404, Vec::new(), br#"{"errors":[{"code":"MANIFEST_UNKNOWN"}]}"#.to_vec())),
        (format!("HEAD /v2/app/manifests/{tag}"), document(b"", "application/vnd.oci.image.index.v1+json", &index_digest)),
        (format!("GET /v2/app/manifests/{index_digest}"), document(index, "application/vnd.oci.image.index.v1+json", &index_digest)),
        (format!("HEAD /v2/app/manifests/{tag}.sig"), document(b"", "application/vnd.oci.image.manifest.v1+json", ALPINE_AMD64)),
    ]);
    let host = serve(routes).await;
    let found = referrers(&format!("{host}/app@{subject}"), None).await.unwrap();
    assert_eq!(found.source, Some(Found::TagSchema));
    assert_eq!(found.items.iter().filter(|r| r.found == Found::TagSchema).count(), 2);
    let cosign = found.items.iter().find(|r| r.found == Found::CosignTag).unwrap();
    assert_eq!((cosign.category, cosign.entry.digest.as_str(), cosign.tag.clone()), (Category::Signature, ALPINE_AMD64, Some(format!("{tag}.sig"))));
}

#[tokio::test]
async fn the_referrers_api_is_used_when_the_registry_has_it() {
    let subject = format!("sha256:{}", "2".repeat(64));
    let routes = HashMap::from([(
        format!("GET /v2/app/referrers/{subject}"),
        (200, vec![("content-type", "application/vnd.oci.image.index.v1+json".to_string())], fixture!("mcr-referrers.json").to_vec()),
    )]);
    let host = serve(routes).await;
    let found = referrers(&format!("{host}/app@{subject}"), None).await.unwrap();
    assert_eq!((found.source, found.items.len(), found.items[0].category), (Some(Found::Api), 1, Category::Signature));
    let nothing = format!("sha256:{}", "3".repeat(64));
    let found = referrers(&format!("{host}/app@{nothing}"), None).await.unwrap();
    assert_eq!((found.source, found.items.len()), (None, 0), "neither the API nor the tag");
}

#[tokio::test]
async fn tags_resolve_by_head_and_measure_their_layers_and_config() {
    let routes = HashMap::from([
        ("HEAD /v2/base/manifests/3.20".to_string(), document(b"", "application/vnd.oci.image.manifest.v1+json", ALPINE_AMD64)),
        (
            format!("GET /v2/base/manifests/{ALPINE_AMD64}"),
            document(fixture!("alpine-amd64-manifest.json"), "application/vnd.oci.image.manifest.v1+json", ALPINE_AMD64),
        ),
        (format!("GET /v2/base/blobs/{ALPINE_CONFIG}"), (200, Vec::new(), fixture!("alpine-amd64-config.json").to_vec())),
    ]);
    let host = serve(routes).await;
    let details = tag_details(&format!("{host}/base:3.20")).await.unwrap();
    assert_eq!(details.digest, ALPINE_AMD64);
    assert_eq!(
        (details.size, details.created.as_deref(), details.platform.as_deref()),
        (Some(3_630_321), Some("2026-04-16T23:53:26.803599608Z"), Some("linux/amd64"))
    );
    let view = manifest(&format!("{host}/base:3.20")).await.unwrap();
    assert!(view.verified && view.tag.as_deref() == Some("3.20") && view.described.layers_size == 3_630_321);
    let config = blob(&format!("{host}/base@{ALPINE_CONFIG}")).await.unwrap();
    assert!(config.verified && config.text.unwrap().contains("\"rootfs\""));
}

#[tokio::test]
async fn documents_that_dont_match_their_digest_are_discarded() {
    let claimed = sha256(b"what the manifest promised");
    let other = fixture!("dotnet-runtime-amd64-manifest.json");
    let routes = HashMap::from([
        (format!("GET /v2/app/manifests/{claimed}"), document(other, "application/vnd.docker.distribution.manifest.v2+json", &claimed)),
        (format!("GET /v2/app/blobs/{claimed}"), (200, Vec::new(), b"something else".to_vec())),
        ("GET /v2/app/manifests/lying".to_string(), document(other, "application/vnd.docker.distribution.manifest.v2+json", &claimed)),
        // A registry that answers HEAD without naming the digest is read by tag instead.
        (
            "HEAD /v2/app/manifests/lying".to_string(),
            (200, vec![("content-type", "application/vnd.docker.distribution.manifest.v2+json".to_string())], Vec::new()),
        ),
    ]);
    let host = serve(routes).await;
    let results = [
        manifest(&format!("{host}/app@{claimed}")).await.map(drop),
        blob(&format!("{host}/app@{claimed}")).await.map(drop),
        manifest(&format!("{host}/app:lying")).await.map(drop),
    ];
    for result in results {
        let message = result.unwrap_err().to_string();
        assert!(message.contains("doesn't match its digest"), "{message}");
    }
}

/// Reads real registries anonymously: Docker Hub, GHCR and MCR.
#[tokio::test]
#[ignore = "requires internet access"]
async fn live_registries_serve_verified_manifests_and_referrers() {
    let alpine = manifest("alpine:3.20").await.unwrap();
    assert_eq!(alpine.described.kind, Kind::Index);
    let amd64 = alpine.described.manifests.iter().find(|e| e.platform.as_deref() == Some("linux/amd64")).unwrap();
    let attested = referrers(&format!("alpine@{}", amd64.digest), Some(&alpine.digest)).await.unwrap();
    let details = tag_details("alpine:3.20").await.unwrap();
    eprintln!(
        "alpine:3.20 {} ({} entries, verified {}), amd64 {}: {:?} bytes, created {:?}; referrers via {:?}: {:?}",
        alpine.digest,
        alpine.described.manifests.len(),
        alpine.verified,
        amd64.digest,
        details.size,
        details.created,
        attested.source,
        attested.items.iter().map(|r| (r.category, r.found)).collect::<Vec<_>>()
    );
    assert!(attested.items.iter().any(|r| r.found == Found::Index));
    assert!(details.size.is_some_and(|s| s > 1_000_000) && details.created.is_some());

    let cosign = manifest("ghcr.io/sigstore/cosign/cosign:latest").await.unwrap();
    let signed = referrers(&format!("ghcr.io/sigstore/cosign/cosign@{}", cosign.digest), None).await.unwrap();
    eprintln!(
        "cosign {} referrers via {:?}: {:?}",
        cosign.digest,
        signed.source,
        signed.items.iter().map(|r| (r.category, r.entry.artifact_type.clone())).collect::<Vec<_>>()
    );
    assert!(signed.items.iter().any(|r| r.category == Category::Signature));
    let bundle = manifest(&format!("ghcr.io/sigstore/cosign/cosign@{}", signed.items[0].entry.digest)).await.unwrap();
    let payload = blob(&format!("ghcr.io/sigstore/cosign/cosign@{}", bundle.described.layers[0].digest)).await.unwrap();
    eprintln!("first signature: {} with a {} byte bundle, verified {}", bundle.described.artifact_type.unwrap_or_default(), payload.size, payload.verified);
    let ghcr_details = tag_details("ghcr.io/sigstore/cosign/cosign:latest").await.unwrap();
    eprintln!("cosign:latest on {:?}: {:?} bytes, created {:?}", ghcr_details.platform, ghcr_details.size, ghcr_details.created);

    let runtime = manifest("mcr.microsoft.com/dotnet/runtime:9.0").await.unwrap();
    let first = &runtime.described.manifests[0].digest;
    let notary = referrers(&format!("mcr.microsoft.com/dotnet/runtime@{first}"), Some(&runtime.digest)).await.unwrap();
    let summary = summary("mcr.microsoft.com/dotnet/runtime:9.0", Some("linux/arm64")).await.unwrap();
    eprintln!(
        "dotnet/runtime:9.0 {} ({}); referrers via {:?}: {:?}; arm64 {} with {} bytes of layers",
        runtime.digest,
        runtime.described.media_type,
        notary.source,
        notary.items.iter().map(|r| (r.category, r.entry.artifact_type.clone())).collect::<Vec<_>>(),
        summary["manifest"]["digest"],
        summary["manifest"]["layersSize"]
    );
    assert_eq!(notary.source, Some(Found::Api));
    assert!(notary.items.iter().any(|r| r.category == Category::Signature));
}

#[test]
fn referrer_pages_follow_the_link_header_within_the_repository() {
    let digest = "sha256:abc";
    let relative = format!("</v2/me/app/referrers/{digest}?n=2&last=sha256:def>; rel=\"next\"");
    assert_eq!(next_page(&relative, "ghcr.io", "me/app").as_deref(), Some("referrers/sha256:abc?n=2&last=sha256:def"));
    let absolute = format!("<https://GHCR.io/v2/me/app/referrers/{digest}?last=x>; rel=next, <https://ghcr.io/v2/me/app/referrers/{digest}>; rel=\"first\"");
    assert_eq!(next_page(&absolute, "ghcr.io", "me/app").as_deref(), Some("referrers/sha256:abc?last=x"));
    assert_eq!(next_page("<https://evil.example/v2/me/app/referrers/x>; rel=\"next\"", "ghcr.io", "me/app"), None, "another host");
    assert_eq!(next_page("</v2/other/repo/referrers/x>; rel=\"next\"", "ghcr.io", "me/app"), None, "another repository");
    assert_eq!(next_page("</v2/me/app/referrers/x>; rel=\"prev\"", "ghcr.io", "me/app"), None);
}