---
title: Settings
description: Each Settings section in order, covering version details, registries, updates, appearance, engine resources, startup, notifications, logs, backup and Labs.
share: Themes, engine limits, sign-ins and log retention
---

Settings holds Quayside's preferences and the facts about your install. Open it from **Settings** in the sidebar, press <kbd>Ctrl</kbd> <kbd>,</kbd>, or type "Open Settings" in the command palette. Selecting a section in the list on the left scrolls to it. Changes apply as you make them, and once anything in a section differs from the default, a button such as **Reset Appearance** appears beside its title.

When your organization manages Quayside, a setting it locks shows a lock and "Set by your organization", its control is unavailable, and **Reset** leaves it alone. See [Managed settings](/docs/managed-settings).

Press <kbd>Ctrl</kbd> <kbd>F</kbd> to search labels, hints and related words, such as "cpu" or "token".

::shot settings-about | Settings open on About, with the version, system details and links to report a bug or open Diagnostics

## About

About shows the Quayside version with **Release Notes** and **View on GitHub**, and under **System**, the engine, platform, WebView2 and Tauri versions, with **Copy**. **Report a bug** opens a GitHub issue with those details filled in, and **Diagnostics** opens [Diagnostics](/docs/diagnostics). After Quayside updates itself, **Update history** lists each version change, linked to its release notes.

When your organization manages Quayside, About starts with **Managed by your organization**. **View Policy** lists each key the organization set, with its value and where it's set.

## Registries

Registries comes right after About, since private images, pushes and private tabs in [Explore](/docs/explore) all need a sign-in. Each registry you're signed in to has **Browse**, which opens its tab in Explore, and **Sign Out**. **Sign In…** starts with a row of providers: Docker Hub, GitHub, Azure, AWS, Google Cloud, Quay and Other. Docker Hub, GitHub and Quay need no host; the others ask for one, such as `myregistry.azurecr.io`. Each engine keeps its own sign-ins, and the engine stores the token. Quayside only remembers which registries you used.

For GitHub, Azure, AWS and Google registries, Quayside asks the provider's CLI for a token from the account it's signed in to, so the dialog has no user name or password to fill in.

For GitHub, **Continue with GitHub** uses the GitHub CLI's sign-in. When the CLI isn't signed in, or its sign-in can't use packages, Quayside starts the CLI's browser sign-in for you: the dialog shows a one-time code, **Copy Code and Open GitHub** opens github.com, and the dialog finishes on its own once you approve. There's no terminal command to run. A `GH_TOKEN` or `GITHUB_TOKEN` variable that can't use packages doesn't get in the way: Quayside falls back to the CLI's own sign-in.

::shot registry-device-code | The one-time code to enter on GitHub, while Quayside waits for approval

The other CLIs need to be signed in first:

| Registry | CLI | Sign the CLI in first with |
|---|---|---|
| `ghcr.io` | GitHub CLI | `gh auth login -s write:packages` (or `gh auth refresh -s write:packages` to add the scope) |
| `*.azurecr.io` | Azure CLI | `az login` |
| `<account>.dkr.ecr.<region>.amazonaws.com`, `public.ecr.aws` | AWS CLI | `aws configure sso` or `aws configure` |
| `*-docker.pkg.dev`, `gcr.io` and `*.gcr.io` | Google Cloud CLI | `gcloud auth login` |

::shot registry-sign-in | Signing in to ghcr.io with your GitHub account

Azure, AWS and Google tokens expire after a few hours, so their rows in Settings have **Sign In Again** to get a fresh one. A GitHub CLI token lasts until you revoke it.

Other registries, and anyone who prefers to paste a token, use **Use an access token instead**. For Docker Hub, GitHub and Quay the dialog links to the page that creates a token.

::shot settings-registries | Sign-ins for ghcr.io, an Azure container registry and Docker Hub

::engines Registry sign-in

## Updates

| Setting | What it does |
|---|---|
| Check for updates | **Check Now** looks for a newer version. When one is available it becomes **Get** plus the version, then **Restart to Update** once downloaded |
| Install updates | **Automatic** (default) downloads in the background and asks before restarting. **Notify Me** only tells you. **Manual** waits for you to check. In the Flatpak it's **New versions**, with **Notify Me** and **Manual** |
| Channel | **Stable** (default) gets features once they've settled. **Preview** gets them as soon as they're built |

See [Updates](/docs/updates).

## Appearance

::shot settings-appearance | Theme choices and palette previews

| Setting | Options |
|---|---|
| Theme | **System** (default) follows your OS, including Windows high contrast. **Light** and **Dark** fix it |
| Palette | Galvanized (default), Harbor, Graphite, Linen, Sage, Dusk, Ink, Mondrian, Midnight or High Contrast, each previewed as a small Quayside window |
| Accent color | The color of primary actions, selection and progress. Pink Ink is the default |
| Accent reach | **Subtle** keeps the accent to controls. **Tinted** (default) washes the title bar, sidebar and status bar with it. **Vivid** also fills the status bar and the current page in the sidebar |
| Text size | 90% to 200% (100% by default), scaling text, spacing and controls together |
| Interface font, Code font, Reading font | Any installed font for the interface, for logs, the terminal and files, and for READMEs |
| Density | **Comfortable** (default) or **Compact**, which fits more rows and hides secondary row details |
| Motion | **System** (default) follows your OS's reduce-motion setting (Animation effects on Windows). **Reduce** turns off transitions and spinners |
| Use the system title bar | Linux only. Your desktop draws the title bar and window buttons, and Quayside's search and tools sit in a bar below it. Off by default |

