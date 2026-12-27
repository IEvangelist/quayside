# Rest idle engines

Backlog id `w2-resource-saver`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | `resource-saver` |
| Depends on | [w0-flags-policy](w0-flags-policy.md), [w0-test-perf-infra](w0-test-perf-infra.md) |
| Touches | engine-core, dockerapi |

Why: Docker's Resource Saver, and its resume failures ([docker/desktop-feedback#142](https://github.com/docker/desktop-feedback/issues/142), 106 reactions).
- Idle means no running containers, no Docker API traffic and no engine work from the UI for N minutes (10 by default), tracked from the event stream and the proxy, with no polling.
- Resting per engine: Docker Engine in Quayside's distro runs `wsl --terminate`; a Podman machine runs `podman machine stop`; WSL Containers has its own idle timeout, shown here too; Apple stops when it's safe; native Linux engines don't rest.
- Wake on demand: the Docker API proxy holds incoming requests while it starts the engine (up to 30 s), and UI actions start it too. A toast says "Waking Docker Engine for docker", and the status bar shows Resting with a moon lamp.
- Activity notes each rest and wake, with the memory freed and the wake time.
- Settings, with the flag on: idle minutes per engine, and never resting while a Kubernetes cluster or Watch is running.
- Tests: the idle state machine with a fake clock; live (rest, then `docker ps` through the proxy wakes the engine); flows; DOM. Performance: waking takes under 5 s for a WSL distro and under 15 s for a Podman machine, recorded in Diagnostics and `docs/performance.md`.
- Docs: `engines.md` (Resource saver); `labs`. Shots `status-resting`, `settings-resource-saver`. CHANGELOG.
