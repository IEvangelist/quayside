---
title: Container details
share: Logs, a shell, files and live stats for every container
description: One page per container, with its logs, a shell, its files, networks, mounts, live usage and raw inspect output.
---

Open any container from the [Containers](/docs/containers) list to see its details. The header tells you whether it's running, which image it came from, which ports you can open and the command it started with. The tabs below it hold the logs, a shell, the files and the rest.

::shot container-logs | The api container's details, following its logs

## The header and facts

The header shows the container's lamp and state, how long it has been up and when it was created. Its actions change with the state: **Start** when the container is stopped, **Stop** and **Restart** while it runs, and **Open in Browser** when it publishes a web port. With more than one port, **Open in Browser…** asks once which to open and remembers it, as [Ports](/docs/ports#open-in-browser) describes. **Edit…** changes its ports, environment, volumes, command, limits or GPUs, and **More** beside it renames, duplicates, commits or exports the container, as its row menu does on the [Containers](/docs/containers#rename) page.

Under the header is a row of facts about the container:

| Fact | Shows |
|---|---|
| Image | The image it runs, linked to that image's page |
| Endpoints | Each published port as `localhost:18089 → 80/tcp`, which opens in your browser while the container runs. Ports the image exposes that you haven't published are dashed |
| Command | The command it runs, or *Image default* |
| Container ID | The ID in groups of four, with a copy button |
| Restart policy | When the engine restarts it, with an edit button |
| Limits | CPU and memory limits, with an edit button |
| GPUs | For a container with GPUs, which ones and what they give it, such as *Every GPU · CUDA and DirectX 12*, with an edit button. See [GPUs](/docs/gpus) |
| Compose | The app and service it belongs to, if any |

> [!TIP]
> Press <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>F</kbd> to fold the header away so the current tab fills the window, and <kbd>Esc</kbd> to bring it back.

### Editing a container

Most engines can't change a running container's ports or environment in place, so Quayside recreates the container with your changes. It stops and removes the old container, then runs a new one with the same name. Data in named volumes survives, and if the new container fails to start, Quayside puts the old one back.

::engines Edit ports, env, volumes

## Logs

The Logs tab follows the container as it writes, with stdout and stderr merged in the order the lines arrived. Search with <kbd>Ctrl</kbd> <kbd>F</kbd>, and turn **Timestamps** and **Wrap Lines** on or off from the toolbar.

Structured lines get parsed for you. JSON, logfmt, syslog and systemd output (from pino, Serilog, ECS, slog, .NET, OpenTelemetry, journald and others) shows each line's level and message, and you can open a line to see its other fields and filter by any of them. ANSI colors come through, a stack trace folds into the entry that logged it, and **Levels to show** hides the levels you don't care about.

Press <kbd>F8</kbd> to jump to the next error and <kbd>Shift</kbd> <kbd>F8</kbd> to go back to the previous one.

::engines Follow logs with timestamps

## Timeline

::shot container-timeline-logs | Logs Around This for the api container: its logs a minute either side of when it became healthy

The Timeline tab shows what happened to the container and who did it: what the engine reported, such as a crash with its exit code or a health check turning unhealthy, and changes made through Quayside or an agent, such as Apply Changes recreating it with a new image. It appears once the change timeline is on in [Labs](/docs/labs). Quayside keeps a container's timeline under its name, so it carries on after Apply Changes or Watch replaces the container. [App details](/docs/app-details#timeline) describes the entries, **Logs Around This**, **Diagnose From Here** and how long Quayside keeps them.

## Terminal

The Terminal tab opens a shell inside the container. It runs in a pseudo-console, so colors, resizing and exit codes all work. Quayside uses `bash` when the image has it and `sh` when it doesn't. When an image has no shell at all, the tab offers a debug shell instead.

::shot container-terminal | A shell in the api container

Copy with <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>C</kbd> and paste with <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>V</kbd>. <kbd>F6</kbd> moves focus out of the terminal and back to the rest of the page.

::engines Interactive exec terminal

### Debug shells

Distroless and hardened images ship without a shell. When the Terminal tab finds none, it says **This image has no shell** and offers **Open Debug Shell**, with a choice of how BusyBox's tools reach the container:

