# Sandboxes for coding agents

Backlog id `w3-sandboxes-v2`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | None (sandboxes already exist) |
| Depends on | [w0-test-perf-infra](w0-test-perf-infra.md) |
| Touches | sandbox, mcp-catalog |

Why: [docker/desktop-feedback#466](https://github.com/docker/desktop-feedback/issues/466) (127 reactions), [#73](https://github.com/docker/desktop-feedback/issues/73) (33), [#227](https://github.com/docker/desktop-feedback/issues/227) (36), [#92](https://github.com/docker/desktop-feedback/issues/92) and [#228](https://github.com/docker/desktop-feedback/issues/228); [orbstack/orbstack#2295](https://github.com/orbstack/orbstack/issues/2295) (243).
- Agent presets for Claude Code, Codex CLI, GitHub Copilot CLI, OpenCode, Gemini CLI and Aider. Each has a suggested image, an egress allowlist (its model API hosts, package registries and github.com), a read-write project folder, keys passed from the keyring as environment variables, and an install command. You pick one in New Sandbox.
- Ports exposed on 127.0.0.1; CPU, memory, swap and process limits; extra mounts (read-only by default); snapshots of the sandbox's disk.
- A flight recorder per sandbox: commands run (exec and MCP), egress requests from the gateway's access log (host, allowed or denied, bytes), file changes in shared folders, and resource samples. It exports as JSON or Markdown.
- Live egress requests: a denied host raises a notification and an in-page card, "The sandbox tried to reach pypi.org", with Allow Once, Always for This Sandbox and Deny. The gateway reloads its list without a restart.
- Sandboxes from a `devcontainer.json` (image or Dockerfile; features are unsupported this round, and the UI says so).
- MCP sandbox tools gain `expose_port` and `get_flight_record`. CLI `quayside sandbox ...`.
- Tests: unit; live with gVisor (installed by a `live.yml` step on CI's Linux runners only; local live tests use the runtimes the engines already have); flows; DOM. Performance: the recorder costs under 2% CPU; the access log is read in 250 ms batches.
- Docs: `sandboxes.md`. Shots `sandbox-presets`, `sandbox-flight-recorder`, `sandbox-egress-request`. CHANGELOG.
