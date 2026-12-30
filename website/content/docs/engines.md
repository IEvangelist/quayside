---
title: Choose an engine
description: How Quayside finds WSL Containers, Docker Engine, Podman and Apple's containers, runs Windows containers beside them, picks the one to open with, starts, sets up, installs and updates them, switches between them, shows them all on one page, and reaches engines on other computers over SSH.
share: One app over WSL Containers, Docker Engine, Podman and Apple's containers
---

Quayside runs Linux containers on an engine you already have: WSL Containers, Docker Engine or Podman, and on a Mac with Apple silicon, Apple's containers. On Windows it can also set up Docker's Windows engine, so [Windows containers](#windows-containers) run beside them. It can also use Docker Engine or Podman on another computer, over SSH. The first time it opens, the welcome screen shows a card for each engine with whether it's ready and the next step for it. After that, the engine switcher at the top of the sidebar names the engine in use and lets you change it, **Settings** > **Engines** lists all of them, and the [Engines page](#every-engine-at-once) shows what each one runs.

::shot welcome | The welcome screen, with a card for each engine and whether it's ready

## The engines

| Engine | What Quayside needs | Status on Windows |
|---|---|---|
| WSL Containers | `wslc` 2.9.3 or later, which comes with WSL | Verified on 3.1.0 |
| Docker Engine | Docker Engine 24 or later, without Docker Desktop | Verified on 29.10.2 in a WSL distro |
| Podman | Podman 5.0 or later and a Podman machine | Verified on 5.8.11 with a rootful machine |
| Windows Containers (Labs) | Windows 10 or 11 Pro, Enterprise or Education, or Windows Server. Quayside sets up Docker's Windows engine 29.10.2 | Verified on Windows Server 2025 in CI |

### WSL Containers

WSL Containers starts on demand, so it never needs a **Start** button. If `wslc` isn't on your PC, **Get WSL Containers** runs `wsl --install --no-distribution`, and **Update** runs `wsl --update`. Windows asks for permission for both.

Restart policies depend on the WSL version. WSL 3.1 supports all of them. WSL 3.0.5 supports only `always`, so Quayside runs `on-failure` and `unless-stopped` containers with `always` instead. Versions before 3.0.5 can't restart containers, so Quayside leaves the policy off. In both cases the app's log, the move results and Docker API warnings say what changed.

### Docker Engine

Quayside first looks for a `docker` CLI on Windows and uses whichever engine it's configured for. If that one isn't ready, it tries the `docker` CLI inside each running WSL distro, skipping Docker Desktop's own distros. It never starts a stopped distro just to look. Once it has found Docker Engine in a distro, it remembers it: when that distro is stopped, Docker Engine shows as **Stopped**, and **Start** starts the distro and the Docker service inside it.

WSL stops an idle distro a few seconds after its last command, which would stop every container in it. While Docker Engine is the engine in use, Quayside keeps its distro running, also while Quayside restarts or updates, and lets it go when you switch engines.

**Get Docker Engine** installs Docker's own packages into a WSL distro as root, from Docker's apt repository (Ubuntu and Debian) or dnf repository (Fedora). It picks only an Ubuntu, Debian or Fedora distro and skips the VMs that Podman and Rancher Desktop keep as distros. A PC without one gets Ubuntu first. The distro's own user is added to the `docker` group.

If WSL fails to install Ubuntu and Ubuntu is still missing, Quayside retries once. If setup still fails, run `wsl --install Ubuntu --no-launch` in PowerShell. Once Ubuntu is installed, try **Get Docker Engine** again.

### Podman

Podman runs Linux containers inside a Podman machine. **Get Podman** downloads the installer from Podman's GitHub release and checks it against the release's published checksums before running it. If you have no machine yet, Podman shows **Setup needed** and its button is **Set Up**, which runs `podman machine init --now --rootful`. If the machine is stopped, the button is **Start**, which runs `podman machine start`. Quayside runs these only when you press the button, and their output appears in [Activity](/docs/activity).

Quayside sets machines up rootful because WSL gives a rootless machine no cgroup controllers: containers can't have memory or CPU limits, and their memory isn't reported. On a rootless machine the Run dialog turns the limit fields off and says why. Turn on **Rootful** in **Settings** > **Engine resources** to switch; rootful and rootless keep separate images and containers. The same panel shows Podman's `DOCKER_HOST` value, so Docker tools can use the Podman machine too.

### macOS and Linux (preview)

The macOS and Linux builds are previews. On Linux, Quayside's live engine tests pass against Docker Engine and rootless Podman on Ubuntu 24.04; the macOS build hasn't run against a live Docker Engine or Podman yet. WSL Containers is part of Windows, so they offer Docker Engine and Podman, and Macs with Apple silicon also offer Apple's containers.

| Engine | macOS | Linux |
|---|---|---|
| Docker Engine | The `docker` CLI and its current context: Colima, OrbStack, Lima, Docker Desktop or a remote host. If that context doesn't answer, Quayside uses another context that does. | `dockerd` through the `docker` CLI, rootful, or rootless through its context or the socket in `$XDG_RUNTIME_DIR` |
| Podman | A Podman machine, set up and started from Quayside as on Windows | Podman itself, rootless, with no machine |

- Quayside doesn't move engines there, or change their CPUs and memory. Use the engine's own settings.
- When `docker` is Podman's stand-in (`podman-docker`), Docker Engine shows as not installed, and Podman is listed as itself.
- On macOS, when the current context belongs to Colima, Docker Desktop, OrbStack or Rancher Desktop and it isn't running, Docker Engine reads as stopped. **Start** runs `colima start` for Colima, or opens the app and waits up to three minutes for its engine to answer.
- On Linux, a socket you may not open (`permission denied`) comes with the fix: join the `docker` group or use rootless Docker.
- Rootless Podman on Linux needs memory and CPU cgroup controllers delegated to it for container limits. Without them, the Run dialog turns the limit fields off and says why.
- Apps opened from the Dock or a desktop launcher get a short `PATH`, so Quayside also looks where Homebrew, Podman's installer, OrbStack and Rancher Desktop put their commands.

Quayside installs and updates engines on macOS and Linux with the package manager it finds:

| Engine | macOS | Linux |
|---|---|---|
| Docker Engine | **Get Docker Engine** runs `brew install colima docker`, then `colima start`, which downloads Colima's VM the first time. **Update** runs `brew upgrade colima docker` and `colima update`, which updates Docker Engine inside the VM. Both need [Homebrew](https://brew.sh). | **Get Docker Engine** installs Docker's own packages from its apt repository (Ubuntu and Debian) or dnf repository (Fedora) and adds you to the `docker` group; sign out and back in to use it without `sudo`. **Update** upgrades those packages. |
| Podman | **Get Podman** runs `brew install podman`. Without Homebrew, on a Mac with Apple silicon, it downloads Podman's installer package, checks it against the release's published checksums and opens it in Installer. **Update** uses whichever of the two installed Podman. | **Get Podman** installs your distro's `podman` package, and **Update** upgrades it. |

On Linux, the desktop asks for your password through `pkexec` before the packages install as root. Quayside offers an update only when Homebrew, apt or dnf installed the engine it found, so an engine you installed another way, or OrbStack and Docker Desktop on a Mac, is left alone. It offers your distro's Podman only when that package meets the minimum version: Ubuntu 24.04's Podman 4.9 doesn't, so there **Get Podman** links to Podman's install page instead.

### Apple containers

On a Mac with Apple silicon, Quayside also runs containers with Apple's [`container`](https://github.com/apple/container), which boots each Linux container in its own lightweight VM. It needs `container` 1.8.0 or later; **Get Apple Containers** opens Apple's releases, which have its signed installer.

Apple's containers have no Docker daemon, so Quayside answers Docker's API for them and turns each request into `container` commands; [Docker API and CLI](/docs/docker-api#on-apple-containers) has the details. Quayside's screens reach them through its own copy of the docker CLI, and **Set Up** downloads that copy (about 40 MB) the first time. When Apple's services are stopped, **Start** runs `container system start --enable-kernel-install`, which also downloads the Linux kernel the VMs boot, once.

What Apple's containers can't do is turned off with the reason:

- Pausing, and changing a container in place: Quayside recreates it with the new settings instead.
- Restart policies and health checks, which Apple doesn't keep. They're dropped with a warning.
- Privileged containers, devices and host networking, which kind, k3d and minikube need.
- Joining or leaving a network after a container is created.
- Moving Apple's data, or giving the whole engine CPUs and memory: each container gets its own when it's created.

### Windows containers

Windows 10 and 11 Pro, Enterprise and Education, and Windows Server, run Windows containers: images built on Windows Server Core or Nano Server, such as IIS and .NET Framework apps. Quayside runs them with Docker's own Windows engine, set up as a Windows service of Quayside's own beside your Linux engine. Both keep running, and the engine switcher moves between them as between any two engines. Windows containers are in Labs: turn on **Windows containers** in **Settings** > **Labs**, then select **Set Up…** on their card in the engine switcher, or open **Settings** > **Windows containers**.

::shot engine-windows-setup | The setup page before setup: what Set Up changes, and the timeline of what Quayside read on this PC

The setup page shows a timeline of what this PC has, with what Quayside read for each step, and lists what **Set Up** changes before anything happens:

| Step | What Set Up does |
|---|---|
| Windows edition | Nothing. Windows Home has no Containers feature, so the page says so and stops there. |
| Containers feature | Turns on Windows' Containers feature. Windows restarts to finish. |
| Hyper-V (optional) | Turns on Hyper-V when you tick **Also turn on Hyper-V**. Windows restarts to finish. |
| Docker's Windows engine | Downloads Docker 29.10.2 for Windows (about 52 MB) from download.docker.com into Quayside's tools folder and checks it against its pinned SHA-256. A file that doesn't match stops setup, with both hashes. |
| Engine service | Copies the engine into `C:\Program Files\Quayside Windows Engine`, where only administrators can change it, and checks its SHA-256 there. Then it registers the service `quayside-windows-engine`, listening on `\\.\pipe\quayside_windows_engine`. |

Windows asks for administrator approval once, for every change marked **Administrator**. Declining it changes nothing. The service starts only when Quayside needs it, and setup lets your account start and stop it and use its pipe, so Quayside never asks for administrator rights again. When a Windows feature was turned on, the page offers **Restart Windows…**; after the restart, using Windows containers starts the engine. The engine keeps its images, containers and volumes in `C:\ProgramData\Quayside Windows Engine`. It never takes Docker Desktop's `docker_engine` pipe or reads Docker Desktop's settings.

Any account on the PC can make a folder in `C:\ProgramData`, so setup reuses the data root only when it's a real folder, not a link, that SYSTEM and Administrators own and that no one else appears in. The same goes for the `config` folder inside it. Anything else there is moved aside, renamed with the date and time, such as `Quayside Windows Engine.moved-20261228-101500`, and kept for you to look through; Quayside doesn't use what's in it. Setup then makes a new folder that only SYSTEM and Administrators can open, with those permissions from the moment it exists, and writes the engine's `daemon.json` afresh. When it moves something aside, the setup page says what and why until you dismiss it. Removing Windows containers with their data deletes the data root only when it passes the same check, and never follows a link inside it; one that doesn't pass is left as it is, and the page says so.

::shot windows-data-root-moved | The setup page after Set Up moved aside a data root another account made first

The service rests stopped, and every account on a PC shares pipe names, so another program could serve a pipe called `quayside_windows_engine` while the engine is stopped. Quayside uses the pipe only while the service's own process serves it, running as SYSTEM. Detection, the [Docker API](/docs/docker-api) endpoint and [Resource saver](#resource-saver) check each connection. When something else holds the name, the engine reads **Not responding** and the setup page **Can't be used**, each with who holds it, and Quayside sends it nothing. Setting up again doesn't change that, so the page doesn't offer it: close that program or sign that account out, then press **Check Again**.

::shot windows-pipe-taken | The setup page while another account holds the engine's pipe name

Containers run with process isolation unless you choose Hyper-V in the Run dialog's **Isolation**. Process isolation runs a container on this PC's own kernel, so the image has to be built for this PC's Windows build, or for one Windows lets it run: Windows 11 runs images built for Windows Server 2022, and Windows 11 24H2 runs images built for Windows Server 2025. Hyper-V isolation gives each container a small VM with the image's own kernel, so images built for older Windows run too, once Hyper-V is on. The setup page, the **Runs Here** column on [Images](/docs/images) and each tag on [Explore](/docs/explore) say how an image runs here.

::shot windows-containers | Windows containers in use, beside the Linux engines in the engine switcher

What Windows containers can't do is turned off with the reason:

- Docker's Windows engine builds with its classic builder, which has no BuildKit: no build secrets, other platforms, cache options, builders, Bake or build history. It keeps cached build steps as images, which removing unused images clears.
- Pausing a container.
- The debug shell, and what else Quayside does with BusyBox, a small Linux image: browsing and copying volumes, save points and network traces.
- Registry mirrors, which go in the engine's `daemon.json`, in a folder only administrators can change.
- A GPU reaches a container with process isolation only, and only as every GPU or none, through DirectX's device class.

New networks use Windows' `nat` driver, and containers on one find each other by name. Every engine on the PC shares Windows' default `nat` network, so while another Windows engine runs, such as Docker on Windows Server, Quayside's engine can't answer names there: put containers that look each other up on a network of their own. **Remove…** on the setup page removes the service and the engine behind one administrator prompt, and, when you tick it, the images, containers and volumes too. Windows' Containers feature stays on, since other programs may use it.

## Detection and readiness

Quayside asks each engine for its version and whether it answers: `wslc version` and `wslc info`, `docker version`, `podman --version`, `podman machine list` and `podman info`, or `container system status`. For Windows containers it reads the service's state and asks the engine on its pipe. It checks every engine at startup, when you press **Check Again** in the engine switcher or **Refresh** on the Engines page, and after you start or switch one. Each state comes with the button for its next step:

| Lamp | Meaning | Button |
|---|---|---|
| Ready | The engine answered | **Use** and the engine's name |
| Stopped | The Podman machine, Docker Engine's WSL distro, Apple's container services, Quayside's Windows engine service, or on macOS the Colima VM or desktop app behind the current context, is stopped | **Start** |
| Setup needed | Podman has no machine, Quayside doesn't have its docker CLI for Apple's containers yet, or Windows containers aren't set up or wait for Windows to restart | **Set Up**, or **Set Up…** for Windows containers, which opens their setup page |
| Update needed | The installed version is older than Quayside needs | **Update** |
| Not installed | Quayside didn't find the engine | **Get** and the engine's name |
| Not responding | The engine was found but didn't answer; the card shows why | **Check Again** |

::diagram engine-states | Each state and the button that moves it on

The engine in use shows **In use** instead of a button. The status bar also shows its name, version and lamp, and the lamp reads **Reconnecting…** while Quayside has lost contact with it. [Troubleshooting](/docs/troubleshooting) covers what to do when an engine stops answering.

::engines Detect engine

::engines Start a stopped engine

## Versions and updates

**Settings** > **Engines** shows each engine's version, and the version of its daemon or machine when that differs from the CLI. Quayside compares them with the newest stable release on GitHub once a day.

- An update in the version you have gets an **Update to** button, here and on the engine's tile on the [Engines page](#every-engine-at-once). For the engine in use, Quayside also says so in a toast once per release, with **Open Settings**; an engine you aren't using waits here and on its tile until you switch to it.
- A new major version is offered next to its release notes, without the nudge, because it can change behavior.
- When the CLI and the engine are on different versions, Quayside says so, and the update targets the older one.

Installs and updates run in [Activity](/docs/activity) with their output, like a pull or a build, and you can cancel them. Docker Engine restarts after an update, so running containers stop; ones with a restart policy come back.

::engines Update the engine from Quayside

## Move to another engine

**Settings** > **Engines** > **Move…**, or **Move to Another Engine** in the command palette, brings apps, containers, volumes and images from one engine to another. Coming from Docker Desktop, start it first: Quayside reaches its engine through the `docker` CLI, as Docker Engine.

Pick the engine to move from and the one to move to, then tick what to bring. The volumes and images an app or container uses come with it. When you press **Move**, Quayside:

- copies each image straight from the source's `save` into the target's `load`;
- copies each volume as a tar between a short-lived helper on each engine, after stopping what uses it so nothing writes mid-copy;
- starts each Compose app on the target from the compose file it was started with;
- recreates each standalone container from its settings: ports, environment, mounts, command, restart policy, limits, labels, health check and networks.

::diagram engine-move | What a move copies, and how

Nothing is deleted from the engine you moved from. What moved is stopped there, so its ports are free for the target; start it there again to go back. A volume or container the target already has is skipped and left as it is. A volume whose copy fails is removed from the target, so moving again copies it afresh, and the apps and containers that use it aren't started there; the move says which volumes held them back. The move runs in [Activity](/docs/activity) and you can cancel it.

Beside each app and container, Move says how it will run on the engine you're moving to, read from the app's compose file or from the settings Move carries for a container. A container's other settings, such as `init` or `cap_add`, are listed as left out. Once you tick something with a problem there, **On** *engine* under the lists names each one with its fix, and **Move** asks first when something would stop it from starting: **Move Anyway** moves it as it is. With nothing in the way, **Move** asks as before. The app's [Portability tab](/docs/app-details#portability) has the whole report.

::shot move-portability | Moving storefront to WSL Containers, which refuses its worker's init: true

A [remote engine](#remote-engines) can be either end of a move, listed with its REMOTE chip among the engines. Its images and volumes cross SSH, between this computer and the host, or through this computer when both ends are remote engines, so before anything moves the confirmation lists each image and volume with its size, counting the volumes as it opens, and the total. The move's progress and **Cancel** work as for any other. A folder an app or container mounts from this computer can't reach the host, so Move shows it as a blocker beside the item, and moving it anyway fails that item with the reason. A remote engine that isn't in use is connected for the move and let go after it.

::shot move-remote | Moving storefront to build-box: what crosses SSH, with each image's and volume's size

## Engine data on disk

**Storage** > **Where data lives** lists the folder and drive Quayside and each installed engine keep their data on, how much each takes and how much room each drive has left. **Move…** moves one of them to a folder you choose, so a full system drive isn't the limit:

- WSL Containers copies its session disks to the new folder, points its `session.storagePath` setting there and removes the old copy once it runs from the new place. If it doesn't, the setting goes back and nothing is lost.
- Docker Engine's WSL distro and Podman's machine move with `wsl --manage <distro> --move`. The engine stops first and starts again after.
- Quayside's own build history, scanners, AI runtime, downloads, layer cache and SBOMs move to the folder too. **Use Default Folder** brings them back. If you got the docker CLI from Quayside, its `PATH` entry and `cliPluginsExtraDirs` follow it to the new folder.

Before copying, Quayside checks the drive has room for the data plus a margin, and refuses the move if it doesn't. A move that fails or is cancelled removes what it had copied to the new folder and starts the engine again where it was.

WSL keeps a stopped distro's disk open until its virtual machine shuts down, about a minute after the last distro stops, so moving Docker Engine or Podman waits for that. If other WSL distros are running, the move stops and names them; stop them, or run `wsl --shutdown`, and move again. Docker Desktop keeps its own disk, so Quayside shows it without a **Move…** button.

## Reset an engine

**Settings** > **Engines** has **Reset** on each running engine, with two choices. Each asks first and says what happens.

| Choice | What it does | What stays |
|---|---|---|
| **Reset the System…** | Stops the engine and starts it again: WSL Containers' session, the WSL distro Docker Engine runs in, or the Podman machine. Stopping a distro stops anything else running in it, and the confirmation names the distro | Images, containers, volumes and settings. Containers with a restart policy start again |
| **Delete Everything…** | Removes every container, image, volume, network you created and the build cache, then resets the system. The confirmation counts each of them, with sizes where the engine reports them | The engine itself and its settings |

Deleting everything can't be undone. Quayside resets the system only where it runs the engine. For a Docker Engine reached through another Docker context, or Podman on Linux without a machine, **Reset the System…** says why it can't, and **Delete Everything…** deletes without the restart. Quayside's Kubernetes cluster has the same two choices under **Settings** > **Kubernetes** (see [Kubernetes](/docs/kubernetes)). Apple's containers can't be reset from Quayside yet.

## The engine Quayside opens with

At startup Quayside opens with the engine you last used, if that engine is ready. If it isn't, Quayside shows the welcome screen instead of picking another engine. When you haven't chosen yet, it opens with the only ready engine, and asks when more than one is ready or none is.

Quayside doesn't wait for the other engines before it opens with the one you last used, so its containers show as soon as that engine answers. Until the others answer, **Container engines** says Quayside is still looking for them, and they join the list when they do.

::shot engine-switcher-looking | Container engines just after startup: WSL Containers is in use while Quayside still looks for the other engines

## Switch engines

Select the engine switcher at the top of the sidebar to open **Container engines**. Each engine is a card, and the whole card is the button for its next step: **Use Docker Engine** on a ready engine, **Start** on a stopped Podman machine. **Check Again** at the bottom detects every engine again.

::shot engine-switcher | The engine switcher, with WSL Containers in use, Docker Engine ready and Podman stopped

You can also switch from **Settings** > **Engines**, which has a row for each engine with its lamp and the same button, or from the [command palette](/docs/command-palette) (<kbd>Ctrl</kbd> <kbd>K</kbd>), which offers **Switch to** each other engine that's ready.

::shot settings-engines | Engines in Settings: WSL Containers in use, Docker Engine ready and Podman stopped

Below the engines, **GPUs** lists this computer's GPUs and what each engine can give containers, with **Check GPU** to prove it. See [GPUs](/docs/gpus).

Each engine keeps its own containers, images and volumes, so after a switch every page shows what the new engine has. A Compose app's Watch stops when you switch, because it follows one engine's containers. If a request was still running against the old engine, it stops with "The active engine changed before this request finished. Try again."

Switching engines asks first when an app on the engine in use has something the new engine refuses, such as `init: true` on WSL Containers, or a folder from this computer on a [remote engine](#remote-engines), and lists each blocker with its fix. Quayside reads the apps it already listed and their compose files for this, so the check asks no engine anything. **Switch Anyway** switches; the app's [Portability tab](/docs/app-details#portability) shows what to change.

::shot switch-ask | Switching back to WSL Containers, which refuses the shop worker's init: true

## Every engine at once

**Engines** in the sidebar opens a page with a tile for each engine Quayside found: the ones on this computer, Windows containers once they're set up, and your [remote engines](#remote-engines). **All Engines** at the top of the engine switcher and **Go to Engines** in the [command palette](/docs/command-palette) open it too.

::shot engines-overview | The Engines page: WSL Containers in use, Docker Engine ready beside it, Podman's machine stopped, and build-box and gpu-lab on other computers

The tile of a running engine shows:

- how many of its containers run;
- the room its images, containers and volumes take on disk;
- the CPU and memory its running containers use, added up, with a line of each since you opened the page (100% CPU is one CPU);
- its last change, such as a container that stopped with exit code 137;
- its apps and the containers outside apps, running ones first, with **Open** on the engine in use and **Move Here** on the others.

The tile of the remote engine in use also counts its ports [forwarded to this computer](#forward-ports-to-this-computer), with a lamp for any that are reconnecting or that the host refused. The count opens the [Ports](/docs/ports) page.

The tile of an engine that isn't running says why, and Quayside doesn't start it. Each tile's button is the engine switcher's: **Use Docker Engine** on a ready engine, **Start** on a stopped Podman machine, **Wake Now** on an engine [Resource saver](#resource-saver) rests. Switching asks first when an app has something the new engine refuses, as the switcher does. Windows containers' tile says it runs Windows images only, and an engine on this computer with an [update](#versions-and-updates) out says which version, with **Release Notes** and **Update to** it.

**Move Here** opens [Move](#move-to-another-engine) from that engine to the one in use, with the app, container or image ticked and how it will run there. Dragging a row by its grip onto the engine in use does the same, and <kbd>Esc</kbd> cancels the drag. A remote engine's rows offer it too, and what moves crosses SSH. Windows containers and the Linux engines don't offer it to each other, since an image built for one doesn't run on the other.

### Find on every engine

Type in **Engines** > **Find on every engine**, or type in the command palette and pick **Find on Every Engine**, to search the containers and images of every running engine at once. Containers match by name, image or app, grouped by engine. Each image is listed once with the engines that have it, such as "postgres:17-alpine is on WSL Containers, Docker Engine, and build-box", with **Open** when the engine in use has it, **Move Here** when another running engine has it, on this computer or remote, and **Pull Here** otherwise. **Not searched** names each engine the search left out and why: stopped, resting or not answering. A search never starts an engine.

::shot engines-search | Finding postgres on every engine: a container on WSL Containers, Docker Engine and build-box each, the image on all three, and Podman not searched because its machine is stopped

### Reading every 10 seconds

While the page is open, Quayside reads each running engine every 10 seconds, with one container list and, when containers run, one `stats` reading. The trend lines come from those reads, so they cost nothing more. A remote engine that isn't in use is read through its own API, over an SSH connection Quayside keeps open while the page reads it and closes a minute after, so a read doesn't sign in to the host again; its tile's first CPU reading comes with the second read on Docker Engine, which measures from one read to the next. The disk an engine takes is measured in the background at most every 5 minutes, so a new tile says **Measuring…** at first. Docker Engine in a WSL distro is read only while its distro runs: Quayside asks WSL which distros run before each read, and once it has found the distro stopped, it doesn't ask again for 30 seconds. The engine in use keeps its distro running, so Quayside asks only when that engine doesn't answer. Leaving the page stops the reads, a resting engine isn't read until it wakes, and the foot of the page says how long the slowest read took. **Refresh** in the header (<kbd>F5</kbd>) detects every engine again and reads them now. **Pause Live Updates** at the foot stops the reads, and the tiles and trend lines hold still, until **Resume Live Updates** (see [Live updates](/docs/accessibility#live-updates)).

Agents get the same view with `glance_engines` and `find_on_engines` in the [MCP server](/docs/mcp-server)'s `overview` toolset.

## Resource saver

Resource saver stops the engine in use after it sits idle, so its memory goes back to the computer, and starts it again when something needs it. It's off until you turn it on in **Settings** > **Labs**. Then **Settings** > **Resource saver** sets how long each engine sits idle before it rests: 10 minutes unless you pick 5, 15, 30 or 60.

::shot status-resting | Docker Engine resting: the banner says when it stopped and how much memory that freed, the status bar shows a moon, and the list shows the containers the engine had

The engine is idle while no container runs on it, no [Docker API](/docs/docker-api) client is partway through a request, no agent or `quayside` command has called it, and you haven't started, stopped or changed anything on it in Quayside. Looking at pages doesn't count, so a window left open doesn't keep the engine up. Quayside learns all this from the engine's events and the requests it passes on, so it checks nothing on a timer. A running job keeps the engine awake too, and so do Watch following an app and Quayside's [Kubernetes](/docs/kubernetes) cluster, unless you turn those switches off in Settings.

| Engine | Resting | Waking |
|---|---|---|
| WSL Containers | Quayside lets go of its session, and WSL Containers stops the session after its own idle timeout, 30 seconds unless **Settings** > **Engine resources** sets another | Starts a session, as any `wslc` command does |
| Docker Engine in a WSL distro | Stops the distro with `wsl --terminate`, but only when nothing else runs in it | Starts the distro and Docker Engine in it |
| Podman on Windows and macOS | Stops the Podman machine Quayside uses | Starts the machine |
| Apple's containers | Stops Apple's container services | Starts them |
| Windows containers | Stops Quayside's Windows engine service | Starts the service, which your account may do without an administrator |

A WSL distro should wake in under 5 seconds, Windows containers' service in under 10, and a Podman machine or Apple's services in under 15. Docker Engine in Docker Desktop, Colima or OrbStack, Docker Engine and Podman on Linux, and [remote engines](#remote-engines) don't rest: something else looks after them, or there's no machine to stop. Settings says which applies.

While the engine rests, the status bar shows a moon and a banner says when it stopped and how much memory that freed. Lists show what the engine had then. Opening a page doesn't wake it; the page waits until the engine is awake. These wake it:

- Starting, stopping, creating or removing anything in Quayside, or **Wake Now** in the banner.
- A request to the [Docker API](/docs/docker-api). The request waits up to 30 seconds while the engine wakes, then fails with a message that says the engine didn't wake and why.
- An agent calling an [MCP server](/docs/mcp-server) tool that needs the engine, or a [`quayside` command](/docs/command-line) that does. Both wait up to a minute.
- A [scheduled save point](/docs/volumes#save-points) coming due.

A toast names the program that woke it, such as `docker` or Testcontainers, and how long waking took. **Rest Now** in Settings rests the engine at once when no container runs, and `quayside engine rest` does the same from a terminal.

::shot settings-resource-saver | Resource saver in Settings: Docker Engine rests at 10:40 AM, each engine's idle time, the switches that keep it awake and its last wake

When you use the WSL distro Docker Engine runs in, such as with a terminal open in it, Quayside leaves the distro running and says so in Settings. Docker Engine rests once those programs close. Turning Resource saver off wakes a resting engine.

## Remote engines

Docker Engine or Podman on another computer works as an engine too, such as a Linux build server or a machine with a bigger GPU. Quayside reaches it over SSH with the OpenSSH client on this computer, and signs in the way `ssh` does in a terminal: with your SSH agent or a key file, and with what `~/.ssh/config` says for the host. It never asks for a password or a passphrase.

::shot remote-engine-add | Add a Remote Engine after its test: every step passed, and Docker Engine 27.3.1 on build-box is 2 ms away

### Add a remote engine

Select **Add Remote Engine…** at the foot of the engine switcher. It's also in **Settings** > **Remote engines**, on the welcome screen and in the command palette.

1. Choose **Docker Engine** or **Podman**.
2. Pick a host from your SSH config, or type a name or address. Pasting `ssh://dev@build-box:2222` fills in the user and port as well.
3. Leave **User** and **Port** empty to use your SSH config's, or else your user name here and port 22.
4. Under **Sign in with**, choose **SSH agent**, or **Key file** and one of the private keys in `~/.ssh`. **Choose File…** finds a key somewhere else.
5. Select **Test Connection**.

The test shows each step as it finishes:

| Step | What it checks |
|---|---|
| SSH client | `ssh` is on this computer, and the agent holds a key when you sign in with it |
| SSH connects | The host's key is one this computer trusts, the host accepts the sign-in, and the account's login shell reads quoted words as sh, bash, zsh, dash and fish do |
| Engine found | `docker` or `podman` is on the `PATH` that SSH sessions get |
| Version | Docker Engine 24 or later, or Podman 5.0 or later, answers. One `docker info` or `podman info` then reads what the host is: its processor, whether the engine is rootless, its cgroups, its runtimes and its GPUs, which Quayside keeps with the engine for [portability](/docs/app-details#remote-engines) |
| API reachable | `docker system dial-stdio` or `podman system dial-stdio` reaches the engine's API |
| Round-trip time | The median of five echoes over the connection |

A failed step says what `ssh` reported and how to fix it, and **Copy Report** copies the test as Markdown. Once the test passes, **Add** saves the engine, and **Add and Use** saves it and switches to it.

### Trust a host key

Quayside connects only to a host whose key this computer already trusts. The first time you test a host, the test stops at **SSH connects** and shows the key the host offered, with its SHA-256 fingerprint split into blocks of eight characters. Compare it with the fingerprint the host shows for itself: run `ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub` there. **Trust and Test Again** records that key, and only that key, in Quayside's own `known_hosts` file, then runs the test again. Keys already in your `~/.ssh/known_hosts` count as trusted, and Quayside never writes to that file.

::shot remote-engine-host-key | A new host's key, with its fingerprint in blocks to compare and Trust and Test Again

When a host's key changes, the test stops with ssh's warning. If the host was reinstalled, remove its old key from the `known_hosts` file the warning names, then test again. If it wasn't, don't connect: something may be between you and the host.

### Use a remote engine

The engine switcher lists remote engines under this computer's, each with a REMOTE chip, its host and its state. Quayside reads each one's state over SSH when the switcher opens, at most once a minute. The switcher shows the states it knows at once, and each card shows the new one as soon as its own host answers, so a host that's off doesn't hold up the others; a card Quayside hasn't read yet says **Checking** until then. While a remote engine is in use, the switcher and the status bar show the chip, and the status bar shows the round trip as a lamp: filled with the time in milliseconds, **Slow** from 150 ms, and **No answer** when a check fails. Quayside measures it every 30 seconds, over the connection that's already open.

::shot engine-switcher-remote | The engine switcher with build-box in use 2 ms away, and gpu-lab, Podman on another host, ready to use

Published ports link to the remote host instead of `localhost`, and a port the engine publishes only on its own loopback address, `127.0.0.1`, has no link. [Forward a port](#forward-ports-to-this-computer) to open it at `localhost` here.

What needs this computer's files, or reaches into the engine's host, is turned off with the reason:

- Mounting a folder from this computer. Named volumes work, and so do folders on the host given as absolute paths, such as `/srv/app`. A Compose app that mounts folders from this computer won't start there.
- Moving the engine's data, setting its CPUs and memory, restarting it and resetting it. Do these on the host.
- On Podman, building images, uploading and downloading a container's files, and the debug shell's Copy In, because Podman's commands run on the host.

Builds work on Docker Engine, which receives the build context over the connection. Watch copies changed files to apps on either engine; its rebuild actions build an image, so they need Docker Engine.

Switching to a remote engine asks first when an app on the engine in use won't start there as it's written, as switching between this computer's engines does. The question names what's in the way, such as a folder the app mounts from this computer, or a `build:` folder on Podman, which builds on its host. Verdicts that depend on the host, such as an image's processor, GPUs and limits, come from what the engine's last connection test read. Each app's [Portability tab](/docs/app-details#remote-engines) and each container's has a column for every remote engine.

::shot switch-ask-remote | Switching to build-box asks first: shop mounts two folders from this computer, which build-box can't reach

### Forward ports to this computer

**Forward to This Computer** carries a remote engine's published port to `localhost` on this computer, over SSH. It's on each of the engine's rows on the [Ports](/docs/ports) page, beside each port under **Endpoints** on a container's page, and beside each port under **On this computer** on an app's page. A forwarded row reads `localhost:8080 -> build-box:8080`, and **Open in Browser** opens the address here. A port the engine publishes only on the host's loopback address forwards too, because SSH connects to it from the host's side.

::shot remote-ports-forwarded | The Ports page on build-box: shop-web-1's port 8080 at localhost:8081, since 8080 is taken here, aspire-dashboard's 18888 at localhost:18888, and two ports still on build-box

The port here has the host's number when it's free, and otherwise the next free one above it. The row says why, as in "localhost:8081, since 8080 is taken here". A port below 1024, which this computer keeps from programs, moves up by 8000, so port 80 listens on 8080. Quayside listens on `127.0.0.1` and `[::1]` only, so other computers can't reach a forward.

**Forward This App's Ports** on an app's page forwards every port its running containers publish, and the ports of its containers that start later, until you turn it off. Quayside keeps the choice for each remote engine and app, and forwards the app's ports again each time you use that engine.

::shot remote-app-forward | shop on build-box with Forward This App's Ports on: web at localhost:8081 and api at localhost:3000

A forward stops when you select **Stop Forwarding**, when its container stops, when you switch to another engine, and when Quayside quits. When the connection drops, ssh starts again after a second, then after twice as long each time, up to 30 seconds. With [local domains](/docs/local-domains) on, a remote container's names open its forwarded ports.

The host has to let SSH forward ports, which OpenSSH does unless its configuration says otherwise. A forward the host refuses says so, with what to change:

- `AllowTcpForwarding` in `/etc/ssh/sshd_config` is `yes`, the default.
- Your key's line in `~/.ssh/authorized_keys` has no `no-port-forwarding` or `restrict`, and no `PermitOpen` leaves the port out.

Quayside doesn't forward through a host whose entry in your SSH config opens forwards of its own with `LocalForward`, `RemoteForward` or `DynamicForward`, because each forward's connection would open them again. Move those lines to a `Host` entry of their own, such as `Host build-box-tunnels`.

### The connection

- For Docker Engine, Quayside runs `docker system dial-stdio` on the host over SSH and serves the engine's API on a private pipe on this computer (a socket on macOS and Linux) that only you can open. Its own docker CLI calls, the event stream and the [Docker API](/docs/docker-api) all go through it. Idle connections stay open for 4 minutes, so refreshing a list doesn't sign in again.
- For Podman, Quayside runs `podman` on the host over SSH for anything that changes something. Its lists of containers, images, volumes and networks, and what containers use, go through Podman's API with `podman system dial-stdio` over connections that stay open, as Docker Engine's do, so the Containers page's readings every few seconds don't sign in again each time. That needs the host's Podman socket on, which the connection test checks; without it, Quayside reads over SSH, signing in for each read, and tries the API again after 5 minutes.
- Every `ssh` command runs with `BatchMode=yes`, so a missing key, or a key that needs its passphrase, fails with a message instead of waiting for input. On macOS and Linux, commands to one host share a connection, which closes 2 minutes after the last one.
- Each forwarded port gets an `ssh` of its own, with `-L 127.0.0.1:<port>` and `-L [::1]:<port>` and the engine's user, port and key. It also runs `cat` on the host, which ends with the forward: over a connection with nothing else open, Windows' OpenSSH 9.5 holds back each small packet, adding about 30 ms to every request. An account that can't run commands gets its forwards without it.
- For your terminal, Quayside makes a Docker context, or a Podman connection when this computer has Podman, named after the engine, so `docker --context quayside-build-box ps` works. Removing the engine removes it.

### SSH on Windows

Windows 10 and 11 include the OpenSSH client. If yours doesn't have it, turn on **OpenSSH Client** in Windows' **Settings** > **System** > **Optional features**. Signing in with the agent needs the **OpenSSH Authentication Agent** service running, and Windows disables it by default. The test says when it's off and shows the command an administrator can run to start it; Quayside never changes the service itself.

```powershell
Get-Service ssh-agent | Set-Service -StartupType Automatic -PassThru | Start-Service
```

A key without a passphrase works without the agent: choose it under **Key file**.

### From a terminal

[`quayside remote`](/docs/command-line) lists your remote engines with their state, version and round trip, and `quayside engine use <name>` switches to one. `quayside remote test <name>` runs the connection test on a saved engine, step by step, and `quayside remote test <host>` tries a host first. `quayside remote add <name> <host>` tests the host's engine, then saves it:

```text
> quayside remote add build-box dev@build-box.lan
✓ SSH client    OpenSSH_for_Windows_9.5p1, LibreSSL 3.8.2
✗ SSH connects  build-box.lan offered a host key nothing on this computer trusts yet.
    Compare the fingerprint with build-box.lan's own (on build-box.lan, run: ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub). Trust it only if they match.
dev@build-box.lan offered the ED25519 host key SHA256:Xm2fQ0vXH8KcbR1o5Ywk3E9Zk7JqL4uTn6aPdS1hGc0.
Trust dev@build-box.lan's host key? [y/N] y
✓ SSH client       OpenSSH_for_Windows_9.5p1, LibreSSL 3.8.2
✓ SSH connects     Signed in as dev with publickey
✓ Engine found     /usr/bin/docker
✓ Version          Docker Engine 27.3.1
✓ API reachable    Answered in 41 ms through docker system dial-stdio
✓ Round-trip time  2 ms (median of 5)

✓ Docker Engine 27.3.1 on build-box.lan is ready, 2 ms away.
Added build-box (dev@build-box.lan).
```

`--podman` adds Podman, `--key <file>` signs in with a key file rather than the agent, and `--use` switches to the engine once it's added. A script can't answer the host key question, so it gives the fingerprint it expects with `--host-key`; Quayside trusts that key and no other. `quayside remote remove <name>` forgets an engine and its context after asking.

`quayside ports forward <container>[:<port>]` forwards a port of the remote engine in use, after saying what will listen here and asking, and `--app <name>` keeps an app's ports forwarded. `quayside ports unforward` stops either:

```text
> quayside ports forward shop-web-1:80
Quayside listens on 127.0.0.1 and ::1 on this computer and carries each connection to build-box over SSH:
  build-box.lan:8080 (shop-web-1, port 80)
Forward build-box.lan:8080 to this computer? [y/N] y
✓ Forwarding localhost:8081 -> build-box.lan:8080 (shop-web-1, port 80)
  On 8081 here, since 8080 is taken on this computer.
```

## Verified on every engine

Every workflow marked Yes in the [engine compatibility](/docs/compatibility) matrix has run against a real engine. One live test suite runs the same workflows on WSL Containers, Docker Engine and Podman, and Windows containers have a suite of their own on GitHub's Windows runners.

When the engine in use can't do something, Quayside disables that action and says why. On WSL Containers, for example, Pause is off because `wslc` has no pause command.