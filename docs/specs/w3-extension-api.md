# Quayside's own extension API

Backlog id `w3-extension-api`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | `quayside-extensions` |
| Depends on | [w0-flags-policy](w0-flags-policy.md), [w0-test-perf-infra](w0-test-perf-infra.md) |
| Touches | extensions |

Why: Docker paused new public extension submissions, and Quayside's extension story depends on Docker's catalog.
- Manifest `quayside-extension.json`: id, name, version, publisher, icon, UI entry and permissions (`containers:read`, `containers:act`, `images:read`, `logs:read`, `network:fetch:<hosts>`, `mcp:tools`, `palette:commands`, `notifications`), plus contributions (pages, detail tabs for containers, images and apps, palette commands and MCP tools).
- Packaged as an OCI image labeled `dev.quayside.extension`, or loaded from a folder in dev mode, which reloads on change.
- The UI runs in an isolated `<id>.localhost` frame, as Docker extensions do today. Calls go over postMessage to a host bridge that checks each permission and records the call in the call log. Backend containers are optional, through Compose.
- SDK `packages/extension-sdk` (TypeScript types and a client; the maintainer publishes it to npm) and a sample, `samples/extension-hello`.
- Install from an image (with its cosign status shown) or a folder, after a permission review, which repeats when an update asks for more.
- The Extensions page lists Quayside and Docker extensions together.
- Tests: manifest validation fixtures, permission checks per call, flows, DOM. Docs: a new `extension-api` page with the SDK reference. Shots `extension-permissions`, `extensions-quayside`. CHANGELOG.
