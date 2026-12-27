# Registry allowlist, organization reporting, offline bundles

Backlog id `w3-enterprise`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | `org-reporting` (reporting only) |
| Depends on | [w0-flags-policy](w0-flags-policy.md), [w0-http-proxy-ca](w0-http-proxy-ca.md), [w1-image-updates-trust](w1-image-updates-trust.md) |
| Touches | dockerapi, policy, images |

- Registry allowlist (`registries.allow` in policy): enforced on pull, push, run and create, build `FROM` lines, Compose up, Docker API requests (refused with the reason), MCP tools, templates, and Explore (where blocked registries are disabled with the reason). Intune's WSL containers allowlist is read as another source when present.
- Signed images (`registries.requireSigned`, with identities): verified with cosign before a container starts.
- Organization reporting (the flag, with the endpoint from policy): an OpenTelemetry export at the policy's interval with the Quayside version, OS, engines and versions, policy compliance, flags, counts, and vulnerability totals per image digest. Names are included only if policy allows. Settings > Organization shows exactly what was sent, and when, like the AI page's "What was sent".
- Offline bundles: Create Offline Bundle… picks the CLIs, the scanners and their databases, k3s, k3d, helm, cosign, busybox and the helper images (as OCI archives), and optionally template images, then writes a zip with a manifest and checksums. Install from Offline Bundle… verifies and installs it. `tools.mirror` in policy points downloads at an internal mirror.
- For IT: ADMX and ADML templates generated from the policy schema, a macOS configuration profile, a Linux policy file and MSI properties.
- Tests: enforcement at every entry point, the Intune reader against fixtures, the reporting payload, bundle verification, flows, DOM. Docs: `managed-settings`; a new `offline` page. Shots `registry-blocked`, `settings-organization`, `offline-bundle`. CHANGELOG.
