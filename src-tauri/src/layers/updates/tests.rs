use std::collections::HashMap;

use reqwest::StatusCode;
use serde_json::json;

use super::{
    super::{
        archive::RunConfig,
        oci::tests::{document, serve},
        remote::{ImageRef, sha256},
    },
    preview::{config_changes, layer_changes, package_changes, vulnerability_changes},
    trust::{Expected, Failure, Verdict, attestation_statement, bundle_signer, checked, known, parse_failure, parse_provenance, parse_verified, verify_args},
    *,
};
use crate::security::{ScannerKind, Severity, Vulnerability};

macro_rules! registry {
    ($name:literal) => {
        include_bytes!(concat!("../../../tests/fixtures/registry/", $name)).as_slice()
    };
}

macro_rules! cosign {
    ($name:literal) => {
        include_str!(concat!("../../../tests/fixtures/cosign/", $name))
    };
}

const ALPINE_AMD64: &str = "sha256:c64c687cbea9300178b30c95835354e34c4e4febc4badfe27102879de0483b5e";
const ALPINE_CONFIG: &str = "sha256:bf8527eb54c3680e728d5b4b383a8ba730d72dae7236fbc8dff97ed6b224a731";
const OLD: &str = "sha256:0000000000000000000000000000000000000000000000000000000000000001";
const INDEX: &str = "application/vnd.oci.image.index.v1+json";
const MANIFEST: &str = "application/vnd.oci.image.manifest.v1+json";

fn image(registry: &str, repository: &str, tag: &str) -> ImageRef {
    ImageRef { registry: registry.into(), api: registry.into(), repository: repository.into(), reference: tag.into() }
}

// ───────────── Reading what a registry says ─────────────

#[test]
fn registry_answers_become_a_reason_people_can_act_on() {
    let hub = image("docker.io", "library/aspiredev", "latest");
    let ghcr = image("ghcr.io", "acme/api", "2");
    assert_eq!(problem(&ghcr, StatusCode::OK), None);
    let found = |i: &ImageRef, s: StatusCode| problem(i, s).map(|p| (p.status, p.message)).unwrap();
    assert_eq!(found(&ghcr, StatusCode::NOT_FOUND), (Status::NotFound, "ghcr.io has no tag 2 for acme/api.".into()));
    assert_eq!(
        found(&hub, StatusCode::UNAUTHORIZED),
        (Status::NotFound, "Docker Hub has no official image named aspiredev.".into()),
        "Docker Hub answers a missing repository as if it were private"
    );
    assert_eq!(found(&ghcr, StatusCode::FORBIDDEN).0, Status::NeedsSignIn);
    assert_eq!(
        found(&image("docker.io", "acme/api", "1"), StatusCode::UNAUTHORIZED).0,
        Status::NeedsSignIn,
        "only official images are known not to be private"
    );
    assert!(found(&ghcr, StatusCode::TOO_MANY_REQUESTS).1.contains("limiting requests"));
    assert_eq!(found(&ghcr, StatusCode::BAD_GATEWAY), (Status::Error, "ghcr.io answered 502 Bad Gateway.".into()));
}

#[test]
fn tags_are_checked_and_digests_are_not() {
    let t = target("postgres:17-alpine").unwrap();
    assert_eq!(t.key, "docker.io/library/postgres:17-alpine");
    assert_eq!(target("ghcr.io/acme/api").unwrap().key, "ghcr.io/acme/api:latest");
    assert_eq!(target("localhost:5000/team/app:dev").unwrap().key, "localhost:5000/team/app:dev");
    assert_eq!(target(&format!("alpine@{OLD}")), None, "a digest never moves");
    assert_eq!(target("--rm"), None);
}

#[test]
fn a_tag_written_in_full_is_the_one_the_engine_lists_short() {
    let alpine = target("docker.io/library/alpine:3.21").unwrap();
    let id = format!("sha256:{}", "b2".repeat(32));
    let listed = |tag: &str| Image {
        id: id.clone(),
        repository: Some("alpine".into()),
        tag: Some(tag.into()),
        size_bytes: None,
        created_at: None,
        containers: None,
        pin: None,
        held: None,
    };
    assert_eq!(find_listed(vec![listed("3.20"), listed("3.21")], &alpine).map(|(name, _)| name).as_deref(), Some("alpine:3.21"));
    assert!(find_listed(vec![listed("3.20")], &alpine).is_none());

    assert!(runs("docker.io/library/alpine:3.21", &alpine, &id), "WSL Containers lists a container's image as it was written");
    assert!(runs("alpine:3.21", &alpine, &id));
    assert!(runs("b2b2b2b2b2b2", &alpine, &id), "a container whose tag moved on shows its image's ID");
    assert!(runs("redis", &target("redis:latest").unwrap(), "sha256:ffff"));
    assert!(!runs("alpine:3.20", &alpine, "sha256:ffff"));
    assert!(!runs("quay.io/library/alpine:3.21", &alpine, "sha256:ffff"));
}

