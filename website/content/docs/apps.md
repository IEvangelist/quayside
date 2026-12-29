---
title: Apps
description: Open a compose.yaml as an app, then start, stop, restart and apply changes to all of its services together, with checks before it starts.
share: Run a whole Compose stack from its compose.yaml
---

An app is a set of services described in a compose.yaml. The Apps page lists the apps Quayside knows about, and you start or stop each one as a whole. Open it from **Apps** in the sidebar or **Go to Apps** in the [command palette](/docs/command-palette). Select an app to open its page, covered in [App details](/docs/app-details).

::shot apps | Two Compose apps and two Kubernetes apps, one of them in trouble

## Opening a compose file

Select **Open Compose File…** and choose a `.yaml` or `.yml` file, or drop a compose.yaml (or a folder with one in it) anywhere on the page. Quayside reads the file, adds the app to the list and opens it. If the file can't be read as an app, a notification says why.

A project without a compose file yet can get one: **Containerize a Folder…**, on this page while it has no apps or in the command palette, drafts a `compose.yaml` with a Dockerfile, then builds and runs the app (see [Containerize a folder](/docs/containerize)).

Apps you started with Compose outside Quayside appear too, found through their containers. When those containers don't record where the compose file is, the app's page says *Started outside Quayside* and offers **Open Compose File…**. Until you open the file, **Start** only starts the containers that already exist, and **Apply Changes** and **Pull Images** aren't available.

## The list

| Column | Shows |
|---|---|
| App | The app's name and its folder (for a Kubernetes app, its namespace and context). Apps published from Aspire carry an *Aspire* mark, apps on a cluster a *Kubernetes* one, and dev containers a *Dev Container* one |
| Status | The app's lamp |
| Services | Up to six services, each with a dot for its state, then a count of the rest. For a dev container with one container, what it's built from |

The filter box matches app names, folders, namespaces and service names. Each row has a start or stop button and a **More actions** menu with **Open in Browser** (when a running service publishes a web port), **Restart**, **Pull Images**, **Show in Folder** and **Remove…**. An app with no containers yet has **Forget** in place of **Remove…**, which takes it off the list.

The status lamp reads the whole app:

