---
title: Docker API and CLI
description: Use the docker CLI, Docker Compose, Testcontainers and VS Code with the engine selected in Quayside, WSL Containers and Apple's containers included.
share: The Docker API on every engine Quayside runs, WSL Containers included
---

Quayside serves the Docker Engine API on a named pipe, so Docker clients work with whichever engine is selected in Quayside. That includes the `docker` CLI, Docker Compose, Buildx, Testcontainers, the Docker SDKs and VS Code's container tools. On WSL Containers and Apple's containers, which have no Docker API of their own, this is how those tools reach them. The setting is in **Settings** > **Docker API**, and it's on by default.

::diagram docker-api | Each engine gets the request its own way; the client sees Docker's API on all four

## Connect a client

::shot settings-docker-api | Settings > Docker API with both pipes listening, the quayside context and the docker CLI download

| Address | When to use it |
|---|---|
| `npipe:////./pipe/docker_engine` | Windows' default Docker pipe. Clients use it with no setup at all. Quayside serves it only while nothing else does, and never where Docker Desktop is installed |
| `npipe:////./pipe/quayside-docker` | Quayside's own pipe, always there while the setting is on. Set `DOCKER_HOST` to it, or use the `quayside` context |

Settings shows both, with whether each is listening and a button to copy its `DOCKER_HOST` value. .NET's Docker client, which Testcontainers for .NET uses, writes a pipe with two slashes (`npipe://./pipe/quayside-docker`) and rejects the docker CLI's four, so each pipe also has a **.NET** button that copies that form. **Create Context** in the same section adds a `quayside` context to the docker CLI, and **Use It** makes it the current one, so `docker context use default` brings back what you had. On macOS and Linux the endpoint is a socket in a folder only you can open, and Settings shows its `unix://` address.

Only your Windows account can open either pipe. Anything that can connect can run containers as you, which is true of every Docker endpoint; turn the setting off if you don't use Docker clients.

Docker clients in a WSL distro can't open a Windows pipe. [Docker inside WSL distros](/docs/wsl-integration) puts a relay in each distro you choose, which answers on a socket there and passes each connection to this pipe.

## Get the docker CLI

Quayside doesn't need the `docker` CLI. To use one with it, **Settings** > **Docker API** > **Get the docker CLI** downloads the docker CLI 29.10.2, Docker Compose 5.8.1 and Buildx 0.39.1 into Quayside's own folder and checks each against a pinned checksum. It then points Docker at the plugins with `cliPluginsExtraDirs` in `~/.docker/config.json`, so `docker compose` and `docker buildx` work. **Add to PATH** puts the folder on your user `PATH` for new terminals. **Remove** deletes Quayside's copies and undoes both changes.

A docker CLI you installed another way works the same with Quayside's pipe.

## Testcontainers

Testcontainers finds Windows' default pipe by itself, so with Quayside serving it there's nothing to set. On Quayside's own pipe, set `DOCKER_HOST` to `npipe://./pipe/quayside-docker` for Testcontainers for .NET. Testcontainers for Java, Go and Python take the docker CLI's four-slash form. Testcontainers for Node.js can't read a pipe from `DOCKER_HOST` (its URL parsing drops the `.` in `//./pipe/`), so on Windows it needs Quayside serving the default pipe. On a Mac, set `DOCKER_HOST` to the `unix://` address Settings shows, or use the `quayside` context.

`samples/testcontainers` in the repository has the same program for .NET, Node.js, Java, Go and Python. Each one runs the PostgreSQL and Redis modules, random host ports with wait strategies, exec, copying and reading files, logs, networks with aliases, bind mounts, an image built from a Dockerfile, and a container reaching a port on the host. Ryuk, Testcontainers' clean-up container, removes everything when the session ends. On WSL Containers the .NET, Java, Go and Python programs pass all of these.

Testcontainers starts Ryuk as privileged, which WSL Containers and Apple's containers can't do. Ryuk only needs the Docker socket, so Quayside starts it without privileges and says so in the response's warnings. Modules that do need a privileged container, like k3s or Docker-in-Docker, are refused.

`cargo test --lib -- --ignored dockerapi::testcontainers` runs every program against a private Quayside endpoint on each engine installed, and `dockerapi::testcontainers::go::podman` runs one. Apple's containers need a Mac that boots VMs, which GitHub's hosted runners aren't, so the **Apple containers** workflow runs them on a self-hosted Mac when started with **testcontainers** checked.

## On WSL Containers

WSL Containers runs `dockerd` inside its session, and Quayside passes requests to it, so the API is Docker's own: BuildKit builds, `docker exec`, attaching, logs, events and copying files all behave as they do on Docker Engine. A few requests go through `wslc` instead, because WSL Containers has to know about them:

