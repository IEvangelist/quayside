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

## Running on another engine

A compose file that runs on one engine can fail on another: WSL Containers refuses `privileged` and `init`, and Apple's containers run no health checks. The chips under an app's header say how it runs on each engine, such as *WSL Containers: 1 blocker* or *Docker: ready*, and its [Portability tab](/docs/app-details#portability) lists what to change, with the changes Quayside can make to the file for you.

Switching engines asks first when an app on the engine in use has a blocker on the new one, and lists each blocker with its fix. **Switch Anyway** switches, and with nothing in the way the switch happens at once, as before. [Move to another engine](/docs/engines#move-to-another-engine) shows the same verdicts for what you move.

## Init and sidecar containers

Quayside gives each service a role. An init container, such as a database migration, runs once before the services that wait on it. Its lamp reads *Completed*, or *Failed* with its exit code, where another container would read Exited. A sidecar shares another service's network (`network_mode: service:web`) and is listed right after that service. In the Services tab its Ports column reads *Uses web's*.

An app counts as running once its other services are up and every init container has completed, so finished init steps don't make it look partly running. The page header keeps count, as in *2 of 2 init steps done*.

## Apps from Aspire

**Publish from Aspire…** opens [Deploy](/docs/deploy), which publishes an Aspire AppHost to Docker Compose. Aspire writes the compose file to an `aspire-output` folder, and apps opened from there carry the *Aspire* mark in the list and run like any other app.

## Kubernetes apps

Apps on a Kubernetes cluster show in the same list, marked *Kubernetes* with their namespace and context. Choose the context with the **Kubernetes** button in the page header. [Kubernetes apps](/docs/kubernetes) covers how Quayside finds them and what you can do with them. To run a Compose app on a cluster, **Preview for Kubernetes…** turns it into Kubernetes objects and says what changes on the way: see [Compose to Kubernetes](/docs/compose-to-kubernetes).

## Dev containers

Dev containers that VS Code or the Dev Container CLI made show in the same list, marked *Dev Container*, with what each is built from. **Open Dev Container…** in the page header lists a project folder's dev containers before they're built, and dropping a `.devcontainer` folder or a devcontainer.json on the page does the same. [Dev containers](/docs/dev-containers) covers opening them in VS Code, Rebuild and the rest.
