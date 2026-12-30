---
title: Sandboxes
description: Run a coding agent, or code you don't trust, on its own kernel, in a container or in a microVM on Windows, with only the hosts and folders you name, and keep a record of everything it does.
share: Give an agent one isolated Linux box and nothing else
---

A sandbox is a container that runs on its own kernel, or on Windows a small VM of its own, and reaches only the hosts you list and sees only the folders you share. You approve all of that before it first starts. Make one for Claude Code, Codex CLI, GitHub Copilot CLI, OpenCode, Gemini CLI or Aider, from a project's `devcontainer.json`, or empty. Its flight recorder keeps the commands, requests and file changes in it, and a host it tries that isn't on its list asks you while it runs. Open it from **Sandboxes** in the sidebar.

::shot sandboxes | Sandboxes page with gVisor checked, a running sandbox handed to an agent and one waiting for review

## Isolation

A sandbox gets its own kernel from a runtime the active engine already has:

| Engine | Runtime |
|---|---|
| Docker Engine | gVisor (`runsc`) or Kata Containers, when installed where Docker Engine runs |
| Podman | libkrun (`krun`), gVisor or Kata Containers, when installed |
| Apple containers | Every container already runs in its own VM |
| WSL Containers, Docker Desktop | None. The page says so and lists the runtimes the engine reported |

