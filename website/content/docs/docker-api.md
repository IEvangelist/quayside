---
title: Docker API and CLI
description: Use the docker CLI, Docker Compose, Testcontainers and VS Code with the engine selected in Quayside, WSL Containers included.
share: The Docker API on every engine Quayside runs, WSL Containers included
---

Quayside serves the Docker Engine API on a named pipe, so Docker clients work with whichever engine is selected in Quayside. That includes the `docker` CLI, Docker Compose, Buildx, Testcontainers, the Docker SDKs and VS Code's container tools. On WSL Containers, which has no Docker API of its own, this is how those tools reach it. The setting is in **Settings** > **Docker API**, and it's on by default.

## Connect a client

::shot settings-docker-api | Settings > Docker API with both pipes listening, the quayside context and the docker CLI download

| Address | When to use it |
|---|---|
| `npipe:////./pipe/docker_engine` | Windows' default Docker pipe. Clients use it with no setup at all. Quayside serves it only while nothing else does, and never where Docker Desktop is installed |
| `npipe:////./pipe/quayside-docker` | Quayside's own pipe, always there while the setting is on. Set `DOCKER_HOST` to it, or use the `quayside` context |

Settings shows both, with whether each is listening and a button to copy its `DOCKER_HOST` value. .NET's Docker client, which Testcontainers for .NET uses, writes a pipe with two slashes (`npipe://./pipe/quayside-docker`) and rejects the docker CLI's four, so each pipe also has a **.NET** button that copies that form. **Create Context** in the same section adds a `quayside` context to the docker CLI, and **Use It** makes it the current one, so `docker context use default` brings back what you had. On macOS and Linux the endpoint is a socket in a folder only you can open, and Settings shows its `unix://` address.

Only your Windows account can open either pipe. Anything that can connect can run containers as you, which is true of every Docker endpoint; turn the setting off if you don't use Docker clients.

## Get the docker CLI

Quayside doesn't need the `docker` CLI. To use one with it, **Settings** > **Docker API** > **Get the docker CLI** downloads the docker CLI 29.10.2, Docker Compose 5.8.1 and Buildx 0.39.1 into Quayside's own folder and checks each against a pinned checksum. It then points Docker at the plugins with `cliPluginsExtraDirs` in `~/.docker/config.json`, so `docker compose` and `docker buildx` work. **Add to PATH** puts the folder on your user `PATH` for new terminals. **Remove** deletes Quayside's copies and undoes both changes.

A docker CLI you installed another way works the same with Quayside's pipe.

## Testcontainers

Testcontainers finds Windows' default pipe by itself, so with Quayside serving it there's nothing to set. On Quayside's own pipe, set `DOCKER_HOST` to `npipe://./pipe/quayside-docker` for Testcontainers for .NET. Clients that follow the docker CLI, such as Testcontainers for Java and Go, take its four-slash form.

On WSL Containers, Testcontainers for .NET 4.17 runs its modules (PostgreSQL and Redis were checked), random host ports with wait strategies, `ExecAsync`, copying and reading files, logs, networks with aliases, bind mounts from this PC, images built from a Dockerfile, and `ExposeHostPortsAsync`. Ryuk, its clean-up container, removes everything when the session ends. Testcontainers starts Ryuk as privileged, which WSL Containers can't do; Ryuk only needs the Docker socket, so Quayside starts it without privileges and says so in the response's warnings. Modules that do need a privileged container, like k3s or Docker-in-Docker, are refused.

`samples/testcontainers` in the repository is the program that checks this, and `cargo test --lib -- --ignored dockerapi::live::live_testcontainers_dotnet` runs it against a private Quayside endpoint.

## On WSL Containers

WSL Containers runs `dockerd` inside its session, and Quayside passes requests to it, so the API is Docker's own: BuildKit builds, `docker exec`, attaching, logs, events and copying files all behave as they do on Docker Engine. A few requests go through `wslc` instead, because WSL Containers has to know about them:

- Creating, starting, stopping, restarting, killing and removing containers. That's how published ports reach Windows and folders from this PC get mounted.
- Creating and removing networks and volumes. WSL Containers only uses ones it made.
- Container lists and inspects show the port and folder on this PC, not the ones inside WSL Containers' VM, so Testcontainers and Compose connect to the right address.

Containers can reach this PC as `host.docker.internal`, including services listening only on `127.0.0.1`, and `extra_hosts` entries with `host-gateway` resolve to the same address. A container can mount `/var/run/docker.sock`, as Testcontainers' Ryuk and Portainer do. Folders from WSL Containers' VM are mounted read-only, so removing their volume can't delete anything in the VM.

What WSL Containers can't do is refused with the reason rather than ignored: privileged containers, devices, the host's process or IPC namespaces, read-only root filesystems, kernel parameters, and pausing. Options it doesn't need, like log drivers and scheduling hints, are listed in the response's warnings, the way Docker reports them.

## On the other engines

Requests go straight to the engine's own API: Docker Engine's through `docker system dial-stdio`, and Podman's through its machine's pipe. When Docker Engine runs in a WSL distro, folders from this PC in a create request become the distro's `/mnt/<drive>` paths.

## Diagnostics

Each request from a Docker client is in **Diagnostics** under **Docker clients**, with its status and how long it took. Health checks and the inspects Compose repeats every second are left out so they don't bury the rest.