- Creating, starting, stopping, restarting, killing and removing containers. That's how published ports reach Windows and folders from this PC get mounted.
- Creating and removing networks and volumes. WSL Containers only uses ones it made.
- Container lists and inspects show the port and folder on this PC, not the ones inside WSL Containers' VM, so Testcontainers and Compose connect to the right address.

Containers can reach this PC as `host.docker.internal`, including services listening only on `127.0.0.1`, and `extra_hosts` entries with `host-gateway` resolve to the same address. A container can mount `/var/run/docker.sock`, as Testcontainers' Ryuk and Portainer do. Folders from WSL Containers' VM are mounted read-only, so removing their volume can't delete anything in the VM.

What WSL Containers can't do is refused with the reason rather than ignored: privileged containers, devices, the host's process or IPC namespaces, read-only root filesystems, kernel parameters, and pausing. Options it doesn't need, like log drivers and scheduling hints, are listed in the response's warnings, the way Docker reports them.

## On the other engines

Requests go straight to the engine's own API: Docker Engine's through `docker system dial-stdio`, and Podman's through its machine's pipe. When Docker Engine runs in a WSL distro, folders from this PC in a create request become the distro's `/mnt/<drive>` paths. A container that mounts the socket or pipe a client reached Quayside on, as Testcontainers' Ryuk does, gets Docker Engine's `/var/run/docker.sock` instead, because Quayside's socket answers only you and Ryuk runs as root. Podman's API lists its default network as `bridge` but only creates containers on it by its own name, so a create that names `bridge` gets `podman`.

A [remote engine](/docs/engines#remote-engines) in use answers here too: requests go over SSH to `docker system dial-stdio` or `podman system dial-stdio` on its host. Folders in a create request are folders on that host, since this computer's don't reach it.

## On Apple containers

Apple's `container` has no Docker API, so on a Mac with Apple silicon Quayside answers Docker's API for it. Each request becomes `container` commands, and their output comes back in Docker's shapes. Quayside's own screens go through the same translation with its copy of the docker CLI, so a container made with `docker run` or Compose shows up in Quayside, and one made in Quayside shows up in `docker ps`.

- Creates map Docker's options onto `container create`: ports, environment, labels, folders from this Mac, named volumes (made when missing), tmpfs, networks with aliases, CPUs, memory, capabilities, DNS, ulimits, `--init` and read-only root filesystems. A port published without a host port gets a free one on this Mac.
- Logs, attach, `exec` with or without a terminal, copying files in and out, stats, events, waits, pulls, pushes, tags, saves, loads, commits and builds work. Builds run on Apple's builder; the docker CLI uses its classic builder for them, because BuildKit's session protocol isn't there.
- Containers reach this Mac as `host.docker.internal`, and `extra_hosts` entries are written to their hosts file after each start.
- A container that mounts the Docker socket, like Testcontainers' Ryuk, gets `DOCKER_HOST` pointing at a Docker API Quayside opens on TCP for Apple's container networks, because a VM can't share a socket from this Mac. Quayside answers only addresses on those networks. Ryuk runs without the privileges it asks for, as on WSL Containers.
- Files copied into a container before it starts, which Testcontainers does, go in as it starts.

Some differences from Docker stay visible:

- Apple doesn't keep exit codes, so `docker wait` and `docker run` report 0. An `exec`'s exit code is real.
- Logs have one stream, so stderr arrives as stdout, and timestamps are the time Quayside read the line.
- Restart policies and health checks are ignored with a warning, and anonymous volumes become tmpfs mounts.
- Privileged containers, devices, host networking, shared namespaces and kernel parameters are refused with the reason. So are pausing, renaming, updating a container in place, and joining or leaving a network after the container is created.
- Image saves are OCI archives, and `docker import` isn't available.
- Containers find each other by name only once Apple has a DNS domain, set up as [Apple's networking guide](https://github.com/apple/container/blob/main/docs/networking.md) describes: a `[dns] domain` in `~/.config/container/config.toml`, then `sudo container system dns create <domain>`. Network aliases, like Compose's service names, then answer on their own network. Without a domain, containers are still created, with a warning.
- Apple keeps every name unique across all containers, so replicas can't share an alias. Compose recreates a changed service by renaming its new container, which Apple can't do, so run `docker compose down` before `up` after changing one.

GitHub's macOS runners can't boot VMs, so the **Apple containers** workflow (`.github/workflows/apple-container.yml`) checks everything short of a running container on each change, with the real docker CLI and Compose: images, networks, volumes, creating containers and Compose projects. On a Mac that boots them, `cargo test --lib -- --ignored dockerapi::apple::live` runs the rest: starting, `exec`, copying, logs, stats and `docker run`.

## Diagnostics

Each request from a Docker client is in **Diagnostics** under **Docker clients**, with its status and how long it took. Health checks and the inspects Compose repeats every second are left out so they don't bury the rest.
