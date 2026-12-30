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
| `npipe:////./pipe/quayside-docker` | Quayside's own pipe, there while the setting is on. Set `DOCKER_HOST` to it, or use the `quayside` context. If another program holds the name, Quayside serves on [a name of its own](#a-pipe-someone-else-holds) instead |

Settings shows both, with whether each is listening and a button to copy its `DOCKER_HOST` value. **Create Context** in the same section adds a `quayside` context to the docker CLI, and **Use It** makes it the current one, so `docker context use default` brings back what you had. On macOS and Linux the endpoint is a socket in a folder only you can open, and Settings shows its `unix://` address, which every client reads.

### Each client's form of a pipe

Docker clients don't agree on how to write a pipe's address. **Copy for…** beside each pipe in **Settings** > **Docker API** gives the form each client reads: four slashes for the docker CLI, Go, Java and Python, two for .NET. Testcontainers for Node.js reads no pipe from `DOCKER_HOST`, so its line says to leave the variable unset, and whether Quayside serves Windows' default pipe, which Node.js finds by itself.

::shot settings-docker-api-copy-for | Copy for on Quayside's pipe: each client's DOCKER_HOST, and what Testcontainers for Node.js does instead

The table comes from running each client against Quayside's pipe on Windows with every spelling in it. The live tests in `src-tauri/src/dockerapi/clients.rs` keep what they found in `src-tauri/tests/golden/docker-clients.json`, and a test fails when this table says otherwise.

| Client | `npipe:////./pipe/…` | `npipe://./pipe/…` | `npipe://localhost/pipe/…` | `npipe://\\.\pipe\…` | `npipe:\\.\pipe\…` | Carries the test's trace |
|---|---|---|---|---|---|---|
| docker CLI 29.10.2 | Yes | No | No | No | No | No |
| Testcontainers for Go 0.45.0 | Yes | No | No | Yes | No | Yes |
| Testcontainers for Java 2.0.5 | Yes | No | No | No | No | No |
| Testcontainers for Python 4.15.0 | Yes | No | No | No | Yes | Yes |
| Testcontainers for .NET 4.17.0 | No | Yes | Yes | No | No | No |
| Testcontainers for Node.js 12.2.3 | No | No | No | No | No | Yes |

A client that can't read the address doesn't always say so. Testcontainers for Go, .NET and Node.js try Windows' default pipe next, and reach whatever serves it, Docker Desktop included. The last column says whether a client's requests carried a test's W3C `traceparent` with OpenTelemetry set up the usual way for its language; [Test sessions](/docs/testcontainers#traces-from-your-tests) has the setup for each.

Quayside reads every spelling in the table wherever it meets an address: `DOCKER_HOST`, a Docker context, `podman info`, k3d's host, and a remote engine's socket you paste. It refuses a pipe on another computer (`npipe://build-box/pipe/docker_engine`) and a name with `..` in it. When Quayside's own `DOCKER_HOST` names a pipe in another spelling (set for Testcontainers for .NET, for example), the docker CLI, k3d and the other tools it runs get the four-slash form they read.

Only your Windows account can open either pipe. Anything that can connect can run containers as you, which is true of every Docker endpoint; turn the setting off if you don't use Docker clients.

Docker clients in a WSL distro can't open a Windows pipe. [Docker inside WSL distros](/docs/wsl-integration) puts a relay in each distro you choose, which answers on a socket there and passes each connection to this pipe.

## A pipe someone else holds

Every account on a Windows computer shares one set of pipe names. When another program has made `\\.\pipe\docker_engine` or `\\.\pipe\quayside-docker` before Quayside starts, Quayside connects to that pipe without sending anything and asks Windows which process serves it: the account it runs as, its integrity level and its program. The line under the pipe in **Settings** > **Docker API** says what Windows answered:

- Docker Desktop, Podman or another program running as you: the line names it, and Quayside leaves the pipe alone.
- A Windows service, or a program an administrator started: Quayside leaves the pipe alone.
- A pipe Windows doesn't let you open, or a holder Windows doesn't describe: the line says Quayside can't tell. It never guesses.

