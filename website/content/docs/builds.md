---
title: Builds
description: Check a Dockerfile and fix it before you build, build images from a Dockerfile or project folder, follow each step as it runs, and look back at past builds with their Dockerfile and full log.
share: Every build, with its steps, cache hits and log
---

The Builds page is where you work on Dockerfiles and build images from them. It checks a Dockerfile before you build, and keeps a history of the images you build in Quayside, with each build's steps, cache hits, duration and output. Open it from **Builds** in the sidebar or with **Go to Builds** in the command palette.

No Dockerfile yet? **Containerize a Folder…** reads a project folder and drafts a Dockerfile, a `.dockerignore` and a `compose.yaml` for it (see [Containerize a folder](/docs/containerize)).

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

When the Dockerfile has problems or warnings, the dialog says how many under the Dockerfile field, with a link to review them in the workbench. You can still build.

## Check a Dockerfile

**Dockerfiles** at the top of the page lists the Dockerfiles you opened before, each with how many problems and warnings its last check found. **Open Dockerfile…**, **Open Folder…**, **Check a Dockerfile…** in the command palette, or dragging a Dockerfile or a folder with one in it from File Explorer onto the page opens it in the Dockerfile workbench. In a folder, Quayside looks for `Dockerfile`, `Containerfile` or `dockerfile`; a folder without one offers **Containerize This Folder**. A file without a `FROM` line isn't treated as a Dockerfile.

::shot dockerfile-workbench | The Dockerfile workbench with a warning marked on each line it's about

The workbench shows the Dockerfile with a marker beside each line a check is about, and the findings beside it, grouped into correctness, security, build cache and image size, worst first. Each finding says what Quayside found, why it matters and how to fix it, often with a snippet to copy. Press a marker to jump to its finding, or a finding to see its lines. Press an instruction's keyword, like `CMD` or `ARG`, to read what it does, its forms and what catches people out. The checks run on this computer, without AI, and the workbench checks the file again when you come back to the window, so edits you make elsewhere show up.

**Build…** opens the Build an Image dialog for this Dockerfile and its folder. **Open in VS Code** opens the file at the selected finding's line, and the buttons beside it copy the path, show the file in its folder and check it again.

A multi-stage Dockerfile shows its stages above the file: each stage's base, the stages it copies from, and which one is the final image.

### Fix a finding

Quayside can make some fixes itself: exec-form `CMD` and `ENTRYPOINT`, an absolute `WORKDIR`, `USER` for a base image that already has a non-root user, cleaning `apt`, `apk`, `pip`, `yum` and `dnf` caches, `COPY` instead of `ADD`, and a `.dockerignore` with what your folder holds that shouldn't be sent to the builder. **Fix This** on a finding, or **Review Fixes…** for all of them, shows every change as a diff first, including a new `.dockerignore`. **Make Fixes** writes them, and only if the file hasn't changed since Quayside checked it. Everything else in the file stays as it was.

::shot dockerfile-fixes | Six fixes shown as a diff of the Dockerfile and a new .dockerignore

To turn a check off for one instruction, put `# quayside ignore=<rule>` on the line above it, with the rule shown at the bottom of the finding. Docker's own `# check=skip=<Name>` directive at the top of the file turns off the checks that match [Docker's build checks](https://docs.docker.com/reference/build-checks/), which the finding names.

### Base image

**Base Image** looks up smaller images of the same version as the one the final stage starts from, such as `node:22-slim` and `node:22-alpine` for `node:22`, distroless and chiseled images, or a JRE instead of a JDK. Each one is checked against its registry, with its download size for this computer's platform and what you give up (Alpine's musl libc, no shell, the need for a build stage). **Use This Image** changes the `FROM` line, after showing you the diff, for images that work without other changes. It never suggests another major version.

### Learn

