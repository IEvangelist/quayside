---
title: App details
description: The tabs of an app's page, with its dependency graph, merged logs, Watch rules, network findings, mounts, preflight checks, how it runs on each engine and its compose file.
share: An app's graph, logs and checks on one page
---

Open an app from the [Apps](/docs/apps) list to see its page. The header shows the app's lamp, its **Start**, **Stop**, **Restart** and **Apply Changes** buttons, how it runs on each engine, and facts about its compose file, services, networks and volumes. In a window shorter than 760 pixels the facts fold into one line, which opens them, as a [container's](/docs/container-details#the-header-and-facts) do. If Quayside can't read the compose file, or skips settings in it, a banner above the tabs says so. Press <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>F</kbd> to fold the header away so the current tab fills the window; each tab remembers it.

## Graph

::shot app-graph | The shop app: cache and db feed api and worker once healthy, and api feeds web

The graph places each service to the right of the services it waits for, with arrows from each dependency. A dashed arrow is labeled *when healthy* or *after it finishes* when the compose file sets that condition. Each node shows the service's lamp, image, published ports, volumes and bound folders, plus a dot for each network it's on. A network's dots share its color and its letter, such as **F** for `shop_frontend`, so they read without the color too, and the legend at the top pairs each letter with its network's name. A screen reader hears each service's networks by name. Init containers sit left of what waits on them and say how they finished, and sidecars sit beneath the service whose network they share. A model the compose file declares, with [Local models](/docs/local-models#models-in-compose-files) on, is a node of its own, tagged **Model**, left of the services that use it, with who serves it.

Hovering over a node highlights what it connects to, and selecting it opens its container. Right-click a node for **Open Container**, **View Logs**, **Open Terminal**, **Trace a Request…**, **Open in Browser**, **Start** or **Stop**, **Restart**, **Highlight Connections**, **Copy Service Name** and **Copy Image Name**.

| To | Do this |
|---|---|
| Zoom | <kbd>Ctrl</kbd> and the mouse wheel, a pinch, or <kbd>+</kbd> and <kbd>-</kbd> |
| Pan | The mouse wheel, a drag on empty canvas, the arrow keys (hold <kbd>Shift</kbd> to move further), or **Pan left**, **Pan up**, **Pan down** and **Pan right** in the toolbar, which each move a quarter of the view |
| Fit the graph to the window | <kbd>0</kbd>, a double-click on empty canvas, or **Fit to view** |
| Show it at actual size | <kbd>1</kbd>, or select the zoom percentage |

**Export** in the toolbar, also on the canvas's right-click menu, offers **Copy Image**, **Copy as Mermaid**, **Save as PNG…**, **Save as SVG…** and **Save as Mermaid…**. Images use the colors of your current theme, and PNGs are drawn at twice the size. Paste Mermaid text into a `mermaid` code block in any Markdown file.

## Services

::shot app-services | The shop app's services with what each waits for, its health, image and ports

The Services tab lists the graph's services as a table: each service's name, lamp, image and published ports. Under the name it says what the service starts after, such as *After cache, db*, or what its role means. A hammer marks a service built from source. Select a row to open its container. An app whose compose file declares models lists them under the services: each model's key, what it pulls, the services that use it, and who serves it.

## Logs

::shot app-logs | Output from all five services, tagged by service

The Logs tab follows every service at once, in time order, with each line tagged by its service in that service's color. Select a service's chip above the logs to hide or show its lines. The tab starts with the last 300 lines. Parsing, **Levels to show** and <kbd>F8</kbd> work the same as on a [container's Logs tab](/docs/container-details#logs).

The [query field](/docs/container-details#queries) works across the services: `service:api` keeps one service's entries, and `-service:web` leaves one out. [Summary](/docs/container-details#summary) counts the most common services first, so a spike in one stands out. [Saved queries](/docs/container-details#saved-queries) belong to the app, and each of its containers' Logs tabs lists them too. With [alert rules](/docs/container-details#alert-rules) on in Labs, a rule on the app watches every container in it, including ones Apply Changes or Watch makes later. A Kubernetes app's Logs tab takes queries, the summary, saved queries and rules; a rule there follows every container in the app's pods, including the pods a rollout or a restart brings, and its firing names the pod that matched. A dev container's rule follows its container across **Rebuild**.

## Timeline

::shot app-timeline | What happened to the shop app this morning, newest first, with who did each thing

The Timeline tab shows what happened to the app and its containers, when, and who did it. It belongs to the change timeline, a [Labs](/docs/labs) feature: the tab appears once you turn it on in **Settings** > **Labs**, and Quayside records nothing before then. The timeline holds:

- engine events for the app's containers: created, started, exited with an exit code, killed, out of memory, healthy or unhealthy, renamed, updated and removed
- Apply Changes, with the containers it created, recreated and started, why it recreated each one, and the compose file's diff since the last Apply Changes
- a container moving to a new image, with the old and new image IDs
- stops, starts, restarts, renames, duplicates and commits from Quayside, Watch rebuilds, and edits to the compose file from Quayside, Watch or the [AI assistant](/docs/ai)
- changes agents made through the [MCP server](/docs/mcp-server), under the name the agent gave
- edits to the compose file from an editor, Git or another program, noticed the next time Quayside reads the file

Entries are grouped by day, newest first, each with its time, a lamp, a title, who did it and the kind of change. **You**, **Watch**, an agent's name and **Assistant** mark changes made through Quayside. **Engine** marks what the engine did on its own: a restart policy, a crash, or a command run outside Quayside. **Outside Quayside** marks a compose file edited elsewhere. The engine events an action set off fold under it, so one Apply Changes entry says "7 engine events" instead of filling the list. A container that keeps crashing and restarting folds into one row, such as "Crashed and restarted 4 times".

A crash, a kill, an unhealthy health check or a failed action names the last change anyone made in the two hours before it, such as "2 min after Recreated worker · You". Select it to go to that change.

**All**, **Changes** and **Problems** narrow the list, and **Filter** finds entries by title, service, who did it, file or image. A line marks each stretch when recording was off. **Show Older** reads 200 more entries. In a terminal, `quayside timeline shop` prints the same list, newest first (see [Command line](/docs/command-line)).

### Entry details

::shot app-timeline-entry | An Apply Changes entry: what it recreated and why, the new image and the compose diff

Select an entry's title, or press <kbd>Enter</kbd> on it, to open it. It says when it happened, who did it, how long an action took and what changed:

| Entry | Shows |
|---|---|
| Apply Changes | The containers it created, recreated and started, why it recreated each one, how many it left alone, and the compose file's diff |
| An image change | The old and new image IDs. **Compare** opens the two in [Compare](/docs/image-details#compare-with-another-image) |
| A recreated container | Each setting that changed, before and after |
| A compose file edit | The diff |
| A failure | The error Quayside got |
| An engine event | The exit code, health status or old name the engine reported |

Diffs mask environment values the same way the AI assistant does, so a password in the compose file stays out of the timeline. When only masked values changed, the entry says so.

**Logs Around This** opens the container's logs from a minute before the entry to a minute after, with the moment marked. A container's logs go with it when Apply Changes or Watch replaces it, so an entry from before then says so. With [AI](/docs/ai) on, **Diagnose From Here** asks the assistant about that moment, with the timeline and the logs around it as evidence. **Diagnose** on an app or container in trouble reads its recent timeline as well. The **…** menu on each entry also has **Copy Entry**.

### Keeping and clearing

Each app and each container has its own timeline in Quayside's data folder, up to 5 MB, and each entry stays 30 days. A [remote engine](/docs/engines#remote-engines)'s apps and containers have timelines apart from those on this computer's engine of the same kind. Past 5 MB, Quayside drops the oldest entries. **Clear…** deletes the timeline you're looking at, and recording goes on. Turning the change timeline off in Labs stops recording and offers to delete everything it kept. Nothing leaves your computer; [Privacy](/docs/privacy#data-on-your-pc) lists what's stored.

::engines Change timeline

## Watch

::shot app-watch | The shop app's watch rules and a timeline of recent syncs, restarts and rebuilds

The Watch tab lists the `develop.watch` rules in the compose file: the service, the action (**Sync**, **Sync and Restart**, **Sync and Run**, **Restart** or **Rebuild**), the path it follows and any patterns it skips.

Turn on **Watch** in the header once the app is running, or use **Start Watching** in the [command palette](/docs/command-palette) while the app's page is open, and Quayside acts on each file you save as its rule says. **Changes** lists everything Watch did, newest first, with the time, how long it took and the files involved; a rebuild links to its build with **View Build**. Watch stops when you stop the app, and picks up again when you start it from Quayside.

When Windows can't keep up with a burst of changes, such as switching Git branches, Quayside copies the whole folder again and removes from the container the files you deleted meanwhile.

When the compose file has no rules, **Add Watch Rules** suggests them from the Dockerfile of each service with a `build:` section: dependency files and the Dockerfile trigger a rebuild, and what the Dockerfile copies into the image syncs as you save. Copy a service's snippet, or select **Add to compose.yaml** (named after your file) to have Quayside add a `develop:` section to each service, leaving the rest of the file and its comments as they are.

::engines Watch and rebuild

## Network

::shot app-network | A warning that web may start before api is ready, with the fix to copy

**Findings** lists networking mistakes across the app's services: settings that point at `localhost`, names that can't resolve, port mismatches and conflicts, internal networks and duplicate aliases. Each finding has a lamp (Problem, Warning or Note), what it means, a fix, and often the config to copy. For services that run nginx or Caddy, Quayside reads the proxy config and reports its targets, and for services with Traefik labels, it checks the routes they set up. **Check Again** runs the checks again.

Below the findings, **Trace a Request** tests whether one service can reach another; [Networks](/docs/networks) describes the trace. A trace keeps running if you switch to another tab, and shows its result when you come back.

## Storage

::shot app-storage | Every mount in the shop app: two read-only folders and two volumes

The Storage tab lists every source of data the app mounts: a folder on your PC, a named or anonymous volume, or memory. For each one you see which services mount it and at what path, whether the mount is read-only, and which containers outside the app also mount it. A folder is tagged *Missing* when nothing is at that path and *Empty* when it has nothing in it. **Measure** counts a volume's size on request, and the buttons on each row show a folder in Explorer or open the volume.

## Checks

::shot app-checks | One warning found before starting, with the depends_on fix to copy

The Checks tab runs the same checks as **Start**, without starting anything. Problems will likely stop the app from starting as written, and the tab shows how many there are, while warnings and notes don't stop it. A published port that another program on your computer holds, or that [Windows reserved](/docs/ports#ports-windows-reserves), is a problem, and the finding names the program or the range. Besides what stops an app from starting, the tab runs the [network findings](/docs/networks#network-findings) against the compose file, so a service that uses `localhost` to reach another, a name a service can't reach from its networks, a published port the image doesn't listen on, or a Traefik label that points at the wrong port shows up before the first Start. These are warnings: the app starts, but those requests fail. Each finding comes with a fix, and **Check Again** runs the checks again after you edit the file. With [AI](/docs/ai) on, **Suggest a Fix** proposes a change to the compose file as a diff and applies it only after you confirm.

## Portability

::shot app-portability | The shop app's Portability tab: WSL Containers refuses the worker's init: true, which Quayside can take out

The Portability tab checks each setting in the app's compose file against what every engine does with it: WSL Containers, Docker Engine, Podman and Apple's containers, including engines this computer can't run. It reads the file and nothing else, so nothing starts and no engine is asked anything. The chips under the app's header give each engine's verdict, and each chip opens this tab on that engine.

| Verdict | Means |
|---|---|
| Blocker | The engine or Quayside refuses the setting, so the app doesn't start there as written |
| Issue | The app runs, but without the setting or with it applied another way, such as a restart policy Apple's containers leave off |
| Not checked | Nobody has checked what the engine does with it, so Quayside says so instead of guessing |
| Note | The app runs as written, with something worth knowing, such as ports that open on every address |

It looks at privileged mode, `init`, `read_only`, security options, kernel parameters, devices, restart policies, health checks and the services that wait for them, network modes, host names, anonymous volumes, the Docker socket that Testcontainers mounts, Windows paths, ports without an address, `platform`, build secrets and platforms, volume drivers, GPUs and limits. For an engine Quayside has detected, what detection found settles some of these: a rootless Podman machine can't apply memory and CPU limits, so they're a blocker there.

Some findings come with a change Quayside can make to the compose file: taking out a setting an engine refuses, writing a Windows path inside the app's folder as a relative one, or publishing ports on 127.0.0.1. The button shows the change as a diff, and **Make Change** writes only those lines, keeping the file's comments and quoting. Quayside reads the changed file back and writes nothing if anything else would change, or if the file changed since you saw the diff. **Undo** puts the file back as long as nothing else has changed it since, and with the [change timeline](#timeline) on, both land on the app's timeline.

::shot app-portability-fix | Taking init: true out of the worker service, shown as a diff before anything is written

::shot app-portability-table | Every setting the shop app uses that engines treat differently, with each engine's verdict

**Every engine**, at the end of the tab, lists the settings the app uses that engines treat differently, with a verdict for each engine. Apple's containers can't start on GitHub's macOS runner, so their verdicts come from Quayside's own code rather than a Mac that boots VMs, and the tab says so on that engine.

### Remote engines

::shot app-portability-remote | The shop app on build-box, a remote engine on an arm64 host: web mounts folders from this computer, and its images' processors aren't checked yet

Each [remote engine](/docs/engines#remote-engines) you've added gets a column, a chip and a card after this computer's engines, named after it, with its REMOTE chip and host. Its verdicts are its engine's, Docker Engine or Podman, worked out for that host from what its last connection test read: the host's processor, whether the engine is rootless, its cgroups, its runtimes and its GPUs. A check asks the host nothing, so it costs no SSH call.

A remote engine has rows of its own. A folder or file the app mounts from this computer is a blocker there, since the host can't reach it; the fix is a named volume or a folder on the host. Published ports open on the host, such as `build-box:8080`, so a note gives each address, and [Forward to This Computer](/docs/engines#forward-ports-to-this-computer) brings one to `localhost` here. An image that doesn't come for the host's processor stops there with *exec format error*. Podman on another computer builds there, so a service with `build:` is a blocker on it, while Docker Engine's CLI sends the folder to its host. The Docker socket, host networking and devices act on the remote host, and a note says so. Secrets and configs with a `file:` source still work, since Quayside reads the file here and copies it into the container.

When the host's processor isn't this computer's, whether each image comes for it isn't checked until **Check Images** asks each image's registry, which is the only time the tab reaches the network. A remote engine Quayside hasn't tested since you added it says *Not checked* for what depends on its host, and **Test Connection…** opens the engine's Edit dialog and tests it, which reads the host.

## Compose file

::shot app-file | The shop app's compose.yaml with syntax highlighting

The Compose File tab shows the file Quayside read, with syntax highlighting and line numbers. **Show in Folder** opens its folder in Explorer.

## Tabs from extensions

A [Quayside extension](/docs/extension-api) can add tabs to every app's page, after **Notes**, each marked with a puzzle piece and named for the extension it comes from.
