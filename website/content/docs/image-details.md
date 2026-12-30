---
title: Image details
description: One page per image, with whether it's ready to publish, the files each layer adds, how efficiently it's built, how it compares with another image, its configuration, its installed packages and SBOM, the containers that use it, its vulnerability scan, whether a newer image is published and who signed it, and inspect output.
share: See which files each layer of an image added
---

Open any image from the [Images](/docs/images) list to see its details. The header shows the image's platform, size, layer count, when it was built and how many containers use it. Its actions are **Run…**, **Pull Again** for a tagged image, **More** with **Tag…**, **Push**, **Save to File…** and **Compare With…**, and a remove button that asks first. If containers still use the image, the confirmation tells you the engine will refuse until they're gone.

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

<kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>F</kbd> folds the header away so the current tab fills the window, and <kbd>Esc</kbd> brings it back; each tab remembers it. In a window shorter than 760 pixels the facts fold into one line under the header, which opens them, as a [container's](/docs/container-details#the-header-and-facts) do.

## Readiness

The Readiness tab opens first and says whether the image is ready to publish, or how many things to fix before you push it. Every check runs on this computer from what Quayside already knows about the image, without AI.

::shot image-readiness | The Readiness tab for shop-api:latest, with a secret in its environment to fix first

| Group | Checks |
|---|---|
| Runtime | The user it runs as (root fails), a health check, and whether your program or a shell is process 1 and gets `SIGTERM` |
| Secrets | Environment variables named like passwords, tokens or keys, secrets in its build history, and `.env` files, private keys and credential files in its filesystem |
| Contents | The efficiency score and wasted space, build tools left in the image, files anyone can write to, setuid programs, and whether it has a shell or a package manager |
| Supply chain | Critical and high vulnerabilities from its last scan, an SBOM, the standard OCI labels (source, version, revision, licenses, description) and a version tag instead of `latest` |
| Platform | The platform it was built for, and how to build for Arm as well |

Each check says what it found, why it matters and how to fix it, with the names or paths behind it (never the values of secrets). Checks that need more show how to find out: **Read Layers** reads the image's layers for its file checks, **Scan Now** scans it with your scanner, and **List Packages** lists its packages with Syft. Others open the tab with the details. When the image's base is known (from its `org.opencontainers.image.base.name` label, or the Dockerfile Quayside built it from), **Base image** lists smaller images of the same version, as the [Dockerfile workbench](/docs/builds#base-image) does.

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

Opening a file previews it in place: text and code with highlighting, Markdown, images, audio, video, or a hex view for binary data. **Download…** saves the file to your PC, and **Open** opens it in the app your OS uses for that type. <kbd>Esc</kbd> goes back to the tree. A symbolic link offers **Go to Target**.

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

## Compare with another image

**More** > **Compare With…** puts this image beside another one: pick an image on this engine (or type its name or ID), or choose **A Registry** and type a reference like `node:22-slim` to read that one straight from its registry without pulling it. **Compare with Previous Build** on a [build](/docs/builds) and **Compare With…** on Browse Files in [Explore](/docs/explore) open the same page, and **Change…** on either side, or **Swap**, picks again.

Comparing needs every layer of both images, read the same way as the Layers tab: a local image up to 1 GB is read on its own, larger ones wait for **Read Layers**, and a registry image shows its download size and waits for **Download Layers**. Layers both images share are only read once. The comparison then has three tabs:

| Tab | Shows |
|---|---|
| Summary | The base OS (from `/etc/os-release`), platform, size, layer and file counts, entrypoint, command, user, working folder, stop signal and health check side by side; then the packages added, removed or at another version (a registry image's come from the SBOM its registry holds, such as the one Docker's official images carry), grouped by type with **All**, **Added**, **Removed** or **Changed** and a filter; then the environment variables, exposed ports, volumes and labels that differ. **Show Unchanged** adds the rest, and values whose names look like secrets stay hidden until **Show Secrets** |
| Layers | Both images' layers, base first, lined up: *Shared* layers are identical (nothing in them differs), *Changed* ones sit in the same place with different contents, and *Added* or *Removed* ones are in only one image. Each shows the step that made it and its size, and opens that layer in its image's Layers tab |
| Files | Every file added, removed or changed between the two images' final filesystems, grouped by folder, with **All**, **Added**, **Removed** or **Changed** and a path filter. A changed file says what changed: its contents, size, permissions, owner, type or link target |

Files are compared after each image's layers are merged, the way containers see them, so files a later step deleted don't count, and a file rewritten with the same bytes isn't a change. Open a file to see it: a changed text file shows a line-by-line diff (the first megabyte of each version), and **Open in** shows the two versions side by side in the diff tool you set for `git difftool` (`git config --global diff.tool`), or in VS Code when that's on your `PATH`. Long files changed in several places still diff line by line. An added or removed file opens in the usual preview. **Save** keeps either version.

The file list takes the arrow keys, <kbd>Home</kbd>, <kbd>End</kbd> and <kbd>Page Up</kbd> or <kbd>Page Down</kbd>; <kbd>←</kbd> and <kbd>→</kbd> fold and unfold a folder, and <kbd>Enter</kbd> opens a file. <kbd>Esc</kbd> goes back to the list.

::engines Compare two images

## Config

The Config tab lists the image's environment variables and labels, each with a copy button. Values whose names look like secrets stay hidden until you press **Show Secrets**.

::shot image-config | Environment variables and labels for shop-api:latest

::engines Image details: config

## Packages

The Packages tab lists what's installed in the image: its OS release from `/etc/os-release`, the OS packages (apk, dpkg or rpm) and the language packages, like npm, pip, NuGet, Go modules, Cargo and Maven. Quayside reads them with [Syft](https://github.com/anchore/syft), Anchore's free, open source SBOM tool, on your PC. If Syft isn't there yet, **Get Syft** downloads it after you confirm, the same way the [scanners](/docs/security#scanners) are downloaded.

**List Packages** exports the image through the engine's own `save` and runs Syft over it, as a job in [Activity](/docs/activity) that you can cancel. Quayside keeps the list for that image, so it's there next time; **List Again** reads it again.

Packages are grouped by type, OS packages first. Each shows its name, version, licenses and the file it was found in, with the layer that holds that file. Filter by name, version, license or path, or press a type's chip to see only that type. Lists with thousands of packages stay quick to scroll.

**Export SBOM** saves the image's software bill of materials as **CycloneDX JSON** or **SPDX JSON**, wherever you choose. Both come from the same Syft run as the list, so exporting is instant.

> [!TIP]
> Once an image's packages are listed, a scan of it reads the saved SBOM instead of exporting the image again, and finds the same vulnerabilities. Trivy gets a copy with each OS package's source package added, which it matches Debian and Alpine advisories by; Red Hat-based images are still exported for Trivy.

## Containers

The Containers tab lists the containers created from this image with their state, and the tab's label carries the count. Each one opens its [container details](/docs/container-details). When nothing uses the image, the tab says so: removing it frees its space, and you can pull it again later.

::shot image-containers | The one container that uses shop-api:latest

## Security

The Security tab holds the image's latest vulnerability scan. Until there is one, **Scan Image** runs a scan with every installed scanner (Trivy, Grype or both); after that, **Scan Again** replaces it. The report shows counts by severity, how many fixes are available, and when and with which scanners it ran. If the image changed after the scan, a warning says the report is for an older version.

Filter the vulnerabilities by ID, package or summary, or press a severity chip to see only that severity. Each one lists its ID (linked to the advisory), severity, the package and installed version, the version that fixes it or *No fix yet*, and a summary. With [AI](/docs/ai) turned on, **Explain** beside a vulnerability asks your model what it means for this image. The [Security](/docs/security) page covers the scanners and scanning every image.

::shot image-security | A Trivy report for shop-api:latest

## Updates

The Updates tab, on tagged images, says whether a newer image is published under the tag and what taking it means. Its label carries an arrow while an update is waiting, and the header shows **UPDATE**, which opens the tab. Until the image has been checked, **Check for Updates** asks its registry, the same way as on the [Images](/docs/images#check-for-updates) page; nothing is asked on its own.

::shot image-updates-tab | The Updates tab for postgres:17-alpine: the current and latest digests, then tiles for the download, packages, vulnerabilities fixed and new, and settings that change

The top line says *Update available* with when the newer image was published and when Quayside checked, or *Up to date*. Below it, **Current** and **Latest** show each image's digest in groups of four, when it was built, its platform, size and layer count, each with a copy button. Then a row of tiles, each opening the two images in [Compare](#compare-with-another-image):

| Tile | Shows |
|---|---|
| Download | What pulling the update downloads (its layers this image doesn't share), how many layers are new and how the size changes |
| Packages | Packages changed, added and removed, from the SBOMs the registry holds for both images (Docker's official images carry them). Without one, the tile says why: List Packages on the Packages tab covers this image |
| Fixed and New | Vulnerabilities the update fixes and the ones it brings, by severity. Grype (or Trivy) scans both SBOMs on your PC; with neither installed, **Get a scanner** opens the [Security](/docs/security) page |
| Settings | Environment variables, ports, volumes, labels and run settings that differ, such as `PG_VERSION` going from 17.7 to 17.8 |

Reading the previews takes manifests, configs and SBOMs only, never the layers, and runs once per update: leave the tab and come back, and the answer is there.

### Trust

**Trust** says who signed the image the update would bring (or, when it's up to date, the one you have), checked with [cosign](https://github.com/sigstore/cosign):

| Lamp | Means |
|---|---|
| *Verified* | The signature holds and comes from the signer expected for this image |
| *Signed* | The signature holds, and nobody said whose to expect. The signer is shown once cosign confirms it by name; otherwise the panel says *Signed (signer not verified)* |
| *Didn't verify* | A signature is there but it's from someone else, or it doesn't hold. The reason names who did sign |
| *Not signed* | No cosign or Sigstore signature |
| *Notation* | Only Notation signatures, which Quayside lists but doesn't check |
| *Not checked* | It's signed, but cosign isn't here yet. **Get cosign** downloads it after you confirm |

::shot image-trust | The Trust panel for cgr.dev/chainguard/nginx: verified, signed by Chainguard's release workflow, with its transparency log entry, source repository, commit, build date and signed attestations

Under the lamp are the signer's identity and issuer, when it was signed, its entry in Sigstore's transparency log (opening it on search.sigstore.dev), and for builds on GitHub Actions, the repository, commit and workflow run. Signed SLSA provenance adds the builder and build date, and the attestations attached to the image (SBOM, provenance, VEX) are listed with whether each is signed. Provenance Docker's builder attached without a signature is shown as such.

Quayside knows whose signature to expect for Chainguard's images, Kubernetes' (`registry.k8s.io`) and Docker Hardened Images. For anything else, **Expect a Signer…** takes a keyless identity and issuer (such as a GitHub Actions workflow address and `https://token.actions.githubusercontent.com`) or a public key, and checks again against it. Quayside remembers it for the repository; **Forget** goes back to the list. Keyless checks contact Sigstore's public services (see [Privacy](/docs/privacy)).

Without an expected signer, anyone who can push to the repository can attach a signature whose certificate names someone else. So Quayside shows a signer only after cosign verifies the signature for that identity and issuer exactly, trying up to 3 of the identities the attached signatures claim. When none checks out, the panel and `get_image_update` say *Signed (signer not verified)* and name no signer; **Expect a Signer…** checks for the one you trust.

### Update and recreate

| Action | Does |
|---|---|
| **Update** | Pulls exactly the digest previewed, by digest, tags it with the image's name, and keeps the image it replaced for 7 days. Containers keep running on the current image. Called **Update Image Only** when containers use the image |
| **Update and Recreate N Containers** | The same, then replaces each container on the image with a new one on the update that keeps what the container was created with, its anonymous volumes included. Containers in a Compose app go through [Apply Changes](/docs/apps); others are recreated one at a time, and one that won't start is put back as it was. It asks first, naming the containers |

When the image has containers, **Containers it recreates** under the tiles says what happens to each one before you take the update:

::shot image-updates-recreate | Containers it recreates for postgres:17-alpine: shop-db-1 through its app, pg-reports keeping everything, pg-scratch with 2 settings left out, and agent-db, a sandbox, not recreated

| Lamp | Means |
|---|---|
| *Through its app* | Its Compose app's Apply Changes recreates it from the compose file. It keeps its anonymous volumes, as `docker compose up` does |
| *Keeps everything* | It's recreated on its own with every setting it was created with |
| *N settings left out* | The same, except the settings named, which no setting of Quayside's holds |
| *Not recreated* | It stays on the current image, with why: a [sandbox](/docs/sandboxes) keeps the image you reviewed, and Podman makes and replaces a pod's infra container itself |

A container recreated on its own keeps its environment, command and entrypoint, user and working folder, labels (its Compose app's and Quayside's included), ports, restart policy, CPU, memory, swap and process limits, health check, host and domain name, its networks with its aliases on each, its volumes and folders, memory mounts, the anonymous volumes its image declares (mounted again by name, so the data stays with it), GPUs, devices, privileged mode, added and dropped capabilities, security options, `/dev/shm` size, extra hosts, DNS servers and options, sysctls, ulimits, init, terminal, runtime and Podman pod. Settings the list can name as left out: the limit on restarts (a container run with `--restart on-failure:5` restarts on failure as often as it fails), publishing every exposed port on a random host port (`--publish-all`), a fixed address on a network, the host's processes (`--pid host`), extra groups (`--group-add`), links (`--link`), the user namespace mode, CPU pinning, memory reservation, `--oom-kill-disable`, and mounts other than volumes, folders and memory.

The question before the update says the same: one row per container, with what it leaves out in warning ink and why a container that stays isn't recreated. [Duplicate](/docs/containers#duplicate) reads a container the same way, but a copy runs beside the original, so it gets fresh anonymous volumes and none of the original's network aliases.

The pull shows its progress in [Activity](/docs/activity), where you can cancel it, and a notification says which containers were recreated and until when the previous image is kept. A container that couldn't be recreated is named with the reason.

Before a container that mounts a named volume is replaced, Quayside stops it and takes a [save point](/docs/volumes#save-points) of the volume, so the copy holds data at rest. Compose containers get theirs from Apply Changes the same way. The save points follow the limits in [Settings > Save points and volume backups](/docs/settings#save-points-and-volume-backups), and a notification names them with **Restore…**. An anonymous volume isn't saved this way, but the new container mounts the same one, so its data stays.

With the [change timeline](/docs/app-details#timeline) on, the Timeline tab of each recreated container records the move with the old and new image IDs, credited to you or to the agent that asked. A container recreated on its own reads *Updated to the latest postgres:17-alpine*, and one in a Compose app shows under that app's Apply Changes entry.

### Roll back

::shot image-roll-back | Rolling back postgres:17-alpine, with the offer to put back the data in shop_pgdata from the save point the update took

For 7 days after an update, the tab says when the update was taken, and **Roll Back** puts the tag back on the previous image and recreates the same containers on it, keeping what they were created with and their anonymous volumes as the update did. It asks first. Quayside keeps the previous image for that week even through cleanups; if you remove it anyway, rolling back pulls it again by its digest. See [The version an update replaced](/docs/images#the-version-an-update-replaced). The change timeline records the way back too, as *Rolled back to the previous postgres:17-alpine*.

When the update took save points, the question offers **Put back the data in** the volumes **from before the update**. A newer version may have changed its data in a way the previous one can't read, such as a database's files. Once the containers run the previous image, Quayside stops them, keeps a save point of what the volumes hold now, puts back the copies from before the update and starts them again. Whatever the containers wrote since the update is in that new save point.

::engines Image updates

## Inspect

The Inspect tab shows the engine's full JSON for the image, highlighted, with **Copy JSON**. Use it for anything the other tabs don't cover.

::shot image-inspect | Inspect output for shop-api:latest

## Tabs from extensions

A [Quayside extension](/docs/extension-api) can add tabs to every image's page, after **Inspect**, each marked with a puzzle piece and named for the extension it comes from.