| Way | What it does | Engines |
|---|---|---|
| Toolbox | Runs BusyBox in a container beside this one, sharing its processes and network. The container's files are at `/target`, and nothing is written into the container. | Docker Engine, Podman |
| Copy In | Copies BusyBox (1.2 MB) into the container at `/.quayside-debug` while the shell is open, and removes it when the shell closes. | Every engine |

::shot container-debug-shell-choose | rates-api has no shell, and on WSL Containers, which can't run a toolbox, Copy In is chosen

Quayside picks Toolbox wherever the engine can run one. A way that can't work for a container stays in the list, turned off, with the reason. WSL Containers has no `--pid` that would let a toolbox join another container's processes. Docker Engine's copy can't write into a container whose root folder is read-only, so only the toolbox works there. On Podman, Copy In uses an in-memory folder mounted with `exec` (such as `--tmpfs /debug:exec`) when the root is read-only. Apple's containers take copied files through the container's own `tar`, so there Copy In works only for an image that has `tar`, which an image without a shell rarely does.

A debug shell's toolbar carries a **DEBUG** chip and says where the container's files are. **Tools** lists what BusyBox has, grouped by what each tool is for, and `busybox --list` prints the rest. The shell runs as root.

::shot container-debug-shell | A toolbox shell in rates-api, listing the container's files at /target, its processes and the port it listens on

For network work, pick **netshoot** as the toolbox image instead of BusyBox. It's about 160 MB, with `curl`, `dig`, `tcpdump`, `nmap`, `iperf3` and more.

::shot container-debug-shell-tools | Tools lists BusyBox's commands by what they're for

A container that has a shell can still get a debug shell, for tools its image leaves out: **Debug Shell…** in the terminal's toolbar, **Debug Shell** in the container's row menu on the Containers page, or **Open Debug Shell in** and the container's name in the command palette.

Nothing is downloaded until you open a debug shell. Toolbox images are pulled the first time, pinned by digest (`busybox:1.37` and `nicolaka/netshoot:v0.17`), and the pull's progress shows under the terminal. Copy In's BusyBox comes from the official `busybox:1.37-musl` image on Docker Hub, through your [network settings](/docs/network-settings), and is checked against its SHA-256 before Quayside keeps it. If Quayside quits, or the container stops, before BusyBox is removed, Quayside removes it the next time it connects to the engine or the container starts.

::engines Debug shell through a toolbox
::engines Debug shell by copying BusyBox in

## Files

The Files tab lists the container's file system. Filter the current folder, type a path with <kbd>Ctrl</kbd> <kbd>L</kbd>, and go back and forward with <kbd>Alt</kbd> <kbd>←</kbd> and <kbd>Alt</kbd> <kbd>→</kbd>. Opening a file previews it, whether it's text, an image or a binary, and <kbd>[</kbd> and <kbd>]</kbd> step to the previous and next file in the folder.

**Upload** copies files and folders into the container, and downloading copies them out to your machine. Deleting asks first and names exactly what it will remove.

::shot container-files | Browsing files inside a container

::engines Browse container files
::engines Download and upload files

## Network

The Network tab lists the networks the container is on, with its address and aliases on each one and the ports it publishes.

You can also trace a request from here. Enter a target such as `db`, `db:5432` or `http://web/health`. From this container's side, Quayside resolves the name, checks for a shared network, looks for a listener, opens a connection and reads the HTTP response. The trace finishes with a sentence that says what's wrong and how to fix it.

::shot container-network | Tracing a request from api to the database

::engines Trace a request

## Storage

The Storage tab lists every folder, volume and in-memory mount the container uses. For each one you can see where it's mounted inside the container, where it comes from on your machine, which other containers mount it and whether a bound folder exists. A volume's size is one click away.

::shot container-storage | The mounts of the db container

## Stats

The Stats tab charts CPU, memory, network in and network out as they change, with the current value, the peak and the running totals. Quayside only polls for usage while the tab is on screen.

::shot container-stats | Live CPU, memory and network usage

::engines Live CPU, memory

A container with an NVIDIA GPU also gets a chart of the GPU's use and one of its memory, read every 2 seconds while the tab is open. See [GPU use](/docs/gpus#gpu-use).

## Inspect

The Inspect tab shows the engine's full JSON description of the container, formatted and searchable. Use it for anything the other tabs don't cover.

::shot container-inspect | Inspect output for a container
