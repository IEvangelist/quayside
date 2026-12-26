# Backlog

Ideas and committed-but-not-started work, grouped by theme. Each item says what it is, why it matters, and where the idea came from. Nothing here is scheduled until it moves into active work.

## Now

In this order. Production hardening and the first performance pass are done (see [performance.md](performance.md)).

1. **Logs that understand themselves:** recognize JSON (pino, Serilog, ECS, slog, .NET, OpenTelemetry), logfmt, syslog, systemd and journald lines; levels, fields, ANSI colors, grouped stack traces; filter by level or field.
2. **Network diagnostics:** trace a request from one container to another (DNS, shared networks, listening address, connect, HTTP) with a plain verdict, and catch the usual mistakes (`localhost` between services, port mismatches, nginx upstreams resolved once at startup).
3. **Apps that configure and connect correctly:** a preflight before `up`, a view of every volume and bind mount, and main, init and sidecar roles. See [app-model.md](app-model.md).
4. **Watch and rebuild:** Compose `develop.watch` (sync, rebuild, sync and restart) on every engine, honoring `.dockerignore`.
5. **Image layers: done.** Browse the files of any image layer, local or remote, without running or pulling it (the first part of image craft, below).
6. **Kubernetes:** a second app provider on the same model, through `kubectl` and a chosen context. The model is designed now; the provider comes after image layers.
7. **AI:** a Quayside MCP server and a few in-app assists, off by default. See [ai.md](ai.md).

## Theme: Image craft (inspect, optimize, compare)

Quayside today leans toward running apps and services: containers, Compose apps, logs, terminals. Peers asked for the other half of the job, which is building images well: seeing exactly what's inside, finding waste, and comparing versions. Three tools set the bar:

