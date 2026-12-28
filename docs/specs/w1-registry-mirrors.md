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

## As built

- The backend is a module, `src-tauri/src/engine/mirrors/`: `mod.rs` (the list in `mirrors.json`, the policy's, and what reads found at each mirror), `engines.rs` (each engine's row, Apply and its scripts), `probe.rs` (health and Test), `commands.rs` and `live.rs`. Engine rows reuse w1-proxy-engines' `ApplyState`, changes and Apply dialog through an `EngineTopic` in `src/lib/engineNetwork.ts`.
- The fallback is in `layers::remote::Registry`, so Explore's tags, manifests, referrers and remote layers get it, and so does any reader that builds a `Registry`, such as w1-image-updates-trust's update checks. Mirrors are tried in order, then the registry. Any answer other than 2xx passes the read on; a connection failure skips that mirror for 10 minutes for every read. A mirror's own sign-in is looked up by its host; the registry's is never sent to it. Catalog listings skip mirrors. Docker Hub's tag list falls back to the registry API through the mirrors when `hub.docker.com` fails.
- A mirror's path is a namespace inside it (`/v2/<path>/<repository>/…`), as Podman and containerd read it, which fits Harbor, Artifactory and Nexus projects. Addresses can't hold a sign-in or a query, and `http://` is allowed: Podman's drop-in marks it `insecure`, and Docker Engine talks plain HTTP to it.
- Docker Engine in a WSL distro reads `registry-mirrors` again on SIGHUP, so Apply reloads it (`systemctl reload docker`, or `kill -HUP` without systemd) rather than restarting it, and containers keep running. `dockerd --validate` checks the new file first; the old one stays in `/etc/quayside/daemon.json.before-mirrors`, and a stamp in `/etc/quayside` tells Quayside's list apart from one set by hand. dockerd started with `--registry-mirror` flags refuses mirrors in the file too, so that row is read-only. Docker Engine takes Docker Hub mirrors at a registry's root only; the others stay with Quayside's reads and Podman, and the row says which.
- A Podman machine gets `/etc/containers/registries.conf.d/quayside-mirrors.conf`, then `systemctl try-restart podman.service` in the machine; Podman on Linux gets `~/.config/containers/registries.conf.d/quayside-mirrors.conf`, which loads after `/etc`'s and wins per prefix.
- WSL Containers 3.1.0's `settings.yaml` has no mirror key, and Apple's `container` has only `[registry] domain`, so both are Not supported. Docker Desktop, Colima and Docker Engine on Linux are read-only, with the `registry-mirrors` setting to paste.
- Policy: `registries.mirrors` as a map locks the registries it names, and others stay the person's own; `{ "value": {...}, "locked": false }` is where Quayside starts until the person saves a list.
- Health is one `/v2/` request per mirror, 4 at a time with a 4-second connect timeout, kept 10 minutes and keyed by the network settings, so a proxy change checks again. Test adds a manifest HEAD for a small image the registry has, from the mirror alone: `library/alpine:latest` for Docker Hub, and known images for `mcr.microsoft.com`, `registry.k8s.io` and `quay.io`.
- The MCP server's `get_proxy_status` includes the mirrors, their health and the active engine's row, rather than a tool of their own: one more tool put the full catalog over `CATALOG_BUDGET` in `mcp/tests.rs`.
- Left out: when a mirror pages the referrers API with a `Link` header that names its own host or namespace, only the first page is read, since `layers::oci::next_page` follows links back to the registry alone.
