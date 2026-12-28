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

## As built

- The backend is a module, `src-tauri/src/engine/proxy/`: `engines.rs` (each engine's row, Apply and its scripts), `containers.rs` (what new containers get), `commands.rs`, and `live.rs`.
- Docker Engine in a WSL distro: the drop-in reads the variables from `/etc/quayside/proxy.env`, which only root can read, since it holds the proxy's sign-in. The distro needs systemd; without it the row is Not supported and says how to turn it on. Fedora distros use `update-ca-trust`. `proxies` in `/etc/docker/daemon.json` wins over the drop-in, so the row is read-only then. Restarting dockerd stops running containers, so Apply offers Apply Only, and the row then offers the restart.
- Podman machine: certificates go in as `quayside-<fingerprint>.crt`, then Podman's API service restarts with `systemctl try-restart`, which keeps containers running. Podman on Linux gets Quayside's own bundle as `SSL_CERT_FILE`, since its trust store needs root.
- WSL Containers has no proxy setting: `.wslconfig` doesn't reach its session VM and `wslc settings` has no proxy key ([microsoft/WSL#40981](https://github.com/microsoft/WSL/issues/40981)), so it's Not supported. Apple's `container` pulls with the Mac's own proxy and keychain, so it's read-only. Docker Desktop always reports its forwarder (`http.docker.internal:3128`), so its row can't tell whether it matches.
- New containers: the bundle's folder, `container-certificates/` in the data folder, is mounted at `/etc/ssl/quayside`, because WSL Containers mounts folders but not single files, and Quayside keeps the bundle current for containers made earlier. Containers never get the proxy sign-in. `NO_PROXY` adds the engines' names for this computer and an app's own services. A proxy on loopback reaches containers as `host.docker.internal` (`host.containers.internal` on Podman). Docker API creates get the same in each engine's handler in `dockerapi/` (`wsl.rs`, `podman.rs`, `wslc.rs`, `apple/`). An engine on another computer gets the proxy without the bundle.
- Pulls are recorded for the insight, and the MCP server has `get_proxy_status` in the `network` toolset.
- Live tests: every engine runs the env and bundle check and HTTPS through a CONNECT proxy running in the engine. The scripts Apply runs are run as root in Ubuntu 24.04 and Fedora 43 containers with a stand-in `systemctl`, covering both trust-store tools. A pull through the applied proxy runs on Podman on Linux, the one engine Quayside configures that CI or the test PC has; Docker Engine in a WSL distro is covered by those script checks and unit tests.