| Lamp | Means |
|---|---|
| Not started | None of its containers exist yet |
| Running | Every service runs and every init container finished |
| Starting | Services are still starting |
| *2 of 5 running* | Some of its long-running services are up |
| Stopped | Its containers exist but none is running |
| Unhealthy | A service is failing its health check |
| Init failed | An init container exited with an error |
| File missing | The compose file isn't where it was |
| Worktree missing | A [stack's](#parallel-stacks) git worktree was deleted, and nothing of it runs |

## Starting, stopping and applying changes

The app's page has **Start**, **Stop**, **Restart** and **Apply Changes** in its header. **Start** creates and starts everything in the compose file. Once every service runs, the button becomes **Open in Browser** if a service publishes a web port. After you edit the compose file, **Apply Changes** updates the running app to match it.

Each action runs as a job in [Activity](/docs/activity), where you can follow its output or cancel it. While it runs, the app's lamp names the action and the page header shows the latest line of output.

**Remove app** (the trash button on the app's page) and **Remove…** in the list delete the app's containers and networks after you confirm. Volumes keep their data, and starting the app again recreates the rest.

Apps with `develop.watch` rules also get a **Watch** switch, which syncs, restarts or rebuilds services as you save. [App details](/docs/app-details) covers the Watch tab.

::engines Watch and rebuild

## Compose files Quayside reads

Quayside reads the compose file the way `docker compose` does. Next to the file you open, it merges `compose.override.yaml` (or `docker-compose.override.yml`), then any files `COMPOSE_FILE` names in the folder's `.env`. It follows `include:` and `extends:` too.

| Setting | On every engine |
|---|---|
| `profiles` | Services in a profile start only when it's on. Turn profiles on with the **Profiles** button in the app's header, or with `COMPOSE_PROFILES`; **Apply Changes** then starts or removes their services |
| `secrets`, `configs` | Copied into the container, read-only, before it starts: secrets at `/run/secrets/<name>`, configs at `/<name>`, or each one's `target`. A change to the file takes effect when the container is recreated |
| `scale`, `deploy.replicas` | One container per replica, named `<app>-<service>-<n>`. A smaller count removes the extra ones. Replicas can't share a fixed host port or a `container_name` |
| `pull_policy` | `always` pulls on every start, `never` refuses to start without the image, `build` builds every time, and `missing` (the default) pulls or builds only what isn't there |
| `post_start`, `pre_stop` | Run in the container with `exec` after it starts and before it stops. A failing `pre_stop` hook is logged and the container still stops |
| `depends_on` with `restart: true` | The service is recreated whenever the service it depends on is |
| `depends_on` with `required: false` | A dependency that isn't in the file is skipped |
| `extra_hosts`, `dns`, `cap_add`, `ulimits`, `stop_grace_period`, `shm_size`, `gpus`, `platform` | Passed to the engine |

WSL Containers has no way to set `privileged`, `init`, `read_only`, `security_opt`, `sysctls` or `devices`, so a service that uses them doesn't start there, and the checks say so first. It also has no `--add-host`: Quayside writes `extra_hosts` and `host.docker.internal` into the container's hosts file after each start.

## Checks before starting

Starting an app from its compose file runs its checks first. They look for missing variables and env files, bind-mounted files and folders that don't exist, ports already taken, services that don't wait for a health check, images built for another processor, settings the engine can't apply, [GPUs](/docs/gpus#in-compose-files) the engine can't give, replicas that can't share a port, and secrets, networks or volumes that aren't defined or don't exist.

When a check finds a problem that will likely stop the app from starting, Quayside asks before going ahead. The dialog lists each problem with its fix, and **Start Anyway** starts the app as written. Warnings and notes don't interrupt the start. If the checks can't run at all, the app starts and the engine reports any error itself.

::diagram app-start-checks | Only a likely blocker stops to ask

> [!TIP]
> The app's Checks tab runs the same checks without starting anything, with a fix to copy for each finding.

## From a terminal

[`quayside apps`](/docs/command-line) lists the apps on the engine in use with their state, ports and compose file. `quayside apps up` starts the app in the folder you're in, or the one you name by its name, its compose file or its folder, after the same checks; when they find a problem it lists them and asks. `down`, `start`, `stop` and `restart` do what the page's buttons do, and each prints the containers' steps as they happen:

```text
> quayside apps down shop
Removing shop deletes its containers (shop-web-1, shop-db-1) and networks. Volumes keep their data, and starting the app again recreates everything else.
Remove shop? [y/N] y
web | removed
db | removed
Network shop_default | removed
Removed shop.
```

`down --volumes` deletes the app's volumes and their data too. <kbd>Ctrl</kbd> <kbd>C</kbd> cancels an action as **Cancel** in Activity does, and `--json` prints what the app answered for scripts.

## Running on another engine

A compose file that runs on one engine can fail on another: WSL Containers refuses `privileged` and `init`, and Apple's containers run no health checks. The chips under an app's header say how it runs on each engine, such as *WSL Containers: 1 blocker* or *Docker: ready*, and its [Portability tab](/docs/app-details#portability) lists what to change, with the changes Quayside can make to the file for you.

Switching engines asks first when an app on the engine in use has a blocker on the new one, and lists each blocker with its fix. **Switch Anyway** switches, and with nothing in the way the switch happens at once, as before. [Move to another engine](/docs/engines#move-to-another-engine) shows the same verdicts for what you move.

## Init and sidecar containers

Quayside gives each service a role. An init container, such as a database migration, runs once before the services that wait on it. Its lamp reads *Completed*, or *Failed* with its exit code, where another container would read Exited. A sidecar shares another service's network (`network_mode: service:web`) and is listed right after that service. In the Services tab its Ports column reads *Uses web's*.

An app counts as running once its other services are up and every init container has completed, so finished init steps don't make it look partly running. The page header keeps count, as in *2 of 2 init steps done*.

## Apps from Aspire

**Publish from Aspire…** opens [Deploy](/docs/deploy), which publishes an Aspire AppHost to Docker Compose. Aspire writes the compose file to an `aspire-output` folder, and apps opened from there carry the *Aspire* mark in the list and run like any other app.

## Parallel stacks

People and coding agents often work on several branches at once, each in its own git worktree (`git worktree add`). Every worktree has its own copy of the compose.yaml, and every copy asks for the same project name and the same host ports, so only one of them can run at a time. With **Parallel stacks** on in [Labs](/docs/labs), a compose file in a linked worktree runs as a stack of its own, beside the main checkout's app:

| | The main checkout | A worktree on `feature/cart` |
|---|---|---|
| Project name | `shop` | `shop-feature-cart` |
| Host ports | 8080 and 3000 | 43080 and 43000, on 127.0.0.1 |
| Networks and volumes | `shop_default`, `shop_data` | `shop-feature-cart_default`, `shop-feature-cart_data` |
| A `container_name` the file sets | `shop-api` | `shop-api-feature-cart` |

The project name is the one the file gives, then the branch. A file at the top of a worktree that doesn't set `name:` takes the repository's name, since Compose would otherwise name it after the worktree's folder. A worktree with a detached HEAD uses git's name for the worktree instead of a branch. A stack keeps the name it was made with when its worktree changes branch.

::shot apps-stacks | The shop's repository on the Apps page: the main checkout, then two worktree stacks with their branches and ports, and one whose worktree is gone

### Ports

Each stack gets a block of 100 ports between 40000 and 48999, picked from its repository and worktree, and each port keeps its last two digits where it can: in the block that starts at 43000, web's 8080 becomes 43080 and api's 3000 becomes 43000. Quayside keeps what each stack was given with the app, so a stack has the same ports every time it starts, on every engine, and no two stacks get the same port. A port the file publishes without an address opens on 127.0.0.1, so a stack answers on this computer only. A port with no host port in the file is left for the engine to pick, as before.

When a stack starts and another program holds one of its ports, or Windows reserved it, that port moves to a free one in the same block and the stack's other ports stay where they are. The start's output names the port, what holds it and where it moved.

### Services that need each other's ports

Every service in a stack gets a variable for each service's host port: `QUAYSIDE_PORT_<SERVICE>` for the first port the service publishes, and `QUAYSIDE_PORT_<SERVICE>_<PORT>` for each of its ports, with `_UDP` after a UDP one. A page that calls its API from the browser can build the API's address from them. The compose file can use the same names, with a default for when it runs outside a stack:

```yaml
services:
  web:
    environment:
      API_URL: http://localhost:${QUAYSIDE_PORT_API:-3000}
```

### On the Apps page

A repository with a stack gets a bay of its own on the Apps page: its main checkout's app first, with its branch, then a row for each stack with a **WORKTREE** chip, its branch and each port with the port it moved to. Other apps stay below, under **Other apps**. A stack's page adds **Worktree**, its branch and repository, and **Stack ports** to its facts. While the stack runs, each port opens in your browser from there.

::shot app-stack | shop-feature-cart's page: the WORKTREE chip and branch beside its lamp, then its branch and repository and its ports with the ports they moved to

A stack whose worktree was deleted reads **Worktree missing** and can't start again, since its compose file went with the worktree. **Remove Stack and Its Volumes** deletes its containers, networks and volumes, with the data in them, and forgets the stack and its ports. Quayside finds what to delete from what it kept about the stack, since the compose file went with the worktree. The same item is in the **More actions** menu of every stack.

### From a terminal

The terminal button on **Stack ports** (**Copy Compose Command**) writes the stack's changes into a Compose override file in Quayside's data folder, then copies the command that merges it after the app's own files:

```sh
docker compose -p shop-feature-cart -f compose.yaml -f ~/.quayside/stacks/shop-feature-cart.yaml up -d
```

The override replaces the stack's ports with `!override`, which needs Docker Compose 2.24 or later. A stack started this way is the same one the Apps page lists.

### Agents

An agent working in a worktree can give [`start_app`](/docs/mcp-server) a path in it, such as the folder it works in, and Quayside starts that worktree's stack. You're asked first, as for any start, and the question names the stack and its ports. With the flag on, the `stacks` toolset's `get_stack` tells an agent which app a worktree runs as and where each of its services listens. An agent's start runs only the files you were asked about: if the compose file, an env file or an override changes before it runs, Quayside refuses it and names the file, and a service on the host's network or another container's is refused for agents (see [Starts that reach this computer](/docs/mcp-server#starts-that-reach-this-computer)).

### With the flag off

Turning Parallel stacks off stops new stacks. A compose file in a worktree then runs under the name and ports its file gives, as the main checkout's app does, so the two can't run at once; its page says so, with **Turn On in Labs**. A stack you already have keeps its name and ports until you remove it, so nothing it made is left behind under a name Quayside no longer uses.

## Kubernetes apps

Apps on a Kubernetes cluster show in the same list, marked *Kubernetes* with their namespace and context. Choose the context with the **Kubernetes** button in the page header. [Kubernetes apps](/docs/kubernetes) covers how Quayside finds them and what you can do with them. To run a Compose app on a cluster, **Preview for Kubernetes…** turns it into Kubernetes objects and says what changes on the way: see [Compose to Kubernetes](/docs/compose-to-kubernetes).

## Dev containers

Dev containers that VS Code or the Dev Container CLI made show in the same list, marked *Dev Container*, with what each is built from. **Open Dev Container…** in the page header lists a project folder's dev containers before they're built, and dropping a `.devcontainer` folder or a devcontainer.json on the page does the same. [Dev containers](/docs/dev-containers) covers opening them in VS Code, Rebuild and the rest.
