---
title: Settings
description: Each Settings section in order, covering version details, registries, image updates, Quayside updates, appearance, engine resources, startup, notifications, logs, backup and Labs.
share: Themes, engine limits, sign-ins and log retention
---

Settings holds Quayside's preferences and the facts about your install. Open it from **Settings** in the sidebar, press <kbd>Ctrl</kbd> <kbd>,</kbd>, or type "Open Settings" in the command palette. The list on the left sorts the sections into groups: About, General, Appearance, Engines, Images and storage, Networking, Developer tools, Organization and Labs. Selecting a group shows its sections. The chevron beside a group lists its sections without opening it, and selecting one of them opens the group at that section. As you scroll or follow a link, the list marks the section you're on and scrolls itself to keep that section and its group in view. Changes apply as you make them, and once anything in a section differs from the default, a button such as **Reset Appearance** appears beside its title.

Windows containers, Resource saver, Linux machines, Local domains and Alert rules have sections once their feature is on in [Labs](/docs/labs). Until then, the list leaves them out, and a link to one of them opens Labs at that feature's switch.

When your organization manages Quayside, a setting it locks shows a lock and "Set by your organization", its control is unavailable, and **Reset** leaves it alone. See [Managed settings](/docs/managed-settings).

Press <kbd>Ctrl</kbd> <kbd>F</kbd> to search labels, hints and related words, such as "cpu" or "token". A search looks through every group, and the list shows only the groups and sections that match.

::shot settings-about | Settings open on About, with the version, system details and links to report a bug or open Diagnostics

## About

About shows the Quayside version with **Release Notes** and **View on GitHub**, and under **System**, the engine, platform, WebView2 and Tauri versions, with **Copy**. **Report a bug** opens a GitHub issue with those details filled in, and **Diagnostics** opens [Diagnostics](/docs/diagnostics). After Quayside updates itself, **Update history** lists each version change, linked to its release notes.

When your organization manages Quayside, About starts with **Managed by your organization**. **View Policy** lists each key the organization set, with its value and where it's set.

## Organization

Organization shows what your organization's policy does beyond settings, and has the tools IT uses to deploy one:

