---
title: Builds
description: Build images from a Dockerfile or project folder, follow each step as it runs, and look back at past builds with their Dockerfile and full log.
share: Every build, with its steps, cache hits and log
---

The Builds page keeps a history of the images you build in Quayside, with each build's steps, cache hits, duration and output. Open it from **Builds** in the sidebar or with **Go to Builds** in the command palette.

::shot builds | Recent builds of shop-api and shop-worker

## Start a build

**Build…** on this page or on the Images page, or **Build an Image…** in the command palette, opens the Build an Image dialog. It runs the engine's own build, the same as `wslc build`, `docker build` or `podman build`.

| Field | Use |
|---|---|
| Folder | The build context. Everything in it goes to the builder, so keep a `.dockerignore` up to date |
| Dockerfile | Empty uses the one in the folder; **Browse…** picks another file |
| Name and tag | Empty builds an untagged image. Choosing a folder suggests a name from it, like `my-app:latest` |
| Build arguments | **Add Argument** adds a row. Arguments the Dockerfile declares appear as chips you can add with their defaults |
| Target stage | Empty builds the last stage. The Dockerfile's named stages appear as chips |
| Secrets | Files the build reads with `RUN --mount=type=secret,id=<id>`. Quayside keeps each file's path, never what's in it. Not available on Podman for Windows, whose client fails on any `--secret` ([podman-container-tools/podman#29223](https://github.com/podman-container-tools/podman/issues/29223)) |
| Platform | Builds for another platform, like `linux/arm64`. `RUN` steps for another processor need emulation (QEMU) in the engine. On Podman, the base image you already had is replaced by that platform's, so pull it again before running it here. WSL Containers builds for this PC's platform only |
| Don't use the cache | Runs every step again |
| Pull newer base images | Checks the registry for newer `FROM` images |

A build started on the Builds page opens its own page so you can watch it. One started anywhere else shows in [Activity](/docs/activity), with a bar for each step and the current step's latest output.

::engines Build images with step progress

### Drop a Dockerfile

Drag a Dockerfile, or a folder with one in it, from File Explorer onto the Builds page. Quayside finds the Dockerfile (`Dockerfile`, `Containerfile` or `dockerfile` in a folder), suggests a tag, stages and build arguments, and opens the dialog for you to check before pressing **Build**. **Choose Dockerfile…** and **Choose Folder…** at the bottom of the page do the same without dragging. A file without a `FROM` line isn't treated as a Dockerfile.

## The history

| Column | Shows |
|---|---|
| Image | The build's tag, or its folder name when it has none, with the folder path below |
| Status | *Building*, *Succeeded*, *Failed*, *Cancelled* or *Interrupted* |
| Steps | How many steps the build has and how many came from the cache, with a bar for the cached share |
| Duration | How long the build took, counting up while it runs |
| Started | How long ago it started, with the exact time on hover |

Filter by image, folder or status. A row's menu has **Build Again** (**Cancel Build** while it runs), **Edit and Build Again…**, **View Log**, **Copy Folder Path** and **Delete…**. Deleting removes the build's record and log from Quayside, never the image it built. **Clear History** deletes every finished build and leaves running ones alone. Quayside keeps the 100 most recent builds.

## Builders

Below the history, **Builders** lists the engine's BuildKit builders from `docker buildx ls`: each one's name, driver, BuildKit version, the platforms it builds for and whether it's running. The builder that `docker buildx build` uses says *In use*. A builder Docker can't reach shows why.

The last row is the build cache, with how many entries it holds, its size and how much of it no image uses now. **Clear Cache** deletes the unused part after you confirm, so the next builds that relied on it run those steps again.

Docker Engine and WSL Containers build with BuildKit, so both show builders and the build cache. For WSL Containers, Quayside runs the `docker` CLI inside its session, which runs Docker Engine. Podman builds with Buildah, which keeps cached steps as images; **Remove Unused** on the [Storage](/docs/storage) page clears them.

## Build details

Open a build to see its status, duration and when it started, with the step it's on while it runs. The header has **Build Again** (**Cancel Build** while it runs) and **Edit and Build Again…**, and once a build succeeded, **Compare with Previous Build** when the build before it of the same tag made a different image that's still on the engine. It opens the two images side by side, from the earlier to this one, with what changed in their settings, layers and files (see [Compare with another image](/docs/image-details#compare-with-another-image)). The facts below show the folder, the Dockerfile, the image (a link once the build succeeds), how many steps were cached, and the target stage and build arguments when you set them.

### Efficiency

A build that succeeded shows an **Efficiency** card above the tabs: the image's efficiency score, wasted space, size and how many suggestions it has, read from its layers like the image's [Efficiency tab](/docs/image-details#efficiency), which **Details** opens. Under 90%, where Dive's CI check fails, the card warns and says how much space is wasted. Below that, the card compares it with the previous successful build of the same tag: the score in points, and the change in wasted space and size. When there's no earlier build, or the earlier build's image has since been removed, the card says so instead.

### Steps

Each step shows its number as the engine counts them (`3/9`), and its stage in a multi-stage build, its instruction, whether it ran or came from the cache, and how long it took. Press a step that printed output to see what it printed. The running step and a failed step open by themselves.

::shot build-steps | The numbered steps of a shop-api:latest build, each run or cached

### Dockerfile

The Dockerfile tab shows the Dockerfile with highlighting, its path and a button to copy the path. Quayside reads the file from disk when you open the tab, so you see the file as it is now. If it has moved, the tab says it's no longer where the build found it.

::shot build-dockerfile | The multi-stage Dockerfile a shop-api build used

### Log

The Log tab has the build's full output with line numbers, and its label shows the log's size. Lines that mention an error or a failure stand out. Filter the lines, or **Copy Log** to copy all of it. While the build runs, new lines appear as the build prints them, and the log follows the end unless you scroll up to read. The tab shows the last 10,000 lines, and a runaway build's log stops growing at 20 MB with a note saying so.

::shot build-log | The log of a failed build, with the npm errors highlighted

## Failed and cancelled builds

When a build fails, a banner above the tabs gives the error, the failed step opens in Steps, and the Dockerfile tab marks the line it came from with *Failed on line* and its number. With [AI](/docs/ai) turned on, **Explain This Failure** beside the banner asks your model what went wrong.

A cancelled build keeps its record and log with the status *Cancelled*. If Quayside closes while a build is running, the build is marked *Interrupted* and its page says it was cut short; build it again to get the image.
