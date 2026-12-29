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

## As built

The flight recorder reads the gateway's log and the sandbox's use through the engine's own Docker API ([sandbox-recorder-api](sandbox-recorder-api.md)), in `sandbox/recorder/api.rs`:

- A recording keeps two connections, one for the log and one for the readings. Docker Engine on this computer is reached at the pipe or socket its CLI's context names, read from Docker's own files (`docker_endpoint`): Docker Desktop's `\\.\pipe\dockerDesktopLinuxEngine`, Linux's `/var/run/docker.sock`. Every other engine is reached the way the Docker API endpoint reaches it (`dockerapi::upstream::route_for`): Podman's pipe or socket, which one `podman info` finds and the recorder keeps until a recording can't use it, `wslc system session run docker system dial-stdio`, `docker system dial-stdio` in a WSL distro, a remote engine's forward, and Quayside's own socket for Apple's containers. A context naming `\\.\pipe\quayside-docker` (or a fallback of it, or Quayside's Unix socket) is refused, and so is a pipe this process serves, which is how `\\.\pipe\docker_engine` reads when Quayside holds it (`GetNamedPipeServerProcessId`).
- The log is `GET /containers/{gateway}/logs?follow=1&stdout=1&stderr=1&since=<s>`. `Demux` takes the 8-byte frame headers apart, holds a frame or a line that a read splits, tells a TTY's raw log from a multiplexed one by the response's type or its first 4 bytes, stops at stream 3 (the engine's own error) and cuts a line at 64 KB. Whole lines go to the batch handler unchanged. When the log ends, the recorder follows it again after 2 seconds from the last request's second, on the same connection when the engine kept it, and drops what's at or before that request's millisecond, as `follow_args` does for the command.
- A reading is `GET /containers/{name}/stats?stream=0&one-shot=1` on the kept connection, every 15 seconds. It took about a third less of Quayside's CPU than one streamed read for each sample with the documents in between dropped on Docker Desktop, and 44% less through WSL Containers, and it has the engine read the container once a sample rather than every second. A one-shot reading has no `precpu_stats`, so the CPU is `docker stats`' formula between it and the reading before, the average since then, and a first reading is followed by another a second later. Without the host's CPU time, the time between readings stands in. Memory leaves out the page cache that can be dropped, as `docker stats` does. The readings are checked against what `docker stats` showed for the very same documents, recorded from Docker 29.10.2 (`tests/fixtures/sandbox-recorder`).
- Where the route can't be found or nothing answers the first request, the recording runs `logs --follow` and `stats` as before, writes one warning to the call log, and tries the API again when the sandbox next starts.
- Apple's containers have no API, and Quayside's answer for them (`dockerapi::apple`) runs Apple's `container` command. A sample there is a `container list` and a `container stats`, where it was a `docker stats`, a `container list` and two `container stats` a second apart. Following the log runs `container logs`, and a `container list` every second to stop once the gateway does, as it did under `docker logs --follow`.
- Sampling went back to every 15 seconds: following a busy sandbox took 0.31 and 0.73% of one core on Docker Desktop 29.10.2, all of it in Quayside, against 2.00 to 2.80% before, and 1.20 and 1.61% on WSL Containers 3.1.0 against 2.36 and 2.76%, in a release build on the test PC while other builds kept its CPU at 100% ([performance.md](../performance.md#sandboxes)).
- WSL Containers can't run a sandbox, so `end_to_end` and `agent_sandbox` skip there, and `recorder_cpu` runs its busy sandbox on WSL Containers' own runtime to measure the recorder's way to that engine.