/// A registry with one image: an index listing only linux/amd64 (so every machine picks it) over
/// alpine's real manifest and config.
fn alpine_index() -> (Vec<u8>, String) {
    let index = json!({
        "schemaVersion": 2,
        "mediaType": INDEX,
        "manifests": [{ "mediaType": MANIFEST, "digest": ALPINE_AMD64, "size": registry!("alpine-amd64-manifest.json").len(), "platform": { "architecture": "amd64", "os": "linux" } }]
    });
    let bytes = serde_json::to_vec(&index).unwrap();
    let digest = sha256(&bytes);
    (bytes, digest)
}

async fn alpine_registry() -> (String, String) {
    let (index, digest) = alpine_index();
    let routes = HashMap::from([
        ("HEAD /v2/base/manifests/3.20".to_string(), document(b"", INDEX, &digest)),
        (format!("GET /v2/base/manifests/{digest}"), document(&index, INDEX, &digest)),
        (format!("GET /v2/base/manifests/{ALPINE_AMD64}"), document(registry!("alpine-amd64-manifest.json"), MANIFEST, ALPINE_AMD64)),
        (format!("GET /v2/base/blobs/{ALPINE_CONFIG}"), (200, Vec::new(), registry!("alpine-amd64-config.json").to_vec())),
        // A registry that answers HEAD without naming the digest.
        ("HEAD /v2/quiet/manifests/1".to_string(), (200, vec![("content-type", MANIFEST.to_string())], Vec::new())),
        ("GET /v2/quiet/manifests/1".to_string(), document(registry!("alpine-amd64-manifest.json"), MANIFEST, ALPINE_AMD64)),
    ]);
    (serve(routes).await, digest)
}

#[tokio::test]
async fn a_moved_tag_is_read_by_head_with_its_date_and_platform_image() {
    let (host, digest) = alpine_registry().await;
    let base = target(&format!("{host}/base:3.20")).unwrap();
    let remote = fetch(&base, &[OLD.to_string()], None).await;
    assert_eq!((remote.digest.as_deref(), remote.media_type.as_deref(), remote.problem.as_ref()), (Some(digest.as_str()), Some(INDEX), None));
    assert_eq!(remote.published.as_deref(), Some("2026-04-16T23:53:26.803599608Z"), "from the platform image's config");
    assert_eq!(remote.manifests, [ALPINE_AMD64]);

    let unchanged = fetch(&base, std::slice::from_ref(&digest), None).await;
    assert_eq!((unchanged.digest.as_deref(), unchanged.published.as_ref()), (Some(digest.as_str()), None), "an image that didn't move reads nothing more");

    let quiet = fetch(&target(&format!("{host}/quiet:1")).unwrap(), &[], None).await;
    assert_eq!(quiet.digest.as_deref(), Some(ALPINE_AMD64), "read whole and hashed when HEAD doesn't name it");

    let missing = fetch(&target(&format!("{host}/base:9.99")).unwrap(), &[], None).await;
    assert_eq!(missing.problem.map(|p| p.status), Some(Status::NotFound));
}

#[tokio::test]
async fn what_was_read_about_a_digest_is_kept_with_it() {
    let (host, digest) = alpine_registry().await;
    let base = target(&format!("{host}/base:3.20")).unwrap();
    let known = Remote { digest: Some(digest.clone()), published: Some("2026-01-01T00:00:00Z".into()), ..Default::default() };
    let remote = fetch(&base, &[OLD.to_string()], Some(known)).await;
    assert_eq!(remote.published.as_deref(), Some("2026-01-01T00:00:00Z"), "a digest seen before isn't read again");
}

// ───────────── Comparing with what the engine has ─────────────