- **[Dive](https://github.com/wagoodman/dive)** (Go, terminal UI): walks an image layer by layer, shows each layer's file tree with added, modified and removed files, and scores efficiency (wasted space from files that later layers overwrite or delete). It has a CI mode that fails builds under a threshold.
- **[Dredge](https://github.com/mthalman/dredge)** (.NET, CLI and terminal UI): inspects images in a registry **without pulling them** (or local ones via `docker://`). It covers layers, cumulative files, file history, installed packages, OS release info, wasted space, and tag-to-tag comparisons (semantic, by layer, or in a diff tool). It also handles manifests, tags and OCI referrers, and exports HTML reports.
- **[Registry Explorer](https://oci.dag.dev/)** (web): browses a registry's repositories, tags, indexes and manifests as clickable JSON, lists and reads files inside layers, and follows referrers such as signatures, SBOMs and attestations.

### Inspect (new panel): done
A first-class way to look inside any image, local or remote, without running it. Shipped as the Layers tab on image detail and Browse Files on Explore tags; layers are read natively in Rust (`src-tauri/src/layers/`) and cached by `diff_id`.
- **Layers:** each layer with its size, the instruction that made it (history `created_by`), and its digest.
- **Files:** each layer's own files, or the merged filesystem up to that layer, with added, modified and removed markers, like Dive. File previews reuse the existing file explorer and preview: text, images, hex and markdown. Files can be saved out.
- **Works on images, not just containers:** for local images via the engine's `save`; for remote images straight from the registry API, so nothing is pulled (like Dredge and Registry Explorer).
- **Where it lives:** the Layers tab on image detail, plus Browse Files on Explore's tags.
- **File history:** every layer that added, changed, stored again or removed a path, and how it was removed (`src-tauri/src/layers/history.rs`), from the path's row in the tree.
- File sets are checked against Dredge (`dredge image ls --recursive --long`) on `nginx:1.27-alpine` and `python:3.12-slim`: the same paths, kinds, sizes and link targets, and the same total bytes. Quayside names the layer that last changed a path where Dredge names the layer that added it. Efficiency (below) is checked against Dive. Podman saves with `--uncompressed`, so its layers aren't gzipped for Quayside to unzip; not yet run against a live Podman.

### Efficiency and waste: done (stretch open)
Shipped as the Efficiency tab on image detail and on Explore's Browse Files, an efficiency card on a finished build's page, and the `image_efficiency` agent tool, all from the layer index (`src-tauri/src/layers/efficiency.rs`).
- An efficiency score and wasted bytes per image, computed exactly as Dive's `filetree/efficiency.go` does (it matches Dive 0.13.1 on node:22-alpine and python:3.12-slim, file by file), with the files responsible and the layers they appear in. Files inside folders a later step deleted or emptied, which Dive doesn't count, are listed separately.
- The largest files and folders, and the biggest layers, each opening the Layers tab at that path or layer.
- After a build: an efficiency card on the build result, comparing it to the previous build of the same tag (build records now keep the image ID).
- Suggestions grounded in what was found: package caches left behind (clean them in the same `RUN`), build tools in the final image (a multi-stage build), and build-context files such as `.git`, `node_modules` or tests (a `.dockerignore` entry). Each one lists the files involved.
- Stretch: "tree shaking", meaning files the app never touches at runtime, as in [mint/slim](https://github.com/mintoolkit/mint). This needs runtime tracing, so it's an exploration, not a commitment.

### Dockerfile checks and publish readiness: done
Shipped as the Dockerfile workbench on the Builds page (`/builds/dockerfile`), the Readiness tab on image detail, and the `check_dockerfile` and `get_image_readiness` agent tools, all from `src-tauri/src/craft/`.
- A Dockerfile parser that keeps every instruction's lines (`craft/dockerfile.rs`): parser directives, continuations, heredocs, flags, exec and shell form, stages and `ARG`/`ENV` scope.
- 43 checks across correctness, security, build cache and image size (`craft/rules.rs`), each with why and a fix, about half with a mechanical fix shown as a diff before it's written. `# quayside ignore=<rule>` and Docker's `# check=skip=` turn them off. The build context's `.dockerignore` is matched as Docker matches it (`craft/context.rs`).
- Base image advice (`craft/bases.rs`): smaller images of the same version from a table of well-known families, confirmed and sized from their registries.
- Publish readiness (`craft/readiness.rs`): runtime, secrets, contents, supply chain and platform checks over the image's configuration, history, final filesystem, scan and SBOM.

### Compare: done
Shipped as the Compare page (`/images/compare`), opened from **Compare With…** on image detail and Explore's Browse Files, and **Compare with Previous Build** on a finished build, plus the `compare_images` agent tool, all from the layer index (`src-tauri/src/layers/compare.rs`).
- Two images side by side, each local or straight from a registry, starting with a semantic view: base OS (`os-release`), platform, size, entrypoint, command, user, working folder, stop signal, health check, env, labels, exposed ports and volumes.
- Then a layer diff (shared layers line up by `diff_id`; between them, layers pair up as changed, or are added or removed, each with its step and size), and a file diff of the merged filesystems (whiteouts and opaque folders applied; changed means type, size, content hash, permissions, owner or link target), grouped by folder, that opens a text diff in the built-in viewer or both versions in VS Code.
- Packages added, removed or at another version, from both images' saved Syft lists, paired by type and name (`diff_packages` in `compare.rs`); an image without a list gets **List Packages** right there, and a registry image needs pulling first.

### Registry browsing without pulling: done
Shipped as View Manifest in Explore (`src/pages/ExploreManifest.tsx`, `src-tauri/src/layers/oci.rs`) and the `get_registry_manifest` MCP tool.
- For any reference: the index (platforms), the manifest and the config as highlighted JSON whose digests are links, OCI and Docker v2 alike, each document verified against its digest. A tag resolves to its digest per platform.
- Tags list sizes and dates on every registry, read from the manifest and config for visible rows when the registry's own API doesn't say.
- Referrers from the OCI 1.1 API, the `sha256-<hex>` tag fallback, cosign's tags and BuildKit's attestations, each readable (DSSE statements decoded).
- The referrers API's `Link` pagination is followed. **Still to do:** verifying signatures (cosign, Notation) rather than only listing them (the page says they aren't checked), and a tag-to-tag compare (see Compare).

### Packages and SBOM
- **Shipped** as the Packages tab on image detail (`src-tauri/src/sbom.rs`): Syft, a pinned and checksum-verified download, lists the OS release, OS packages and language packages and writes CycloneDX and SPDX SBOMs, kept per image ID. Grype scans read the saved SBOM instead of the image, with the same findings. Trivy reads a copy of Syft's CycloneDX with its own source-package fields added (`sbom::for_trivy`), which gives the same findings as the image on Debian and Alpine images; Red Hat-based images are still exported for Trivy.
- Packages added, removed or changed between two images are on the Compare page (see Compare). A registry image's packages come from the SBOM its registry holds (BuildKit and Docker Scout attestations, SBOM referrers, cosign `.sbom` tags), read as SPDX or CycloneDX.

### How to build it
- **Native first:** read layers and manifests in Rust, from the engine's image archive or the registry HTTP API (the registry client and auth already exist). The UI then stays fast, accessible and consistent with the rest of Quayside.
- **Optional hand-off: shipped.** "Open in Dive" and "Open in Dredge" in the Layers tab's menu, run in Quayside's terminal, with an optional verified download of a pinned release like the scanners (`src-tauri/src/explorers.rs`). Neither is a dependency.
- **Verify** against Dive and Dredge output on the same images (layer sizes, file sets, waste) before trusting the numbers.

## Distribution and updates

- **Windows distribution: shipped.** NSIS and MSI installers for x64 and ARM64, signed updates, Stable and Preview channels (see docs/releasing.md). Installers aren't Authenticode-signed. SBOMs ship with each release.
- **macOS and Linux distribution: preview.** `release.yml` builds unsigned Apple silicon and Intel DMGs and an x64 AppImage, deb and rpm next to the Windows installers, each in `latest.json`. Still to do: signing and notarizing the DMG (an Apple Developer ID; see docs/releasing.md), Linux Arm64, Flatpak, and checking install, upgrade and uninstall on each OS.
- **Self-update: shipped** for Windows, the macOS app and the Linux AppImage (`.deb` and `.rpm` update by downloading the new package). Automatic, Notify Me or Manual; an update dialog with notes and progress; restarts wait for running jobs; history in About.

## Platform and compatibility

- **macOS and Linux ports: preview** (issue #10; [compatibility.md](compatibility.md#platforms) lists what's verified).
  - Done: `cfg` modules for platform differences; Docker Engine through docker contexts, native and rootless dockerd, rootless Podman without a machine; the MCP Unix socket with its permissions and peer check tested; AI keys in the Keychain or Secret Service; safe opening of copied-out files; the macOS overlay title bar with traffic lights and a template menu bar icon; ⌘ shortcuts and per-OS fonts; a CI matrix on all three OSes. The Linux build passes clippy and the unit tests on Linux.
  - Also done: **Start** for a stopped Colima VM or Docker Desktop, OrbStack or Rancher Desktop app behind the current context on macOS (`engine::docker::Starter`); the slow-bind check counts every macOS host folder as crossing into the VM; **Use the system title bar** on Linux; per-OS wording for the tray, the credential store and example paths.
  - Linux live: the **Live engines** workflow passes all 35 Docker Engine 28.0.4 and all 34 rootless Podman 6.2.1 live tests on Ubuntu 24.04, plus the Kubernetes live tests on kind (Docker and Podman) and minikube.
  - Still to do: the live suite on macOS (none of the macOS start paths has run on a Mac yet; GitHub's macOS runners can't run containers); install, upgrade and uninstall on each OS; installing and updating engines and moving their data outside Windows.
- **CLI, Compose and builds qualification:** test unmodified clients on each supported engine context, and validate Compose, BuildKit and Buildx behavior.
- **Kubernetes and extensions: shipped.** Quayside's own k3s cluster, the cluster browser, and Docker Desktop extensions with a Marketplace (see [compatibility.md](compatibility.md)). kind and k3d pass on Docker Engine; minikube and kind on Podman haven't run yet.
- **Engine testing: done.** Docker Engine (in a WSL distro) and Podman pass the same live suite as WSL Containers (`src-tauri/src/live.rs`); see [compatibility.md](compatibility.md). Still to do: re-run the WSL Containers column with the shared suite, and run the install jobs on a clean PC.

## Theme: Gaps from the Container Desktop comparison

[Container Desktop](https://github.com/qxsch/ContainerDesktop) (qxsch, Windows only, Docker Engine only) has these and Quayside doesn't, as of its 0.13.0 on 2026-12-23. Each one is checked in its source.

- **A data disk with a size limit you can raise: shipped for the WSL-based engines.** Docker Engine in a WSL distro and Quayside's k3s distro can move their data onto `quayside-data.vhdx`, a dynamic ext4 VHDX next to the distro's disk (`src-tauri/src/engine/datadisk.rs`), and new clusters get one at setup. Storage shows how full it is and raises its limit (32 GiB to start, up to 64 TiB, never lowered); a nearly full data disk is an insight. Quayside attaches it with `wsl --mount --vhd --bare` before each start, and dockerd (through a systemd unit it requires) and k3s won't start without it. Live-tested on a copy of this PC's Docker Engine 29 distro (move, raise, restart without the disk) and a fresh k3s cluster (setup, raise, reset, remove). Still to do: Podman machine; moving an existing cluster keeps its state but not its images (Alpine's tools can't copy overlay xattrs); the Move… path with a data disk ran only up to WSL refusing the move while another distro ran.
- **Sandboxes an agent can use:** a Linux microVM per sandbox with its own kernel, networking off by default, host-enforced egress policy, and a scoped MCP grant to one sandbox. Container Desktop's `cdsbx` does this on Windows Hypervisor Platform through OpenVMM. The cross-platform design and its options are in [sandboxes.md](sandboxes.md). **Option 1 and the policy layer: done** (the Sandboxes page, gVisor, Kata, libkrun or Apple VMs from the engine, an egress allowlist through a gateway, read-only folders, a review before the first start, and Hand to Agent with a `sandbox:<id>` scope); see "Built" in sandboxes.md. Still to do: option 2 (an OpenVMM microVM), which is what Windows needs.
- **Site-to-site cloud networking: done.** Shipped as **Cloud networks** on the Deploy page (`src/components/CloudNetworks.tsx`, `src-tauri/src/cloudnet/`), cloud and engine agnostic where Container Desktop's is Azure only. A gateway container on the chosen container network speaks IPsec (IKEv2, strongSwan) to Azure VPN Gateway, AWS Site-to-Site VPN or Google Cloud VPN, or WireGuard to any WireGuard server; every running container on the network gets a route through it from a helper in its network namespace, containers that start later too, and private DNS zones go through the gateway's dnsmasq. Keys stay in the OS credential store and reach the gateway on stdin into a tmpfs. Setup guides for Azure, AWS, Google Cloud and self-hosted WireGuard are in the docs (`website/content/docs/cloud-networks.md`). Live tests (`cloudnet::live`) pass on WSL Containers and Podman for both protocols, against a stand-in cloud; Docker Engine hasn't run them yet, and no real Azure, AWS or Google Cloud gateway has been tried. Apple containers can't share a network namespace, so the page says it isn't available there.
- **A winget listing: ready, waiting on the first submission.** `IEvangelist.Quayside` is install-only: the manifest sets `RequireExplicitUpgrade`, so `winget upgrade --all` leaves updates to the app, as Container Desktop does. `.github/workflows/winget.yml` submits the Latest release by hand, with manifests from `scripts/winget.ps1`. #51 had removed the per-release job because each release waited on a manual review and a PAT secret; the manual workflow means a release never waits on WinGet. Still to do: the `WINGET_TOKEN` secret and the first winget-pkgs review (docs/releasing.md, WinGet).
- **Engine reset: shipped.** Settings > Engines has **Reset** on each running engine with Container Desktop's two levels: **Reset the System…** (WSL Containers' session, Docker Engine's WSL distro, or the Podman machine stops and starts again; data stays) and **Delete Everything…** (every container, image, volume, created network and the build cache, then the system reset). The confirmation counts what goes. Quayside's k3s cluster has both in Settings > Kubernetes. Each engine's system reset is one arm of `system_reset`/`reset_system` in `src-tauri/src/engine/reset.rs`, so replacing a system disk goes there once engine data has its own disk. Not yet: Apple's containers, and a system reset for a Docker Engine Quayside doesn't host.
- **A list of buildx builders: shipped.** The Builds page lists every BuildKit builder from `docker buildx ls` (driver, status, BuildKit version, platforms) with the build cache's size and **Clear Cache**. WSL Containers counts as having BuildKit: its session runs Docker Engine 25, reached with `wslc system session run docker`, so its build cache now shows on Storage and can be cleared too. Podman (Buildah) and Apple's builder say why they have neither. Agents get builders in `get_disk_usage`; a separate tool didn't fit the MCP catalog's byte budget.
