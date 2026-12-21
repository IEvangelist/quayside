# Engine compatibility matrix

Evidence gathered on Windows 10.0.26300 (x64) with WSL 3.1.0.0 and kernel 6.18.64.2-1:

- WSL Containers (`wslc`) 3.1.0.0.
- Docker Engine 29.10.2 from Docker's apt repository, in an Ubuntu 24.04 WSL distro under systemd. Quayside reaches it with `wsl -d Ubuntu-24.04 --exec docker`.
- Podman 5.8.11 for Windows with a rootful WSL machine (Fedora 44, Podman 5.8.11).

Every cell marked **Yes** passed the shared live suite in `src-tauri/src/live.rs` on that engine; see [Running the live suite](#running-the-live-suite). WSL Containers 3.1.0.0 passed all 33 of its live tests on 2026-12-20. Until then the test PC's name had an em dash, which made the Microsoft Defender for Endpoint plug-in for WSL stop WSL Containers ([microsoft/WSL#42539](https://github.com/microsoft/WSL/issues/42539)); Quayside's **Rename This PC…** fixed that. The WSL Containers cells still marked **Built** change the PC (installing or updating WSL, moving data to another drive) or need a second engine, so the suite skips them unless asked.

Legend: **Yes**: verified on a real engine. **Built**: implemented and covered by unit tests, but not yet run on hardware. **No**: the engine can't do it, and Quayside disables it with a reason. **Not yet**: planned and not built.

| Workflow | WSL Containers | Docker Engine | Podman | Evidence |
|---|---|---|---|---|
| Detect engine, version and readiness | Yes | Yes | Yes | `wslc version`, `wslc info --format json`; `docker version --format {{json .}}`; `podman --version`, `podman machine list --format json`, `podman info --format json` |
| Start a stopped engine or create its machine | Not needed (on demand) | Yes (its WSL distro) | Yes | Podman: `machine start`, or `machine init --now --rootful`. Docker Engine: Quayside remembers the distro it was found in, shows it as stopped, and Start runs `systemctl start docker` (or `service docker start`) there as root. Run only from a user action |
| Install the engine from Quayside | Built (`wsl --install --no-distribution`) | Built | Built | Docker Engine: Docker's apt or dnf repository inside a WSL distro (Ubuntu is installed first when there's none). Podman: the release's Windows installer, checked against its `shasums` |
| Update the engine from Quayside | Built (`wsl --update`) | Yes | Yes | Docker Engine: `apt-get install --only-upgrade` (or `dnf upgrade`) in its distro, then a service restart. Podman: 5.8.10 -> 5.8.11 with the release's installer; see [Versions and updates](#versions-and-updates) |
| Installed and released versions, with update advice | Yes | Yes | Yes | CLI and server versions from each engine's JSON; releases from GitHub, cached for a day |
| List containers with state, health, ports and Compose labels | Yes | Yes | Yes | `lifecycle`, `labels_and_health` |
| Start, stop, restart, kill, remove | Yes | Yes | Yes | `lifecycle` |
| Pause and resume | No | Yes | Yes | `wslc pause` -> "Unrecognized command"; the UI disables Pause with the reason |
| Follow logs with timestamps | Yes | Yes | Yes | `logs --follow --timestamps --tail N`; stdout and stderr are merged by timestamp |
| Live CPU, memory, network and PIDs | Yes (snapshot, ~1 s per call) | Yes | Yes (rootful machine) | A rootless Podman machine on WSL has no cgroup controllers, so memory and PIDs read 0; see [Podman machines](#podman-machines) |
| Memory and CPU limits | Yes | Yes | Yes (rootful machine) | On a rootless machine any memory limit fails to start the container; Quayside reads the controllers from `podman info` and disables the limit fields with the reason |
| Inspect containers, images, volumes and networks | Yes | Yes | Yes | `wslc inspect --type <t>`; `podman <t> inspect` |
| Event stream (create, start, die, stop and so on) | Yes | Yes | Yes | `events`; reconnects with backoff |
| Health transitions | Polled | Polled | Polled | Quayside polls every 2 s while anything is starting, and every 15 s otherwise |
| Image pull with live per-layer bytes | Yes (through ConPTY) | Yes (through ConPTY) | Yes (through ConPTY) | Piped output is block-buffered until exit, so pulls run in a pseudo-console |
| Image list, remove, prune | Yes | Yes | Yes |  |
| Volume list, create, remove, prune | Yes | Yes | Yes | Named volumes persist across container restarts |
| Network list, create (internal), remove, prune | Yes | Yes | Yes | `bridge`, `host` and `none` are built in; Podman's is `podman` |
| Publish ports to `localhost` and `127.0.0.1` | Yes | Yes | Yes | Reached from Windows over HTTP |
| Bind mounts from Windows paths | Yes | Yes | Yes | Docker Engine in WSL gets `/mnt/<drive>/...`; Podman translates `C:\...` itself |
| Container DNS | Yes | Yes | Yes | `nslookup github.com` from a container |
| Health checks | Yes | Yes | Yes | `--health-cmd` reported as starting, then healthy |
| `exec -d` returns immediately | No (blocks) | Yes | Yes | `exec_detached`: `wslc exec -d` 3.1.0.0 still didn't return within 15 s, so Quayside doesn't rely on it |
| Interactive exec terminal | Yes | Yes | Yes | `exec -it <id> sh -c 'bash or sh'` in a pseudo-console; typed input, terminal size and exit codes checked |
| Browse container files | Yes | Yes | Yes | `exec` runs a POSIX `stat` listing; images without `sh` show an explanation |
| Download and upload files and folders | Yes | Yes | Yes | `cp` both ways, and a tar on stdin with `cp -`; folder downloads need a trailing separator on WSLc |
| Delete container files | Yes | Yes | Yes | `exec rm -rf -- <path>`, confirmed by name; `/` is refused |
| Edit ports, env, volumes, command and limits | Yes (recreate) | Yes (recreate) | Yes (recreate) | Stop, remove, then `run` with the same name; on failure the previous spec is recreated. Data in a named volume survives, and rollback restores the old container |
| Change restart policy in place | No (recreate) | Yes (`update --restart`) | Yes (`update --restart`, Podman 5.1 and later) | `wslc` has no `update` or `rename`. Older Podman machines are detected from `podman info` and recreate instead |
| Image details: config, OCI labels, layers | Yes (layer digests) | Yes (build steps via `history`) | Yes (build steps via `history`) | `wslc` has no `image history`; the Layers tab reads build steps from the image config once its files are read |
| Browse the files in a local image's layers (no container) | Yes | Yes | Yes | `save <image>` streamed from stdout (Podman: `save --format oci-archive`), indexed as it streams. Computed layer digests match the config's `diff_ids` on node:22-alpine and python:3.12-slim on every engine. Layer compression differs: WSL Containers saves uncompressed layers named by their `diff_id`; Docker Engine 29 (containerd image store, the default since 29.0) saves the registry's gzip blobs, and Podman's OCI formats compress layers unless given `--uncompressed`, so the Docker and Podman runs above already read compressed layers. A unit test covers gzip and zstd layers in a saved image, and a compressed blob is recognized when the image is read again. Re-checked read-only on WSL Containers 3.1.0 (node:22-alpine, python:3.12-slim, redis:8-alpine, nginx:1.29-alpine, postgres:17-alpine): uncompressed, digests match; no Docker Engine or Podman was installed for this pass |
| File history across layers | Yes | Yes | Yes | Read from the cached layer indexes, the same on every engine. Checked on WSL Containers' redis:8-alpine, whose fourth layer whites out `/usr/lib/libz.so.1.3.2` from the base |
| Open in Dive or Dredge | Dive | Dive; Dredge when Docker runs on Windows | Dive | Optional. Dive reads an archive from the engine's own `save` (`--source docker-archive`), so it never pulls; Dredge reads Docker Engine images with `docker://<image ID>` when Docker runs on this PC (not inside a WSL distro), and registry images on every engine. Both TUIs checked under Quayside's pseudo-console (Dive 0.13.1 on a WSL Containers archive, Dredge 8.0.0 on a registry image) |
| Browse the files in a registry image without pulling it | Yes | Yes | Yes | Registry API, the same for every engine: tag -> index -> platform manifest -> config, then one layer blob at a time when opened, each checked against its digest. Verified on Docker Hub, GHCR and MCR anonymously; private images use sign-ins from Docker's config, its credential helpers, or the GitHub CLI for ghcr.io |
| Compare two images, local or from a registry | Yes | Yes | Yes | Both images' layers are read the same way as browsing their files (`save`, or the registry API), then compared on Quayside's own layer index, so the comparison is the same on every engine. Run settings come from the image config, or `inspect` for images read before Quayside kept them. Verified on WSL Containers with node:22-alpine vs python:3.12-slim and postgres:17-alpine, and with node:22-alpine vs node:22-slim from Docker Hub |
| Registry sign-in and sign-out | Yes | Yes | Yes | `registry login --password-stdin` (WSLc) or `login --password-stdin`. For GitHub, Azure, AWS and Google registries the token comes from `gh auth token`, `az acr login --expose-token`, `aws ecr get-login-password` or `gcloud auth print-access-token` on the host. A rejected token is recognized from the registry's own HTTP status, not the engine's wording. Quayside remembers servers, never secrets |
| Tag and push with live progress | Yes | Yes | Yes | Pushing to a local `registry:2`. Podman gets `--tls-verify=false` for registries on this computer, which Docker allows on its own; Docker Hub pushes without a namespace are caught before they fail |
| Save, load and import image archives | Yes | Yes | Yes | `save --output`, `load --input`, `import <file> [name]` run as cancellable jobs |
| Docker-compatible API and Docker context | Yes (through Quayside) | Yes (native, and through Quayside) | Yes (machine pipe, and through Quayside) | Quayside's endpoint, `\\.\pipe\quayside-docker` and Windows' default `docker_engine` pipe when it's free, reaches the selected engine's own daemon; see [Docker API](#docker-api). `dockerapi::live::live_docker_cli_and_compose_on_wslc` runs the docker CLI 29.10.2, Buildx 0.39.1 and Compose 5.8.1 against it on WSL Containers. Settings also shows Podman's own `DOCKER_HOST` (`npipe:////./pipe/podman-machine-default`) |
| Build images with step progress | Yes (ConPTY) | Yes (BuildKit plain) | Yes | Success, cached steps and a failing `RUN`; one parser handles all three output formats |
| Disk usage and targeted cleanup | Yes (computed; shows the virtual disk) | Yes (`system df`) | Yes (`system df`) | WSLc has no `system df`: Quayside sums image sizes and `ps --size` writable layers; volume sizes aren't reported |
| Volume browse, export, import, clone, used by | Yes | Yes | Yes | A short-lived helper (`busybox`/`alpine` already present, else `busybox:1.37`) mounts the volume; no helper is left behind. Podman lists images as `docker.io/library/...`, so references are compared in one spelling |
| Network details, connect and disconnect | Yes | Yes | Yes | Members come from container inspect on every engine; the alias flag is `--network-alias` on WSLc and `--alias` elsewhere |
| Trace a request (DNS, shared network, listening, TCP, HTTP, DNS over UDP) | Yes | Yes | Yes | A `busybox` helper joins the source with `--network container:<id>`; see [Network diagnostics](#network-diagnostics) |
| Network findings (localhost references, port mismatches and conflicts, internal networks, duplicate aliases, nginx, Caddy and Traefik proxies) | Yes | Yes | Yes | From container, network and image inspect; nginx configs and Caddyfiles read with `exec head`, like file previews; Traefik from container labels. Also run against compose files before they start |
| Image search in Pull (Docker Hub, Quay, Microsoft) and tags for any registry | Yes | Yes | Yes | Registry APIs, the same for every engine: Hub search, Quay v1 search, MCR catalog (cached, matched locally); tags via Hub/Quay/MCR APIs or OCI `tags/list` with an anonymous token (GHCR, ECR, others). GHCR has no search API, so `ghcr.io/<owner>/` lists that owner's packages through GitHub's REST API with the GitHub CLI's token (needs `read:packages`; Quayside stores no token) |
| Diagnostics: call log, latency, health checks, log files | Yes | Yes | Yes | Every engine command, stream and registry request is timed and recorded with secrets masked; daily JSONL files in Quayside's log folder, last 7 days kept |
| Tray icon, close to tray, start at sign-in | Yes | Yes | Yes | Tauri tray with engine status and quick actions; autostart through the OS (Windows Run key, macOS launch agent, Linux autostart entry) launching to the tray; verified on Windows |
| Troubleshooting: diagnostics bundle, clear logs, reset Quayside | Yes | Yes | Yes | Zip with versions, engine detection, health checks, calls and log files, secrets masked; reset touches only Quayside's own settings |
| Watch and rebuild (Compose `develop.watch`: sync, sync+restart, sync+exec, restart, rebuild) | Yes | Yes | Yes | Changes copied as one tar through `cp - <id>:/`, deletions with `exec rm -rf --`, restarts with `restart`, rebuilds through the build history then recreated like Apply Changes; see [Watch and rebuild](#watch-and-rebuild) |
| Compose apps: up, apply changes, stop, start, restart, down | Yes | Yes | Yes | Quayside runs Compose files with each engine's own commands and Compose's labels; the storefront fixture in `src-tauri/tests/fixtures` comes up healthy and answers through nginx from Windows |
| Compose override files, `include`, `extends`, profiles, secrets, configs, replicas, `pull_policy`, lifecycle hooks, `extra_hosts` | Yes, except `privileged`, `init`, `read_only`, `security_opt`, `sysctls` and `devices` | Yes | Yes | `compose_options`: `compose.override.yaml` is merged, a profile's service starts once the profile is on, a secret file and a config's `content:` are readable at their targets, a `post_start` hook runs, `extra_hosts` resolve and `scale: 2` gives two containers, then one after scaling down. Secrets and configs are copied in as one tar with `cp -` between `create` and `start`, because WSL Containers mounts a single bind-mounted file as a folder. WSL Containers has no flags for the options it lacks, so Quayside refuses those services with the reason, and preflight flags them first |
| Changes made with the engine's own CLI show up in Quayside | Yes | Yes | Yes | `outside_cli`: a volume, a network and a container made with the unmodified CLI appear in Quayside's lists, its event stream reports the start, and removing them with the CLI clears them from the lists |
| Apps started with the Compose CLI, and the reverse | Yes (`docker compose` 5.8.1 through Quayside's Docker API) | Yes (`docker compose` 5.8) | Yes (`podman compose` with Docker Compose 5.7 as its provider) | `outside_compose`: an app started with `compose up` is listed with its compose file, and Quayside stops, starts and removes it with its networks and volume; an app Quayside starts is one `compose ps` lists and `compose down -v` removes. Both name networks `<project>_<name>` and volumes `<project>_<name>`. On WSL Containers, `dockerapi::live::live_compose_interop_on_wslc` does the same, and checks that containers Compose recreates (`up --force-recreate`, which renames them) keep their names in Quayside |
| Build a target stage with build arguments, sharing the CLI's cache | Yes | Yes | Yes | `build_options_and_outside_cache`: a `--target` build skips later stages and takes `--build-arg`; steps the CLI already built show as cached in Quayside's build. Steps in named stages show their stage (`[base 2/2]` on BuildKit, `[1/2] STEP 2/2` on Podman) |
| Build secrets and target platforms | Secrets: Yes. Platforms: No | Yes | Platforms: Yes. Secrets: No | `build_secrets_and_platform`: a `--secret id=…,type=file,src=…` build reads the file, and the value stays out of the image's other layers and the build record; `--platform linux/arm64` gives an `arm64` image (`RUN` steps for another processor need QEMU). `wslc build` has `--secret` but no `--platform`. Podman 5.8's Windows client fails on any `--secret` (file or env) with a mixed-separator temp path ([podman-container-tools/podman#29223](https://github.com/podman-container-tools/podman/issues/29223)), so Quayside disables secrets there with that reason |
| Move apps, containers, volumes and images to another engine | Built | Yes | Yes | `move_docker_to_podman` and `move_podman_to_docker`: the storefront app with a row in its database, plus a container on a local-only image with its volume, port, environment and restart policy. Images stream from `save` into `load` (WSL Containers loads from a file); volumes stream as a tar between helpers. Podman's `localhost/` image names lose the prefix on other engines |
| Move an engine's data to another folder | Yes | Yes | Yes | `data_moves_and_comes_back` (with `QUAYSIDE_LIVE_MOVE_TO`): the data moves to another drive and back, with the same containers each time. Docker Engine's distro and Podman's machine move with `wsl --manage <distro> --move`; WSL keeps a stopped distro's disk open until its VM shuts down, about a minute after the last distro stops, so the move waits for that and stops early, naming them, when other distros are running. WSL Containers copies its session disks and points `session.storagePath` at them (single-quoted: WSL Containers can't read a double-quoted `"D:\WSLC"`, whose `\W` is a YAML escape, and starts from its default folder instead), and keeps the old ones until the session's `storage.vhdx` in the new folder is open. Moved to `D:\` and back on WSL Containers 3.1.0. A Docker Engine reached through the Windows CLI (Docker Desktop's) can't be moved from Quayside |
| Kubernetes apps: contexts, discovery, roles, status, Warning events, RBAC denials | Yes | Yes | Yes | Independent of the engine: `kubectl` from PATH against the picked context. Mapping pinned by `kube::tests` from `kubectl get -o json` fixtures; `kube::tests::live::live_sample_app_end_to_end` (run by name with `QUAYSIDE_TEST_KUBECTL`, `QUAYSIDE_TEST_KUBECONFIG`, `QUAYSIDE_TEST_CONTEXT`) passed against kwok 0.8.0 (Kubernetes 1.36.1) with `samples/k8s/shop`: roles, claim binding, FailedScheduling, and denials for a service account (`--as`) |
| Kubernetes actions: apply, rollout restart, scale, delete, `auth can-i` | Yes | Yes | Yes | Same live test: apply a folder, restart, scale to 3, 0 and 1, delete the app; `can-i` yes for the admin and no, with the reason, for the restricted account. Both Kubernetes live tests also pass on Quayside's cluster (context `quayside`), with WSL Containers as the engine |
| Kubernetes logs, exec terminal and port-forward | Yes (Quayside's cluster) | Yes | Built | `kube::tests::live::live_logs_terminal_and_port_forward` on kind 0.33.0 (Kubernetes 1.37.0) and k3d 5.9.0 (k3s 1.35.5) on Docker Engine in WSL: `kubectl logs --timestamps` lines with their timestamps, `kubectl exec -it` in the pseudo-console (the shell sees the terminal size and exit code), and `kubectl port-forward --address 127.0.0.1` to a Service answering over HTTP from Windows. It found that the namespace went after `exec … --` and reached the shell instead of kubectl, so terminals only opened in the context's default namespace; fixed. With WSL Containers as the engine, `kube::cluster::tests::live_cluster` reads a pod's logs, runs `kubectl exec` in it and forwards a pod port on Quayside's cluster |
| Local clusters: kind, k3d, minikube | No: they need privileged containers | kind 0.33.0: Yes. k3d 5.9.0: Yes. minikube: not run | kind 0.33.0: not run | Both Kubernetes live tests pass on a kind and a k3d cluster made inside the Docker Engine distro and reached from Windows kubectl through WSL's localhost forwarding. k3d's kubeconfig names its server `0.0.0.0`, which Windows can't reach; `127.0.0.1` works. kind on Podman (`KIND_EXPERIMENTAL_PROVIDER=podman`) stopped when the test PC's system drive ran out of room: the Podman machine's disk couldn't grow and its file system went read-only. kind, k3d and minikube's Docker driver create privileged node containers, which `wslc` has no flag for, so Quayside's Docker API refuses them on WSL Containers; use Quayside's cluster there |
| Quayside's cluster (k3s 1.37.4 in its own WSL distro) | Yes | Yes | Yes | Independent of the engine; Windows only. `kube::cluster::tests::live_cluster` (with `QUAYSIDE_LIVE_CLUSTER_DIR`): downloads Alpine 3.25.1 and k3s, checks their SHA-256, imports `quayside-k3s` on `D:\`, and is Ready about 5 s after k3s starts. It adds the `quayside` context to a kubeconfig, copies `alpine:3.21` from WSL Containers into containerd (`save` piped into `k3s ctr images import -`), runs a pod from it with `imagePullPolicy: Never`, reads its logs, runs `kubectl exec`, forwards its port 8080 to Windows, lists it as an app, stops, and removes the distro and its disk. Ready means the API server answers, the node is Ready and the `default` service account exists; without the last, a pod created right after start was refused. WSL keeps the distro running only while a process holds it, so Quayside holds `k3s server` in its job object and stops the cluster when it quits |
| Kubernetes cluster browser: every kind (custom resources included), YAML, describe, events, edit with a dry-run diff, delete, Helm releases | Yes | Yes | Yes | Independent of the engine. `kube::browse::tests::live_browse` on Quayside's cluster with kubectl 1.37.4: `api-resources -o wide` (verbs now print comma-separated, without brackets), a ConfigMap listed, shown without `managedFields`, changed with `replace --dry-run=server` shown as a diff and then `replace`, a second `replace` at the stale resourceVersion refused, `describe`, a Secret's values hidden (and refused if written back hidden), and k3s's own Helm release decoded from its Secret |
| Extensions | Not yet | Not yet | Not yet | Phase 5 |

## Running the live suite

`src-tauri/src/live.rs` generates each test once per engine, so the same workflow runs on WSL Containers, Docker Engine and Podman. The tests are ignored by default and clean up after themselves; they pull small public images when they're missing.

```powershell
cd src-tauri
cargo test --lib -- --ignored ::docker --test-threads=1   # one engine
cargo test --lib -- --ignored ::podman --test-threads=1
pnpm test:engine                                          # everything, every installed engine
```

An engine that isn't installed is skipped; set `QUAYSIDE_LIVE_STRICT=1` to fail instead. A stopped engine is started, and a Podman without a machine is set up, the same way the app's buttons do it. Each engine publishes its test ports in its own range, so a container left behind by a failed run on one engine can't block another. The engine update jobs (`docker_update_job`, `podman_update_job`) change what's installed, so they run only with `QUAYSIDE_LIVE_UPDATES=1`.

## Platforms

Everything above was verified on Windows. The macOS and Linux builds are previews. Platform differences live behind `cfg(windows)`, `cfg(unix)` and `cfg(target_os = ...)` in `src-tauri/src`, and `src/lib/platform.ts` in the UI.

| Area | macOS | Linux | Evidence |
|---|---|---|---|
| Build, clippy and unit tests | CI only | Yes | Linux: `cargo clippy --all-targets -- -D warnings` and `cargo test` (476 passed) on Ubuntu 24.04 x64. macOS: the CI matrix in `.github/workflows/ci.yml`, not yet run |
| Docker Engine detection | Built | Built | The `docker` CLI's current context, then any other context that answers (`--context`), then a rootless dockerd's `$XDG_RUNTIME_DIR/docker.sock` on Linux. Podman's `docker` stand-in is told apart by its `OsArch` version field. Unit tests only |
| Podman detection | Built (machine, as on Windows) | Built (no machine) | Linux runs `podman info` directly; rootless limits are noted from its cgroup controllers |
| App window and welcome screen | CI only | Yes | A debug build on Ubuntu 24.04 under WSLg opened, rendered the welcome screen with Docker Engine and Podman (not installed there) and the drawn caption buttons. This found and fixed a crash when the locale is POSIX `C` |
| WSL Containers | No | No | Part of Windows; not offered |
| Install, update and move engines, engine resources | No | No | Windows only for now; each says so |
| Terminal and live pull progress (PTY) | Built | Built | `portable-pty` uses a Unix PTY there |
| MCP server | Built | Yes | A `0600` Unix socket in a `0700` folder that must belong to the user (`$XDG_RUNTIME_DIR` or `$TMPDIR`), with the peer's user ID checked on both ends; `mcp::pipe` and `mcp::tests` pass on Linux |
| AI keys and tokens | Built (Keychain) | Built (Secret Service) | The `keyring` crate; the round-trip test is ignored because it writes to the real store |
| Opening copied-out files | Built (TextEdit for anything that could run) | Built (renamed to `.txt`) | Copies lose their execute permission first |
| Window chrome | Built (overlay title bar, native traffic lights) | Built (Quayside's title bar) | `tauri.macos.conf.json`; Linux keeps `decorations: false` with drawn caption buttons |
| Shortcuts | Built (⌘ glyphs; Command or Control both work) | Same as Windows | `src/lib/platform.ts` |
| Tray, start at sign-in, notifications | Built | Built | Tauri's tray (a template icon in the macOS menu bar, whose menu opens on click), autostart (launch agent, XDG autostart) and notification plugins |
| Packaging and updates | Built (universal DMG, unsigned) | Built (AppImage, deb, rpm) | `release.yml` builds each on its own runner; tauri-action adds each platform to `latest.json` |

## Docker Engine in WSL

WSL stops an idle distro a few seconds after its last `wsl.exe` process exits, and that stops dockerd and every container in it, even under systemd. While Docker Engine in WSL is the engine in use, Quayside holds its distro up with a hidden `sleep` that owns a lock in the distro's `/run`; `flock`'s exit code says whether a distro is held, so a second Quayside never doubles it. The hold outlives Quayside, so containers keep running while it restarts or updates. Switching to another engine releases it, and stopping the distro clears it.

Quayside remembers the distro it last found Docker Engine in (`docker-wsl.json` in its settings folder). When that distro is stopped, Docker Engine shows as stopped with a Start button instead of as missing.

## Podman machines

Quayside sets up new Podman machines rootful (`podman machine init --now --rootful`). WSL gives a rootless machine no cgroup controllers, so memory and CPU limits fail and memory isn't reported. An existing rootless machine keeps working; Settings > Engine resources has a Rootful switch, and the Run dialog says why its limit fields are off. Rootful and rootless keep separate images and containers.

## Versions and updates

Settings > Engines shows each engine's CLI version and, where it's separate, the engine's own version (Docker's daemon, Podman's machine), against the newest stable release on GitHub: `microsoft/WSL`, `moby/moby` (`docker-v*` tags, which docker-ce follows) and `podman-container-tools/podman`. Releases are cached for a day.

- An update inside the installed major version is recommended, and Quayside says so once per release.
- A new major version is offered next to its release notes, not recommended.
- A CLI and engine on different versions are pointed out; the older one is the one to update.
- A version newer than the latest stable release (a preview WSL, for example) counts as up to date.

Podman 5.7 and later ship a new MSI that won't install over the older EXE installer. Quayside finds which one installed Podman from Windows' uninstall entries: it updates an EXE install with the EXE while releases still include one, and removes it before running the MSI otherwise. Podman keeps machines, images and containers through that.
## Network diagnostics

Traces run every probe from a short-lived helper (`quayside-helper-trace-*`, `busybox:1.37`, or `alpine` when that's already present) that joins the source container's network namespace, so they work for any image, distroless included. The helper runs `sleep 120` with `--rm` and is removed with `remove --force` (`rm --force` on Docker and Podman) when the trace ends, fails or is cancelled; the sleep and `--rm` clean it up even if Quayside can't. A second one-shot helper joins the target's namespace to list listening sockets. Values reach the probe scripts only as positional arguments (`sh -c '<script>' sh <host> <port>`), never interpolated, and every operand is checked so it can't start with `-`.

Verified on WSL Containers 3.1.0 with the storefront demo:

| Probe | Command (in the source's namespace unless noted) | Result on WSLc |
|---|---|---|
| Join a namespace | `wslc run -d --rm --name quayside-helper-x --network container:storefront-api-1 busybox:1.37 sleep 120` | Works; `run --rm` ≈ 210 ms, `exec` ≈ 105 ms |
| DNS server | `cat /etc/resolv.conf` | `nameserver 127.0.0.11`, `options ndots:0`, plus the host's search domains. On the default `bridge` network: the host's resolver (`192.168.0.1` here), and container names don't resolve |
| Resolve a service | `nslookup db. 127.0.0.11` | `Address: 172.21.0.2`. The trailing dot skips search domains; without it BusyBox tries every one and exits 1. An unknown name returns no records with exit code 0, so Quayside reads the answers rather than the exit code |
| Listening sockets (target's namespace) | `wslc run --rm --network container:<target> busybox:1.37 netstat -tln` | `:::8080` for the API; `127.0.0.1:9000` for a server bound to loopback. The engine's DNS listener (`127.0.0.11:<port>`) is ignored |
| TCP connect | `nc -z -w 4 <ip> <port>` | Exit 0 when open, 1 otherwise, with no message; Quayside tells refused (instant) from timed out (the full wait) by timing it with `/proc/uptime` (10 ms resolution; `date +%N` isn't supported) |
| HTTP | `wget -S --spider -T 8 http://web:80/` | Status line and headers (`HTTP/1.1 200 OK`, `Server: nginx/1.29.8`); errors read `Connection refused`, `download timed out` or `server returned error: HTTP/1.1 404 Not Found`. HTTPS works, but BusyBox doesn't check certificates |
| UDP sockets (target's namespace) | `netstat -uln` | UDP sockets have no `LISTEN` state; every bound one counts, except the engine's DNS listener |
| DNS over UDP | `nslookup -type=a -timeout=3 -retry=2 -port=53 example.com <ip>` | BusyBox prints `Server:` only once a reply arrives, so any answer (an address, `NXDOMAIN`, `REFUSED`) proves the server is reachable. An ICMP port unreachable shows as `read: Connection refused`; silence ends with `;; connection timed out; no servers could be reached`. Not yet run in the live suite |
| `alpine:3.20` as the helper | Same commands | Same results |

Docker Engine behaves the same way: user-defined networks answer container names at `127.0.0.11`, and the default `bridge` network doesn't. Podman answers names with aardvark-dns at each network's gateway (the `nameserver` in the container's `/etc/resolv.conf`), and its default `podman` network has DNS turned off; Quayside reads `dns_enabled` from `podman network inspect` and suggests the gateway as nginx's `resolver`. The same storefront and `quayside-nd-*` traces pass on both, from the fixtures in `src-tauri/tests/fixtures`.

## Watch and rebuild

Measured on WSL Containers 3.1.0 with a `node:22-alpine` container (`cargo test -- --ignored live_wslc_sync live_wslc_compose_watch live_file_events`):

| What | Command | Result on WSLc |
|---|---|---|
| Copy a batch of changes | `wslc cp - <id>:/` with a tar on stdin | ≈30 ms for 1 file, 29 ms for 10, 33 ms for 100 and 54 ms for 1,000 (4 MB). Missing parent folders are created. Works on a stopped container too |
| The alternatives | `wslc exec -i <id> tar -x -C /`; `wslc cp <file> <id>:<path>` | 73–119 ms per batch; 45–73 ms per file, and `cp` to a file path whose name doesn't exist yet fails with `ERROR_PATH_NOT_FOUND`. So every sync is one tar, whatever its size |
| Delete what's gone | `wslc exec <id> rm -rf -- <paths>` | 67–88 ms; up to 200 paths per call |
| Restart after a sync | `wslc restart <id>` | 10.4 s when the process ignores SIGTERM (Node.js or `sleep` as PID 1), because the engine waits its default 10 s; 1.4 s with `-t 1`, and about 0.4 s for a server that handles SIGTERM. Quayside keeps the engine's default, as Compose does, and the event explains a slow stop |
| Rebuild and recreate | build through the history, then remove and `run` | ≈1 s for a small image on a cached base. An image that didn't change keeps its container |
| File modes | | Files `wslc build` copies from a Windows folder are `0777`. Synced files are `0644`, or `0755` when they start with `#!`, owned by root. Folders already in the container keep their owner and mode |
| File events | `notify` 9 (ReadDirectoryChangesW) | A save is a modify; a new folder of files arrives as the folder plus its files; a folder renamed into place is copied whole; a rename away and a delete remove the path. A deleted watched folder reports itself removed, and Quayside watches it again once it's back. One save can be reported twice about a second apart (antivirus or the indexer touching the file); a content fingerprint drops the repeat |

Docker Engine and Podman read the same tar from stdin with `cp -`; `live_sync` and `live_compose_watch` pass on both.

## Docker API

`src-tauri/src/dockerapi/` serves the Docker Engine API on `\\.\pipe\quayside-docker` (a `0600` socket in Quayside's private folder on macOS and Linux) and on `\\.\pipe\docker_engine` when nothing holds it and Docker Desktop isn't installed. Both pipes are open only to the signed-in user, like the MCP pipe. Each client connection gets one connection to the selected engine's daemon: Podman's machine pipe directly, or `docker system dial-stdio` for Docker Engine (through `wsl.exe` when it's in a distro) and for WSL Containers (`wslc system session run docker system dial-stdio`). Two of those processes are kept ready, because starting one through WSL Containers' session takes 0.25 to 2 seconds, and each is replaced before `dockerd`'s five-minute idle limit. Connections are closed by closing stdin, which lets the daemon's side exit too; killing `wslc.exe` outright left `dial-stdio` running in the VM. Upgraded connections (attach, exec, BuildKit's session) are joined byte for byte, and the client's pipe closes when the daemon's output ends, because a named pipe has no half-close.

Measured on WSL Containers 3.1.0, whose session runs Docker Engine 25.0.3 (API 1.44, BuildKit):

| Finding | What Quayside does |
|---|---|
| A container created on the daemon isn't in `wslc list`, and its published port never reaches Windows | `POST /containers/create` runs `wslc create --pull never` with the request translated flag by flag (`dockerapi::translate`). Options WSL Containers can't honor that change the container (privileged, devices, host namespaces, read-only root, sysctls, `VolumesFrom`) are refused with a 400 and the reason; ones it can ignore come back in `Warnings` |
| A start on the daemon leaves WSL Containers believing the container is still created, and `wslc stop` then `wslc start` doesn't recover the port. A stop or kill on the daemon is noticed | Start, stop, restart, kill and remove run `wslc`; pause and update answer 501 with the reason |
| Networks and volumes made on the daemon show in `wslc network list` and `wslc volume list`, but `wslc create` says they don't exist | Create, remove and network prune run `wslc`. Volume prune stays on the daemon, whose default (anonymous volumes only) `wslc volume prune` may not share |
| The daemon publishes ports to a port in the VM (`HostPort` 20002) and mounts folders from `/mnt/{guid}`; the Windows port and path are in the `com.microsoft.wsl.container.metadata` label | Container lists and inspects are rewritten from the label, so `docker port`, `docker ps` and Testcontainers see `127.0.0.1:18990` |
| `-v /var/run/docker.sock:…` through `wslc` is read as a path on this PC (`D:\var\run\docker.sock`, created as an empty folder) | A path in the VM becomes a WSL Containers volume with the path bind-mounted onto its `_data` folder inside the VM (the daemon mounts volumes recursively). A file or socket is mounted beside its target and reached through a symlink put in place with `PUT /containers/{id}/archive`. Folders and regular files are bound read-only, so removing the volume can't delete anything in the VM; connecting to a socket doesn't need a writable mount. The mounts are checked again on every start, since they go when the VM restarts |
| `host.docker.internal` doesn't resolve in containers. With mirrored networking, the last address of the VM's `loopback0` subnet (169.254.73.254 here) reaches this PC, including services bound only to 127.0.0.1 | After each start through the Docker API or Quayside itself, Quayside adds `host.docker.internal`, and `ExtraHosts` (Compose's `extra_hosts`) kept in a label (`host-gateway` included), to the container's hosts file from the VM. Without `loopback0` (NAT), the default route's gateway is used. A container restarted by its restart policy, rather than through Quayside, doesn't get them again |
| A rename on the daemon works, but `wslc list` keeps the first name. Compose renames every container it recreates | Quayside's list reads current names with `wslc inspect` for containers renamed through the API and ones still showing Compose's `<12 hex>_<name>` temporary name |
| Docker CLI 29 sends `EndpointsConfig: {"default": {}}` when no network is given | Read as the default network |

## WSL Containers SDK

`Microsoft.WSL.Containers` 3.1.0 on NuGet ships `wslcsdk.dll` for x64 and ARM64 with a C header. It manages app-owned sessions (create, start and stop containers, pull with callbacks, process I/O), but it doesn't list containers, volumes, logs, stats or events in the CLI's user session. Quayside therefore uses the CLI's JSON output for the user's session, and reserves the SDK for setup (`WslcGetMissingComponents`, `WslcInstallWithDependencies`).

