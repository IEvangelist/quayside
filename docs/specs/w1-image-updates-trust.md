# Image updates you can inspect, verify and roll back

Backlog id `w1-image-updates-trust`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | None (automatic checks are an opt-in setting) |
| Depends on | [w0-http-proxy-ca](w0-http-proxy-ca.md), [w0-test-perf-infra](w0-test-perf-infra.md) |
| Touches | images, layers, mcp-catalog |

Why: [orbstack/orbstack#1753](https://github.com/orbstack/orbstack/issues/1753) and [podman-desktop/podman-desktop#923](https://github.com/podman-desktop/podman-desktop/issues/923). Arcane and Dozzle show checking the exact candidate digest and rolling back.

Backend:
- `src-tauri/src/layers/updates.rs`: for each local image with a tag and a repo digest, HEAD the registry manifest (index and manifest media types) through the shared client and registry auth, and compare digests (the index digest, or the platform manifest for single-platform images). Results: Up to date; Update available (remote digest and published date, from the config or `org.opencontainers.image.created`); Not found; Needs sign-in; Error. Cached in `image-updates.json` for 6 hours, with at most 4 requests at once. Docker Hub HEADs don't count toward pull limits.
- `images_check_updates(refs?)` streams results over a Channel.
- `image_update_preview(ref)` compares local and remote with `layers/compare.rs` (config and manifests, plus packages from SBOM attestations when the registry has them): size, layers, packages added, removed and changed, vulnerabilities fixed and new by severity (Grype on the attested SBOM), and config changes.
- Trust: cosign, pinned in the `dockertools.rs` table with checksums. `image_verify(ref)` runs `cosign verify` (keyless with an identity and issuer, or with a key) and `cosign verify-attestation` for SLSA provenance and SBOMs. Results: Verified (identity, issuer, time, Rekor entry), Unsigned, or Failed (with the reason). A small table of known identities covers Docker Hardened Images, Chainguard and the Kubernetes images. Notation signatures are listed as "Signed with Notation, not checked".
- `image_update(ref)` pulls the new digest with transfer progress and pins the previous image ID for 7 days through the existing pin mechanism, so cleanup keeps it. It then recreates the containers using the image (Apply Changes for Compose apps, the edit-recreate path for standalone containers). The whole update runs in `savepoints::guarding`, so each container that mounts a named volume is stopped and its volumes get a save point before it's replaced (`before_recreate`, as Apply Changes does), and the update records the group so Roll Back can offer to put the data back.
- Roll Back retags the previous image and recreates the same containers.
- Insights: updates available (info); an update that fixes critical vulnerabilities (warning); an update that's unsigned where the current image is signed (warning).
- Automatic checks: a setting (Off, Daily, Weekly; Off by default) that runs while the app is idle, as a background job.

Frontend:
- Images: an Updates column (a lamp and a word: Up to date, Update available with its age, or Can't check with the reason), Check for Updates in the header, and a Has Update filter.
- Image detail, Updates tab: the current and latest digests in grouped stencil style, with dates; tiles for size, packages, vulnerabilities fixed and new, and config changes, each opening Compare; a Trust panel with Signed by <identity> (lamp), provenance (builder, source repository, commit, build date) and attestations; actions Update, Update and Recreate N Containers, and Roll Back.
- Containers on an outdated image show an UPDATE chip by the image name.

Engines: checks and verification work on all four (they're registry-side); pulls and recreation follow each engine's support.
Agents and CLI: MCP toolset `images` with `check_image_updates` and `get_image_update` (read) and `update_image` (asks first). CLI `quayside images updates`.
Tests: unit (digest comparison per media type, the cache, cosign output fixtures, the identity table); live (pull an older alpine tag, check, update, roll back) on Docker, Podman and WSL Containers; flows; DOM.
Performance: 100 images checked in under 20 s on broadband; no calls while automatic checks are off and the page is closed; previews read manifests and configs only.
Docs: `images.md` and `image-details.md` (Updates and Trust); `privacy.md` (registry HEADs, and that cosign contacts Sigstore's public services for keyless checks). Shots `images-updates`, `image-updates-tab`, `image-trust`. CHANGELOG.