#[test]
fn engines_record_registry_digests_their_own_way() {
    let docker = json!({ "Id": "sha256:db311a288aef4e4e0a3c2c1de9a948150774c7a16ac449fc117c899faff8902c", "RepoDigests": ["debian@sha256:db311a288aef4e4e0a3c2c1de9a948150774c7a16ac449fc117c899faff8902c"], "Os": "linux", "Architecture": "amd64", "Created": "2026-12-18T00:00:00Z" });
    let (id, local) = local_of(&docker).unwrap();
    assert_eq!((id.as_str(), local.platform.as_deref()), ("sha256:db311a288aef4e4e0a3c2c1de9a948150774c7a16ac449fc117c899faff8902c", Some("linux/amd64")));
    assert_eq!(current_digests(&local, &target("debian:13").unwrap().image), ["sha256:db311a288aef4e4e0a3c2c1de9a948150774c7a16ac449fc117c899faff8902c"]);

    // Podman writes IDs bare and records the list's digest and the platform image's.
    let podman = json!({ "Id": "5".repeat(64), "RepoDigests": [format!("docker.io/library/alpine@{OLD}"), format!("docker.io/library/alpine@{ALPINE_AMD64}")], "Os": "linux", "Architecture": "arm64", "Variant": "v8" });
    let (id, local) = local_of(&podman).unwrap();
    assert_eq!((id, local.platform.as_deref()), (format!("sha256:{}", "5".repeat(64)), Some("linux/arm64/v8")));
    assert_eq!(current_digests(&local, &target("alpine:3.20").unwrap().image).len(), 2);

    // One image under two names: each name's digests are its own.
    let tagged_twice = Local { digests: vec![format!("aspiredev@{OLD}"), format!("contoso.azurecr.io/aspiredev@{ALPINE_AMD64}")], ..Default::default() };
    assert_eq!(current_digests(&tagged_twice, &target("contoso.azurecr.io/aspiredev:1").unwrap().image), [ALPINE_AMD64]);
    assert_eq!(current_digests(&tagged_twice, &target("aspiredev:latest").unwrap().image), [OLD]);
}

#[test]
fn an_image_is_up_to_date_when_any_digest_it_was_pulled_as_is_the_tags() {
    let t = target("alpine:3.20").unwrap();
    let index = "sha256:00000000000000000000000000000000000000000000000000000000000000aa";
    let local = |digests: &[&str]| Local { digests: digests.iter().map(|d| format!("alpine@{d}")).collect(), ..Default::default() };
    let remote = Remote {
        checked_ms: 1,
        digest: Some(index.into()),
        media_type: Some(INDEX.into()),
        published: Some("2026-12-20T00:00:00Z".into()),
        ..Default::default()
    };
    let status = |l: &Local, id: &str, r: &Remote| check_of("alpine:3.20", id, Some(l), &t, Some(r)).status;

    assert_eq!(status(&local(&[index]), "sha256:ffff", &remote), Status::UpToDate, "the index it was pulled by");
    let moved = check_of("alpine:3.20", "sha256:ffff", Some(&local(&[OLD])), &t, Some(&remote));
    assert_eq!(
        (moved.status, moved.current.as_deref(), moved.latest.as_deref(), moved.published.as_deref()),
        (Status::UpdateAvailable, Some(OLD), Some(index), Some("2026-12-20T00:00:00Z"))
    );
    // Docker's containerd store makes the image's ID the index digest.
    assert_eq!(status(&local(&[OLD]), index, &remote), Status::UpToDate);
    // The engine kept this platform's manifest, and the index only changed for others.
    let one_platform = Remote { manifests: vec![ALPINE_AMD64.into()], ..remote.clone() };
    assert_eq!(status(&local(&[ALPINE_AMD64]), "sha256:ffff", &one_platform), Status::UpToDate);
    // A single-platform image: its manifest digest is the tag's.
    let single = Remote { digest: Some(ALPINE_AMD64.into()), media_type: Some(MANIFEST.into()), ..Default::default() };
    assert_eq!(status(&local(&[ALPINE_AMD64]), "sha256:ffff", &single), Status::UpToDate);

    let built_here = check_of("alpine:3.20", "sha256:ffff", Some(&Local::default()), &t, Some(&remote));
    assert_eq!(built_here.status, Status::Local);
    let refused = Remote { problem: Some(Problem { status: Status::NeedsSignIn, message: "Sign in.".into() }), ..Default::default() };
    let failed = check_of("alpine:3.20", "sha256:ffff", Some(&local(&[OLD])), &t, Some(&refused));
    assert_eq!((failed.status, failed.message.as_deref()), (Status::NeedsSignIn, Some("Sign in.")));
}

#[test]
fn answers_stand_for_six_hours_and_old_ones_are_forgotten() {
    let now = 1_000 * TTL_MS;
    let answer = |age: u64| Remote { checked_ms: now - age, ..Default::default() };
    assert!(answer(TTL_MS - 1).fresh(now));
    assert!(!answer(TTL_MS).fresh(now));
    let mut store = Store::default();
    store.remote.insert("a".into(), answer(TTL_MS));
    store.remote.insert("b".into(), answer(FORGET_MS));
    let applied = |until_ms: u64| Applied {
        engine: EngineKind::Docker,
        reference: "redis:8".into(),
        previous_id: "sha256:a".into(),
        previous_digest: None,
        id: "sha256:b".into(),
        digest: "sha256:c".into(),
        containers: Vec::new(),
        at_ms: 1,
        until_ms,
        rolled_back_ms: None,
        saved: None,
    };
    store.applied = vec![applied(now - 1), applied(now + 1)];
    store.tidy(now);
    assert_eq!(store.remote.keys().collect::<Vec<_>>(), ["a"], "expired answers stay to show until a month passes");
    assert_eq!(store.applied.len(), 1, "an update whose previous image isn't kept can't be rolled back");
    assert!(store.undoable(EngineKind::Docker, "redis:8", now).is_some());
    assert!(store.undoable(EngineKind::Docker, "docker.io/library/redis:8", now).is_some(), "however the tag is written");
    assert!(store.undoable(EngineKind::Podman, "redis:8", now).is_none());
}

