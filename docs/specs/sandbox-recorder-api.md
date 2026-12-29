# The flight recorder through the engine's API

Backlog id `sandbox-recorder-api`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | None |
| Depends on | [Sandboxes for coding agents](w3-sandboxes-v2.md) |
| Touches | `sandbox/recorder.rs`, a new reader for the engine's API beside it, `dockerapi/upstream.rs` (read, extend only if needed) |

Why: the flight recorder misses its budget of 2% of one core while a sandbox is busy. `sandbox::live::recorder_cpu` measured 2.42% in a release build on Windows with Docker Desktop at 18 requests a second: 0.81% in Quayside and 1.61% in the `docker` commands the recorder runs, a `logs --follow` on the gateway and a `stats` process for every sample, each sample 0.08 to 0.2 s of CPU. To get closer, sampling moved from every 15 seconds to every 30. On CI's debug build, Docker Engine with gVisor took 2.67% at 60 requests a second and rootless Podman 2.32% at 87. [performance.md](../performance.md#sandboxes) has the numbers.

## Reading the engine's API

Read the gateway's log and the samples over the engine's own Docker API, so following a sandbox starts no process on Docker Desktop or Podman, and one long-lived process at most elsewhere.

- Reach the daemon as the Docker API endpoint does (`dockerapi::upstream::route_for`), with one change for Docker: when the CLI's current context names a named pipe or Unix socket on this computer (Docker Desktop's `npipe:////./pipe/dockerDesktopLinuxEngine`, a Linux `unix:///var/run/docker.sock`), connect to it directly rather than through `docker system dial-stdio`. Never connect through Quayside's own endpoint (`\\.\pipe\docker_engine` or `\\.\pipe\quayside-docker` when Quayside holds it): its hooks would wake, record and screen the recorder's own reads.
- The gateway's log: `GET /containers/{gateway}/logs?follow=1&stdout=1&stderr=1&since=<seconds>` on one connection per running sandbox. Without a TTY the body is multiplexed: an 8-byte header (stream, then a big-endian length) before each frame, and a frame or a line can split across reads. Hand whole lines to the batch handler the recorder has now, unchanged. When the stream ends (the engine or the gateway restarted), reconnect from the last line's time with the rule `follow_args` uses today, so no line is lost or read twice.
- Samples: CPU, memory, processes and network from `GET /containers/{name}/stats`, over a kept connection, worked out from the fields `docker stats` uses (the CPU delta between `cpu_stats` and `precpu_stats`). Measure both ways and keep the cheaper one: `stream=0&one-shot=1` for each sample, or one `stream=1` read once per sample with the documents in between discarded. Podman's compatible API answers both; check the first sample's CPU there.
- Sample every 15 seconds again if the budget holds at that rate. If it doesn't, keep 30 and record why in the As built section.
- Engines: Docker (Desktop, Engine in a WSL distro, Linux and macOS), Podman (its API on the machine's pipe or socket), WSL Containers (the `dial-stdio` route: one long-lived process per stream instead of a process per sample) and remote engines (their forward). Apple: use Quayside's own Apple socket if it answers logs and stats; otherwise keep the command line for Apple and say so in the docs.
- When the API can't be reached (Podman not serving it, a context Quayside can't read), fall back to today's commands for that sandbox, write one line to the log saying why, and try the API again when the sandbox next starts.

## Tests

- Unit: the demultiplexer, with frames split at every byte offset, stderr frames, a TTY stream with no headers, and a partial line held until the rest arrives. The sample parser, from recorded responses of Docker 29 and Podman 6 (one-shot and streaming), with the numbers `docker stats` showed for the same sample. Reconnection, against a stand-in API on 127.0.0.1 (a named pipe on Windows if that's the path under test) that ends the follow mid-line and then serves the rest: every line arrives once, in order. The fallback, with the stand-in refusing connections.
- The recorder's tests pass unchanged.
- Live: `sandbox::live::recorder_cpu`, `end_to_end` and `agent_sandbox` on Docker Desktop and WSL Containers on the test PC (release build for `recorder_cpu`), and on CI with `live.yml` for Docker with gVisor and for rootless Podman. WSL Containers can't run a sandbox, so `end_to_end` and `agent_sandbox` skip there; `recorder_cpu` runs its busy sandbox on WSL Containers' own runtime, which measures the recorder's way to that engine. `busy_core` checks on every engine that a container keeping one core busy reads as about one core, and prints the engine's own stats documents for the fixtures.
- Bench: `sandbox_recorder/demux_10k_frames` beside `handle_10k_access_lines`.

## Performance

| Measure | Budget |
|---|---|
| Following a busy sandbox, every process the recorder starts included | Under 2% of one core at the rate `recorder_cpu` drives, in a release build on Windows with Docker Desktop and with WSL Containers |
| Processes the recorder starts while a sandbox runs | None on Docker Desktop and Podman; one per stream on WSL Containers; none per sample anywhere |
| Demultiplexing 10,000 frames | Under the time `handle_10k_access_lines` takes for the same lines |

The live test keeps the repository's convention and holds the budget only with `QUAYSIDE_LIVE_BUDGETS=1`; the numbers in performance.md show it met.

## Docs

- [performance.md](../performance.md#sandboxes): the Sandboxes rows, with the new numbers and what each engine starts.
- [sandboxes.md](../../website/content/docs/sandboxes.md#flight-recorder) and [docs/sandboxes.md](../sandboxes.md): the sample rate, and how the recorder reads the gateway.
- The As built section of [w3-sandboxes-v2.md](w3-sandboxes-v2.md), and `CHANGELOG.md` under Unreleased.
- Nothing visible changes except the sample rate in the docs, so there are no new screenshots.
