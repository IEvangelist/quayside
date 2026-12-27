# An MCP gateway with approvals

Backlog id `w3-mcp-gateway`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | `mcp-gateway` |
| Depends on | [w3-sandboxes-v2](w3-sandboxes-v2.md), [w0-http-proxy-ca](w0-http-proxy-ca.md), [w0-flags-policy](w0-flags-policy.md) |
| Touches | mcp-catalog, sandbox |

Why: [orbstack/orbstack#2056](https://github.com/orbstack/orbstack/issues/2056) (98 reactions) and [#2175](https://github.com/orbstack/orbstack/issues/2175); [rancher-sandbox/rancher-desktop#9118](https://github.com/rancher-sandbox/rancher-desktop/issues/9118). Docker's gateway lives in its classic UI.
- A catalog from the MCP Registry API (`registry.modelcontextprotocol.io/v0/servers`) with search, plus a short Recommended list. Each server shows its publisher, repository, transport (stdio package, OCI image or remote), required settings and secrets, and version.
- Each server runs in its own sandbox (with gVisor when present; otherwise a plain container, and the reason), with an egress allowlist drawn from its metadata, secrets from the keyring as environment variables, and folders only when you share them. Remote servers go through Quayside, which handles OAuth in the browser or sends configured headers.
- One endpoint for agents: `quayside mcp --gateway` combines the enabled servers' tools with Quayside's own, names them `<server>.<tool>`, and applies Off, Ask First or Allow per tool through `confirm.rs` and `policy.rs` with a new `mcp:<server>` scope. Tools load in groups, so catalogs stay small.
- MCP Servers in the AI page's Agents area: each server with a lamp (Running, Stopped, Needs a Secret), its tools with switches, call counts, the last error, and a flight recorder.
- Every call appears in the call log and in OpenTelemetry with its server and tool.
- Tests: catalog fixtures, naming and policy, live (the reference "everything" server in a container, called through the gateway), flows, DOM. Performance: under 20 ms of gateway overhead per call; servers start on first use and stop when idle.
- Docs: a new `mcp-gateway` page; `privacy.md` (the registry API). Shots `mcp-gateway`, `mcp-server-tools`. CHANGELOG.