#[test]
fn the_shipped_updates_file_still_reads() {
    let store: Store = crate::persist::fixtures::load("v0.12.0/image-updates.json");
    let docker = &store.checks["docker"];
    assert_eq!(
        docker.iter().map(|c| (c.reference.as_str(), c.status)).collect::<Vec<_>>(),
        [("ghcr.io/acme/private-api:2", Status::NeedsSignIn), ("postgres:17-alpine", Status::UpdateAvailable)]
    );
    let facts = &store.facts[docker[1].latest.as_ref().unwrap()];
    assert_eq!((facts.fixes_critical, facts.signed, facts.current_signed), (Some(2), Some(false), Some(true)));
    assert_eq!(store.remote["docker.io/library/postgres:17-alpine"].manifests.len(), 1);
    assert_eq!(store.applied[0].containers, ["shop-cache-1"]);
    assert_eq!(
        store.applied[0].saved.as_ref().map(|s| (s.group.as_str(), s.volumes.as_slice())),
        Some(("g194f1c0e8a00ab12", &["shop_cache-data".to_string()][..]))
    );
    assert_eq!(store.checked_ms["docker"], 1_798_200_000_000);
}

#[test]
fn the_shipped_signers_file_still_reads() {
    let chosen: std::collections::BTreeMap<String, Expected> = crate::persist::fixtures::load("v0.12.0/image-signers.json");
    assert!(matches!(&chosen["ghcr.io/acme/api"], Expected::Keyless { issuer, .. } if issuer == "https://token.actions.githubusercontent.com"));
    assert!(matches!(&chosen["registry.example.com/team/db"], Expected::Key { skip_log: false, signatures: None, .. }));
}

// ───────────── Who signed it ─────────────

#[test]
fn cosign_names_the_signer_of_signatures_stored_the_older_way() {
    let signers = parse_verified(cosign!("verify-legacy.json"));
    assert_eq!(signers.len(), 1);
    let s = &signers[0];
    assert_eq!((s.identity.as_deref(), s.issuer.as_deref()), (Some("krel-trust@k8s-releng-prod.iam.gserviceaccount.com"), Some("https://accounts.google.com")));
    assert!(s.log_index.is_some() && s.signed_at.as_deref().is_some_and(|t| t.ends_with('Z')));
    assert!(s.log_url.as_deref().is_some_and(|u| u.starts_with("https://search.sigstore.dev/?logIndex=")));
    // Sigstore bundles verify without saying who signed; the bundle says.
    for verified in [cosign!("verify-bundle.json"), cosign!("verify-annotations.json")] {
        let signers = parse_verified(verified);
        assert_eq!(signers.len(), 1);
        assert_eq!((signers[0].identity.as_ref(), signers[0].log_index), (None, None));
    }
    assert!(parse_verified("not json").is_empty());
}

#[test]
fn cosign_failures_say_whether_anything_was_signed_and_by_whom() {
    assert_eq!(parse_failure(cosign!("no-signatures.txt")), Failure::NoSignatures);
    assert_eq!(
        parse_failure(cosign!("no-matching.txt")),
        Failure::Mismatch { subjects: vec!["krel-trust@k8s-releng-prod.iam.gserviceaccount.com".into()], issuer: Some("https://accounts.google.com".into()) }
    );
    assert_eq!(parse_failure("Error: GET https://ghcr.io/token?scope=x: DENIED: denied\nerror during command execution: …"), Failure::Denied);
    assert_eq!(parse_failure("Error: getting trusted root: connection refused\n"), Failure::Other("getting trusted root: connection refused".into()));
}

