# Security review 3 fixes

Backlog id `sec-review-3`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | None |
| Depends on | Everything that landed between 4547c4bc and a941fb56 |
| Touches | mcp tools, podman, apps, devcontainers, org (bundles, Docker API screen), layers/updates (trust), sandbox |

Why: a security review of the code that landed between 4547c4bc and a941fb56 found six issues. The coordinator fixed the sandbox egress ACLs (Squid's `-n`) and the network paths opened from `.git` files and devcontainer.json. This item fixes the other four.

## Agent-run YAML and Compose files

- The MCP `play_kube` tool runs Kubernetes YAML an agent writes, and its confirmation lists only names, host ports, volumes and images. Podman honors `hostPath` volumes, `privileged`, `hostNetwork`, `hostPID`, `hostIPC`, added capabilities and host ports on every address. `run_container` refuses all of these for agents (named volumes only, no host network, ports on 127.0.0.1) and enforces the registry allowlist; `play_kube` does neither. Under an "Allow changes" policy it runs without a dialog.
- `start_app` takes any absolute Compose file path, and its confirmation names the path but not `privileged`, host namespaces, added capabilities, devices or bind mounts in a file the agent may have written.
- `rebuild_dev_container` says it runs lifecycle commands but not that `initializeCommand` runs on this computer.

Fix:
- `play_kube` from an agent refuses what `run_container` refuses: `hostPath` volumes, `privileged: true`, `allowPrivilegeEscalation: true`, host namespaces, added capabilities, and host ports without `hostIP: 127.0.0.1`, each with a sentence that names the setting and the object. Every image the YAML names goes through `org::allow::enforce`. Play Kube from the window still allows them, and its confirmation lists each one.
- `start_app` with a path, and any app an agent starts, lists privileged services, host network or PID, added capabilities, devices and bind mounts outside the project folder in its confirmation. When any is present the call asks even where the policy allows changes.
- `rebuild_dev_container` shows `initializeCommand` and says it runs on this computer, with the same rule.

## Offline bundles

- `inspect()` checks every item against `SHA256SUMS` and the manifest, but both come from the bundle. Only tools and binaries are also checked against hashes Quayside builds in; scanners are planned with `pinned: None`. Installing writes the bundle's `trivy` or `grype` into the tools folder, which `security::locate` prefers, and images are loaded under whatever names the archive declares, including names Quayside runs itself (`busybox:1.37`, `alpine:3.21`, `alpine/socat:1.8.1.3`, template images).

Fix:
- Pin the scanner releases by version and SHA-256 as the other tools are, and refuse a bundle whose scanner doesn't match.
- A policy key names the public key bundles must be signed with. When it's set, install verifies the signature over the manifest before reading any item. Making a bundle signs it when given the private key. Without the policy key, the review says the bundle is unsigned.
- The manifest records each image's digest, and install checks what `docker load` loaded, and under which names, against it. An image under a name Quayside runs itself is refused unless its digest is the one Quayside pins.

## Trust panel signers

- For images with no known or chosen publisher, cosign verifies with `--certificate-identity-regexp .*` and `--certificate-oidc-issuer-regexp .*`. For Sigstore bundle signatures its JSON names no subject, so Quayside reads every bundle the registry lists, parses their certificates without verifying them, and shows the first identity as the signer. Someone who can push can attach a bundle whose certificate names the real publisher's release workflow.

Fix: show only identities cosign verified. Verify each bundle before reading its certificate, or label the result "Signed (signer not verified)", in the window and in `get_image_update`.

## Organization policy bypasses

- The Docker API screen splits the raw path before percent-decoding, while dockerd routes on the decoded path, so `images%2Fcreate` and `<id>%2Fstart` pass unscreened. `query()` keeps the last of repeated parameters while Docker reads the first, so `fromImage=evil.io/x&…&fromImage=ghcr.io/team/app` is checked as the allowed image. `POST /containers/{id}/restart` and the libpod routes are never screened, and a classic build passes when the scanner can't find its Dockerfile (a symlink entry, an xz or bzip2 context, `remote=`).
- Inside Quayside, Restart of a stopped container skips the signature check; sandboxes pull and create without `enforce` and `before_start`; `podman kube play` pulls whatever the YAML names.

Fix: decode the path before matching, and refuse encoded `/` and `\` in paths. Refuse repeated screened parameters. Screen restart and the libpod equivalents. Fail closed when a build's Dockerfile can't be read. Check signatures on Restart, and send sandbox and kube play pulls and starts through `enforce` and `before_start`.

## Tests and docs

- A test for each refusal, each disclosure in a confirmation, each tampered bundle (changed scanner, unsigned with a policy key, an image under a Quayside name), the unverified signer label, and each bypass above (`%2F`, repeated parameters, restart, libpod, an unreadable Dockerfile).
- Docs: `managed-settings.md` (the bundle signing key), `offline.md`, `mcp-server.md` (what agents can't run), `privacy.md` if anything new is sent, `troubleshooting.md` for each new refusal. CHANGELOG under Fixes.