| Row | What it shows |
|---|---|
| Registries | The registries the policy allows, each list with where it's set, and **Check an image**, which says as you type whether Quayside may pull an image here and why not. See [Allowed registries](/docs/managed-settings#allowed-registries) |
| Signed images | The signers the policy trusts, the cosign that checks them and the images checked lately. See [Signed images](/docs/managed-settings#signed-images) |
| Organization reporting | Where reports go and when, **Send Now**, **Preview Next Report**, and each report Quayside sent with its body exactly as it went. It's a Labs feature; while it's off, the row has **Turn On in Labs**, or says why it can't run. See [Organization reporting](/docs/managed-settings#organization-reporting) |
| Offline bundles | **Create Offline Bundle…** and **Install from Offline Bundle…**, and what the last bundle installed. See [Offline bundles](/docs/offline) |
| Templates for IT | **Export Templates…** writes the Group Policy templates, a macOS profile, a Linux policy file and the MSI's properties. See [Templates for IT](/docs/managed-settings#templates-for-it) |

Without a policy, Organization says so, and offline bundles and the templates still work.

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

### Mirrors

A mirror is a registry that serves another registry's images, such as `mirror.gcr.io`, Google's copy of popular Docker Hub images, or a pull-through project in your company's Harbor, Artifactory or Nexus. Reads from a mirror don't count against Docker Hub's pull limits, and a mirror on your network answers sooner.

Under **Mirrors**, each registry lists its mirrors in the order Quayside tries them. Docker Hub is always there, and **Mirror Another Registry…** adds another registry, such as `ghcr.io`. Type an address in **Add a mirror for Docker Hub** and press **Add**, or **Test** it first. An address with a path, such as `https://harbor.contoso.com/dockerhub-proxy`, holds the registry's images under that path, as Harbor and Artifactory projects do. The arrow buttons move a mirror up or down the list, and the trash button removes it.

::shot settings-mirrors | Mirrors for Docker Hub and GitHub Container Registry with their lamps and what Quayside's reads found, then each engine's row

Quayside's own registry reads use the mirrors as soon as you add them: [Explore](/docs/explore)'s tags, manifests and signatures, and the files of an image you haven't pulled, come from each mirror in order, then from the registry itself. A mirror that doesn't have an image passes the read on. One that can't be reached is skipped for 10 minutes, so a mirror that's down costs one failed connection, and its row says until when.

Each mirror's lamp says how it answered: **Reachable**, **Plain HTTP** for a mirror without TLS, **Warning**, **Can't connect** or **Not working**. Under it, the row counts the reads it served for Quayside. Quayside checks the lamps when Settings opens and keeps them for 10 minutes. Nothing checks in the background.

**Test** connects to the mirror, checks that it answers the registry API at `/v2/`, then asks it for a small image the registry has, such as `library/alpine:latest` for Docker Hub. When the mirror's certificate comes from an authority this computer doesn't trust, **Add This Certificate** adds it to [Network settings](/docs/network-settings) and tests again. When the mirror asks for a sign-in, **Sign In to** its host opens the sign-in for it.

::shot settings-mirrors-test | A test of a Harbor mirror of Docker Hub: it connects, answers the registry API and has library/alpine:latest

### Mirrors in engines

An engine pulls with its own settings, so `docker pull` and `podman pull` use a mirror once the engine has it. Under **Mirrors in engines**, each engine has a row with the same lamps as [Engines](/docs/network-settings#engines) in Network settings, and **Apply…** where Quayside runs the engine. **Apply…** shows each file it writes, with the change to it, and each command it runs, before anything changes.

::shot settings-mirrors-apply | Apply for Docker Engine in a WSL distro: the change to daemon.json, then the reload

| Engine | What Apply does |
|---|---|
| Docker Engine in a WSL distro | Sets `registry-mirrors` in `/etc/docker/daemon.json` and keeps the rest of the file. `dockerd --validate` checks the file first, and the one it replaces stays in `/etc/quayside/daemon.json.before-mirrors`. Then `systemctl reload docker`, or a SIGHUP without systemd, has dockerd read it again. Running containers keep running |
| A Podman machine | Writes `/etc/containers/registries.conf.d/quayside-mirrors.conf` through `podman machine ssh`, then restarts Podman's API service in the machine. Containers keep running |
| Podman on Linux | Writes `~/.config/containers/registries.conf.d/quayside-mirrors.conf`, which the next pull reads |
| Docker Desktop, Colima, Docker Engine on Linux and other Docker hosts | Nothing. The row shows the `registry-mirrors` setting with **Copy**, and where it goes, such as Docker Desktop's **Settings** > **Docker Engine** |
| WSL Containers | Nothing. Its `settings.yaml` has no mirror setting, so it pulls from each registry directly |
| Apple's containers | Nothing. The `container` tool has a default registry and no mirrors |

Docker Engine takes mirrors for Docker Hub only, at a registry's root, so it leaves out a mirror with a path and the mirrors of other registries; its row says which. Podman takes mirrors for any registry, paths included. A mirror at an `http://` address has no TLS: Podman's file marks it `insecure`, and Docker Engine talks plain HTTP to it.

Your organization can set the mirrors and lock them. A locked registry shows "Set by your organization", and its mirrors can be tested but not changed. See [Managed settings](/docs/managed-settings).

From a terminal, [`quayside mirrors`](/docs/command-line) lists each registry's mirrors with their lamps, the reads each served since Quayside started, and the engine in use's row. `--refresh` checks the lamps again. `quayside mirrors test` runs **Test** on every saved mirror, one after another, and exits with code 1 when one fails; `quayside mirrors test <address>` tests a mirror before you save it, for Docker Hub unless `--registry` names another. Adding, ordering and applying mirrors stay in Settings, where you see each change first.

::engines Registry mirrors

## Images

Images comes after Registries. Its settings are about the images on your engines, not Quayside itself.

::shot settings-images | Settings open on Images, with automatic checks off, when the last check ran, and Quayside's copy of cosign

| Setting | What it does |
|---|---|
| Check for image updates | **Off** (default) checks only when you ask. **Daily** or **Weekly** checks every tagged image while the window is idle, as a job in [Activity](/docs/activity), and tells you about updates it hadn't seen before. Off sends no requests |
| Last check | When the last check of the active engine's images ran and how many tags can be updated. **Check Images** checks every tagged image now |
| Signature checks | The Updates tab checks who signed an image with cosign, the Sigstore project's tool. **Get cosign** downloads a pinned release (3.1.7) from its GitHub release into Quayside's tools folder and checks it against the published SHA-256; **Remove** deletes Quayside's copy. A cosign on your `PATH` is used when Quayside has none of its own |

See [Check for updates](/docs/images#check-for-updates) and the [Updates tab](/docs/image-details#updates). An organization can set and lock automatic checks with the `imageUpdateChecks` key; see [Managed settings](/docs/managed-settings).

## Builds

| Setting | What it does |
|---|---|
| Suggest images from registries while you type | On (default), the [Dockerfile editor's completion](/docs/dockerfile-editor#completion) asks registries for images, tags and digests that match the name you're typing: Docker Hub, Quay, Microsoft Artifact Registry, GitHub and the registries your engine signed in to. Each registry gets only the name, and only when the name is on it. Off, completion suggests the engine's images, Quayside's list of official images and the file's stages, and asks no registry |

An organization can set and lock it with the `imageSuggestions` key; see [Managed settings](/docs/managed-settings).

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
| Language | **System** (default) uses your OS's language when Quayside has it, and English otherwise. **English** keeps it in English. The machine-translated languages and the pseudo-locale are listed after them (see [Language](#language)) |
| Theme | **System** (default) follows your OS, including Windows high contrast. **Light** and **Dark** fix it |
| Palette | Galvanized (default), Harbor, Graphite, Linen, Sage, Dusk, Ink, Mondrian, Midnight or High Contrast, each previewed as a small Quayside window |
| Accent color | The color of primary actions, selection and progress. Pink Ink is the default |
| Accent reach | **Subtle** keeps the accent to controls. **Tinted** (default) washes the title bar, sidebar and status bar with it. **Vivid** also fills the status bar and the current page in the sidebar |
| Text size | 90% to 200% (100% by default), scaling text, spacing and controls together |
| Interface font, Code font, Reading font | Any installed font for the interface, for logs, the terminal and files, and for READMEs |
| Density | **Comfortable** (default) or **Compact**, which fits more rows and hides secondary row details |
| Motion | **System** (default) follows your OS's reduce-motion setting (Animation effects on Windows). **Reduce** turns off transitions and spinners |
| Use the system title bar | Linux only. Your desktop draws the title bar and window buttons, and Quayside's search and tools sit in a bar below it. Off by default |

### Palettes

The Containers page in each palette, in the theme this site is using. Select one to enlarge it, then use the arrow buttons or the Left and Right keys to compare the rest.

::palettes

### Language

Quayside is written in English, and the Language list also has machine-translated languages: Deutsch, Español, Français, 日本語, Português (Brasil) and 中文（简体）. Each is listed in its own name, with its name in your current language and how much of Quayside it covers so far. GitHub Copilot wrote the first translations, Azure AI Translator translates text added after them, and native speakers haven't checked them yet, so anything not translated shows in English. Text that comes from an engine or from Quayside's backend stays in English in every language: an engine's errors, insights, desktop notifications and the confirmations MCP clients ask for. This website is in English too.

::shot settings-language | The Language list: System and English, then Deutsch, Español, Français, 日本語, Português (Brasil) and 中文（简体）, each with its English name and how much of Quayside it covers, and the pseudo-locale for checking layouts

Picking a language changes the window at once, without a restart. Dates, numbers, lists and the labels built into controls (a popover's Dismiss button for screen readers, a table's sort announcements) follow it too. **System** picks the first of your OS's languages that Quayside has. The language button in the title bar shows the current language's short code, such as EN or DE, and opens the same list from any page.

::shot settings-language-german | Settings in German, with Deutsch picked and a note on how much of it is machine-translated

For screen readers, the window says which language it's in once that language has translations. In a translated window, English left in a sentence that carries a link or formatting is marked as English, so a screen reader pronounces it as English; other English text takes the window's language.

**Pseudo-locale** is for checking layouts: text from Quayside's catalog shows accented and about a third longer, in brackets, so you can see where a translation would be cut off. Text that reads plainly isn't in the catalog yet.

An organization can set the language with the `language` setting (see [Managed settings](/docs/managed-settings#settings-a-policy-can-set)). To correct a translation or add a language, see [Localization](https://github.com/IEvangelist/quayside/blob/main/docs/localization.md) in Quayside's repository.

## Engines

Each engine is a row with its lamp, version and next action, such as **Use Docker Engine** to switch to it or **Start** to get it running. The engine you're on says **In use**. Quayside opens with the engine you last used, and asks you if that one isn't ready. Each row shows the installed version with **Install** or **Update** when there's a newer release, and a running engine has **Reset** (see [Reset an engine](/docs/engines#reset-an-engine)). **GPUs** lists this computer's GPUs and what each engine can give containers, with **Check GPU** (see [GPUs](/docs/gpus)). **Move…** brings apps, containers, volumes and images from one engine to another, and **Open Storage** shows where each engine keeps its data, with a way to move it. See [Engines](/docs/engines).

## Remote engines

**Remote engines** lists Docker Engine and Podman on other computers that you added, each with its host, its state and the terminal command that reaches it, such as `docker --context quayside-build-box ps`. **Add Remote Engine…** adds one, **Edit…** changes one and tests it again, **Use** switches to it, and **Remove** forgets it along with the context Quayside made for your terminal. The engine in use can't be changed or removed: switch to another one first. The section also shows the SSH client Quayside found. See [Remote engines](/docs/engines#remote-engines).

::shot settings-remote-engines | Remote engines in Settings: build-box and gpu-lab, each with its terminal command and its buttons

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

On Podman, the sliders start at the machine's current settings. **Use Default** puts a slider back to its default. Docker Engine's resources are set where it runs: in `.wslconfig` for a WSL distro (see [WSL memory](#wsl-memory)), or on the host for a remote engine.

## Save points and volume backups

Quayside takes a [save point](/docs/volumes#save-points) of a volume on its own before Apply Changes, an image update or an agent recreates a container that uses it. This section sets how much room they take:

::shot settings-save-points | Automatic save points on, keeping 3 for each volume, skipping volumes over 1 GB and stopping at 10 GB in all

| Setting | Default |
|---|---|
| Take save points on their own | On |
| Automatic save points to keep for each volume | 3. The ones you take stay until you delete them |
| Skip volumes larger than | 1 GB |
| Room for save points | 10 GB for every save point on an engine. The oldest automatic ones go first, and each volume keeps its newest |

Whatever the settings, Quayside doesn't take a save point that would leave less than 5% of the engine's disk free (at least 2 GB, at most 10 GB). The section also shows how many save points the engine has and their size, every [backup schedule](/docs/volumes#on-a-schedule) with its last run, and the backup passphrases kept in your OS's credential store, each with **Forget**. A passphrase a schedule uses can't be forgotten until the schedule goes or stops encrypting.

## Docker API

**Docker API** (on by default) lets Docker clients use the engine selected in Quayside. The section shows the pipes clients connect to with their `DOCKER_HOST` values, creates and switches to a `quayside` Docker context, and downloads the docker CLI with Compose and Buildx. See [Docker API and CLI](/docs/docker-api).

## Test sessions

**Record test sessions** (on by default) lists each Testcontainers run through the Docker API on the Tests page. With **Keep test containers and stable ports** on in [Labs](/docs/labs), the section also has **Keep containers** and the stable ports you added, with **Add Stable Port…**. **Clear History** forgets the runs that ended. See [Test sessions](/docs/testcontainers).

## WSL distros

On Windows, **WSL distros** lists each WSL distro with a switch that turns Docker on in it, so docker, Docker Compose and Testcontainers there use the engine selected in Quayside. Quayside lists each change before it makes it, **Test** checks a distro from the inside, and turning it off undoes the changes. See [Docker inside WSL distros](/docs/wsl-integration).

## WSL memory

On Windows, **WSL memory** sets in `.wslconfig` how much of this PC's memory WSL may take, and whether it gives memory its file cache holds back to Windows. A change shows as a diff before it's saved and applies once WSL restarts. **Open Storage** shows what WSL holds now. See [WSL memory](/docs/storage#wsl-memory).

## Network

Network chooses how Quayside finds a proxy (**System**, **Manual**, **PAC Script** or **Off**), saves a proxy sign-in, tests the connection to Docker Hub, GitHub Container Registry and Quayside's updates, and adds certificates for a network that inspects HTTPS. The tools Quayside runs, such as `docker` and `kubectl`, get the same settings. See [Network settings](/docs/network-settings).

::shot settings-network | A manual proxy with its sign-in, the connection test and two added certificates

## Local domains

With **Local domains and HTTPS** on in [Labs](/docs/labs), this section sets up names such as `web.shop.localhost` for your containers: a checklist for listening, the certificate authority and trusting it, with **Trust…** and **Check**, then every name and what it opens, the certificate authority with **Copy Certificate** and **Remove…**, and **Show Hosts Lines…** for programs that don't find the names. While the flag is off, the section shows only when a certificate authority made before is still there, with **Remove…**. See [Local domains](/docs/local-domains).

## Kubernetes

Sets up, starts, stops, resets and removes Quayside's own k3s cluster, chooses whether its `quayside` context goes into your kubeconfig and whether it starts with Quayside, and downloads kubectl when it isn't on your PATH. See [Kubernetes apps](/docs/kubernetes#quaysides-cluster).

## Dev containers

A checklist of what [dev containers](/docs/dev-containers) use: the Dev Container CLI that Rebuild runs (with the command that installs it when it's missing), how Rebuild reaches the active engine, and VS Code for **Open in VS Code**. **Check Again** looks again after you install something.

## Sandboxes

How a sandbox's [flight recorder](/docs/sandboxes#flight-recorder) keeps and shows its record:

| Setting | Default | What it does |
|---|---|---|
| **Flight record size** | 4 MB | How large each sandbox's record may grow, from 1 MB to 1,024 MB. When it's full, its oldest events go until half is left. A smaller size trims records that are already larger. |
| **Events on the Flight Recorder tab** | 2,000 | How many of a record's newest events the tab loads and its lanes show, from 500 to 50,000. The exports always have every event. |
| **Playhead step** | 30 seconds | How far <kbd>Shift</kbd> <kbd>←</kbd> and <kbd>Shift</kbd> <kbd>→</kbd> move the playhead when you [scrub through a run](/docs/sandboxes#scrub-through-a-run), from 1 second to an hour. |

An organization can set or lock each one with `flightRecordMb`, `flightEventsShown` and `flightStepSeconds` in [managed settings](/docs/managed-settings#settings-a-policy-can-set).

## Startup

**Start Quayside when you sign in** opens Quayside in the notification area (the menu bar on macOS, the system tray on Linux) when you sign in. In the [Flatpak](/docs/install#flatpak), the switch asks your desktop's Background portal, and your desktop may ask you first. The portal can't tell Quayside later what it did, so the switch shows your desktop's last answer, and after a refusal it's off and says your desktop didn't allow it. On a desktop without the Background portal the switch stays off, and its hint says where to add Quayside to your desktop's startup applications instead. **Keep running when the window closes** (on by default) leaves Quayside in the notification area, watching your containers. **Quit Quayside** is in the icon's menu there.

::shot settings-startup | Startup's switches for starting Quayside at sign-in and keeping it running when the window closes, above Notifications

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

A container's log history is also what a Logs tab's [queries](/docs/container-details#queries) and summary read.

## Alert rules

With **Log alert rules** on in [Labs](/docs/labs), this section lists every [alert rule](/docs/container-details#alert-rules): its name, what it watches (a container, an app, a pod, a dev container or a Kubernetes app), its threshold, its state and when it last fired, with **Open Logs** and a switch to turn it off. **Open Logs** goes to the Logs tab the rule was made on. Rules are made and edited from a Logs tab's **Rules**.

## AI and agents

The AI provider, its model and the MCP server are on the AI page, and **Open AI** goes there. See [AI and agents](/docs/ai).

## Keyboard

Keyboard lists the global shortcuts. See [Keyboard shortcuts](/docs/keyboard-shortcuts).

**Single-key shortcuts** covers the shortcuts that are one key without <kbd>Ctrl</kbd> or <kbd>Alt</kbd>: <kbd>?</kbd> for the shortcuts, <kbd>[</kbd> and <kbd>]</kbd> between a container's files, <kbd>H</kbd> for a path's history in an image's layers, and <kbd>+</kbd>, <kbd>-</kbd>, <kbd>0</kbd> and <kbd>1</kbd> on a graph. It's on unless you turn it off. Off, those keys do nothing, which helps if you use speech input or press keys by accident; <kbd>Ctrl</kbd> <kbd>/</kbd> still shows the shortcuts and <kbd>Alt</kbd> <kbd>H</kbd> a path's history. An organization can set it with `singleKeyShortcuts` in [managed settings](/docs/managed-settings#settings-a-policy-can-set).

::shot settings-keyboard | Keyboard settings: the Single-key shortcuts switch above the list of shortcuts

## Backup

**Copy Settings** puts your settings on the clipboard as JSON. **Import from Clipboard** reads that JSON back and replaces your current settings, keeping the default for any value it doesn't recognize.

::shot settings-backup | Backup, with Copy Settings and Import from Clipboard

## Labs

Labs holds features that change your system, need administrator rights, open a listener or run in the background. Each is off until you turn it on, and says what it changes first. See [Labs](/docs/labs).