On Windows, a sandbox can also skip the engine and run in a [microVM](#microvms-on-windows) Quayside starts itself, whatever the active engine is.

**Isolation** lists the runtimes the engine reports. **Check** starts a small container with the runtime and one without and compares their kernels; a runtime that fails, or that reports the engine's own kernel, is marked "Didn't isolate". You can only make a sandbox with a runtime that passed.

The [Run dialog](/docs/containers) offers the same checked runtimes under **Kernel**, and a container's details say whose kernel it runs on.

## microVMs on Windows

On Windows, Quayside can run a sandbox in a small virtual machine of its own, with no container engine involved: [OpenVMM](https://github.com/microsoft/openvmm) on Windows Hypervisor Platform, running the Linux 7.3.7 kernel and Ubuntu 26.04.1 userland of Microsoft's [NVX](https://github.com/microsoft/nvx). The review, presets, keys, ports, flight recorder, host requests, snapshots and **Hand to Agent** work as they do for a sandbox on an engine. It's in Labs: turn on **microVM sandboxes on Windows** in **Settings** > **Labs**.

::shot sandbox-microvm | New Sandbox on WSL Containers making a Claude Code sandbox in an OpenVMM microVM, with 2 CPUs, 4 GB of memory and a 16 GB disk

**Sandboxes** shows what a microVM needs under **microVMs**:

| Needs | What Quayside does |
|---|---|
| Windows Hypervisor Platform | Checks that it's on and a hypervisor runs. **Turn On…** says first that it takes administrator rights and a restart, then runs `dism /Online /Enable-Feature /FeatureName:HypervisorPlatform /All /NoRestart` through Windows' permission prompt. Quayside doesn't restart Windows unless you choose **Restart Windows…**. If it still isn't ready after a restart, turn on virtualization in the PC's firmware settings |
| The NVX runtime | **Download** fetches about 69 MB from GitHub once, through your [network settings](/docs/network-settings): OpenVMM, NVX's kernel and initramfs, and its Ubuntu image. Each file is checked against the SHA-256 Quayside pins, and a file that doesn't match stops the download and keeps nothing, with both hashes shown. Quayside then makes a copy of the initramfs with only what a sandbox's boot runs, which boots faster, and checks it the same way. The runtime takes about 123 MB in Quayside's data folder. **Remove Runtime** deletes it; sandboxes keep their disks |

In **New Sandbox**, choose **OpenVMM microVM** under **Kernel**. On WSL Containers and Docker Desktop, which have no isolating runtime, it's the only choice. Its image is NVX's Ubuntu, and it asks for a machine:

| Setting | Starts at | Takes |
|---|---|---|
| CPUs | 2 | 1, 2, 4 or 8 |
| Memory | 1 GB, or 4 GB for an agent | 256 MB to 64 GB |
| Disk | 16 GB | 1 to 256 GB |

The disk is a sparse file in Quayside's data folder, so it takes only what the sandbox writes. A microVM has no swap and no cap on processes. CPUs and memory change on **Ports and Limits**, and a running microVM takes them when it next starts. The first start makes the disk, and every start after that takes about half a second. An idle microVM holds about 82 MB of this computer's memory with 1 GB, about 97 MB with 2 GB and about 150 MB with 4 GB, nearly all of it memory its Linux has used. Task Manager shows OpenVMM's own 4 MB of that, without the VM's. Stopping one shuts its Linux down and keeps the disk. Quitting Quayside stops every microVM, and none outlives it. Quayside's data folder can't move while one runs.

What's different from a sandbox on an engine:

| | On an engine | In a microVM |
|---|---|---|
| Kernel | The runtime's: gVisor, Kata Containers or libkrun | NVX's Linux, in a VM of its own |
| Network off | No network | No network device at all |
| Listed hosts | An egress gateway container | A proxy in Quayside on 127.0.0.1, which the VM reaches at 10.0.0.1. The VM has no other route out and no DNS |
| Folders | Bind mounts | Shared with virtio-fs, read-only unless **Writable**. A folder can't be shared along with one inside it, or at `/etc`, `/run` or NVX's own paths |
| Ports | A BusyBox container for each | Quayside listens on 127.0.0.1 and makes each connection to the port inside the VM, so a server listening on 127.0.0.1 there is reached too |
| Agent presets | The preset's image | Node.js 22.24.0 from `nodejs.org`, checked against its SHA-256, then the agent with npm. Aider needs Python, which the image doesn't have |
| Snapshots | An image, taken while it runs | A copy of its disk, taken while it's stopped |
| Commands and terminals | Through the engine | Through NVX's guest agent, as the user `nvx`, with `/tmp` on the disk as home |
| Flight recorder | Reads the gateway's log and `docker stats` through the engine | Reads the proxy's requests and the VM's process inside Quayside, so it runs no other program |

From a terminal, `quayside sandbox new pr-review --microvm --folder .` makes one; `--disk-gb` sets its disk.

### Licenses

| Component | License | Source |
|---|---|---|
| OpenVMM | MIT | [microsoft/openvmm](https://github.com/microsoft/openvmm) |
| NVX and its guest programs | MIT | [microsoft/nvx](https://github.com/microsoft/nvx) |
| Linux 7.3.7 with NVX's patches | GPL-2.0-only | `microvm-linux-source-7.3.7.tar.gz`, attached to each Quayside release |
| Alpine 3.24.1 initramfs, 56 packages | Each package's own: GPL-1.0 to GPL-3.0, LGPL, MIT, BSD, Apache-2.0, MPL-2.0, ISC, Zlib and public domain | `microvm-alpine-source-<NVX release>.tar.gz`, attached to each Quayside release |
| Ubuntu 26.04.1 userland | Each package's own | Canonical's archive at [launchpad.net/ubuntu](https://launchpad.net/ubuntu) |

Each Quayside release also attaches `microvm-runtime-NOTICES.md`, with the license texts and the lists of packages. NVX publishes OpenVMM unsigned. A Quayside release whose installers are signed signs OpenVMM too, and Quayside downloads that copy from its own release, after checking that it's the same program as NVX's.

## Make a sandbox

**Sandboxes** > **New Sandbox** starts with what the sandbox is for: an empty one, one of six coding agents, or a project's `devcontainer.json`.

::shot sandbox-presets | New Sandbox's choices: an empty sandbox, Claude Code, Codex CLI, GitHub Copilot CLI, OpenCode, Gemini CLI, Aider and a devcontainer.json

An empty sandbox is Ubuntu 24.04 with no network and no folders. Choosing an agent fills in the rest from its preset, and every field stays yours to change:

| Agent | Image | Hosts | Key it reads |
|---|---|---|---|
| Claude Code | `node:22-bookworm` | `api.anthropic.com`, `registry.npmjs.org`, `github.com` | `ANTHROPIC_API_KEY` |
| Codex CLI | `node:22-bookworm` | `api.openai.com`, `registry.npmjs.org`, `github.com` | `OPENAI_API_KEY` |
| GitHub Copilot CLI | `node:22-bookworm` | `*.githubcopilot.com`, `api.github.com`, `github.com`, `registry.npmjs.org` | `GH_TOKEN` |
| OpenCode | `node:22-bookworm` | `api.anthropic.com`, `api.openai.com`, `models.dev`, `registry.npmjs.org`, `github.com` | `ANTHROPIC_API_KEY` or `OPENAI_API_KEY` |
| Gemini CLI | `node:22-bookworm` | `generativelanguage.googleapis.com`, `registry.npmjs.org`, `github.com` | `GEMINI_API_KEY` |
| Aider | `python:3.12-bookworm` | `api.openai.com`, `api.anthropic.com`, `pypi.org`, `files.pythonhosted.org`, `github.com` | `OPENAI_API_KEY` or `ANTHROPIC_API_KEY` |

An agent's sandbox shares the project folder you choose read-write at `/workspace`, where the agent starts. It installs the agent with npm or pip the first time it starts, through its own network, and runs with 4 GB of memory, no swap and at most 2048 processes.

With the network **Off**, the sandbox has no network at all: no internet, nothing on this computer, no other containers. With **Only Listed Hosts**, give host names, `*.domain` for a domain and every name under it, addresses and ranges. The sandbox reaches them on ports 80 and 443 through an egress gateway Quayside runs next to it, outside the sandbox's kernel. Programs have to use the `HTTP_PROXY` and `HTTPS_PROXY` settings Quayside gives them; the sandbox has no other way out.

| Field | What it sets |
|---|---|
| **Keys** | The keys an agent reads, saved or not (see below) |
| **Install command** | A command that runs once inside the sandbox, the first time it starts |
| **More** | Ports on 127.0.0.1, limits, and more folders from this computer, read-only unless you tick **Writable** |

::diagram sandbox-egress | The only way out of a sandbox with listed hosts

### Keys

A key you save in New Sandbox, or on a sandbox's **Ports and Limits** tab, goes to Windows Credential Manager (your Keychain on a Mac, your keyring on Linux) and never comes back to the window. Quayside reads it when it makes the sandbox's container and again each time it opens the sandbox's terminal, and hands it to the engine's command in that command's environment only, so it isn't on a command line, in an image, in a file or in a log. Programs in the sandbox read it from their environment, and the flight recorder hides its value wherever it would show.

A key you save or replace later reaches the agent the next time you open the terminal. Other programs in the sandbox keep the values its container was made with, and those are in the container's settings on the engine, where `docker inspect` shows them, as any container's environment is.

Apple's containers take environment values only as arguments, where other programs can read them, and a [remote engine](/docs/engines#remote-engines) runs on another computer, so neither gets keys. The agent signs in inside the sandbox there.

### From a devcontainer.json

Choose a folder with `.devcontainer/devcontainer.json` or `.devcontainer.json`. Quayside reads its image or Dockerfile and build arguments, `forwardPorts`, `containerEnv`, `workspaceFolder` and `postCreateCommand`, and shares the project folder read-write where the file puts it. When `postCreateCommand` runs a package tool, the network lists the registry it downloads from, such as `api.nuget.org` for `dotnet restore`.

A Dockerfile is built by the engine's builder before the sandbox first starts, outside the sandbox and with the network open. The review says so, and a Dockerfile that changes after you approved it asks for a new review before it's built.

Dev Container features aren't installed yet. New Sandbox and the review name the ones the file asks for, and the sandbox starts without them. Quayside also leaves out `runArgs`, `mounts`, `capAdd`, `privileged`, `securityOpt`, `initializeCommand` (which would run on this computer) and the lifecycle commands other than `postCreateCommand`, and lists the ones the file has. A `devcontainer.json` that runs Docker Compose isn't supported. To work in the project's full dev container with its features, open it as a [dev container](/docs/dev-containers) instead; that container isn't a sandbox and reaches what any container does.

## Review before it starts

Saving opens the review: every sentence of what the sandbox can reach and change, with its kernel, hosts, folders, keys, ports, limits and anything it builds or installs. **Approve and Start** starts it with exactly that. Quayside won't start a sandbox whose settings differ from what you approved, and agents can't make sandboxes, change what one reaches or start one you haven't reviewed. **What It Can Reach** in a sandbox's menu shows the same list later.

::shot sandbox-review | The review before a sandbox first starts, with Approve and Start

The start shows each step as it happens: pulling or building the image, starting the egress gateway, starting the sandbox on its own kernel, opening its ports and, the first time, running its install command. A failed install leaves the sandbox running and says why; **Run Install** on its page runs it again. **Run Claude Code** (or the agent you chose) opens its terminal with the agent running in the project folder.

Stopping keeps the sandbox's files. **Delete Sandbox** removes its container, its disk, its gateway, its ports, its snapshots, its flight record and any agent's access. Shared folders on this computer stay as they are.

## A sandbox's page

A sandbox's name opens its page: what it is and reaches, and tabs for its flight recorder, a terminal, its ports and limits, and its snapshots.

### Flight recorder

::shot sandbox-flight-recorder | A Claude Code sandbox's flight recorder: lanes for commands, network, files and CPU, the hosts it reached with the ones refused, and its events newest first

The flight recorder follows every running sandbox and keeps:

- Commands run by `exec_in_sandbox`, `quayside sandbox exec` and the install step, with who ran each, its exit code, how long it took and the end of its output
- Agents' calls to the sandbox's tools, and whether you allowed them
- Every request through the egress gateway, from the gateway's log: the host, whether it was allowed, and the bytes
- Files made, changed and removed in the sandbox's writable folders
- Its CPU, memory, processes and network every 15 seconds, its CPU as an average since the sample before
- What you did to it, such as starting it, opening a port or answering for a host

A terminal's commands aren't recorded one by one; that a terminal opened and closed is.

Quayside reads the gateway's log and the samples through the engine's own API, on two connections it keeps while the sandbox runs. Where the engine serves a pipe or socket on this computer, as Docker Desktop and Podman do, Quayside opens it itself and recording starts no process, apart from one `podman info` that finds Podman's socket for the first recording after Quayside starts. Through WSL Containers, Docker Engine in a WSL distro or a remote engine's SSH connection, each connection is one process for as long as it's kept. Apple's containers have no API of their own, so Quayside answers for them by running Apple's `container` command: two for each sample, and one every second while it follows the gateway's log. When the API can't be reached, as when Podman isn't serving it, Quayside runs the engine's `logs` and `stats` commands instead until the sandbox next starts, and the [call log](/docs/diagnostics#call-log) says why.

Four lanes show when each kind of event happened, with refused requests and failed commands marked, and the CPU as a line. Below them, the hosts the sandbox reached, and its events newest first: filter them by lane, search them, and open a command for its output. **Export Markdown…** and **Export JSON…** save the whole record. A record keeps up to 4 MB unless you change that in **Settings** > **Developer tools** > **Sandboxes**. When it's full, its oldest events go until half is left. It stays on this computer in Quayside's data folder until the sandbox is deleted.

#### Scrub through a run

The lanes work as a scrubber, while the sandbox runs or after it stops. Pointing at them shows the time under the pointer and the CPU and memory then.

- Press a point on the lanes to put the playhead on the nearest event. That event's row is marked in the list and scrolls into view. On a refused request or a failed command, the row opens too.
- Drag across the lanes to pick a stretch of time. The list then shows only the events in it, still filtered by lane and search.

While a moment or a stretch is picked, the lanes and the list hold still as they were. New events keep arriving and **Jump to Live** counts them; press it, or the clear button beside the time picked, to follow the recorder again.

From the keyboard, Tab to the lanes:

| Key | What it does |
|---|---|
| <kbd>←</kbd> <kbd>→</kbd> | The event before or after, among the events the list shows |
| <kbd>Shift</kbd> <kbd>←</kbd> <kbd>→</kbd> | 30 seconds back or on, or the step set in **Settings** > **Developer tools** > **Sandboxes** |
| <kbd>Home</kbd> <kbd>End</kbd> | The first or newest event |
| <kbd>Enter</kbd> | Starts a stretch where the playhead is; move, then <kbd>Enter</kbd> again ends it |
| <kbd>Esc</kbd> | Follows the recorder again |

A screen reader reads the time and the event at the playhead, or a stretch's times and how many events are in it.

The page's address keeps what's picked, as `?at=` or `?from=` and `&to=` with times in milliseconds, so going back returns to it. The tab loads the newest 2,000 events, and **Settings** > **Developer tools** > **Sandboxes** can raise that to 50,000. To scrub further back than that, export the record.

### Hosts a sandbox asks for

::shot sandbox-egress-request | A card saying claude-shop tried to reach pypi.org three times, with Deny, Allow Once and Always for This Sandbox

When a sandbox tries a host that isn't on its list, the gateway refuses it and Quayside asks you: a card on the Sandboxes page and the sandbox's page, a notification on any other page, and a desktop notification when Quayside isn't the window you're in and desktop notifications are on.

| Answer | What happens |
|---|---|
| **Allow Once** | Its next request to that host goes through, within 2 minutes. Run the command again in the sandbox |
| **Always for This Sandbox** | The host joins its list. Its approval stands, since you added the host yourself |
| **Deny** | The host stays refused, and Quayside doesn't ask again until the sandbox restarts |

The gateway takes the new list at once; the sandbox keeps running. A request nobody answers stays refused.

### Ports

**Ports and Limits** opens a port of the sandbox on 127.0.0.1, at the same number or another, so programs on this computer reach it and nothing else does. A server in the sandbox has to listen on `0.0.0.0` to be reached. Each open port is a small BusyBox container named `quayside-sbx-<id>-port-<port>` that forwards to the sandbox. A sandbox made with no network gets its ports only when it's made, which gives it a network of its own with no way out.

### Limits

CPUs, memory, swap (on top of memory, 0 for none) and processes. New values apply at once, or before its next start when its runtime can't change them while it runs; the tab says which. A limit you clear stays on its container until the sandbox gets a new container from a snapshot. Apple's containers take CPU and memory when they're made, and nothing after.

### Snapshots

**Take Snapshot…** copies the sandbox's own disk into an image while it runs, with a note to tell it apart. Shared folders stay on this computer and aren't in it. **Restore…** makes the sandbox's container again from a snapshot, and what changed on its disk since is lost. A snapshot keeps the image's environment, working folder and user, and never a key. A sandbox keeps up to 20, and deleting it deletes them. Apple's containers have no snapshots yet.

### Terminal

**Terminal** opens a shell in the sandbox's working folder. For an agent's sandbox, choose the agent's name above it to run the agent first.

## Hand a sandbox to an agent

**Hand to Agent** in a sandbox's menu makes a key for VS Code, Copilot CLI or Claude Desktop and shows the configuration to add. It runs `quayside mcp --sandbox <id>` with the key in `QUAYSIDE_SANDBOX_KEY`. Keep it in your private settings; don't commit it or paste it into a prompt.

That agent's server offers six tools for that sandbox and nothing else in Quayside: `get_sandbox`, `start_sandbox`, `stop_sandbox`, `exec_in_sandbox`, `expose_port` and `get_flight_record`. Handing it over sets the sandbox to **Allow Changes**, so starting, stopping, running commands and opening ports don't open a dialog. Set it to **Ask First** or **Read Only** in the same dialog or under [Policies](/docs/mcp-server#policies). The policy covers that sandbox only, never its engine.

A new key replaces the old one, and **Revoke Access** ends it; the agent's next call is refused. Other agents see your sandboxes through `list_sandboxes` and the same tools, which ask you first under the sandbox's policy.

## From a terminal

[`quayside sandbox`](/docs/command-line) does the same from a terminal while Quayside runs:

```sh
quayside sandbox presets
quayside sandbox new claude-shop --preset claude-code --folder .
quayside sandbox start claude-shop
quayside sandbox expose claude-shop 5173
quayside sandbox record claude-shop --markdown > record.md
```

`new` saves a sandbox without starting it, and `start` shows what it can reach and asks before it first runs. `--folder` takes a folder on this computer's own drives: one on a network share, a mapped network drive included, is refused with the share's own path, as a sandbox can't share it. `record` prints the flight record's summary and newest events, the whole record with `--markdown`, or every event with `--json`.

## Limitations

- Only HTTP and HTTPS leave a sandbox with listed hosts.
- On Apple containers, Off puts the sandbox alone on a network of its own, and its ports aren't opened on 127.0.0.1: reach it at its own address.
- If the gateway comes back on a new address after the engine restarts, the sandbox says so and has to be made again.
- Windows has no sandboxes in containers on WSL Containers or Docker Desktop yet. Docker Engine in a WSL distro with gVisor installed works, and so do [microVMs](#microvms-on-windows).
- A microVM runs on x64 Windows only, as NVX publishes no Arm64 package for Windows, and only reaches the internet through programs that use its proxy settings.
- Rootless Podman maps 65,536 user IDs to your account unless told more, and the egress gateway's image has files owned by user 584792, so a sandbox with listed hosts doesn't start there. Map more in `/etc/subuid` and `/etc/subgid`, such as `yourname:100000:1000000`, then run `podman system migrate`.
