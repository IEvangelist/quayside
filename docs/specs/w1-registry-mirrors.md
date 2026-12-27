# Registry mirrors

Backlog id `w1-registry-mirrors`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | None |
| Depends on | [w0-http-proxy-ca](w0-http-proxy-ca.md), [w0-test-perf-infra](w0-test-perf-infra.md) |
| Touches | engine config, registries |

Why: [rancher-sandbox/rancher-desktop#719](https://github.com/rancher-sandbox/rancher-desktop/issues/719) (25 reactions); Podman Desktop has it.
- Settings > Registries > Mirrors: each upstream (docker.io first; any registry for Podman) maps to an ordered list of mirrors, with Test (`/v2/` reachability, latency, TLS) and a per-engine status of Applied, Needs restart, or Not supported with the reason. Policy can set and lock mirrors.
- Apply:
  - Docker Engine in Quayside's distro: write `registry-mirrors` in `daemon.json` (Docker Hub only) and restart.
  - Other Docker hosts: read-only, with guidance.
  - Podman: write a `registries.conf.d` drop-in (`[[registry]]` with `mirror` entries) and restart the machine.
  - WSL Containers and Apple: check what they allow; otherwise the reason.
- Quayside's own registry reads (Explore, layers, update checks) try mirrors first and fall back to the upstream.
- Tests: config generation, fallback order, a loopback mirror in tests, live on Docker and Podman, flows, DOM. Performance: mirror health cached for 10 minutes. Docs: the registries part of `settings.md`, `explore.md`. Shots `settings-mirrors`. CHANGELOG.
