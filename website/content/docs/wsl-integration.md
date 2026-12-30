---
title: Docker inside WSL distros
description: Turn Docker on in a WSL distro, and docker, Docker Compose and Testcontainers there use the engine selected in Quayside. Quayside lists every change first and undoes them when you turn it off.
share: Docker in your WSL distros, on the engine selected in Quayside
---

Docker clients in a WSL distro, such as `docker`, Docker Compose and Testcontainers, connect to a Unix socket, and Quayside's [Docker API](/docs/docker-api) is a Windows named pipe they can't open. **Settings** > **WSL distros** connects them one distro at a time. Turn a distro on, and Quayside puts a small relay in it that answers on a socket in your home folder and passes each connection to Quayside, so Docker in that distro uses whichever engine is selected in Quayside. Switching engines changes nothing inside the distro. WSL distros are on Windows only.

::shot settings-wsl-distros | Settings > WSL distros with Ubuntu-24.04 turned on, and Debian and Alpine off

## Turn a distro on

Settings lists each distro WSL has, with its WSL version, a lamp, and **Default** on the one `wsl` opens. Distros that other programs run for themselves, such as Docker Desktop's, Rancher Desktop's, Podman's machines and Quayside's own Kubernetes, aren't listed.

Turning a distro's switch on changes nothing yet. Quayside looks inside the distro first, starting it if it's stopped, to find your user, your shell and whether the distro runs systemd, then lists each change it will make:

| Change | Where |
|---|---|
| Copy the relay | `~/.quayside/bin/quayside-wsl-relay`, a 619 KB Linux program with no dependencies |
| Point the relay at Quayside | `~/.quayside/relay.conf`, which names Quayside's `quayside.exe` |
| Start the relay with the distro | A systemd user unit, `~/.config/systemd/user/quayside-wsl-relay.service`, in a distro that runs systemd |
| Start the relay when a shell opens | In other distros, Quayside's lines in `~/.bashrc`, `~/.zshrc`, `~/.config/fish/conf.d/quayside.fish` or `~/.profile`, for the shell you use |
| Create the `quayside` Docker context | In `~/.docker/contexts`, for the relay's socket, `~/.quayside/docker.sock` |
| Make `quayside` the current context | `currentContext` in `~/.docker/config.json` |

The choices under the list change it:

| Choice | Does |
|---|---|
| **Make quayside the current Docker context** | On by default. `docker` and Docker Compose reach Quayside without `--context`, and `docker context use default` goes back to the context you had |
| **Set DOCKER_HOST in new shells** | For Testcontainers and other clients that don't read Docker contexts. New shells get `DOCKER_HOST` for the relay's socket, and `TESTCONTAINERS_DOCKER_SOCKET_OVERRIDE=/var/run/docker.sock`, the socket Testcontainers mounts into its Ryuk container |
| **Answer at /var/run/docker.sock** | For tools that only look there. As root, Quayside links `/var/run/docker.sock` to the relay's socket and makes the link again each time the distro starts, with `/etc/tmpfiles.d/quayside-docker.conf` under systemd or a `[boot]` command in `/etc/wsl.conf` without it. It's unavailable when something else answers there, such as Docker Engine installed in the distro or Docker Desktop's WSL integration |

When the docker CLI isn't in the distro, the list says so, with the command that installs it. Testcontainers and the Docker SDKs don't need it.

**Turn On** makes the changes in order and shows each step as it finishes, with how long it took. The last step asks the engine for its version through the relay. When a step fails, Quayside undoes the steps before it, so the distro is as it was, and **Cancel** stops between steps the same way.

::shot settings-wsl-distros-turn-on | Turning Docker on in Alpine, with DOCKER_HOST chosen: every change, before any is made

Then, in the distro:

```sh
docker run --rm alpine echo ok
```

## Turn a distro off

