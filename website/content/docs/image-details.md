---
title: Image details
description: One page per image, with the files each layer adds, how efficiently it's built, its configuration, the containers that use it, its vulnerability scan and inspect output.
share: See which files each layer of an image added
---

Open any image from the [Images](/docs/images) list to see its details. The header shows the image's platform, size, layer count, when it was built and how many containers use it. Its actions are **Run…**, **Pull Again** for a tagged image, **More** with **Tag…**, **Push** and **Save to File…**, and a remove button that asks first. If containers still use the image, the confirmation tells you the engine will refuse until they're gone.

::shot image-layers | The Layers tab for shop-api:latest, with the files one step added

Under the header is a row of facts from the image's configuration and its OCI labels:

| Fact | Shows |
|---|---|
| Runs | The entrypoint and command, or *No default command* |
| Exposed ports | The ports the image declares, or *None declared* |
| Image ID and Digest | The ID and registry digest, each with a copy button |
| Working directory, User, Volumes | Shown when the image sets them |
| Based on | The base image, from the `org.opencontainers.image.base.name` label |
| Version, Source, License | From the OCI labels. Source, and a license given as a link, open in your browser |

<kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>F</kbd> folds the header away so the current tab fills the window, and <kbd>Esc</kbd> brings it back.

## Layers

The Layers tab shows what's inside the image without running a container. On the left is every step of the build in order, base first. A step that made a layer shows its number, the Dockerfile instruction, a short digest and its size as a bar. Steps that only change settings, like `ENV` or `CMD`, sit between them tagged *No files*.

Quayside exports the image through the engine's own `save` and reads each layer once. Layers become browsable as soon as they're read, with progress like "Reading layer 3 of 7" and a **Cancel** button. Images up to 1 GB are read when you open the tab; larger ones wait for **Read Files**. Quayside keeps what it read for next time. On WSL Containers, which has no `image history`, the step instructions appear once the files are read.

On the right are the files for the selected layer:

| Control | Does |
|---|---|
| **This Layer** | Shows only what this step changed, marked *Added*, *Modified* or *Removed* |
| **Everything Up to Here** | Shows the whole filesystem as of this layer, which is where local images start |
| Filter by path | Keeps the matches and the folders above them |
| **Name** or **Size** | Sorts folders first by name, or largest first |

A line above the tree counts the files and bytes and what the layer changed. Folders you open stay open as you move between layers. The tree takes the arrow keys, <kbd>Home</kbd>, <kbd>End</kbd> and <kbd>Page Up</kbd> or <kbd>Page Down</kbd>; <kbd>←</kbd> and <kbd>→</kbd> fold and unfold folders.

Opening a file previews it in place: text and code with highlighting, Markdown, images, audio, video, or a hex view for binary data. **Download…** saves the file to your PC, and **Open** opens it in its Windows app. <kbd>Esc</kbd> goes back to the tree. A symbolic link offers **Go to Target**.

> [!NOTE]
> Deleting a file in a later step doesn't make the image smaller. Open a removed file and **Show in Layer** takes you to the layer that still carries it.

### File history

To see everything that happened to one path, choose the history icon at the end of its row, press <kbd>H</kbd> on it in the tree, or choose **History** while a file is open. A small panel lists every layer that touched the path, base first:

| Mark | Means |
|---|---|
| *Added* | The layer wrote the path where there was none, including after an earlier layer deleted it |
| *Modified* | The layer wrote it again with different contents, size, permissions, owner or link target, and says which |
| *Copied again* | The layer wrote the same bytes again. Nothing changed, but the image now stores both copies |
| *Removed* | The layer deleted it: with a whiteout for the path itself, by deleting or emptying a folder above it (an opaque folder), or by putting a file where a folder above it was |

Each row shows the layer's number, its build step and the size. Choose a row to open that layer with the path selected, or press <kbd>Esc</kbd> to go back to the tree. History needs every layer: for a registry image, the panel offers to download the ones that aren't here yet.

### Open the image in Dive or Dredge

