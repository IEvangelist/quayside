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
[![Linux](https://img.shields.io/badge/Linux-x64%20%C2%B7%20arm64%20%C2%B7%20preview-2a2433?style=flat-square)](https://ievangelist.github.io/quayside/docs/install)
[![OpenSSF Scorecard](https://img.shields.io/ossf-scorecard/github.com/IEvangelist/quayside?style=flat-square&label=openssf%20scorecard)](https://scorecard.dev/viewer/?uri=github.com/IEvangelist/quayside)

### [Download &rarr;](https://github.com/IEvangelist/quayside/releases/latest) &nbsp;·&nbsp; [Microsoft Store &rarr;](https://apps.microsoft.com/detail/9NGZ6NBPP5SG) &nbsp;·&nbsp; [Read the docs &rarr;](https://ievangelist.github.io/quayside/)

</div>

<br>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/containers-dark.png">
  <img src="docs/images/containers-light.png" alt="Quayside's Containers page: the shop Compose app's five containers with their health, images, ports and memory, then two standalone containers, the Aspire dashboard and a stopped scratchpad">
</picture>

## Why Quayside

You want to run a few containers. You don't want a licence conversation, a background VM you didn't ask for, or a dashboard that hides what the engine is actually doing.

Quayside is a small native app (Tauri and Rust under a React UI) that sits on top of the engine you already have. It finds WSL Containers, Docker Engine, Podman or Apple's containers, uses the one that's ready or asks which when several are, and tells you plainly what each one can and can't do. It never switches engines behind your back.

- Native and light: a desktop app with each OS's own window controls, tray and notifications.
- Engine-honest: every feature says whether your engine supports it, and why not when it doesn't. The [compatibility matrix](docs/compatibility.md) marks a workflow verified only once it has passed on a real engine.
- Free and open: MIT licensed, with no account, no telemetry and no seat counting.

## Every engine, on this computer or another

Docker Engine or Podman on another computer, such as a Linux build server, can be the engine too. **Add Remote Engine…** takes a host from your SSH config, tests each step of the connection, and trusts a host only after you've compared its key's fingerprint. **Forward to This Computer** brings a remote container's published port to `localhost` here, and the Ports page lists every published port with what answers at it.

The Engines page shows every engine at once, on this computer and remote: what runs on each, the disk it takes, its CPU and memory, and its last change. **Find on every engine** searches them all for a container or an image, and **Move Here** brings one to the engine in use. Before you switch engines or move an app, Quayside says what won't run on the other engine and how to change it.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/engines-dark.png">
  <img src="docs/images/engines-light.png" alt="The Engines page with five tiles: WSL Containers in use with 6 of 7 containers running, Docker Engine with Move Here beside its apps, Podman stopped, and two remote engines, build-box and gpu-lab, marked REMOTE">
</picture>

## Compose apps, as a picture

Open a `compose.yaml` and Quayside draws it. Services, the networks they share and the order they start in, with live health on every node. Bring the whole app up or down in one click, apply changes, and export the graph as PNG, SVG or Mermaid for your docs.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/app-graph-dark.png">
  <img src="docs/images/app-graph-light.png" alt="A Compose app drawn as a dependency graph: web, api, worker, db and cache with health status and their networks">
</picture>

Running Aspire? Publish your AppHost to Docker Compose from the Deploy page and run it right here.

Dev containers show up as apps too, rebuilt with the Dev Container CLI. With **Parallel stacks** on in Labs, the Compose file in each git worktree runs as a stack of its own, named after its branch and on its own host ports, so two branches run side by side.

## Logs, terminal and files without leaving the app

Logs read themselves. JSON, logfmt, syslog and systemd lines show their level and message, fields open and filter, stack traces fold into the entry they belong to, and `F8` jumps to the next error. Every container also gets a real terminal, a file browser, live CPU, memory and network charts, and readable inspect output. A container whose image has no shell still gets one: Quayside brings BusyBox or netshoot into its processes and network.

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

When a pull or a build can't get out, **Network Doctor** checks the way out through the engine's VM, this computer and your proxy: DNS, proxy settings, TCP, certificate chains, path MTU and routes, with the fix for the check that fails.

A container's Network tab also lists what connects to it and what it connects to, read live from its TCP sockets.

## Know what's in your images

The Layers tab lists every build step with its size, and the files each layer adds, changes and removes, without running the image. Registry images open the same way, one layer at a time.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/layers-dark.png">
  <img src="docs/images/layers-light.png" alt="The Layers tab for shop-api:latest: each Dockerfile step with its layer size, and the files that layer added">
</picture>

Scan any image with **Trivy**, **Grype** and **Syft**. All three are free, open source and run on your machine, so your images never leave it. Trivy and Grype find known vulnerabilities, and Syft lists each image's packages and writes its SBOM. Quayside downloads them for you, then shows severities, what's fixable and which images are actually in use.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/security-dark.png">
  <img src="docs/images/security-light.png" alt="Security page with the Trivy and Grype scanners, Syft for packages and SBOMs, and vulnerability counts for each image">
</picture>

**Check for Updates** asks each image's registry which image its tag names now, without downloading anything. An image's **Updates** tab compares the two before you take the newer one: the download, the packages that change, the vulnerabilities it fixes and brings, the settings that differ and who signed it. **Roll Back** puts the old image and its containers back for seven days after an update.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/updates-dark.png">
  <img src="docs/images/updates-light.png" alt="The Updates tab for postgres:17-alpine: Update available, published 3 days ago, the current and latest digests, a 41.3 MB download, 6 packages changed, 1 critical, 3 high, 4 medium and 1 low vulnerability fixed, 1 medium new, and Trust saying the latest image isn't signed">
</picture>

## Find the cause, with AI when you want it

Quayside notices problems on its own: restart loops, memory that keeps growing, failing health checks, fixable vulnerabilities and space you can get back, each with the evidence and what to do. Set up GitHub Copilot, an OpenAI-compatible endpoint or a model on your PC (Ollama, Foundry Local), and **Diagnose** and **Fix with AI** investigate with Quayside's own tools and propose the fix. Changes wait for your approval, and you can see exactly what was sent. AI stays off until you turn it on.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/ai-dark.png">
  <img src="docs/images/ai-light.png" alt="The AI page, ready with GitHub Copilot: Ask Quayside with suggested questions, then Insights listing what needs attention, each with Explain or Fix with AI">
</picture>

Your own agent can use Quayside too: GitHub Copilot, Claude or any MCP agent reads your containers, apps and findings through Quayside's MCP server, and acts on them only after you allow it in Quayside ([details](docs/ai.md#the-mcp-server)). The server is off until you turn it on, and it's listed in the [MCP Registry](https://registry.modelcontextprotocol.io). With the **MCP gateway** on in Labs, the agent also reaches other publishers' MCP servers through Quayside, which runs each local one in a sandbox of its own, with every tool off, asking you first or allowed.

## Sandboxes for coding agents

**New Sandbox** starts Claude Code, Codex CLI, GitHub Copilot CLI, OpenCode, Gemini CLI or Aider on a kernel of its own, with your project folder and only the hosts its preset needs. Its API key comes from Windows Credential Manager, your Keychain or your keyring, and never goes into an image, a file or a log. The **Flight Recorder** tab keeps every command, tool call, request through the sandbox's gateway and file change, on lanes over time, and exports them as Markdown or JSON. When the agent tries a host that isn't on its list, Quayside asks you while the sandbox keeps running. With **microVM sandboxes** on in Labs, a sandbox on Windows runs in a small VM of its own, so WSL Containers and Docker Desktop get sandboxes too. None of it needs an account.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/sandboxes-dark.png">
  <img src="docs/images/sandboxes-light.png" alt="The Flight Recorder tab of a running Claude Code sandbox: 3 commands with 1 failed, 45 requests with 4 refused and 34 file changes on lanes over three hours, the hosts it reached with pypi.org refused 3 times, and its events, newest first">
</picture>

## Docker clients, Kubernetes and extensions

Quayside serves the Docker API, so the `docker` CLI, Compose, Testcontainers and VS Code's container tools work with whichever engine you've chosen, WSL Containers included. Each Testcontainers run shows up as a test session, with its containers and, from clients that send it, the test's trace.

Kubernetes apps sit beside your Compose apps with the same graph and merged logs. Quayside's own k3s cluster runs on every OS, in containers with k3d on Docker Engine or Podman, or on Windows in a WSL distro of its own. The Kubernetes page browses every kind and Helm release on any context, with YAML you can edit, Describe, events and each pod's CPU and memory. Helm upgrades and rollbacks show the API server's dry-run diff before anything changes, and **Preview for Kubernetes** turns a Compose app into Kubernetes objects, listing each Compose setting whose meaning changes on the way.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/kubernetes-dark.png">
  <img src="docs/images/kubernetes-light.png" alt="The Kubernetes page: kinds grouped as Workloads, Network, Config, Storage, Access, Cluster and Custom resources beside a table of Deployments with their status and ready replicas">
</picture>

Docker Desktop extensions install from Docker Hub's catalog and run inside Quayside, on every engine. With **Quayside extensions** on in Labs, extensions built for Quayside run with only the permissions you allow them.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/extensions-dark.png">
  <img src="docs/images/extensions-light.png" alt="The Disk Usage extension open in Quayside, showing the space images, containers, volumes and the build cache use">
</picture>

## Make it yours

Ten palettes, a set of accents, light and dark, density and motion settings, all in a searchable Settings page. Quayside targets WCAG 2.2 AA in every theme, follows Windows high contrast, respects reduced motion and is built to be used from the keyboard; its [accessibility conformance report](https://ievangelist.github.io/quayside/docs/accessibility-conformance) answers each WCAG 2.2 criterion with the evidence behind it. `Ctrl+K` opens a command palette that reaches every action and every container. The interface also comes in Deutsch, Español, Français, 日本語, Português (Brasil) and 中文（简体）, machine-translated and not yet checked by native speakers.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/appearance-dark.png">
  <img src="docs/images/appearance-light.png" alt="Appearance settings: Language, with Turn On in Labs for the machine-translated languages, then the theme switch and palette previews">
</picture>

## Labs

Features that change your system, need administrator rights, open a listener or run in the background ship off. Each one says what it changes before you turn it on in **Settings** > **Labs**, and an organization can turn any of them on or off for everyone.

- Windows containers beside your Linux engine, on Docker's Windows engine set up as a service of Quayside's own.
- Local domains such as `web.shop.localhost`, over HTTPS from a certificate authority you trust once.
- USB and serial devices for containers, through usbipd-win on Windows.
- Resource saver, which stops an idle engine and starts it again when anything needs it.
- Linux machines: WSL distros, Lima instances, Apple's container machines and Podman machines on one page, with snapshots you can restore.
- Local models from Ollama, Docker Model Runner, LM Studio and other servers on your computer, for your apps and for Quayside's AI.
- The MCP gateway, microVM sandboxes, parallel stacks, a change timeline, log alert rules, energy estimates, Quayside's own extensions, test containers kept for a look inside and organization reporting.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/labs-dark.png">
  <img src="docs/images/labs-light.png" alt="Settings open on Labs: Change timeline, Log alert rules, Resource saver, Keep test containers and stable ports and Energy estimates, each with a PREVIEW chip, a sentence on what it does, What changes, Docs and its switch">
</picture>

## For organizations

Managed settings lock or preset any setting and Labs feature, deployed with Group Policy, Intune, a macOS configuration profile, a file on Linux or the MSI. A policy can limit the registries people pull from and the AI providers they can choose, require signed images, set the proxy, certificates and registry mirrors, and send Quayside's own downloads through an internal mirror. An [offline bundle](https://ievangelist.github.io/quayside/docs/offline) carries Quayside's tools, the scanners and their databases to a computer without internet, and with **Organization reporting** on, each install sends a summary to the organization's own collector. See [Managed settings](https://ievangelist.github.io/quayside/docs/managed-settings).

## And the rest

- Images, volumes and networks: filter, sort, create and clean up, with confirmations that name exactly what you'd lose. A new network can take a subnet, a gateway, IPv6, macvlan or IPvlan.
- Rename a container, duplicate it onto free ports, commit it to an image or export it as a tar, and give it GPUs, with a check that it really sees them.
- Save points restore a volume in place, and backups go to a folder or a registry, encrypted and on a schedule.
- Builds: build from a Dockerfile or folder, watch each step live and keep a history, or run a Bake definition on the BuildKit builder and cache you choose.
- Templates launch the services an app talks to, such as PostgreSQL or the Aspire dashboard, on 127.0.0.1. **Containerize a Folder…** drafts a Dockerfile, a `.dockerignore` and a `compose.yaml` for the app itself.
- Explore: browse and pull from Docker Hub and Microsoft Artifact Registry.
- Storage: see what's using disk, reclaim it and move any engine's data to another drive. On Windows, compact WSL's disks and set how much memory it takes.
- Network settings: proxies and certificates that reach the engine and its new containers, and registry mirrors.
- Podman's pods, Kubernetes YAML, Quadlet units and secrets, each on a page of its own.
- Docker inside your WSL distros, pointed at the engine you picked in Quayside.
- Diagnostics: health checks, a call log of every engine command and a one-click support bundle.
- The `quayside` command checks on Quayside, its engine and your containers from a terminal, with `--json` and exit codes for scripts.
- Updates: Quayside keeps itself current on the Stable or Preview channel, automatically, when you're told, or only when you check.

## Engines

| Engine | Windows | macOS | Linux |
|---|---|---|---|
| WSL Containers | ✅ Verified (3.1.0) | n/a | n/a |
| Docker Engine | ✅ Verified (29.10.2 in a WSL distro); the Windows CLI also works | Preview: Docker contexts (Colima, OrbStack, Lima, remote) | Preview: dockerd, rootful or rootless |
| Podman | ✅ Verified (5.8.11, rootful machine) | Preview: Podman machine | Preview: rootless Podman, no machine |
| Apple Containers | n/a | Preview: Apple's `container` 1.8 on Apple silicon, through Quayside's Docker API | n/a |
| Windows Containers | Labs: Docker's Windows engine as Quayside's own service, verified in CI on Windows Server 2025 | n/a | n/a |

Docker Engine and Podman on another computer connect over SSH from any OS, as [remote engines](https://ievangelist.github.io/quayside/docs/engines#remote-engines). Quayside can install and update each engine from **Settings** > **Engines** on Windows, and says when a new release is out. **Move to Another Engine** brings apps, containers, volumes and images over from Docker Desktop or any other engine.

Quayside runs on Windows, macOS and Linux from one codebase. OS-specific pieces (window chrome, PTY, tray, start on login, credentials, shortcuts) sit behind platform modules, so every OS gets the same UI. Those builds are previews. On Linux, Quayside's live engine tests pass against Docker Engine 28 and rootless Podman 6 on GitHub's Ubuntu runner. On macOS, CI drives Apple's `container` through Quayside's Docker API with the real docker CLI and Compose, up to starting a container, which GitHub's macOS runners can't boot.

## Install

Get Quayside from the [Microsoft Store](https://apps.microsoft.com/detail/9NGZ6NBPP5SG), which installs and updates it with no SmartScreen prompt, or with `winget install 9NGZ6NBPP5SG --source msstore`.

Or grab `Quayside_x.y.z_x64-setup.exe` (or `arm64`) from the [latest release](https://github.com/IEvangelist/quayside/releases/latest). The setup.exe installs per user with no admin prompt; the `.msi` installs per machine for managed deployments. Either one updates itself from then on.

> [!NOTE]
> The installers aren't code-signed yet, so SmartScreen may warn on first run. Choose **More info**, then **Run anyway**. Updates are signed and verified by the app.

Previews for macOS (`Quayside_x.y.z_aarch64.dmg` for Apple silicon and `Quayside_x.y.z_x64.dmg` for Intel, not signed or notarized yet) and Linux (`.AppImage`, `.deb`, `.rpm` and a Flatpak bundle for x64 and Arm64) come with each release; see [Install](https://ievangelist.github.io/quayside/docs/install).

## Build from source

You'll need Node 24+, pnpm 11 (`npm install -g pnpm`, or `corepack enable` on Node 24; later Node releases don't ship corepack), a stable Rust toolchain and the [Tauri prerequisites](https://tauri.app/start/prerequisites/) for your OS.

```powershell
pnpm install
pnpm tauri dev             # the app, with hot reload
pnpm demo:dev              # the UI in your browser on mocked data, no engine needed
pnpm test                  # frontend unit tests
pnpm test:engine           # Rust tests, plus the live suite on every installed engine
```

[docs/testing.md](docs/testing.md) covers every test layer, the flows through the demo and the performance budgets.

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
| `src-tauri/src/engine/remote/`, `overview/`, `portability/` | Remote engines over SSH, the Engines page's reads of every engine, and the checks behind Portability |
| `src-tauri/src/sandbox/`, `gateway/` | Sandboxes, their flight recorder and microVMs, and the MCP gateway |
| `src-tauri/src/features.rs`, `org/` | Labs flags, and managed settings with the policy templates written from them |
| `src-tauri/src/cli/` | The `quayside` command line |
| `src/lib/` | API bindings, engine context, queries, activity and notifications, preferences, shortcuts |
| `src/pages/`, `src/components/` | Screens and UI built on React Aria Components |
| `src/styles/` | Design tokens and styles |
| `demo/` | The browser demo: the real UI on fixtures, used for docs screenshots, the flows and the accessibility audit |
| `e2e/flows/` | Journeys through the demo, one file per backlog item |
| `website/` | The docs site; pages are Markdown in `website/content/` |
| `docs/specs/` | A spec for each item in the strategic backlog |

</details>

## Learn more

- [The Quayside website](https://ievangelist.github.io/quayside/): docs for every page of the app, with screenshots
- [Contributors](https://ievangelist.github.io/quayside/contributors): community profiles and AI credits
- [DESIGN.md](DESIGN.md): the visual system, tokens and UX rules
- [PRODUCT.md](PRODUCT.md): who it's for and the principles behind it
- [docs/compatibility.md](docs/compatibility.md): what each engine supports
- [docs/performance.md](docs/performance.md): what Quayside costs while it starts and sits idle, measured on release builds
- [docs/testing.md](docs/testing.md): the test layers, the flows and the budgets
- [docs/accessibility.md](docs/accessibility.md): the accessibility audit and its results
- [docs/localization.md](docs/localization.md): the message catalog and the languages
- [docs/releasing.md](docs/releasing.md): cutting a release, update channels and signing
- [docs/website.md](docs/website.md): working on the website and its screenshots
- [docs/backlog.md](docs/backlog.md): what's next, and the strategic backlog with a spec for each item
- [CHANGELOG.md](CHANGELOG.md): release notes

## License

[MIT](LICENSE) © 2026-Present David Pine
