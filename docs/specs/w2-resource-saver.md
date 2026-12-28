# Rest idle engines

Backlog id `w2-resource-saver`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | `resource-saver` |
| Depends on | [w0-flags-policy](w0-flags-policy.md), [w0-test-perf-infra](w0-test-perf-infra.md) |
| Touches | engine-core, dockerapi |

Why: Docker's Resource Saver, and its resume failures ([docker/desktop-feedback#142](https://github.com/docker/desktop-feedback/issues/142), 106 reactions).
- Idle means no running containers, no Docker API request in flight (`/events` excepted), no agent or `quayside` call, and no action from the UI for N minutes (10 by default), tracked from the event stream, the proxy, the MCP server, the command line and the UI's calls, with no polling. Reads from the UI don't count, so an open window doesn't keep the engine up. A running job, Watch and Quayside's k3s cluster keep it awake; the last two are switches.
- Resting per engine (`src-tauri/src/saver/engines.rs`): Docker Engine in a WSL distro runs `wsl --terminate`, but only when no other WSL session runs in the distro (it counts WSL's per-session `Relay(<pid>)` processes); otherwise it stays up and Settings says why. A Podman machine runs `podman machine stop` when Quayside knows which machine it uses. WSL Containers: Quayside lets go of its session and WSL Containers' own idle timeout stops it, shown here and set in Engine resources. Apple runs `container system stop`. Docker Desktop, Colima, OrbStack, native Linux engines and remote engines don't rest. Resting lets go of the event stream and the Docker API's ready connections first, since each holds a session.
- Wake on demand: the Docker API proxy holds a request while it starts the engine, up to 30 s, then answers 503 with "Docker Engine didn't wake: <why>". UI reads wait for the engine without waking it, and UI actions wake it first (`src/lib/resourceSaver.ts`). MCP tools that need the engine and `quayside` commands wait up to 60 s, and a scheduled save point 90 s. A toast says "Waking Docker Engine for docker", and the status bar shows Resting with a moon lamp, with a banner over the page.
- Activity notes each rest and wake, with the memory freed and the wake time.
- Settings, with the flag on: idle minutes per engine, and never resting while a Kubernetes cluster or Watch is running, kept in `resource-saver.json` (`{ minutes: { <engine>: n }, awakeForCluster, awakeForWatch }`). Rest Now and Wake Now; `quayside engine rest` and `quayside engine wake`; the MCP `saver` toolset (`get_resource_saver`, `rest_engine`, which asks first).
- Tests: the idle state machine with a fake clock (`saver::tests`); live (`saver::live`: rest, then `docker ps` through the proxy wakes the engine, on WSL Containers, on a WSL distro and a Podman machine of the test's own, and engines that can't rest stay up); flows (`e2e/flows/w2-resource-saver.mjs`); DOM; a resting engine is reached by no page (`src/test/perf/resting.dom.test.tsx`). Performance: waking takes under 5 s for a WSL distro and under 15 s for a Podman machine, recorded in Diagnostics and `docs/performance.md`.
- Docs: `engines.md` (Resource saver); `labs`. Shots `status-resting`, `settings-resource-saver`. CHANGELOG.