#[test]
fn a_bundles_certificate_names_the_workflow_that_signed_it() {
    let github = bundle_signer(cosign!("bundle-github.json")).unwrap();
    assert_eq!(github.identity.as_deref(), Some("https://github.com/chainguard-images/images/.github/workflows/release.yaml@refs/heads/main"));
    assert_eq!(github.issuer.as_deref(), Some("https://token.actions.githubusercontent.com"));
    assert_eq!(github.source_repository.as_deref(), Some("https://github.com/chainguard-images/images"));
    assert_eq!(github.source_commit.as_deref(), Some("70e52ca17913612c96b84627ddd030a53dfb4b8f"));
    assert_eq!(github.source_ref.as_deref(), Some("refs/heads/main"));
    assert_eq!(github.run.as_deref(), Some("https://github.com/chainguard-images/images/actions/runs/52195490401/attempts/1"));
    // Rekor v2 records no time; the certificate's start stands in, and its shards have no search page.
    assert_eq!((github.log.as_deref(), github.log_index, github.log_url.as_ref()), (Some("log2025-1.rekor.sigstore.dev"), Some(420_704_819), None));
    assert!(github.signed_at.is_some() && !github.key);

    let google = bundle_signer(cosign!("bundle-google.json")).unwrap();
    assert_eq!(
        (google.identity.as_deref(), google.issuer.as_deref()),
        (Some("keyless@projectsigstore.iam.gserviceaccount.com"), Some("https://accounts.google.com"))
    );
    assert_eq!((google.log_index, google.signed_at.as_deref()), (Some(4_451_244_617), Some("2026-12-17T17:25:07Z")));
    assert_eq!(google.log_url.as_deref(), Some("https://search.sigstore.dev/?logIndex=4451244617"));
    assert_eq!(google.source_repository, None, "a service account's certificate carries no build facts");

    let key = bundle_signer(cosign!("bundle-key.json")).unwrap();
    assert!(key.key && key.identity.is_none() && key.log_index == Some(4_451_236_983));
    assert_eq!(bundle_signer("{}"), None);
}

/// Anyone who can push can attach a bundle whose certificate names someone else, so a signer read
/// from one shows only once cosign confirms that identity by name.
#[tokio::test(flavor = "current_thread")]
async fn a_signer_shows_only_once_cosign_confirms_it_by_name() {
    let github = bundle_signer(cosign!("bundle-github.json")).unwrap();
    let google = bundle_signer(cosign!("bundle-google.json")).unwrap();
    let asked = std::cell::RefCell::new(Vec::new());
    let shown = trust::confirmed(vec![github.clone(), google.clone()], |by| {
        let ok = matches!(&by, Expected::Keyless { identity, .. } if Some(identity) == google.identity.as_ref());
        asked.borrow_mut().push(by);
        async move { ok }
    })
    .await;
    assert_eq!(shown.and_then(|s| s.identity), google.identity, "the claimed workflow isn't shown; the identity cosign confirmed is");
    assert_eq!(asked.borrow().len(), 2, "each identity is checked by name, in turn");

    assert_eq!(trust::confirmed(vec![github.clone()], |_| async { false }).await, None);
    assert_eq!(trust::summary_of(&[], None), "Signed (signer not verified)");
    let tries = std::cell::Cell::new(0);
    let many =
        (0..10).map(|i| trust::Signer { identity: Some(format!("https://github.com/x/{i}")), issuer: github.issuer.clone(), ..Default::default() }).collect();
    let none = trust::confirmed(many, |_| {
        tries.set(tries.get() + 1);
        async { false }
    })
    .await;
    assert_eq!((none, tries.get()), (None, trust::MAX_CONFIRMED), "a check asks cosign a few times at most");

    // Bundles that name the same signer keep only the details they agree on.
    let elsewhere = trust::Signer { run: Some("https://github.com/someone/else/actions/runs/1".into()), ..github.clone() };
    let merged = trust::agreed(vec![github.clone(), elsewhere]).unwrap();
    assert_eq!((merged.identity, merged.run), (github.identity.clone(), None));
}

#[test]
fn provenance_names_the_builder_source_and_commit() {
    let slsa1 = attestation_statement(cosign!("attestation-slsa1.json")).and_then(|s| parse_provenance(&s, true)).unwrap();
    assert_eq!(
        (slsa1.predicate_type.as_str(), slsa1.builder.as_deref(), slsa1.verified),
        ("https://slsa.dev/provenance/v1", Some("https://github.com/chainguard-dev/terraform-provider-apko"), true)
    );
    let buildkit = parse_provenance(&serde_json::from_str(cosign!("buildkit-provenance.json")).unwrap(), false).unwrap();
    assert_eq!(buildkit.builder.as_deref(), Some("https://github.com/docker-library"));
    assert_eq!(buildkit.source_repository.as_deref(), Some("https://github.com/alpinelinux/docker-alpine"));
    assert_eq!(buildkit.commit.as_deref(), Some("0db70ae354ee747109ce0b9a0cfbcd3c907bc822"));
    assert_eq!((buildkit.built.as_deref(), buildkit.verified), (Some("2026-04-16T23:53:25.236680971Z"), false));
    let v1 = json!({
        "predicateType": "https://slsa.dev/provenance/v1",
        "predicate": {
            "buildDefinition": { "externalParameters": { "workflow": { "repository": "https://github.com/acme/api" } }, "resolvedDependencies": [{ "uri": "git+https://github.com/acme/api@refs/heads/main", "digest": { "gitCommit": "abc1234def" } }] },
            "runDetails": { "builder": { "id": "https://github.com/actions/runner" }, "metadata": { "startedOn": "2026-12-01T00:00:00Z" } }
        }
    });
    let found = parse_provenance(&v1, true).unwrap();
    assert_eq!(
        (found.source_repository.as_deref(), found.commit.as_deref(), found.built.as_deref()),
        (Some("https://github.com/acme/api"), Some("abc1234def"), Some("2026-12-01T00:00:00Z"))
    );
    assert_eq!(parse_provenance(&json!({ "predicateType": "https://spdx.dev/Document", "predicate": {} }), false), None, "an SBOM isn't provenance");
}