Turning the switch off lists what Quayside changed, and **Turn Off** undoes it: the relay stops, the Docker context you used before is current again, and the `quayside` context, Quayside's lines in your shell profile, the link at `/var/run/docker.sock` and the relay's files go. A file you edited after Quayside wrote it stays as it is, and the result names it. **What Quayside changed**, under a distro that's on, shows the same list.

Quayside keeps the list in `wsl-integration.json` in its data folder. When a distro that's on is unregistered from WSL, Settings lists it on its own, with **Forget** to drop it from the list.

## Test a distro

**Test** checks a distro that's on, from the inside:

| Step | Passes when |
|---|---|
| Distro running | The distro starts |
| WSL interop | Windows programs can run in it, which the relay needs to start Quayside's bridge |
| Relay | The relay runs and answers. Quayside starts it when it isn't running |
| Docker through Quayside | The engine answers through the relay, with its version and how long it took |
| docker CLI | `docker version` works. It's a warning when the docker CLI isn't installed |

When Quayside has a newer relay than the distro, or has moved since the distro was turned on, the lamp reads **Update needed**, and **Update Relay** sets the distro up again with the same choices. When the relay doesn't answer, the lamp reads **Problem**, and **Set Up Again** does the same.

::shot settings-wsl-distros-test | A test of Ubuntu-24.04, with Quayside offering a newer relay

## The relay and the bridge

The relay listens on `~/.quayside/docker.sock`, which only your user can open. With the first connection, it starts `quayside.exe wsl-bridge` through WSL interop and carries every connection over that one process at once. The bridge opens a connection to Quayside's Docker API pipe for each one, so requests from the distro reach the engine the way the docker CLI's do on Windows, and appear in [Diagnostics](/docs/diagnostics) under **Docker clients**. The bridge exits after a minute without connections, and the relay sleeps until the next one, so a distro whose Docker is idle costs nothing on Windows.

::diagram wsl-relay | A Docker client in a WSL distro reaches the engine through the relay, the bridge and Quayside's Docker API

On a test PC, a new connection through the relay took under 2 ms longer than the same connection made on Windows, and the first one, which starts the bridge, about a tenth of a second. `docker load` of a 200 MB image ran at about 80 MB/s from the distro, no slower than the docker CLI on Windows reaching the same engine.

Docker in the distro works while Quayside runs with its Docker API on. Otherwise `docker` there says "Quayside isn't running, or its Docker API is off. Open Quayside to use Docker from this distro."

## Folders in the distro

`docker run -v $(pwd):/app` and Compose's `volumes:` name folders in the distro, which the engine can't see as they are, so Quayside makes each one reachable:

| Engine | A folder from the distro reaches it |
|---|---|
| WSL Containers | Through Windows, as `\\wsl.localhost\<distro>\<path>` |
| Docker Desktop, or Docker Engine in another distro | Shared under `/mnt/wsl/quayside/mounts`, which every WSL 2 distro sees. Quayside makes the bind mount there as root when the container is created, and again when it starts after WSL restarted |
| Docker Engine in the same distro | As it is |

Folders on a Windows drive, such as `/mnt/c/src`, reach every engine as Windows folders. A container that mounts the relay's socket to drive Docker, as Testcontainers' Ryuk does, gets the engine's socket. Podman can't mount a distro's folders through Quayside yet, so it refuses with the reason rather than mount an empty folder. Turning Docker off in the distro stops sharing its folders.

## Docker Engine in a WSL distro

When the engine selected in Quayside is Docker Engine in a WSL distro, and Docker is on in a distro here, Quayside shares Docker Engine's socket at `/mnt/wsl/quayside/docker.sock`, a folder every WSL 2 distro sees. Relays in distros whose user can open that socket connect there directly instead of going through Quayside, and the rest go through Quayside as before. Requests that take this path don't appear in Diagnostics, and Settings says so while it's in use. Selecting another engine stops sharing the socket.

[Troubleshooting](/docs/troubleshooting#docker-in-a-wsl-distro-doesnt-answer) covers the messages Docker in a distro can show.
