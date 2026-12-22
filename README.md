<div align="center">

<img src="public/logo.svg" width="96" height="96" alt="Quayside logo">

# Quayside

**/ˈkiː.saɪd/ &nbsp;·&nbsp; "key-side"**

Where your containers come ashore. A fast, good-looking desktop app for running containers on<br>
**WSL Containers**, **Docker Engine**, **Podman** or **Apple's containers**, with no Docker Desktop required.

[![Latest release](https://img.shields.io/github/v/release/IEvangelist/quayside?style=flat-square&color=ff4fa3&label=release)](https://github.com/IEvangelist/quayside/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/IEvangelist/quayside/total?style=flat-square&color=55e6e6&label=downloads)](https://github.com/IEvangelist/quayside/releases)
[![License: MIT](https://img.shields.io/badge/license-MIT-2a2433?style=flat-square)](LICENSE)
[![Windows](https://img.shields.io/badge/Windows-x64%20%C2%B7%20arm64-2a2433?style=flat-square)](https://github.com/IEvangelist/quayside/releases/latest)
[![macOS](https://img.shields.io/badge/macOS-preview-2a2433?style=flat-square)](https://ievangelist.github.io/quayside/docs/install)
[![Linux](https://img.shields.io/badge/Linux-x64%20%C2%B7%20preview-2a2433?style=flat-square)](https://ievangelist.github.io/quayside/docs/install)
[![OpenSSF Scorecard](https://img.shields.io/ossf-scorecard/github.com/IEvangelist/quayside?style=flat-square&label=openssf%20scorecard)](https://scorecard.dev/viewer/?uri=github.com/IEvangelist/quayside)

### [Download &rarr;](https://github.com/IEvangelist/quayside/releases/latest) &nbsp;·&nbsp; [Read the docs &rarr;](https://ievangelist.github.io/quayside/)

</div>

<br>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/containers-dark.png">
  <img src="docs/images/containers-light.png" alt="Quayside showing a Compose app's five containers with health, ports, CPU and memory, plus a standalone Aspire dashboard container">
</picture>

## Why Quayside

You want to run a few containers. You don't want a licence conversation, a background VM you didn't ask for, or a dashboard that hides what the engine is actually doing.

Quayside is a small native app (Tauri and Rust under a React UI) that sits on top of the engine you already have. It finds WSL Containers, Docker Engine or Podman, picks the one that's ready, and tells you plainly what each one can and can't do. It never switches engines behind your back.

- **Native and light.** A real desktop app with each OS's own window controls, tray and notifications, not a web page in a wrapper.
- **Engine-honest.** Every feature says whether your engine supports it, and why not when it doesn't. The [compatibility matrix](docs/compatibility.md) is verified, not guessed.
- **Free, open and yours.** MIT licensed, no account, no telemetry, no seat counting.

## Compose apps, as a picture

Open a `compose.yaml` and Quayside draws it. Services, the networks they share and the order they start in, with live health on every node. Bring the whole app up or down in one click, apply changes, and export the graph as PNG, SVG or Mermaid for your docs.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/app-graph-dark.png">
  <img src="docs/images/app-graph-light.png" alt="A Compose app drawn as a dependency graph: web, api, worker, db and cache with health status and their networks">
</picture>

Running Aspire? Publish your AppHost to Docker Compose from the Deploy page and run it right here.

## Logs, terminal and files without leaving the app

Logs read themselves. JSON, logfmt, syslog and systemd lines show their level and message, fields open and filter, stack traces fold into the entry they belong to, and `F8` jumps to the next error. Every container also gets a real terminal, a file browser, live CPU, memory and network charts, and readable inspect output.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/logs-dark.png">
  <img src="docs/images/logs-light.png" alt="Structured logs for shop-api-1 with level filters and counts, and an expanded error showing its fields and stack trace">
</picture>

## See how everything connects

The network map shows which containers share which networks, and flags the ones that bridge two.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/networks-dark.png">
  <img src="docs/images/networks-light.png" alt="Network map linking the frontend and backend networks to the containers attached to each">
</picture>

When your api can't reach the database, **Trace a Request** checks from inside the source's network: the name, the network they share, whether the target listens, the connection and the HTTP response. The step that fails says what's wrong and how to fix it.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/trace-dark.png">
  <img src="docs/images/trace-light.png" alt="Trace a Request showing that web reaches api on port 3000: a probe, the name lookup, a shared network, the listening port, the connection and an HTTP 200">
</picture>

## Know what's in your images

The Layers tab lists every build step with its size, and the files each layer adds, changes and removes, without running the image. Registry images open the same way, one layer at a time.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/layers-dark.png">
  <img src="docs/images/layers-light.png" alt="The Layers tab for shop-api:latest: each Dockerfile step with its layer size, and the files that layer added">
</picture>

Scan any image with **Trivy** or **Grype**. Both are free, open source and run on your machine, so your images never leave it. Quayside downloads the scanner for you, then shows severities, what's fixable and which images are actually in use. **Syft** lists each image's packages and writes its SBOM.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/security-dark.png">
  <img src="docs/images/security-light.png" alt="Security page with the Trivy and Grype scanners, Syft for packages and SBOMs, and vulnerability counts for each image">
</picture>

## Find the cause, with AI when you want it

Quayside notices problems on its own: restart loops, memory that keeps growing, failing health checks, fixable vulnerabilities and space you can get back, each with the evidence and what to do. Set up GitHub Copilot, an OpenAI-compatible endpoint or a model on your PC (Ollama, Foundry Local), and **Diagnose** and **Fix with AI** investigate with Quayside's own tools and propose the fix. Changes wait for your approval, and you can see exactly what was sent. AI stays off until you turn it on.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/ai-dark.png">
  <img src="docs/images/ai-light.png" alt="The AI page, ready with GitHub Copilot: Ask Quayside with suggested questions, then Insights listing what needs attention, each with Explain or Fix with AI">
</picture>

## Docker clients, Kubernetes and extensions

Quayside serves the Docker API, so the `docker` CLI, Compose, Testcontainers and VS Code's container tools work with whichever engine you've chosen, WSL Containers included.

Kubernetes apps sit beside your Compose apps with the same graph and merged logs. On Windows, Settings › Kubernetes runs a single-node k3s cluster for you, and the Kubernetes page browses every kind and Helm release on any context, with YAML you can edit, Describe and events.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/kubernetes-dark.png">
  <img src="docs/images/kubernetes-light.png" alt="The Kubernetes page: kinds grouped as Workloads, Network, Config, Storage, Access, Cluster and Custom resources beside a table of Deployments with their status and ready replicas">
</picture>

Docker Desktop extensions install from Docker Hub's catalog and run inside Quayside, on every engine.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/extensions-dark.png">
  <img src="docs/images/extensions-light.png" alt="The Disk Usage extension open in Quayside, showing the space images, containers, volumes and the build cache use">
</picture>

## Make it yours

Ten palettes, a set of accents, light and dark, density and motion settings, all in a searchable Settings page. Quayside meets WCAG 2.2 AA in every theme, follows Windows high contrast, respects reduced motion and works entirely from the keyboard. `Ctrl+K` opens a command palette that reaches every action and every container.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/appearance-dark.png">
  <img src="docs/images/appearance-light.png" alt="Appearance settings with theme switch and palette previews">
</picture>

## And the rest

- **Images, volumes and networks:** filter, sort, create and clean up, with confirmations that name exactly what you'd lose.
- **Builds:** build from a Dockerfile or folder, watch each step live, and keep a history.
- **Explore:** browse and pull from Docker Hub and Microsoft Artifact Registry.
- **Storage:** see what's using disk, reclaim it, and move any engine's data to another drive.
- **Diagnostics:** health checks, a call log of every engine command and a one-click support bundle.
- **MCP server:** let GitHub Copilot, Claude or any MCP agent read your containers, apps and findings, and act on them only after you allow it in Quayside. Off until you turn it on ([details](docs/ai.md#the-mcp-server)).
- **Updates:** Quayside keeps itself current on the Stable or Preview channel, automatically, when you're told, or only when you check.

## Engines

| Engine | Windows | macOS | Linux |
|---|---|---|---|
| WSL Containers | ✅ Verified (3.1.0) | n/a | n/a |
| Docker Engine | ✅ Verified (29.10.2 in a WSL distro); the Windows CLI also works | Preview: Docker contexts (Colima, OrbStack, Lima, remote) | Preview: dockerd, rootful or rootless |
| Podman | ✅ Verified (5.8.11, rootful machine) | Preview: Podman machine | Preview: rootless Podman, no machine |
| Apple Containers | n/a | Preview: Apple's `container` 1.8 on Apple silicon, through Quayside's Docker API | n/a |

Quayside can install and update each engine from Settings › Engines on Windows, and says when a new release is out. **Move to Another Engine** brings apps, containers, volumes and images over from Docker Desktop or any other engine.

Quayside runs on Windows, macOS and Linux from one codebase. OS-specific pieces (window chrome, PTY, tray, start on login, credentials, shortcuts) sit behind platform modules, so every OS gets the same UI. Those builds are previews. On Linux, Quayside's live engine tests pass against Docker Engine 28 and rootless Podman 6 on GitHub's Ubuntu runner. On macOS, CI drives Apple's `container` through Quayside's Docker API with the real docker CLI and Compose, up to starting a container, which GitHub's macOS runners can't boot.

## Install

Grab `Quayside_x.y.z_x64-setup.exe` (or `arm64`) from the [latest release](https://github.com/IEvangelist/quayside/releases/latest). The setup.exe installs per user with no admin prompt; the `.msi` installs per machine for managed deployments. Either one updates itself from then on.

> [!NOTE]
> The installers aren't code-signed yet, so SmartScreen may warn on first run. Choose **More info**, then **Run anyway**. Updates are signed and verified by the app.

Previews for macOS (`Quayside_x.y.z_aarch64.dmg` for Apple silicon and `Quayside_x.y.z_x64.dmg` for Intel, not signed or notarized yet) and Linux (`.AppImage`, `.deb` and `.rpm` for x64 and Arm64) come with each release; see [Install](https://ievangelist.github.io/quayside/docs/install).

## Build from source

You'll need Node 24+, pnpm 11 (`npm install -g pnpm`, or `corepack enable` on Node 24; later Node releases don't ship corepack), a stable Rust toolchain and the [Tauri prerequisites](https://tauri.app/start/prerequisites/) for your OS.

```powershell
pnpm install
pnpm tauri dev             # the app, with hot reload
pnpm test                  # frontend unit tests
pnpm test:engine           # Rust tests, plus the live suite on every installed engine
```

To check accessibility and visuals against the running app, set `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9333` before `pnpm tauri dev`, then:

```powershell
pnpm a11y                                 # axe across every route and theme
pnpm a11y:demo                            # the same on the demo (pnpm demo:dev first), no engine needed
node e2e/review.mjs screens r1            # screenshots: wide, narrow, dark, high contrast
```

<details>
<summary><b>Where things live</b></summary>

| Path | What |
|---|---|
| `src-tauri/src/engine/` | Engine adapters (`wslc.rs`, `docker.rs`, `podman.rs`), parsers, models, hidden process runner. A new engine is an `EngineKind` in `model.rs` and a `Backend` branch in `mod.rs`; the live suite in `live.rs` runs against every engine |
| `src-tauri/src/dockerapi/` | The Docker Engine API endpoint Docker clients connect to, relayed to the active engine |
| `src-tauri/src/mcp/` | The MCP server: the `quayside mcp` relay, the per-user pipe, the tool catalog and confirmations ([docs/ai.md](docs/ai.md#the-mcp-server)) |
| `src-tauri/src/ai/`, `insights/` | AI assists and the deterministic insights behind them |
| `src-tauri/src/kube/` | Kubernetes apps through kubectl, the cluster browser, and Quayside's own k3s cluster (`cluster.rs`) |
| `src-tauri/src/layers/`, `sbom.rs`, `security.rs` | Image layer browsing, packages (Syft) and vulnerability scans |
| `src-tauri/src/netdiag/`, `watch/`, `extensions/` | Network traces, Compose watch, Docker Desktop extensions |
| `src-tauri/src/pty.rs`, `streams.rs` | ConPTY streaming, cancellable streaming and the reconnecting event watcher |
| `src-tauri/src/state.rs`, `commands.rs` | Engine selection, request scoping and typed Tauri commands |
| `src/lib/` | API bindings, engine context, queries, activity and notifications, preferences, shortcuts |
| `src/pages/`, `src/components/` | Screens and UI built on React Aria Components |
| `src/styles/` | Design tokens and styles |
| `demo/` | The browser demo: the real UI on fixtures, used for docs screenshots and the accessibility audit |
| `website/` | The docs site; pages are Markdown in `website/content/` |

</details>

## Learn more

- [The Quayside website](https://ievangelist.github.io/quayside/): docs for every page of the app, with screenshots
- [Contributors](https://ievangelist.github.io/quayside/contributors): community profiles and AI credits
- [DESIGN.md](DESIGN.md): the visual system, tokens and UX rules
- [PRODUCT.md](PRODUCT.md): who it's for and the principles behind it
- [docs/compatibility.md](docs/compatibility.md): what each engine supports
- [docs/releasing.md](docs/releasing.md): cutting a release, update channels and signing
- [docs/website.md](docs/website.md): working on the website and its screenshots
- [docs/backlog.md](docs/backlog.md): what's next
- [CHANGELOG.md](CHANGELOG.md): release notes

## Code signing policy

Free code signing provided by [SignPath.io](https://about.signpath.io), certificate by [SignPath Foundation](https://signpath.org). Windows installers will carry this signature once SignPath Foundation approves the project.

- Committers and reviewers: [David Pine](https://github.com/IEvangelist)
- Approvers: [David Pine](https://github.com/IEvangelist)

Privacy: this program will not transfer any information to other networked systems unless specifically requested by the user or the person installing or operating it. See the [privacy policy](https://ievangelist.github.io/quayside/docs/privacy) for what Quayside keeps and every service it contacts.

## License

[MIT](LICENSE) © 2026-Present David Pine