#[test]
fn known_publishers_say_whose_signature_to_expect() {
    let expected = |reference: &str| known(&super::super::remote::parse_reference(reference).unwrap()).map(|p| (p.name, p.expected));
    assert!(
        matches!(expected("cgr.dev/chainguard/static:latest"), Some((name, Expected::Keyless { identity, .. })) if name == "Chainguard" && identity.ends_with("release.yaml@refs/heads/main"))
    );
    assert!(
        matches!(expected("registry.k8s.io/pause:3.10"), Some((_, Expected::Keyless { identity, issuer })) if identity == "krel-trust@k8s-releng-prod.iam.gserviceaccount.com" && issuer == "https://accounts.google.com")
    );
    assert!(matches!(expected("dhi.io/python:3.13"), Some((_, Expected::Key { key, skip_log: true, signatures: None })) if key == trust::DHI_KEY));
    assert!(
        matches!(expected("acme/dhi-node:22"), Some((_, Expected::Key { signatures: Some(s), .. })) if s == "registry.scout.docker.com/acme/dhi-node"),
        "a mirrored hardened image keeps its signatures in Docker Scout's registry"
    );
    assert_eq!(expected("alpine:3.20"), None);
    assert_eq!(expected("cgr.dev/acme/private:1"), None, "only Chainguard's public images sign the same way");
}

#[test]
fn cosign_gets_the_signer_to_expect_and_the_exact_digest() {
    let pause = image("registry.k8s.io", "pause", "3.10");
    let keyless = Expected::Keyless { identity: "me@example.com".into(), issuer: "https://accounts.google.com".into() };
    assert_eq!(
        verify_args(&["verify"], &pause, OLD, Some(&keyless)),
        [
            "verify",
            "--output",
            "json",
            "--certificate-identity",
            "me@example.com",
            "--certificate-oidc-issuer",
            "https://accounts.google.com",
            "--",
            &format!("registry.k8s.io/pause@{OLD}")
        ]
    );
    let key = Expected::Key { key: trust::DHI_KEY.into(), skip_log: true, signatures: None };
    let args = verify_args(&["verify-attestation", "--type", "slsaprovenance1"], &pause, OLD, Some(&key));
    assert_eq!(&args[..7], ["verify-attestation", "--type", "slsaprovenance1", "--output", "json", "--key", trust::DHI_KEY]);
    assert!(args.contains(&"--insecure-ignore-tlog=true".to_string()));
    assert!(verify_args(&["verify"], &pause, OLD, None).contains(&"--certificate-identity-regexp".to_string()), "anyone's signature, to show who signed");
}

#[test]
fn signers_people_type_in_are_checked() {
    let keyless = |identity: &str, issuer: &str| checked(Expected::Keyless { identity: identity.into(), issuer: issuer.into() });
    assert!(
        keyless(" me@example.com ", "https://accounts.google.com")
            .is_ok_and(|e| e == Expected::Keyless { identity: "me@example.com".into(), issuer: "https://accounts.google.com".into() })
    );
    assert!(keyless("--insecure", "https://accounts.google.com").is_err(), "never a flag");
    assert!(keyless("me@example.com", "http://issuer").is_err(), "issuers are https");
    assert!(keyless("", "https://issuer").is_err());
    let key = |key: &str| checked(Expected::Key { key: key.into(), skip_log: false, signatures: Some("evil".into()) });
    assert!(matches!(key("https://example.com/cosign.pub"), Ok(Expected::Key { signatures: None, .. })), "where signatures live is Quayside's to say");
    assert!(key("C:\\no\\such\\key.pub").is_err());
}

#[test]
fn referrers_count_signatures_and_list_what_else_is_attached() {
    use super::super::oci::{Found, referrers_in};
    let notary = referrers_in(registry!("mcr-referrers.json"), Found::Api).unwrap();
    let (signatures, notation, attached) = trust::sort_referrers(&notary);
    assert_eq!((signatures, notation, attached.len()), (1, true, 0), "MCR signs with Notation");
    let cosign = referrers_in(registry!("cosign-referrers-tag.json"), Found::TagSchema).unwrap();
    let (signatures, notation, _) = trust::sort_referrers(&cosign);
    assert_eq!((signatures, notation), (2, false));
}

