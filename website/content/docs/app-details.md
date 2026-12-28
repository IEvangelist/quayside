---
title: App details
description: The tabs of an app's page, with its dependency graph, merged logs, Watch rules, network findings, mounts, preflight checks and compose file.
share: An app's graph, logs and checks on one page
---

Open an app from the [Apps](/docs/apps) list to see its page. The header shows the app's lamp, its **Start**, **Stop**, **Restart** and **Apply Changes** buttons, and facts about its compose file, services, networks and volumes. If Quayside can't read the compose file, or skips settings in it, a banner above the tabs says so. Press <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>F</kbd> to fold the header away so the current tab fills the window.

## Graph

::shot app-graph | The shop app: cache and db feed api and worker once healthy, and api feeds web

The graph places each service to the right of the services it waits for, with arrows from each dependency. A dashed arrow is labeled *when healthy* or *after it finishes* when the compose file sets that condition. Each node shows the service's lamp, image, published ports, volumes and bound folders, plus a colored dot for each network it's on; the legend at the top names the networks. Init containers sit left of what waits on them and say how they finished, and sidecars sit beneath the service whose network they share.

Hovering over a node highlights what it connects to, and selecting it opens its container. Right-click a node for **Open Container**, **View Logs**, **Open Terminal**, **Trace a Request…**, **Open in Browser**, **Start** or **Stop**, **Restart**, **Highlight Connections**, **Copy Service Name** and **Copy Image Name**.

| To | Do this |
|---|---|
| Zoom | <kbd>Ctrl</kbd> and the mouse wheel, a pinch, or <kbd>+</kbd> and <kbd>-</kbd> |
| Pan | The mouse wheel, a drag on empty canvas, or the arrow keys (hold <kbd>Shift</kbd> to move further) |
| Fit the graph to the window | <kbd>0</kbd>, a double-click on empty canvas, or **Fit to view** |
| Show it at actual size | <kbd>1</kbd>, or select the zoom percentage |

**Export** in the toolbar, also on the canvas's right-click menu, offers **Copy Image**, **Copy as Mermaid**, **Save as PNG…**, **Save as SVG…** and **Save as Mermaid…**. Images use the colors of your current theme, and PNGs are drawn at twice the size. Paste Mermaid text into a `mermaid` code block in any Markdown file.

## Services

::shot app-services | The shop app's services with what each waits for, its health, image and ports

The Services tab lists the graph's services as a table: each service's name, lamp, image and published ports. Under the name it says what the service starts after, such as *After cache, db*, or what its role means. A hammer marks a service built from source. Select a row to open its container.

## Logs

::shot app-logs | Output from all five services, tagged by service

The Logs tab follows every service at once, in time order, with each line tagged by its service in that service's color. Select a service's chip above the logs to hide or show its lines. The tab starts with the last 300 lines. Parsing, **Levels to show**, search and <kbd>F8</kbd> work the same as on a [container's Logs tab](/docs/container-details).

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

## Compose file

::shot app-file | The shop app's compose.yaml with syntax highlighting

The Compose File tab shows the file Quayside read, with syntax highlighting and line numbers. **Show in Folder** opens its folder in Explorer.
