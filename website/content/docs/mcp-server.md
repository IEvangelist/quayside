---
title: MCP server
description: Let GitHub Copilot, Claude or any MCP client read your containers through Quayside, and change them only after you allow it.
card: mcp-confirm
share: Your agent can see your containers. You decide what it changes.
---

Quayside is an MCP server. Turn it on and the agent you already use, GitHub Copilot in VS Code or the CLI, Claude Desktop, or any other MCP client, can list your containers and apps, read their logs, check an app before it starts and read your vulnerability scans. Anything that changes something waits for you to allow it in Quayside first.

::shot ai-agents | The Agents section of the AI page: the server on, an agent connected and its recent calls

## Turn it on

Open the **AI** page (<kbd>Ctrl</kbd> <kbd>I</kbd>) and switch on **MCP server** in the Agents section. Nothing listens on the network: agents start Quayside with `mcp` as its argument, and that process reaches the running app through a channel only your account can open: a named pipe on Windows, or a Unix socket in a private folder on macOS and Linux. Quayside has to be running with the server on.

When your organization turns the server on or off through [managed settings](/docs/managed-settings), the switch shows a lock and "Set by your organization", and you can't change it here.

## Add Quayside to your agent

The Agents section has **Add to VS Code**, **Add to Copilot CLI** and **Add to Claude Desktop**. VS Code opens the server for you to review and install. For the Copilot CLI and Claude Desktop, Quayside writes its own entry into the agent's configuration file and leaves every other server in it alone; start a new Copilot CLI session or restart Claude afterwards. When an agent runs Quayside from an older location, the button reads **Update**.

To do it by hand, open **Copy the configuration yourself** in the Agents section. It shows each agent's configuration with the real path to Quayside on your PC and a copy button. It looks like this for VS Code, in `.vscode/mcp.json` or your user configuration (run **MCP: Open User Configuration**):

```json
{
  "servers": {
    "quayside": {
      "type": "stdio",
      "command": "C:\\Users\\you\\AppData\\Local\\Quayside\\quayside.exe",
      "args": ["mcp"]
    }
  }
}
```

| Agent | Where the configuration goes |
|---|---|
| VS Code | `.vscode/mcp.json` in a workspace, or **MCP: Open User Configuration** for every workspace |
| GitHub Copilot CLI | `~/.copilot/mcp-config.json` (`%USERPROFILE%\.copilot\mcp-config.json` on Windows), or `/mcp add` in the CLI |
| Claude Desktop | `claude_desktop_config.json` (**Settings** > **Developer** > **Edit Config**), then restart Claude |

## The MCP Registry