#[test]
fn every_verdict_has_the_name_the_window_reads() {
    for (verdict, name) in [
        (Verdict::Verified, "verified"),
        (Verdict::Signed, "signed"),
        (Verdict::Unsigned, "unsigned"),
        (Verdict::Failed, "failed"),
        (Verdict::Notation, "notation"),
        (Verdict::NotChecked, "notChecked"),
    ] {
        assert_eq!(serde_json::to_value(verdict).unwrap(), name);
    }
}

// ───────────── What an update changes ─────────────

#[test]
fn layers_shared_with_the_current_image_arent_downloaded_again() {
    let ids = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
    let layers = layer_changes(&ids(&["base", "deps", "app"]), &ids(&["base", "deps2", "app2", "extra"]), &[10, 200, 30, 4]);
    assert_eq!((layers.shared, layers.changed, layers.added, layers.removed), (1, 2, 1, 0));
    assert_eq!(layers.download_bytes, 234, "every new layer but the shared base");
    let removed = layer_changes(&ids(&["base", "old"]), &ids(&["base"]), &[10]);
    assert_eq!((removed.removed, removed.download_bytes), (1, 0));
}

#[test]
fn settings_that_change_are_listed_run_settings_first() {
    let config = |env: &[&str], cmd: &[&str], label: &str| RunConfig {
        env: env.iter().map(|e| e.to_string()).collect(),
        cmd: cmd.iter().map(|c| c.to_string()).collect(),
        labels: [("org.opencontainers.image.version".to_string(), label.to_string())].into(),
        ..Default::default()
    };
    let changes = config_changes(
        &config(&["PG_VERSION=17.1", "PATH=/bin"], &["postgres"], "17.1"),
        &config(&["PG_VERSION=17.2", "PATH=/bin"], &["postgres", "-c"], "17.2"),
    );
    let keys: Vec<(&str, &str)> = changes.iter().map(|c| (c.section.as_str(), c.key.as_str())).collect();
    assert_eq!(keys, [("settings", "cmd"), ("env", "PG_VERSION"), ("labels", "org.opencontainers.image.version")]);
    assert_eq!((changes[1].before.as_deref(), changes[1].after.as_deref()), (Some("17.1"), Some("17.2")));
}

#[test]
fn packages_and_vulnerabilities_are_compared_both_ways() {
    let package = |name: &str, version: &str| crate::sbom::Package {
        name: name.into(),
        version: version.into(),
        kind: "apk".into(),
        licenses: Vec::new(),
        path: None,
        layer: None,
        purl: None,
    };
    let packages = package_changes(
        &[package("openssl", "3.0.1"), package("zlib", "1.3"), package("old", "1")],
        &[package("openssl", "3.0.8"), package("zlib", "1.3"), package("new", "2")],
        false,
    );
    assert_eq!((packages.added, packages.removed, packages.changed, packages.unchanged), (1, 1, 1, 1));

    let finding = |id: &str, severity: Severity| Vulnerability {
        id: id.into(),
        severity,
        package: "openssl".into(),
        installed: "3.0.1".into(),
        fixed: None,
        title: None,
        url: None,
        ratings: Vec::new(),
    };
    let before = [finding("CVE-1", Severity::Critical), finding("CVE-2", Severity::High), finding("CVE-3", Severity::Low)];
    let after = [finding("CVE-3", Severity::Low), finding("CVE-9", Severity::Critical)];
    let v = vulnerability_changes(&before, &after, ScannerKind::Grype);
    assert_eq!((v.fixed.critical, v.fixed.high, v.fixed.low), (1, 1, 0));
    assert_eq!((v.new.critical, v.new.low), (1, 0));
    assert_eq!(v.fixed_top.iter().map(|f| f.id.as_str()).collect::<Vec<_>>(), ["CVE-1", "CVE-2"], "most severe first");
}

#[test]
fn updates_pull_the_exact_digest_by_the_name_written() {
    assert_eq!(apply::pinned_name("alpine:3.20", OLD), format!("alpine@{OLD}"));
    assert_eq!(apply::pinned_name("localhost:5000/team/app:dev", OLD), format!("localhost:5000/team/app@{OLD}"));
    assert_eq!(apply::pinned_name("ghcr.io/acme/api", OLD), format!("ghcr.io/acme/api@{OLD}"));
}

