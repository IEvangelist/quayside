# Proxies and certificates inside engines and containers

Backlog id `w1-proxy-engines`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | None |
| Depends on | [w0-http-proxy-ca](w0-http-proxy-ca.md), [w0-test-perf-infra](w0-test-perf-infra.md) |
| Touches | engine config, dockerapi, compose-runner |

Why: engines pull through the proxy, and containers make TLS calls of their own. Docker Desktop, Podman Desktop and OrbStack configure both.

Backend (`src-tauri/src/engine/proxy.rs`), applied per engine with a status of Applied, Needs restart, or Not supported with the reason:
- Docker Engine in Quayside's WSL distro: a systemd drop-in, `/etc/systemd/system/docker.service.d/quayside-proxy.conf`, with the proxy variables; added certificates go into `/usr/local/share/ca-certificates/quayside/`, then `update-ca-certificates` runs and dockerd restarts. A Docker Engine Quayside doesn't host (Docker Desktop, contexts, native Linux) is read-only: Quayside shows what's set and where to change it.
- Podman machine: `podman machine ssh` writes `/etc/containers/containers.conf.d/quayside-proxy.conf` and copies certificates into `/etc/pki/ca-trust/source/anchors/`, then runs `update-ca-trust`. Native Linux Podman uses `~/.config/containers/containers.conf.d/`.
- WSL Containers and Apple's `container`: apply what their settings allow (check WSL's `autoProxy` and the `wslc` settings, and Apple's system properties); otherwise Not supported, with the reason.
- New containers, optional "Pass the proxy to new containers": the Run dialog, the Compose runner and container create in `dockerapi/translate.rs` add the proxy variables (upper and lower case) unless the container sets its own, as the Docker CLI's `proxies` setting does.
- New containers, optional "Trust added certificates in new containers": Quayside writes a bundle of the OS store's roots plus the added certificates, mounts it read-only at `/etc/ssl/quayside/ca-bundle.crt`, and sets `SSL_CERT_FILE`, `REQUESTS_CA_BUNDLE`, `CURL_CA_BUNDLE`, `GIT_SSL_CAINFO` and `NODE_EXTRA_CA_CERTS`. Java trust stores aren't covered, and the UI says so.
- An insight for pulls failing with proxy or certificate errors, with the fix.

Frontend: Settings > Network gains Engines and Containers, a row per engine with its lamp and Apply, and the two container switches. The Run dialog notes "Proxy and certificates passed in" when they're on.
Tests: unit (drop-in and `containers.conf` generation, the env merge never overriding explicit values, bundle building); live (env visible through `exec env`, the bundle mounted, a pull through a loopback test proxy) on Docker, Podman and WSL Containers; flows; DOM.
Performance: applying runs once per change; container create adds under 0.2 ms.
Docs: the engines section of `network-settings`; compatibility row "Proxy and certificates in the engine"; troubleshooting. Shots `settings-network-engines`. CHANGELOG.
