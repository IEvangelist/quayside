---
title: Dev containers
description: Dev containers from VS Code and the Dev Container CLI, listed with your apps. Open one in VS Code, rebuild it, stop or remove its container, and read what its devcontainer.json sets up.
share: Every dev container on your engine, listed with your apps
---

A dev container is a project's development environment in a container, described by a `devcontainer.json` in the project ([the Dev Container specification](https://containers.dev/implementors/json_reference/)). VS Code's Dev Containers extension and the Dev Container CLI build them. Quayside lists the dev containers on the active engine with your other apps on the [Apps](/docs/apps) page, marked **Dev Container**, and lists the folders you open in Quayside before they're built.

::shot apps-dev-container | The Apps page with four dev containers among the Compose and Kubernetes apps

## Finding dev containers

The Dev Container CLI labels every container it makes with the folder it's for (`devcontainer.local_folder`) and its devcontainer.json (`devcontainer.config_file`). Quayside reads those labels, so a dev container VS Code made last week shows up without you doing anything. Its row shows what it's built from, such as `devcontainers/typescript-node:1-22-bookworm + 2 features`, rather than the made-up name its container got.

**Open Dev Container…** on the Apps page opens a project folder, its `.devcontainer` folder, or a devcontainer.json. You can also drop one of those on the page. Quayside looks for `.devcontainer/devcontainer.json`, `.devcontainer.json`, and `.devcontainer/<name>/devcontainer.json` for a folder with more than one configuration. Each configuration is a dev container of its own, named after its folder, such as `ml-lab (python)`. A folder you open stays listed while it has no container, so you can build it from here. Quayside keeps the last 30 in `devcontainers.json` in its data folder, and **Forget** takes one off the list.

A dev container on Compose (`dockerComposeFile` in its devcontainer.json) is one app: every service its Compose project starts, listed once as the dev container. Its page has a **Services** tab, and Stop and Start act on the whole project.

## A dev container's page

The header has its lamp and the name its devcontainer.json gives it. Below are its folder, its devcontainer.json, the image, Dockerfile or Compose file it's built from, the folder inside the container your project is mounted at (**Workspace**), and its container.

::shot dev-container | A dev container's page: its folder, configuration, image, workspace and container, then its features and lifecycle commands

**Overview** reads the devcontainer.json for you:

- Features, each with the options it sets.
- Lifecycle commands, in the order they run, with when each one runs. `initializeCommand` is marked **This computer**: it runs on your computer, each time before the container is created or started. The rest run inside the container.
- Ports. VS Code forwards the ones in `forwardPorts` to this computer while it's connected; the engine publishes the ones in `appPorts`.
- The VS Code extensions it installs in the container.
- Who it works as, what happens when VS Code closes, the names of the environment variables it sets (never their values), its mounts, extra `docker run` arguments and what it needs from the computer.