#[test]
fn an_update_and_its_roll_back_go_on_the_change_timeline_as_opposite_moves() {
    use crate::engine::model::{Container, ContainerState};
    let container = |name: &str, app: Option<&str>| Container {
        id: "c0ffee".repeat(2),
        name: name.into(),
        image: "nginx:1.29-alpine".into(),
        command: None,
        state: ContainerState::Running,
        health: None,
        status: String::new(),
        created_at: None,
        ports: Vec::new(),
        compose_project: app.map(str::to_string),
        compose_service: app.map(|_| "web".to_string()),
        compose_dir: None,
        compose_file: None,
        networks: Vec::new(),
        devcontainer: None,
    };
    // A Compose container whose compose file is gone is recreated alone, so it's recorded here.
    let alone = [container("proxy", None), container("shop-web-1", Some("shop"))];
    let moved = |step| apply::moves(step, &alone, "nginx:1.29-alpine", OLD, ALPINE_AMD64);

    let (title, up) = moved(apply::Step::Update);
    assert_eq!(title, "Updated to the latest nginx:1.29-alpine");
    let ways = |changes: &[crate::timeline::ImageChange]| {
        changes.iter().map(|c| (c.container.clone().unwrap_or_default(), c.from.clone(), c.to.clone())).collect::<Vec<_>>()
    };
    assert_eq!(ways(&up), [("proxy".into(), OLD.into(), ALPINE_AMD64.into()), ("shop-web-1".into(), OLD.into(), ALPINE_AMD64.into())]);
    assert_eq!((up[0].app.as_deref(), up[0].reference.as_str()), (None, "nginx:1.29-alpine"));
    assert_eq!((up[1].app.as_deref(), up[1].service.as_deref()), (Some("shop"), Some("web")), "so it goes on the app's timeline too");

    let (title, back) = moved(apply::Step::RollBack);
    assert_eq!(title, "Rolled back to the previous nginx:1.29-alpine");
    assert_eq!(ways(&back), [("proxy".into(), ALPINE_AMD64.into(), OLD.into()), ("shop-web-1".into(), ALPINE_AMD64.into(), OLD.into())]);
}

#[test]
fn an_anonymous_volume_keeps_its_name_through_an_update_and_its_roll_back() {
    use crate::engine::{RunSpec, model::EngineKind, ops};
    let fixture = |name: &str| -> serde_json::Value {
        serde_json::from_str(&std::fs::read_to_string(crate::live::fixture(&format!("container-ops/{name}"))).unwrap()).unwrap()
    };
    const ANONYMOUS: &str = "5adb88c49804216615e084003889e3d04d6a5c4d0170be78d80eea46ba4a2d0c";
    let mounted = |spec: &RunSpec| spec.volumes.iter().find(|v| v.target == "/anon").map(|v| v.source.clone());
    let (old, image) = (fixture("docker-29.10.2-inspect-everything.json"), fixture("docker-29.10.2-image-alpine.json"));
    let old_id = image["Id"].as_str().unwrap().to_string();

    // The update: the new container on the tag, and the old one to put back if the new one won't start.
    let read = ops::read(&old, Some(&image), EngineKind::Docker, ops::Purpose::Recreate).unwrap();
    let (next, previous) = apply::specs(&read, &old_id, "alpine:3.21");
    assert_eq!((next.image.as_str(), mounted(&next).as_deref()), ("alpine:3.21", Some(ANONYMOUS)));
    assert_eq!((previous.image.as_str(), mounted(&previous).as_deref()), (old_id.as_str(), Some(ANONYMOUS)));
    assert_eq!(next.name.as_deref(), Some("qsops-probe-everything"), "recreating keeps the name");

    // The container the update made mounts the volume by name; rolling it back reads it the same way.
    let mut updated = old.clone();
    updated["Id"] = json!("0a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f9");
    updated["Image"] = json!(ALPINE_CONFIG);
    let newer = json!({ "Id": ALPINE_CONFIG, "Config": image["Config"].clone() });
    let read = ops::read(&updated, Some(&newer), EngineKind::Docker, ops::Purpose::Recreate).unwrap();
    let (back, kept) = apply::specs(&read, ALPINE_CONFIG, "alpine:3.21");
    assert_eq!(mounted(&back).as_deref(), Some(ANONYMOUS), "rolled back onto the same volume");
    assert_eq!(mounted(&kept).as_deref(), Some(ANONYMOUS), "and put back on it if the roll back fails");
    let volume = format!("{ANONYMOUS}:/anon");
    for spec in [&next, &previous, &back, &kept] {
        for kind in [EngineKind::Docker, EngineKind::Podman] {
            let args = crate::engine::Backend { kind, exe: "engine".into(), prefix: Vec::new() }.args_spec(spec, true).unwrap();
            assert!(args.windows(2).any(|w| w == ["--volume", volume.as_str()]), "{kind:?}: {args:?}");
        }
    }
}