Quayside is listed in the [official MCP Registry](https://registry.modelcontextprotocol.io) as `io.github.IEvangelist/quayside`, from 0.12.0 on, and each Stable release updates the listing. MCP clients and catalogs that read the registry can find Quayside there. The server runs inside Quayside, so the listing has no package to install: it links to this page, where the steps above add Quayside to your agent.

## Tools load as the agent needs them

An agent starts with Quayside's core tools: engines, insights, containers, logs, apps, recent events, `show_in_quayside`, and starting, stopping and restarting containers and apps. When it needs more, it calls `load_toolset` with one or more groups:

| Toolset | Tools |
|---|---|
| `apps` | App notes, preflight, how an app runs on each engine, compose files and edits, applying changes, services, scaling, opening and removing apps |
| `images` | Images, layers, efficiency, readiness, registry manifests, packages, comparisons, update checks and updates, pulls, removal and scans |
| `builds` | Build history, Dockerfile checks, rebuilds, the build cache and disk use |
| `network` | Networks and creating them, ports, network findings, request traces, Network Doctor, the proxy and registry mirrors |
| `system` | Volumes and their save points, container stats, GPUs, running and removing containers, and commands in containers |
| `containers` | Renaming a container, and committing one to an image |
| `sandbox` | The sandboxes you made: starting and stopping one, commands in it, opening its ports on 127.0.0.1, and its [flight record](/docs/sandboxes#flight-recorder) |
| `templates` | The [template](/docs/templates) catalog, what's launched from it, and launching a template |
| `craft` | [Containerize a folder](/docs/containerize#agents): a Dockerfile, `.dockerignore` and `compose.yaml` drafted for a project folder, and writing them |
| `bake` | [Bake](/docs/builds#bake): a `docker-bake.hcl`, `docker-bake.json` or Compose file's targets, groups and variables, and baking them |
| `timeline` | `get_timeline`: what changed on an app or a container and who did it, newest first, while the [change timeline](/docs/app-details#timeline) is on in [Labs](/docs/labs) |
| `remote` | The [remote engines](/docs/engines#remote-engines) you added, with each one's state and round trip, and a connection test of one. Adding, trusting a host key, switching and removing stay with you |
| `logs` | `query_logs`: a container's or an app's recent logs searched with the [Logs tab's query language](/docs/container-details#queries), newest matches first, with secrets masked. `get_log_alerts`: your [alert rules](/docs/container-details#alert-rules) on containers, apps, pods, dev containers and Kubernetes apps, what each follows or why it can't, and when it last fired, while they're on in Labs |
| `kubernetes` | [Helm releases](/docs/kubernetes#helm), their history, upgrades and rollbacks, and CPU and memory from the cluster's metrics API, in the context the Apps page shows |
| `wsl` | `get_wsl_storage`: on Windows, each [WSL disk](/docs/storage#wsl-disks) with what it takes on the drive, what's used inside and what compacting frees, and the memory WSL's VMs hold. Compacting and restarting WSL stay with you |
| `podman` | [Podman](/docs/podman)'s pods and starting or stopping them, Kubernetes YAML made from containers and playing it, and secrets by name, never their values |
| `saver` | `get_resource_saver`: whether the engine in use rests when idle, when it rests next, and its last rest and wake. `rest_engine` rests it now, after asking you. Both are there while [Resource saver](/docs/engines#resource-saver) is on in [Labs](/docs/labs). A tool that needs a resting engine wakes it, so there's no tool to wake one |
| `energy` | `get_energy`: about how many watts each engine's processes and the busiest containers use, and which engines keep a CPU busy with no container running, while [energy estimates](/docs/container-details#energy) are on in Labs |
| `devcontainers` | [Dev containers](/docs/dev-containers#agents): `list_dev_containers`, with what each is built from, its features, ports and lifecycle commands, and any mistake in its devcontainer.json; and `rebuild_dev_container`, which always asks you first and shows any `initializeCommand`, which runs on this computer |
| `convert` | [Compose to Kubernetes](/docs/compose-to-kubernetes#for-agents): an app's compose file as Kubernetes objects, what changes meaning on the way, and deploying them |
| `organization` | `check_image_allowed`: whether your organization's [allowed registries](/docs/managed-settings#allowed-registries) let Quayside pull an image on the active engine, why not, and whether its containers need a verified signature |
| `models` | `list_models`: the [model servers](/docs/local-models) on this computer, each with its models and OpenAI-style address. `pull_model`: pulls a model into Ollama or Docker Model Runner, after asking you. While Local models is on in Labs |
| `stacks` | `get_stack`: given a path in a git worktree, the app its compose file runs as, its repository and branch, where each service listens and the `QUAYSIDE_PORT_…` variables its services get, while [Parallel stacks](/docs/apps#parallel-stacks) is on in Labs |
| `tests` | `list_test_sessions`: the [Testcontainers runs](/docs/testcontainers) through Quayside's Docker API with how each ended, or one run's containers with how long each took to be ready and what removed it. `release_test_session`: lets a run that Keep Containers holds go on, after asking you, while it's on in Labs |
| `domains` | `list_local_domains`: the names that open containers, such as `web.shop.localhost`, with the container and port each opens, its address and whether HTTPS is trusted, while [local domains](/docs/local-domains) are on in [Labs](/docs/labs). Trusting and removing the certificate authority stay with you |
| `machines` | `list_machines`: the WSL distros, Podman machines, Lima instances and Apple container machines here, with each one's state, disk, snapshots and what can be done with it. `machine_action` starts, stops or takes a snapshot of one, after asking you. Both are there while [Linux machines](/docs/machines) is on in Labs |
| `devices` | [USB devices](/docs/usb-devices#agents-and-the-command-line): `list_usb_devices`, with each device's state, its paths for containers and the containers using it, and `attach_usb_device` and `detach_usb_device`, which ask you first, while USB devices is on in Labs. Sharing a device needs administrator rights, so it stays with you |
| `windows` | `get_windows_engine`: whether [Windows containers](/docs/engines#windows-containers) can run on this PC, each setup step, what **Set Up** would change and which isolation containers can use. `check_windows_image`: whether a Windows image runs here and how, from the engine's copy of it or else the registry. Both are there while Windows containers are on in Labs. Setting them up stays with you, since Windows asks for administrator approval |
| `overview` | [Every engine at once](/docs/engines#every-engine-at-once): `glance_engines` reads each running engine, here and on other computers, for its containers and apps, CPU, memory, disk and last change, and says why it didn't read the others. `find_on_engines` finds containers and images by name on every running engine and names the engines it didn't search. Neither starts an engine |
| `gateway` | `list_mcp_servers`: the servers in the [MCP gateway](/docs/mcp-gateway), each with its state and tools. `search_mcp_registry`: servers in the MCP Registry, to suggest one, since only you add one. While the MCP gateway is on in Labs |

A [Quayside extension](/docs/extension-api#tools-for-agents) given `mcp:tools` adds a toolset named after its id while it's installed and turned on, with [Quayside extensions](/docs/labs) on. Its tools are named `ext_<id>_<tool>` and run in the extension's page; the ones that change something ask you first, as the rest do.

Each tool takes room in the agent's context on every turn, so a short list leaves more room for your containers' logs and details. Prompts load the toolsets they use on their own. Quayside tells the agent its list changed, which VS Code and the Copilot CLI pick up, and the reply carries the new tools too. For an agent that never refreshes its list, add `--all-tools` after `mcp` in its configuration to list every tool from the start:

```json
"args": ["mcp", "--all-tools"]
```

## Other MCP servers through Quayside

With the [MCP gateway](/docs/mcp-gateway) on in Labs, Quayside also runs MCP servers from the MCP Registry, each in a sandbox of its own, and offers their tools to agents that add `--gateway` after `mcp`. Each server is a toolset named after it, its tools are `<server>.<tool>`, and each tool is off, asks you first or runs, as you set it on the server's page. `--all-tools` lists every server's tools too.

## Reading answers right away

Tools that only read answer at once, on whichever engine is active (`get_registry_manifest` reads the registry instead):

| Tool | What it returns |
|---|---|
| `get_engines` | The engines Quayside found, whether each is ready, what each can do and which one is active, with the [Labs](/docs/labs) features that are on. When the active engine is a [remote engine](/docs/engines#remote-engines), its name and host |
| `get_insights` | What Quayside's own checks noticed, most serious first, the same list as Insights on the AI page: restart loops, crashes, out-of-memory kills, failing health checks, fixable vulnerabilities, port conflicts, space to reclaim and more, each with its evidence and a recommendation. Memory and CPU insights need the stats Quayside samples while its window shows |
| `list_containers` | Containers with their state, health, image, ports and Compose app |
| `list_images`, `list_volumes`, `list_networks` | Images with tags, sizes and usage; volumes; networks |
| `list_apps`, `get_app` | Compose apps and [Kubernetes apps](/docs/kubernetes) (by ids like `k8s/shop/web`), and one app's services, roles, ports, mounts, networks and dependency graph |
| `get_logs` | Recent log lines from a container or a whole app, with secrets masked |
| `get_preflight` | An app's checks before it starts: missing files, ports in use, images for another processor, each with a fix |
| `get_portability` | How an app or a container runs on each engine, as an app's [Portability tab](/docs/app-details#portability) shows it: each setting an engine refuses, leaves off or treats differently, with what to change. Each [remote engine](/docs/engines#remote-engines) is an engine of its own there, by its name and host. `engine` narrows it to one: an engine's id, or a remote engine's name. It reads the compose file or the container's settings and runs nothing |
| `get_network_findings` | Network problems between containers, like names that don't resolve or ports nothing listens on |
| `list_endpoints` | Every port published on your computer, as the [Ports](/docs/ports) page lists it: what it goes to, what answers there and the programs holding it. Given a port, whether it's free, what publishes it, which programs listen on it and the range Windows reserved it in |
| `get_proxy_status` | The proxy and added certificates Quayside uses, whether the active engine pulls with them, and what new containers get, from [Settings > Network](/docs/network-settings). Never the proxy's sign-in. It also has the [registry mirrors](/docs/settings#mirrors) Quayside tries for each registry, whether each answers and what it served, and whether the active engine pulls through them, for pulls that hit Docker Hub's limit |
| `list_scan_reports`, `get_scan_report` | Saved vulnerability scans, with the most severe findings and their fixed versions |
| `get_container_stats` | A snapshot of CPU, memory, network and disk use for one container, one app or everything running |
| `get_gpus` | Your [GPUs](/docs/gpus), what the active engine can give containers (CUDA, DirectX 12, `/dev/dri`) or what it needs first, and which containers have GPUs |
| `list_usb_devices` | This computer's [USB devices](/docs/usb-devices), each with its state (not shared, shared, attached to WSL, unplugged), its paths where the engine's containers run and the containers using it, while USB devices is on in Labs |
| `list_save_points` | The [save points](/docs/volumes#save-points) of the active engine's volumes, newest first: when and why each was taken, its size, its note and the group it was taken with |
| `list_builds`, `get_build` | Recent builds Quayside ran, and one build's steps, error and the end of its log |
| `list_app_files`, `read_app_file` | An app's compose files, Dockerfiles, `.dockerignore` and `.env` files (only in its folder and build folders), or a recorded build's folder and Dockerfile, with every `.env` value and anything secret hidden. Files in build folders outside the app's own folder can be read but not edited |
| `get_disk_usage` | Disk use by kind, what can be reclaimed, the largest images and what uses them, stopped containers, volumes with what mounts them, and the BuildKit builders from `docker buildx ls` |
| `get_image_history` | An image's size, base image, user and layers, with the instruction and size of each. Build argument and `ENV`/`ARG` values are hidden |
| `image_efficiency` | How efficiently an image is built, scored the way Dive scores it: the wasted space and the files behind it, the largest files, folders and layers, and suggestions with the files and steps involved. Reads the image's layers the first time |
| `check_dockerfile` | Quayside's checks of an app's or a build's Dockerfile, as the Dockerfile workbench shows them: each finding's lines, why it matters and how to fix it |
| `get_image_readiness` | Whether an image is ready to publish, as its Readiness tab shows it: its user, health check, signals, secrets, wasted space, scan, SBOM, labels and tag. Reads the image's layers the first time |
| `get_registry_manifest` | An image read from its registry without pulling it: the digest for each platform, one platform's layers, sizes and config, and the signatures, SBOMs and attestations that refer to it. A registry other than Docker Hub, `mcr.microsoft.com`, `ghcr.io`, `quay.io` or one your images already come from asks you first, since the agent would contact it |
| `get_image_packages` | What's installed in an image: its OS release and every OS and language package with its version, licenses and the layer it's in, once you've listed them on the image's Packages tab |
| `compare_images` | What differs between two images on your engine, such as two builds: base OS, size, command, user, the names of environment variables, labels, ports and volumes; packages added, removed or at another version when both images' packages were listed on their Packages tab; shared, changed, added and removed layers with their steps; and the files added, removed and changed, largest first and by folder. Environment values, build argument values and secret-looking label values stay hidden. Reads the images' layers the first time |
| `check_image_updates` | Whether a newer image is published under each tagged image's tag, or the tags it names, as **Check for Updates** on the Images page finds it: up to date, an update with its digest and when it was published, or why it couldn't be checked. Reads registries without pulling |
| `get_image_update` | What updating one image changes, as its [Updates tab](/docs/image-details#updates) shows it: the download, layers, settings, packages, vulnerabilities fixed and new, the containers it would recreate with any setting each would leave out, and who signed the update |
| `get_events` | What happened on the engine in the last hour: containers that started, died, were killed for memory or changed health, and images, volumes and networks that came or went |
| `list_templates` | The [template](/docs/templates) catalog, with any that can't launch on this engine and why, and what's been launched from it with its ports and connection strings. Passwords stay masked |
| `list_remote_engines`, `test_remote_engine` | The [remote engines](/docs/engines#remote-engines) you added, with each one's host, state and round trip, and which is in use. The test signs in over SSH and runs the same six steps as **Test Connection**, with the fix for the first that fails. A host key nobody has trusted yet stops it: only you trust one, in Quayside |
| `list_sandboxes`, `get_sandbox`, `get_flight_record` | The [sandboxes](/docs/sandboxes) you made, each with its kernel, its state and the hosts and folders it can reach, and one sandbox's flight record, oldest first: commands, agents' calls, requests through its gateway with those it refused, changed files and its CPU and memory. Key values stay hidden |
| `helm_list`, `helm_history` | Helm releases in the Kubernetes context, and one release's revisions, the values it was given with secrets masked, and the objects it made |
| `get_metrics` | CPU and memory each node and pod uses now, busiest pods first, or that the cluster has no metrics-server |
| `list_bake_targets` | A Bake file's targets with their Dockerfiles, tags, platforms and what each builds on, its groups and the default group, and its variables as Bake reads them. Values of secret-looking variables and build arguments stay hidden |
| `get_resource_saver` | Whether the engine in use rests when it sits idle and how, when it rests next, what keeps it awake now, and its last rest and wake, while [Resource saver](/docs/engines#resource-saver) is on |
| `convert_to_kubernetes` | An app's compose file as Kubernetes objects: what changes meaning on the way, such as start order, bind mounts, built images and published ports, each with its options, and the files of the Kustomize folder. A Secret's values show as their size. Given a context, it returns a `deploy_id` that `deploy_to_kubernetes` takes |
| `list_machines` | The Linux machines on this computer, each with its kind, state, Linux, disk and snapshots, and whether it can start, stop or take a snapshot now or why not, and the kinds this computer lacks, while [Linux machines](/docs/machines) is on |
| `show_in_quayside` | Opens a page in Quayside's window, such as one container or the Storage page, so you can see what the agent is talking about. It never takes focus from the window you're in |

## Following changes

Agents that support resource subscriptions can follow a resource, such as `quayside://containers`, `quayside://insights` or one container's logs, and Quayside tells them when an engine event changes it. `quayside://events` reads the same list as `get_events`.

## Views in the chat

Agents that show MCP Apps, such as the GitHub Copilot app, display some answers as small views in the chat instead of JSON: container stats as bars against their limits, insights as cards, an app's services in the order they start, and a file change as a diff. The views run offline, can't reach the network, and only ever read; other agents get the same text as before.

## App notes

Each app has a **Notes** tab on its page for facts worth keeping, like "db takes 40 seconds to start on this PC". Agents read them with `get_app_notes` and save one with `add_app_note`, which asks you first and shows the exact note. Every assist and prompt about the app starts with its 10 newest notes, marked as possibly out of date. A note is up to 500 characters, an app keeps up to 50, and Quayside hides secrets in them and refuses a note that's mostly a secret.

## The Quayside skill

**Add Skill** in the Agents section, for VS Code and the GitHub Copilot CLI, puts Quayside's skill in `~/.copilot/skills/quayside`: short instructions that teach the agent to start with `get_insights`, read before it changes anything, and not to try again after you decline. If you edit the skill, Quayside leaves your copy alone until you choose **Update Skill**, and then keeps it as `SKILL.md.quayside.bak`. Start a new chat to use it.

## Handing off to your agent

A finished answer from Quayside's assistant has **Hand Off**. **Continue in VS Code** opens Copilot chat in agent mode with the question and answer filled in; a long answer is shortened in the chat and copied whole to the clipboard. **Copy Copilot CLI Command** copies a `copilot -i` command for PowerShell on Windows or a terminal elsewhere. Values Quayside hid stay hidden.

## Prompts

Quayside's assists come to your agent as prompts, which VS Code and the Copilot CLI list as slash commands. Each one gathers the facts Quayside's own assist starts from, such as a container's state, health checks and last log lines, and hands them to the agent with that assist's instructions.

| Prompt | What it does |
|---|---|
| `triage` | Goes through what Quayside's checks noticed, most serious first, and fixes what it can |
| `diagnose_container` | Finds out why a container stopped, keeps restarting or fails its health check |
| `diagnose_app` | Finds out why a Compose or Kubernetes app isn't fully running |
| `fix_insight` | Confirms one insight still holds, finds the cause and fixes it |
| `harden_app` | Adds health checks, restart policies, limits, pinned images and read-only mounts to a Compose app |
| `free_space` | Finds what's safe to delete, with the evidence, and removes what you allow |
| `why_slow` | Compares a container's CPU and memory with its limits and changes what's wrong |
| `optimize_dockerfile` | Makes an image Quayside built smaller and faster to rebuild, then builds it again |

Arguments complete as you type: container, app and image names, build ids and insight ids come from your engine. The same changes ask you first as when the agent calls a tool on its own.

## Changes ask you first

When an agent wants to change something, Quayside shows a dialog that names the agent and says exactly what will happen. **Deny** has focus, <kbd>Esc</kbd> denies, and a request nobody answers is denied after 2 minutes. With 20 seconds left, the dialog says so, to a screen reader too, and offers **More Time**: it adds 2 minutes, up to 10 times, and the agent's call waits for the new deadline. If Quayside isn't the window you're in and desktop notifications are on, a notification says which agent is asking and what for; you answer in Quayside.

::diagram mcp-call | The path of one tool call, from the agent to an answer

::shot mcp-confirm | Visual Studio Code asking to restart shop-api-1, with Deny, Allow for This Session and Allow

::shot a11y-gaps-1-more-time | The same request with seconds left, and More Time beside the warning

| Asks first (you can allow it for the session) | Asks every time |
|---|---|
| `start_container`, `stop_container`, `restart_container` | `remove_container` |
| `pull_image`, `scan_image`, and `update_image`, which names the digest it pulls and the containers it recreates, and keeps the image it replaces for 7 days | `remove_app`, which deletes volumes only if the agent asked for that |
| `start_app`, `stop_app`, `restart_app`, `apply_app_changes` | `edit_app_file`, which shows the change as a diff (and can add a missing `.dockerignore`), and `undo_app_file_edit` |
| `restart_service`, `rebuild_service` | `remove_image`, `remove_volume`, `prune_build_cache` |
| `take_save_point`, of one volume or every volume of an app, running, paused or stopped while it copies | `restore_save_point`, which names the volumes it replaces and the containers that stop, and keeps a save point of what's there first so the restore can be undone |
| `run_network_trace`, `rebuild_image` | `scale_workload`, `helm_upgrade`, `helm_rollback` and `deploy_to_kubernetes`, which show the diff from a dry run |
| `run_network_doctor`, which runs a short-lived helper container to check the way out to a host on the internet, as [Network Doctor](/docs/diagnostics#network-doctor) does, and returns the verdict, its fixes and each step's result | |
| `run_container`, which publishes ports on 127.0.0.1 only, mounts named volumes (never folders on your PC, except the read-only certificate bundle when **Trust added certificates in new containers** is on, which the request names), can't use the host's network, and gives the container every GPU only when asked (`gpus: "all"`) and the engine can. While [USB devices](/docs/usb-devices) is on it can pass a container a USB device attached now, by the path `list_usb_devices` shows (a serial port or `/dev/bus/usb/BBB/DDD`), and that request asks every time. Any other device, such as a disk, `/dev/mem` or the whole USB bus, is refused | `exec_in_container`, which shows the exact command. A command still running after 30 seconds (or up to 5 minutes when the agent asks) is stopped: Quayside starts it through the container's `sh`, which gives it the command's process, then sends that process and what it started TERM, and KILL 5 seconds later. A container without `sh` can't be reached that way, so Quayside only stops waiting there and tells the agent the command may still be running. With `debug: true`, for an image without a shell or without the program, the command runs with BusyBox's tools as a [debug shell](/docs/container-details#debug-shells) does, and the dialog says which way: a toolbox beside the container, or BusyBox copied in and removed afterwards. Either way, a command past its time limit is stopped. The result's `debug.filesAt` says where the container's files are |
| `open_app`, which lists a compose file on the Apps page without starting it | `write_container_files` when it replaces a file that's already in the folder, which it does only with `overwrite`, showing the diff |
| `start_app` given a path, such as the folder an agent works in, which starts the app whose compose file is there or in a folder above it. In a git worktree with [Parallel stacks](/docs/apps#parallel-stacks) on, that's the worktree's own stack, and the request names it and its ports | |
| `write_container_files`, which creates a project folder's `Dockerfile`, `.dockerignore` and `compose.yaml`, showing each file | |
| `create_network`, which makes bridge networks only. Given `free` as the subnet, it picks one no network or route here uses, VPNs included; a subnet the agent picks that a route or VPN covers is named in the request, and one another network uses is refused | |
| `rename_container`, which says when the container's app finds it by name, and `commit_container`, which names the image and says when it pauses the container | |
| `start_sandbox`, `stop_sandbox`, `exec_in_sandbox`, and `expose_port`, which opens a sandbox's port on 127.0.0.1 only and leaves what the sandbox can reach as it was. Each asks under the sandbox's own policy (see [Sandboxes](/docs/sandboxes#hand-a-sandbox-to-an-agent)). A command `exec_in_sandbox` runs is stopped when it passes its time limit, 5 minutes unless the agent asks for up to an hour, as `exec_in_container` stops one | |
| `launch_template`, which publishes ports on 127.0.0.1 only and returns connection strings with the passwords masked. It can't accept a license or type a token for you, so a template that needs one launches from Quayside first (see [Templates](/docs/templates#agents-and-scripts)) | |
| `bake_targets`, which names every target the run builds and the tags it replaces. Each target joins the build history, as a run from the Bake page does | |
| `pod_action`, and `play_kube`, which names the pods, host ports, volumes and image pulls the YAML makes. It refuses what `run_container` refuses, each with the setting and the object it's on: `hostPath` volumes, `privileged: true`, `allowPrivilegeEscalation: true`, `hostNetwork`, `hostPID` and `hostIPC`, added capabilities, an unconfined seccomp profile, and host ports without `hostIP: 127.0.0.1`. It refuses Podman's own ways past a container too: a claim backed by a host device or folder (`volume.podman.io/device`, or a `type` other than `tmpfs`), a device resource such as `podman.io/device=/dev/sda`, a seccomp or AppArmor profile that's unconfined or comes from this computer, SELinux options, `procMount: Unmasked`, an image volume from Podman's storage or a local archive, and the annotations that do the same (`io.podman.annotations.*`, `run.oci.*`, `org.systemd.property.*`, `io.containers.trace-syscall`). Quayside reads the YAML as Podman does, with merge keys (`<<:`) and field names in any case, refuses a field written twice in different case, and gives Podman the YAML it checked, written out again. Every image the YAML names goes through your organization's [registry list](/docs/managed-settings#allowed-registries). It also refuses YAML with a Secret in it, since the values would reach the call log: make the secret in Quayside and refer to it by name | |
| `rest_engine`, which names the engine in use and how it rests, while [Resource saver](/docs/engines#resource-saver) is on. It rests only while no container runs, and the next tool that needs the engine wakes it | |
| `machine_action`, which names the machine and whether it starts, stops or takes a snapshot of it, while [Linux machines](/docs/machines) is on. Each action asks on its own, so allowing Start for the session doesn't cover Stop or a snapshot. A snapshot an agent takes says so on the machine's page, and pushes out only an older one an agent took | `machine_action` taking a snapshot that deletes one, which names the snapshot it deletes |
| `detach_usb_device`, which names the device and says that containers using it lose it, while [USB devices](/docs/usb-devices) is on | `attach_usb_device`, which names the device and says that Windows can't use it while it's attached and that containers can talk to it directly |

Before `apply_app_changes` or `rebuild_service` recreates a container that uses a volume, Quayside takes a [save point](/docs/volumes#before-risky-changes) of it, as **Apply Changes** does, and its notification names the agent.

**Allow for This Session** lets that agent do the same thing again, on the same engine or Kubernetes context, without asking until it disconnects. Removing anything, editing a file, running a command in a container, scaling a workload, changing a Helm release, deploying to Kubernetes or reaching this computer past the containers never offers it.

### Starts that reach this computer

An agent can write the compose file it asks `start_app` to start. When a service in the app runs privileged, adds capabilities or devices, turns off the protections the engine gives containers, or mounts a folder or reads a file outside the app's folder, the request lists each one under **Reaches this computer**. Such a start asks every time, even under **Allow Changes**, as removing does. A service whose `network_mode` reaches past the app's own networks (`host`, `container:`, `ns:`, `slirp4netns:` or `pasta` options, or `service:` naming a service outside the file) is refused for agents, as `run_container` refuses the host's network. `rebuild_dev_container` does the same for an `initializeCommand`, which runs on this computer before the container is made, and shows the command; a `--network` in its `runArgs` that reaches the host is refused.

Quayside notes every file it read when it asked: the compose file, its env files and `.env`, override files (and ones it looked for that weren't there), and `extends` and `include` targets, or `devcontainer.json` with the Dockerfile, compose files and local features it names. It reads them again when the start or rebuild runs, just before the engine or the Dev Container CLI does, and refuses if any changed, naming the file, so what runs is what you approved.

::shot mcp-reaching | An agent asking to start the monitor app, whose services run privileged, mount the .ssh folder and add network capabilities

The same settings started from Quayside's own window, with **Start** on the Apps page or **Play** in Play Kubernetes YAML, run as before: they're your choice, and Play Kubernetes YAML lists them first.

## Policies

**Permissions** in the Agents section sets a policy for each engine, for the Kubernetes context the Apps page shows, and for each sandbox. Under it, **What each choice does** shows what happens to reads, changes and risky changes under each policy, and **See all tools** lists every tool by kind:

| Policy | What happens |
|---|---|
| **Ask First** (the default) | Every change asks, as above |
| **Allow Changes** | Changes in the first column run without a dialog, and Recent activity shows "Allowed by your policy". Everything in the second column still asks, and so does a start that [reaches this computer](#starts-that-reach-this-computer) |
| **Read Only** | Changes and deletions are refused at once; the agent is told nothing happened and not to try again. This also overrides anything you allowed for the session |

Your organization's [managed settings](/docs/managed-settings) can set the policy an engine, a Kubernetes context or a sandbox starts with. It applies until you choose another.

Reading a manifest from a registry none of your images come from asks under every policy, and so does pulling from one, whether `pull_image` or `run_container` pulls. Policies apply to agents only; Quayside's own assistant always asks.

When your organization [limits registries](/docs/managed-settings#allowed-registries), `pull_image` and `run_container` refuse an image from a registry it leaves out before anything asks you, with the reason, and so does every tool that pulls, builds or starts an app. Agents can ask first with `check_image_allowed`.

## Undoing file changes

Before an agent changes or creates an app's compose file, Dockerfile or `.dockerignore`, with `edit_app_file` or `write_container_files`, Quayside keeps a copy of what was there. **Recent file changes** in the Agents section lists the last 50 with the file, the app or build, the agent and when. **Undo Change** puts the old text back, or deletes a `.dockerignore` the agent created, as long as the file still holds exactly what Quayside wrote; if anything changed it since, the button is off and the file stays as it is. Agents can ask for the same with `undo_app_file_edit`, which asks you first.

> [!TIP]
> Try asking your agent "Why can't the api in my shop app reach the database?" It can read the app, its logs and the network findings, and it asks you before running a trace.

## Seeing what agents did

**Recent activity** in the Agents section lists each call with the agent, the tool and how it ended: Answered, Allowed by you, Allowed by your policy, Refused by your policy or Denied by you. **Open Call Log** shows every call in Diagnostics under Agents, with secrets masked. While the server is on, a small sparkle in the status bar shows where it stands and opens the AI page.

With the [change timeline](/docs/app-details#timeline) on, what an agent changes also shows on the Timeline tab of the app or container it changed, under the name the agent gave: a container it stopped, an app it applied, a compose file it edited, an image update that recreated the container.