When the holder is another account, or a program running as you below Medium integrity (a sandboxed one), Settings also shows a warning row and the AI page has an [insight](/docs/ai#insights). Docker clients can't check who answers a pipe, so tools that reach that program hand it what they send, `docker login` passwords and build contexts included, and it can answer in Quayside's place.

::shot insight-docker-pipe-taken | The insight on the AI page when another account holds Windows' default Docker pipe, with what it means and Open Docker API Settings

::shot settings-docker-api-taken | Another account holds both pipes: Quayside serves on a pipe of its own, and each warning says what to do

When `\\.\pipe\quayside-docker` is taken, Quayside serves on `\\.\pipe\quayside-docker-` followed by 32 random hex digits, a name nobody else can guess. It keeps the name in `docker-pipe.json` in its data folder, so it stays the same after a restart, and picks a new one if that's taken too. **Where clients connect** lists it with its `DOCKER_HOST` value, and the `quayside` context and [WSL distros](/docs/wsl-integration) follow it. A `DOCKER_HOST` you set to `npipe:////./pipe/quayside-docker` yourself still reaches the other program, so change it to the address Settings lists.

When `\\.\pipe\docker_engine` is taken, Docker tools with no context, and anything else that looks for Windows' default pipe by itself, reach the other program, and Quayside can't change where they connect. **Use Quayside's Context** in the warning does what `docker context use quayside` does. The `quayside` context only ever points at a pipe Quayside holds.

The warning lasts until the other account signs out or the sandboxed program closes. Quayside tries a held pipe again every 30 seconds and takes it once it's free.

## Get the docker CLI

Quayside doesn't need the `docker` CLI. To use one with it, **Settings** > **Docker API** > **Get the docker CLI** downloads the docker CLI 29.10.2, Docker Compose 5.8.1 and Buildx 0.39.1 into Quayside's own folder and checks each against a pinned checksum. It then points Docker at the plugins with `cliPluginsExtraDirs` in `~/.docker/config.json`, so `docker compose` and `docker buildx` work. **Add to PATH** puts the folder on your user `PATH` for new terminals. **Remove** deletes Quayside's copies and undoes both changes.

A docker CLI you installed another way works the same with Quayside's pipe.

## Testcontainers

Testcontainers finds Windows' default pipe by itself, so with Quayside serving it there's nothing to set. On Quayside's own pipe, set `DOCKER_HOST` to the form [**Copy for…**](#each-clients-form-of-a-pipe) gives your library. Testcontainers for Node.js can't read a pipe from `DOCKER_HOST` (its URL parsing drops the `.` in `//./pipe/`), so on Windows it needs Quayside serving the default pipe. On a Mac, set `DOCKER_HOST` to the `unix://` address Settings shows, or use the `quayside` context. Each run then shows up on the [Tests](/docs/testcontainers) page with every container it made.

`samples/testcontainers` in the repository has the same program for .NET, Node.js, Java, Go and Python. Each one runs the PostgreSQL and Redis modules, random host ports with wait strategies, exec, copying and reading files, logs, networks with aliases, bind mounts, an image built from a Dockerfile, and a container reaching a port on the host. Ryuk, Testcontainers' clean-up container, removes everything when the session ends. On WSL Containers the .NET, Java, Go and Python programs pass all of these.

Testcontainers starts Ryuk as privileged, which WSL Containers and Apple's containers can't do. Ryuk only needs the Docker socket, so Quayside starts it without privileges and says so in the response's warnings. Modules that do need a privileged container, like k3s or Docker-in-Docker, are refused.

`cargo test --lib -- --ignored dockerapi::testcontainers` runs every program against a private Quayside endpoint on each engine installed, and `dockerapi::testcontainers::go::podman` runs one. `dockerapi::testcontainers::go::keep::podman` runs it with [Keep Containers](/docs/testcontainers#keep-containers) on, checks that the container whose removal it holds stays, then releases it and expects every check to pass. Each run must also show up as a test session. Apple's containers need a Mac that boots VMs, which GitHub's hosted runners aren't, so the **Apple containers** workflow runs them on a self-hosted Mac when started with **testcontainers** checked.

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

## While the engine rests

With [Resource saver](/docs/engines#resource-saver) on, a request to a resting engine wakes it and waits up to 30 seconds, so `docker ps` or a test run works as though the engine had been up. A request keeps the engine awake until its response ends, apart from `docker events`, which a client can follow for hours. When the engine doesn't wake in time, the request fails with a message that says so and why.

## Diagnostics

Each request from a Docker client is in **Diagnostics** under **Docker clients**, with its status and how long it took. Health checks and the inspects Compose repeats every second are left out so they don't bury the rest.

A request that carries the client's W3C `traceparent` header is recorded in the client's trace, under the client's span, and the engine commands it caused sit under the request. With [OpenTelemetry export](/docs/opentelemetry#a-clients-trace) on, a test's container work shows inside the test's own trace. A missing or malformed header starts a trace of its own. The header, and `tracestate` with it, reaches the engine as the client sent it.