## Engines

Each engine is a row with its lamp, version and next action, such as **Use Docker Engine** to switch to it or **Start** to get it running. The engine you're on says **In use**. Quayside opens with the engine you last used, and asks you if that one isn't ready. Each row shows the installed version with **Install** or **Update** when there's a newer release, and a running engine has **Reset** (see [Reset an engine](/docs/engines#reset-an-engine)). **Move…** brings apps, containers, volumes and images from one engine to another, and **Open Storage** shows where each engine keeps its data, with a way to move it. See [Engines](/docs/engines).

## Engine resources

Once an engine is in use, this section sets what it may use. Changes apply when the engine restarts: **Save and Restart** applies them now, and **Save** waits.

::shot settings-resources | Resource sliders for WSL Containers and the switch to publish ports to your network

| Setting | Engines | WSL Containers default |
|---|---|---|
| Processors | WSL Containers, Podman | All of this PC's |
| Memory | WSL Containers, Podman | Half of this PC's |
| Disk limit | WSL Containers, Podman | 1 TB |
| Shut down when idle after | WSL Containers | 30 seconds |
| Publish ports to your network | WSL Containers | Off, so published ports only answer on 127.0.0.1 |

On Podman, the sliders start at the machine's current settings. **Use Default** puts a slider back to its default. Docker Engine's resources are set where it runs: in `.wslconfig` for a WSL distro, or on the host for a remote engine.

## Docker API

**Docker API** (on by default) lets Docker clients use the engine selected in Quayside. The section shows the pipes clients connect to with their `DOCKER_HOST` values, creates and switches to a `quayside` Docker context, and downloads the docker CLI with Compose and Buildx. See [Docker API and CLI](/docs/docker-api).

## WSL distros

On Windows, **WSL distros** lists each WSL distro with a switch that turns Docker on in it, so docker, Docker Compose and Testcontainers there use the engine selected in Quayside. Quayside lists each change before it makes it, **Test** checks a distro from the inside, and turning it off undoes the changes. See [Docker inside WSL distros](/docs/wsl-integration).

## Network

Network chooses how Quayside finds a proxy (**System**, **Manual**, **PAC Script** or **Off**), saves a proxy sign-in, tests the connection to Docker Hub, GitHub Container Registry and Quayside's updates, and adds certificates for a network that inspects HTTPS. The tools Quayside runs, such as `docker` and `kubectl`, get the same settings. See [Network settings](/docs/network-settings).

::shot settings-network | A manual proxy with its sign-in, the connection test and two added certificates

## Kubernetes

Sets up, starts, stops, resets and removes Quayside's own k3s cluster, chooses whether its `quayside` context goes into your kubeconfig and whether it starts with Quayside, and downloads kubectl when it isn't on your PATH. See [Kubernetes apps](/docs/kubernetes#quaysides-cluster).

## Startup

**Start Quayside when you sign in** opens Quayside in the notification area (the menu bar on macOS) when you sign in. It isn't available in the [Flatpak](/docs/install#flatpak), where your desktop's startup applications do the same. **Keep running when the window closes** (on by default) leaves Quayside in the notification area, watching your containers. **Quit Quayside** is in the icon's menu there.

::engines Tray icon

## Notifications

**Windows notifications** (named for your OS), **When a job finishes**, **When a job fails** and **When the engine stops responding** are all on by default. See [Activity and notifications](/docs/activity).

## Logs

::shot settings-logs | Log display switches and retention for container logs and Quayside's own logs

| Setting | Default |
|---|---|
| Show timestamps | Off |
| Wrap long lines | On |
| Container log history | 50,000 lines. Presets go up to 250,000, and **Custom** takes 1,000 to 1,000,000. The engine still has the full log |
| Quayside's own logs | 7 days and up to 100 MB of the Diagnostics call log on disk. **Custom** takes 1 to 365 days and 10 to 10,240 MB |

## AI and agents

The AI provider, its model and the MCP server are on the AI page, and **Open AI** goes there. See [AI and agents](/docs/ai).

## Keyboard

Keyboard lists the global shortcuts. See [Keyboard shortcuts](/docs/keyboard-shortcuts).

## Backup

**Copy Settings** puts your settings on the clipboard as JSON. **Import from Clipboard** reads that JSON back and replaces your current settings, keeping the default for any value it doesn't recognize.

## Labs

Labs holds features that change your system, need administrator rights, open a listener or run in the background. Each is off until you turn it on, and says what it changes first. See [Labs](/docs/labs).