If you use [Dive](https://github.com/wagoodman/dive) or [Dredge](https://github.com/mthalman/dredge), the **…** menu at the end of the Layers tab's toolbar opens the image in them. They run in Quayside's own terminal, over the page; quit them the way you usually do, or close the window. <kbd>F6</kbd> moves from the terminal to the window's buttons.

| Tool | Opens |
|---|---|
| Dive | Local images on every engine. Quayside saves the image with the engine's own `save` for Dive to read, so nothing is pulled, and deletes the copy when Dive closes |
| Dredge | Registry images in Explore, and local images on Docker Engine on this PC, which Dredge reads through Docker's own connection |

Neither is needed for anything else in Quayside. It uses the copy on your `PATH` or from WinGet when there is one. Otherwise, choosing one offers to download it: Quayside fetches a pinned release (Dive 0.13.1, Dredge 8.0.0) from its GitHub release into its own tools folder, which moves with the [data folder](/docs/storage), and checks it against the SHA-256 the release publishes before using it. Nothing is installed system-wide, and **Remove Quayside's Dive** (or Dredge) in the same menu deletes it. If Quayside can't open a terminal of its own, the tool opens in Windows Terminal instead.

::engines Browse the files in a local image

## Efficiency

The Efficiency tab shows how efficiently the image is built and where space goes to waste. It reads the same layers as the Layers tab, so an image read there scores at once, and one that isn't is read the same way: on its own up to 1 GB, or with **Read Layers**.

| Fact | Shows |
|---|---|
| Efficiency | The score, scored the way [Dive](https://github.com/wagoodman/dive) scores images, so the two agree. Below 90% is worth a look |
| Wasted space | Bytes of files written in one layer and then changed or deleted in a later one, and their share of the image |
| Files in the image | What the final filesystem holds |
| In deleted folders | Files inside folders a later step deleted or emptied. Dive leaves these out of its score, but they still take space |

A file written in one layer keeps its bytes in that layer even when a later step replaces or deletes it, so every copy counts as waste, the one you keep included, as in Dive. The tab then lists:

| Section | Lists |
|---|---|
| Suggestions | What to change, each with the files it's about: package caches left behind (apt, apk, npm, pip and others), to clean in the same `RUN` that makes them; compilers and build tools in the final image, for a multi-stage build; and `.git`, `node_modules`, tests or `.env` files copied from the build context, with the `.dockerignore` lines to copy |
| Wasted files | The largest first, with a chip for each layer that wrote or deleted the file |
| Deleted folders | Folders a later step removed, the layers their files came from and the layer that deleted them |
| Largest files and Largest folders | Where the image's size is |
| Biggest layers | Each layer's size, the step that made it and how much of it is waste |

Press a path to open the Layers tab with it selected: a file in the final filesystem opens **Everything Up to Here**, and a layer chip opens that layer's own changes, where the file is marked *Added*, *Modified* or *Removed*. Lists show their first rows; **Show More** shows the rest.

> [!TIP]
> With [AI](/docs/ai) turned on, **Optimize Dockerfile** reads these findings too and proposes the changes, for an image Quayside built.

## Config

The Config tab lists the image's environment variables and labels, each with a copy button. Values whose names look like secrets stay hidden until you press **Show Secrets**.

::shot image-config | Environment variables and labels for shop-api:latest

::engines Image details: config

## Containers

The Containers tab lists the containers created from this image with their state, and the tab's label carries the count. Each one opens its [container details](/docs/container-details). When nothing uses the image, the tab says so: removing it frees its space, and you can pull it again later.

::shot image-containers | The one container that uses shop-api:latest

## Security

The Security tab holds the image's latest vulnerability scan. Until there is one, **Scan Image** runs a scan with Trivy or Grype; after that, **Scan Again** replaces it. The report shows counts by severity, how many fixes are available, and when and with which scanner it ran. If the image changed after the scan, a warning says the report is for an older version.

Filter the vulnerabilities by ID, package or summary, or press a severity chip to see only that severity. Each one lists its ID (linked to the advisory), severity, the package and installed version, the version that fixes it or *No fix yet*, and a summary. With [AI](/docs/ai) turned on, **Explain** beside a vulnerability asks your model what it means for this image. The [Security](/docs/security) page covers the scanners and scanning every image.

::shot image-security | A Trivy report for shop-api:latest

## Inspect

The Inspect tab shows the engine's full JSON for the image, highlighted, with **Copy JSON**. Use it for anything the other tabs don't cover.

::shot image-inspect | Inspect output for shop-api:latest