**Logs** follows its container's output (every service's, for Compose). With [alert rules](/docs/container-details#alert-rules) on in Labs, a rule made from its **Rules** names the dev container by its folder and configuration file, so it follows the new container after **Rebuild**. **Terminal** opens a shell the way VS Code's terminal does: as its remote user, in its workspace folder. **Config File** shows the devcontainer.json itself. With the [change timeline](/docs/app-details#timeline) on, **Timeline** shows what happened to it, and one rebuild's new container continues the same history.

## Open in VS Code

**Open in VS Code** opens a VS Code window attached to the dev container. Quayside runs VS Code's `code` command with the dev container's `vscode-remote://dev-container+…` link, so a container that isn't there yet is built first, as when you reopen a folder in a container from VS Code. It needs VS Code with the Dev Containers extension. **Copy VS Code Command**, in a dev container's menu, copies the same command to run from a terminal.

## Rebuild

**Rebuild…** builds a new container from the devcontainer.json and starts it in place of the old one. Quayside runs the Dev Container CLI (`devcontainer up --remove-existing-container`), the tool VS Code uses, against the active engine. The dialog lists what's about to happen before anything does: the container it removes, the image it pulls or builds, the features it adds and the lifecycle commands it runs. **Build without the cache** builds every layer again, which picks up a newer base image and newer versions of its features.

::shot dev-container-rebuild | A finished Rebuild: five steps with how long each took, and Open in VS Code

Each step shows how long it took, and **Show Output** has the CLI's output. Rebuild is a job in [Activity](/docs/activity), so **Run in Background** closes the dialog and the page follows it. **Cancel** stops the CLI and everything it started. When a lifecycle command fails, its step says so, the steps after it say they didn't run, and the dialog shows the command's output.

Rebuild deletes anything changed inside the old container outside the workspace folder. Your project folder is mounted from this computer, so it stays as it is. Quayside remembers the folder of a dev container it rebuilds, so it stays listed while it has no container, and after a failure, ready to try again.

### The Dev Container CLI

Rebuild needs the Dev Container CLI. Install it with npm, which comes with [Node.js](https://nodejs.org/) 22.12 or later:

```
npm install -g @devcontainers/cli
```

Until it's installed, the Rebuild dialog says so, with the command to copy, and **Check Again** looks again. **Settings** > **Dev containers** shows the same checklist, with VS Code.

::shot dev-container-no-cli | The Rebuild dialog without the Dev Container CLI: the install command to copy, Node.js found, and Rebuild turned off

The CLI drives a Docker-compatible CLI. On Docker Engine, Docker Desktop and Podman, it uses the engine's own CLI, with the context or host Quayside uses. WSL Containers and Docker Engine in a WSL distro have no CLI on Windows that the Dev Container CLI can use, so Rebuild goes through Quayside's [Docker API](/docs/docker-api) with the docker CLI. Turn the API on in **Settings** > **Docker API**, and get the docker CLI there if you don't have it.

Rebuild mounts the dev container's folder from this computer, so it's off on a [remote engine](/docs/engines#remote-engines), with the reason in the dialog.

## Starting, stopping and removing

Stop and Start act on the dev container's container, or on its whole Compose project, as `docker stop` and `docker start` would. VS Code runs `postStartCommand` when it starts a container itself; Start from Quayside doesn't, and Rebuild runs them all.

**Remove…** deletes its container (for Compose, its containers and network; volumes keep their data). Its folder and devcontainer.json stay. A dev container you opened or rebuilt in Quayside stays listed as Not started; one found only from its container's labels leaves the list with its container.

Rebuild, Stop and Remove are credited to you on the change timeline, or to the agent that asked, as [Apply Changes](/docs/app-details#timeline) is.

## A mistake in devcontainer.json

Quayside reads devcontainer.json the way VS Code does: comments and a comma before a closing `}` or `]` are fine. A file that still isn't valid JSON doesn't stop the list. The dev container shows **Config error** when it has no container, and its page shows the line and column, the lines around it with a caret under the spot, and what's wrong in a sentence, such as "A comma is missing at the end of this line." **Show the File** opens **Config File** with that line marked.

::shot dev-container-config-error | docs-site's page with a missing comma on line 8: the lines around it and a caret where the comma goes

A container that's running keeps running. Rebuild stays off until the file is fixed, since the CLI can't build from it.

## From a terminal

[`quayside devcontainers`](/docs/command-line) lists the dev containers with their state and folder. `quayside devcontainers rebuild` and `quayside devcontainers open` take a dev container's name or its folder, and the folder you're in when you give neither, which they open the way **Open Dev Container…** does when Quayside hasn't seen it:

```text
> quayside devcontainers rebuild
Rebuilding api: Quayside runs the Dev Container CLI, the tool VS Code uses, to build a new container from C:\src\api\.devcontainer\devcontainer.json and start it in place of the old one.
  Remove the old container
  Build the image
  Create and start the container
  Run postCreateCommand
Rebuild api? [y/N] y
✓ Remove the old container        1.2 s
✓ Build the image                 38.4 s
✓ Create and start the container  2.1 s
✓ Run postCreateCommand           12.7 s
Rebuilt api.
```

`--no-cache` builds without the cache, and the CLI's output goes to standard error as it comes. `open` opens the dev container in VS Code and prints the `code` command it ran.

## Agents

The [MCP server](/docs/mcp-server)'s `devcontainers` toolset has `list_dev_containers`, which lists them with what each is built from, its features, ports, lifecycle commands and any mistake in its devcontainer.json, and `rebuild_dev_container`, which always asks you first and shows any `initializeCommand`, since it runs on this computer. Just before the Dev Container CLI runs, Quayside reads devcontainer.json again, with the Dockerfile, compose files and local features it names, and refuses the rebuild if any changed since you were asked. An agent can't rebuild a dev container whose `runArgs` or compose services put it on the host's network or another container's.