**Learn** explains the parts of a Dockerfile people most often get wrong: `CMD` and `ENTRYPOINT` (with Docker's table of what runs for each combination), exec and shell form, `ARG` and `ENV`, `COPY` and `ADD`, layers and the build cache, multi-stage builds, and what `EXPOSE` and `VOLUME` do.

### The checks

| Rule | Finds |
|---|---|
| `parse-error` | A line Docker can't read, such as an unknown instruction or a heredoc that never ends |
| `shell-form-cmd` | `CMD` in shell form, which makes the shell process 1 so your program never gets `SIGTERM` |
| `shell-form-entrypoint` | `ENTRYPOINT` in shell form, which also ignores `CMD` and `docker run` arguments |
| `cmd-wrapped-by-entrypoint` | An exec-form `ENTRYPOINT` with a shell-form `CMD`, which passes `/bin/sh -c` to the entrypoint |
| `repeated-instruction` | More than one `CMD`, `ENTRYPOINT` or `HEALTHCHECK` in a stage, where only the last counts |
| `relative-workdir` | A relative `WORKDIR` |
| `cd-in-run` | `cd` at the start of a `RUN`, which doesn't carry over to the next instruction |
| `arg-not-in-scope` | An `ARG` declared before `FROM` and used in a stage without declaring it again |
| `undefined-variable` | A variable nothing in the Dockerfile declares |
| `copy-from-unknown-stage` | `COPY --from` a stage that doesn't exist yet |
| `duplicate-stage-name` | Two stages with the same name |
| `stage-name-casing` | A stage name with capitals |
| `from-as-casing` | `FROM` and `AS` written in different cases |
| `instruction-casing` | An instruction written in a different case from the rest of the file |
| `expose-invalid` | An `EXPOSE` that isn't a port, such as `8080:80` |
| `maintainer-deprecated` | `MAINTAINER`, which Docker deprecated |
| `copy-destination-not-folder` | `COPY` or `ADD` with several sources and a destination that doesn't end in `/` |
| `legacy-key-value` | `ENV key value` or `LABEL key value` instead of `key=value` |
| `runs-as-root` | A final stage that never sets a non-root `USER` |
| `secret-in-arg-or-env` | An `ARG` or `ENV` named like a password, token or key |
| `pipe-to-shell` | `curl` or `wget` piped into a shell |
| `add-url-without-checksum` | `ADD` from a URL without `--checksum` |
| `sudo-in-run` | `sudo` in a `RUN` |
| `chmod-777` | Files made writable by everyone |
| `base-latest-tag` | A base image without a tag, or tagged `latest` |
| `base-not-pinned` | A base image that isn't pinned to a digest |
| `expose-ssh` | `EXPOSE 22` |
| `apt-upgrade` | `apt-get upgrade` in a build |
| `copy-before-install` | `COPY .` before the dependency install, so any code change reinstalls everything |
| `apt-update-alone` | `apt-get update` in a `RUN` without the install |
| `cache-mount` | A package install that could keep its downloads in a BuildKit cache mount |
| `no-dockerignore` | `COPY .` without a `.dockerignore` |
| `dockerignore-gaps` | Folders like `.git`, `node_modules` or `.env` files the `.dockerignore` doesn't leave out |
| `apt-install-without-yes` | `apt-get install` without `-y` |
| `apt-install-recommends` | `apt-get install` without `--no-install-recommends` |
| `apt-lists-left` | apt's package lists left in the layer |
| `apk-cache-left` | `apk add` without `--no-cache` |
| `pip-cache-left` | `pip install` without `--no-cache-dir` |
| `yum-cache-left` | `yum`, `dnf` or `microdnf` without `clean all` |
| `build-tools-in-final-image` | A final image built on an SDK or compiler image, or one that installs compilers |
| `add-instead-of-copy` | `ADD` for local files that aren't archives |
| `dev-dependencies-in-final-image` | `npm ci` or `npm install` in the final stage without `--omit=dev` |
| `consecutive-runs` | Four or more `RUN` instructions in a row |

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

Open a build to see its status, duration and when it started, with the step it's on while it runs. The header has **Build Again** (**Cancel Build** while it runs) and **Edit and Build Again…**, and once a build succeeded, **Check Readiness**, which opens the image's [Readiness](/docs/image-details#readiness) tab, and **Compare with Previous Build** when the build before it of the same tag made a different image that's still on the engine. It opens the two images side by side, from the earlier to this one, with what changed in their settings, layers and files (see [Compare with another image](/docs/image-details#compare-with-another-image)). The facts below show the folder, the Dockerfile, the image (a link once the build succeeds), how many steps were cached, and the target stage and build arguments when you set them.

### Efficiency

A build that succeeded shows an **Efficiency** card above the tabs: the image's efficiency score, wasted space, size and how many suggestions it has, read from its layers like the image's [Efficiency tab](/docs/image-details#efficiency), which **Details** opens. Under 90%, where Dive's CI check fails, the card warns and says how much space is wasted. Below that, the card compares it with the previous successful build of the same tag: the score in points, and the change in wasted space and size. When there's no earlier build, or the earlier build's image has since been removed, the card says so instead.

### Steps

Each step shows its number as the engine counts them (`3/9`), and its stage in a multi-stage build, its instruction, whether it ran or came from the cache, and how long it took. Press a step that printed output to see what it printed. The running step and a failed step open by themselves.

::shot build-steps | The numbered steps of a shop-api:latest build, each run or cached

### Dockerfile

The Dockerfile tab shows the Dockerfile with its path, a button to copy the path, and **Open in Workbench**. Quayside reads the file from disk when you open the tab, so you see the file as it is now, with its findings marked on their lines and listed beside it. If the file changed since the build, the tab says so. If it has moved, the tab says it's no longer where the build found it.

::shot build-dockerfile | The multi-stage Dockerfile a shop-api build used

### Log

The Log tab has the build's full output with line numbers, and its label shows the log's size. Lines that mention an error or a failure stand out. Filter the lines, or **Copy Log** to copy all of it. While the build runs, new lines appear as the build prints them, and the log follows the end unless you scroll up to read. The tab shows the last 10,000 lines, and a runaway build's log stops growing at 20 MB with a note saying so.

::shot build-log | The log of a failed build, with the npm errors highlighted

## Failed and cancelled builds

When a build fails, a banner above the tabs gives the error, the failed step opens in Steps, and the Dockerfile tab marks the line it came from with *Failed on line* and its number. With [AI](/docs/ai) turned on, **Explain This Failure** beside the banner asks your model what went wrong.

A cancelled build keeps its record and log with the status *Cancelled*. If Quayside closes while a build is running, the build is marked *Interrupted* and its page says it was cut short; build it again to get the image.
