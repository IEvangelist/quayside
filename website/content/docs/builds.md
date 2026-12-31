---
title: Builds
description: Check a Dockerfile and fix it before you build, build images from a Dockerfile or project folder, bake every target in a Bake file, choose builders and build caches, follow each step as it runs, and look back at past builds with their Dockerfile and full log.
share: Every build, with its steps, cache hits and log
---

The Builds page is where you work on Dockerfiles and build images from them. It checks a Dockerfile before you build, and keeps a history of the images you build in Quayside, with each build's steps, cache hits, duration and output. Open it from **Builds** in the sidebar or with **Go to Builds** in the command palette.

No Dockerfile yet? **+** creates one in a folder you choose, from a starter that fits the project Quayside finds there (see [Create a Dockerfile](/docs/dockerfile-editor#create-a-dockerfile)). **Containerize a Folder…** reads a project folder and drafts a Dockerfile, a `.dockerignore` and a `compose.yaml` for it (see [Containerize a folder](/docs/containerize)).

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

**Advanced**, folded under those fields, sets the builder and the build cache. Folded, it sums up what's set, such as *Builder multiarch, reads a cache from 1 place*.

| Advanced | Use |
|---|---|
| Builder | Another BuildKit builder from [Builders](#builders). A builder other than the engine's own keeps what it builds to itself, so Quayside loads the image into the engine when the build ends |
| Read a cache from | Folders and registry references whose cached steps the build reuses. A cache that isn't there yet only makes the build slower |
| Save the cache to | A folder, a registry reference, or inside the image (`inline`), for CI or another PC to read. **Every stage** saves the steps of earlier stages too (`mode=max`), so more is reused and the cache is bigger |

Docker Engine takes every option. Its own builder saves a folder or registry cache only with the containerd image store; another builder always can. Podman reads and saves a registry cache only, in a repository without a tag such as `quay.io/you/app-cache`, because Buildah tags each cached step there itself. WSL Containers and Apple's containers take no builder or cache options, and the dialog keeps each one in view, turned off, with the reason.

::shot build-advanced | Advanced open in Build an Image: the multiarch builder, a cache read from a registry reference and saved to a folder with every stage, and a note on the engine's own builder

A build started on the Builds page opens its own page so you can watch it. One started anywhere else shows in [Activity](/docs/activity), with a bar for each step and the current step's latest output.

::engines Build images with step progress

When the Dockerfile has problems or warnings, the dialog says how many under the Dockerfile field, with a link to review them in the workbench. You can still build.

## Check a Dockerfile

**Dockerfiles** at the top of the page lists the Dockerfiles you opened before, each with how many problems and warnings its last check found. **Open Dockerfile…**, **Open Folder…**, **Check a Dockerfile…** in the command palette, or dragging a Dockerfile or a folder with one in it from File Explorer onto the page opens it in the Dockerfile workbench. In a folder, Quayside looks for `Dockerfile`, `Containerfile` or `dockerfile`; a folder without one offers **Containerize This Folder**. A file without a `FROM` line isn't treated as a Dockerfile.

::shot dockerfile-workbench | The Dockerfile editor with each problem and warning underlined, and the findings in the panel under it

The workbench opens the Dockerfile in the [Dockerfile editor](/docs/dockerfile-editor), which checks the text as you type. Each problem and warning is underlined, with its lamp's shape in the gutter, and the **Findings** tab in the [panel under the editor](/docs/dockerfile-editor#the-panel-under-the-editor) lists them worst first, one a line with its category: correctness, security, build cache or image size. The finding you choose says what Quayside found, why it matters and how to fix it, often with a snippet to copy, and the editor shows its lines. Rest the pointer on an instruction's keyword, like `CMD` or `ARG`, to read what it does, its forms and what catches people out. The checks run on this computer, without AI, and the workbench checks the file again when you come back to the window, so edits you make elsewhere show up.

**Save** (<kbd>Ctrl</kbd> <kbd>S</kbd>) writes the editor's text to the file. **Build…** saves first, then opens the Build an Image dialog for this Dockerfile and its folder. **Open in VS Code** opens the file at the selected finding's line and **Check Again** reads the file again, and the buttons after the path copy it and show the file in its folder.

A multi-stage Dockerfile shows its stages above the editor: each stage's base, the stages it copies from, and which one is the final image. Select a stage to fold the others in the editor.

### Fix a finding

Quayside can make some fixes itself: exec-form `CMD` and `ENTRYPOINT`, an absolute `WORKDIR`, `USER` for a base image that already has a non-root user, cleaning `apt`, `apk`, `pip`, `yum` and `dnf` caches, `COPY` instead of `ADD`, and a `.dockerignore` with what your folder holds that shouldn't be sent to the builder. **Fix This** on a finding makes the fix in the editor, where <kbd>Ctrl</kbd> <kbd>Z</kbd> takes it back and **Save** writes it. **Review Fixes…** shows all of them as a diff first, as does a fix that creates a `.dockerignore`. **Make Fixes** puts the Dockerfile's changes in the editor. When the fixes include a new `.dockerignore`, the button reads **Make Fixes and Create File**, and Quayside writes that file straight away, since it's a file of its own. Everything else in the file stays as it was.

::shot dockerfile-fixes | Six fixes shown as a diff of the Dockerfile and a new .dockerignore

To turn a check off for one instruction, put `# quayside ignore=<rule>` on the line above it, with the rule shown at the bottom of the finding. Docker's own `# check=skip=<Name>` directive at the top of the file turns off the checks that match [Docker's build checks](https://docs.docker.com/reference/build-checks/), which the finding names.

### Base image

**Smaller base images** on the editor's [Optimize tab](/docs/dockerfile-editor#optimize) looks up smaller images of the same version as the one the final stage starts from, such as `node:22-slim` and `node:22-alpine` for `node:22`, distroless and chiseled images, or a JRE instead of a JDK. Each one is checked against its registry, with its download size for this computer's platform and what you give up (Alpine's musl libc, no shell, the need for a build stage). **Use This Image** changes the `FROM` line, after showing you the diff, for images that work without other changes. It never suggests another major version.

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
| `secret-in-source` | A credential written into the file: an AWS access key ID, a GitHub, GitLab, Slack or npm token, a private key, a password in a URL, or a password given to a login command. The finding shows the value masked |
| `insecure-download` | A download that skips its certificate check (`curl -k`, `wget --no-check-certificate`, `pip --trusted-host`, npm's `strict-ssl false`, git's `http.sslVerify=false`, or a variable such as `NODE_TLS_REJECT_UNAUTHORIZED=0`), or a file fetched over plain `http://` that the same `RUN` runs |
| `insecure-build` | `RUN --security=insecure`, and `RUN --network=host` as a note |
| `key-in-image` | `COPY` or `ADD` of an SSH key or `.ssh` folder, a `.pem` or `.key` file that isn't a certificate, `.npmrc`, `.pypirc` or an `.env` file |
| `base-end-of-life` | A base image, or the distribution its tag names, past its end of life: Node.js, Python, Go, .NET, Java, PHP, Ruby, Debian, Ubuntu or Alpine. A Debian release that only Debian LTS still fixes is a note |

The Dockerfile editor's [Validate tab](/docs/dockerfile-editor#validate-with-buildkit) runs BuildKit's own checks on a Dockerfile and marks the ones these checks find too.

## Bake

Bake builds every image a definition describes in one run: a `docker-bake.hcl`, a `docker-bake.json` or a Compose file. **Bake** on the Builds page lists the definitions you opened before, with how many targets and groups each has. **Open Bake File…**, **Bake a Folder…**, or dragging a Bake file or a folder with one onto the page opens it on the Bake page. For a folder, Bake reads its own files there: `docker-bake.hcl`, `docker-bake.json`, their `.override` files and the Compose file.

::shot builds-bake | The shop's targets in the graph after baking the ci group

The page reads the definition with `docker buildx bake --list` and `--print`, so targets, groups and variables appear as Bake resolves them, with `inherits` and variables applied.

| Tab | Shows |
|---|---|
| Graph | Each target, right of the targets it builds on through `target:` contexts. An edge names the context when its name differs from the target's. A node has the target's Dockerfile, first tag and platforms, and once a run starts, its steps as a track and how it ended, with a link to its build. Export the graph as SVG or Mermaid from the frame |
| Targets | The same targets in a table: Dockerfile, image, platforms, groups and the last run, each run linking to its build |
| Variables | Each variable's value as Bake reads it now. An environment variable of the same name sets one |

Choose what to bake with the group chips (the default group, each named group, or every target), the checkbox on a node or a row, or **Bake Only** in a node's menu. The line under the options says what the run builds, targets the chosen ones build on included. **Builder** picks a builder for the run, and **Don't use the cache** and **Pull newer base images** work as they do in the Build dialog.

**Bake** runs `docker buildx bake` in the definition's folder, so relative contexts and Dockerfiles start there. The run shows in [Activity](/docs/activity) with **Cancel**, and each target joins the history as a build of its own, with its steps and log and a *Bake* tag. When a target fails, Bake stops the rest, and the banner names the target that failed and the ones that built before it.

::shot builds-bake-targets | The Targets tab after a run where api failed and web stopped

Bake needs Docker Engine. WSL Containers would run Bake inside its session, which can't read the files on this PC, and Podman and Apple's containers have no Bake; the page says so and offers the Build dialog instead.

## The history

| Column | Shows |
|---|---|
| Image | The build's tag, or its folder name when it has none, with the folder path below |
| Status | *Building*, *Succeeded*, *Failed*, *Cancelled* or *Interrupted* |
| Steps | How many steps the build has and how many came from the cache, with a bar for the cached share |
| Duration | How long the build took, counting up while it runs |
| Started | How long ago it started, with the exact time on hover |

Filter by image, folder or status. A row's menu has **Build Again** (**Cancel Build** while it runs), **Edit and Build Again…**, **View Log**, **Copy Folder Path** and **Delete…**. A Bake target's row has **Bake Again** and **Open in Bake** in their place, and **Cancel Bake** stops its whole run. Deleting removes the build's record and log from Quayside, never the image it built. **Clear History** deletes every finished build and leaves running ones alone. Quayside keeps the 100 most recent builds.

## Builders

Below the history, **Builders** lists the engine's BuildKit builders from `docker buildx ls`: each one's name, driver, BuildKit version, when it last built, the platforms it builds for and whether it's running. The builder that `docker buildx build` uses says *In use*. A builder Docker can't reach shows why.

A builder's menu has **Use for Builds**, **Start** or **Stop**, **Inspect…**, **Copy Name** and **Remove…**. **Inspect…** shows each node's endpoint, BuildKit version, platforms, driver options, BuildKit flags, labels and cache cleanup rules. Removing a builder deletes its BuildKit container and its cache after you confirm; images it put into the engine stay. A builder that belongs to a Docker context, such as `default` or Docker Desktop's `desktop-linux`, runs as long as its engine does, so its menu has no **Start**, **Stop** or **Remove…**.

### Create a builder

**Create Builder…** opens Create a Builder.

| Driver | Builds |
|---|---|
| Container | In a BuildKit container on this engine (`docker-container`): for other platforms through emulation, saving caches anywhere, with a cache apart from the engine's. **BuildKit image** pins the image it runs |
| Remote BuildKit | On a BuildKit daemon somewhere else: `tcp://host:port`, with **Use TLS** for a CA certificate and an optional client certificate and key, or `ssh://user@host` |
| Kubernetes | As a deployment in the cluster your kubeconfig's current context points at, with a namespace and 1 to 20 replicas |

The **Platforms** chips set the platforms the builder takes; with none chosen it offers what BuildKit reports. **Put built images into the engine** loads each image a build makes (`default-load=true`), and **Use it for builds** makes it the builder `docker build` and Quayside's builds use.

Before anything changes, **What will change** lists each command Quayside will run and what it does. **Create Builder** then runs them as steps, each with a lamp, a one-line result and how long it took; open a step to see its command and what it printed. A step that fails says why. When the builder was made but BuildKit didn't start, **Remove** takes it away, or fix the cause and use **Start** from its menu.

::shot builders-create | Create a Builder for a remote BuildKit over TLS, with the commands it will run

::shot builders-create-steps | The steps of making a multi-platform builder, each with its result and time

Over SSH, Quayside checks the connection first with `ssh -o BatchMode=yes -o StrictHostKeyChecking=yes`, so a key or an agent has to answer and the host has to be in `known_hosts` already. Nothing asks for a password or a host key. TLS files are for TCP only.

The last row of **Builders** is the build cache, with how many entries it holds, its size and how much of it no image uses now. **Clear Cache** deletes the unused part after you confirm, so the next builds that relied on it run those steps again, and the notification says how much the engine freed.

Docker Engine and WSL Containers build with BuildKit, so both show builders and the build cache. For WSL Containers, Quayside runs the `docker` CLI inside its session, which runs Docker Engine. WSL Containers builds with its own builder, so it lists builders without making or choosing them. Podman builds with Buildah, which keeps cached steps as images; **Remove Unused** on the [Storage](/docs/storage) page clears them.

## BuildKit history

**BuildKit history** lists the builds BuildKit recorded on a builder (`docker buildx history ls`), whichever tool started them: Quayside, a terminal or your editor. The builder in use is the default; the picker shows another's. Each row has the build's name, status, steps and cached steps, duration and start time, and a hammer opens Quayside's own record of the same build when there is one.

A record's menu has **Inspect…**, **Export…**, **Copy Record ID** and **Remove from History…**. **Inspect…** shows the context, Dockerfile, platforms and Git repository, the error with the failing step's output and the Dockerfile lines around it, build arguments, named contexts, labels, the images it started from and what it made. **Export…** and **Export All…** write `.dockerbuild` files, and **Import…** loads one into Docker Desktop's Builds view when Docker Desktop is the engine. Removing a record leaves the image and Quayside's own history alone.

::shot buildkit-history | A failed build's record, with the failing step and the Dockerfile lines around it

BuildKit history needs Docker Engine with Buildx 0.23 or later, and importing needs 0.24 or later; an older Buildx says which version has it.

It also needs BuildKit 0.29 or later on the builder. An older BuildKit can stop while its history is read ([moby/moby#52257](https://github.com/moby/moby/issues/52257)), and for the engine's own builder that stops the engine and the containers running in it. Docker Engine before 29.4 runs such a BuildKit, so Quayside doesn't read that builder's history and says why. Update the engine, or choose a builder of your own in the picker, as [Create a builder](#create-a-builder) makes them with a current BuildKit.

## From a terminal

[`quayside bake`](/docs/command-line) bakes the default group of the Bake file in the folder you're in, or the targets and groups you name, and prints each step as it settles, then a row for each target with its record in the history:

```text
> quayside bake api web
○ api  [1/5] FROM docker.io/library/node:24-alpine  cached
○ api  [2/5] WORKDIR /app  cached
✓ api  [3/5] COPY package*.json ./  done 0.4 s
✓ api  [4/5] RUN npm ci  done 14.2 s
✓ api  [5/5] COPY . .  done 0.6 s
○ web  [1/3] FROM docker.io/library/nginx:1.29-alpine  cached
✓ web  [2/3] COPY site /usr/share/nginx/html  done 0.3 s
✓ web  [3/3] COPY nginx.conf /etc/nginx/conf.d/default.conf  done 0.2 s

TARGET  RESULT       BUILD
api     ✓ succeeded  b-7f3a2c91
web     ✓ succeeded  b-1d0e44b8
```

`-f` names the file or its folder, once for each file. `--builder`, `--no-cache` and `--pull` work as the Bake page's options do, and `--list` prints the targets and groups without building. A failed target fails the command, with code 1, and <kbd>Ctrl</kbd> <kbd>C</kbd> stops the run.

`quayside builders` lists the builders with their driver, state, BuildKit version and platforms. `quayside builders create <name>` takes Create a Builder's choices (`--driver`, `--endpoint`, `--image`, the TLS files, `--namespace`, `--replicas`, `--platform` once for each, `--load` and `--use`), prints the commands it runs, asks, then shows each step as it settles. `use` makes a builder the one `docker build` uses, and `remove` asks first. `quayside builders history [<builder>]` lists what BuildKit recorded, newest first, and on a BuildKit before 0.29 says why it won't read it and exits with code 6.

## Build details

Open a build to see its status, duration and when it started, with the step it's on while it runs. The header has **Build Again** (**Cancel Build** while it runs) and **Edit and Build Again…**, and once a build succeeded, **Check Readiness**, which opens the image's [Readiness](/docs/image-details#readiness) tab, and **Compare with Previous Build** when the build before it of the same tag made a different image that's still on the engine. It opens the two images side by side, from the earlier to this one, with what changed in their settings, layers and files (see [Compare with another image](/docs/image-details#compare-with-another-image)). The facts below show the folder, the Dockerfile, the image (a link once the build succeeds), how many steps were cached, and the target stage and build arguments when you set them, with the builder and cache settings when the build used them. A Bake target's build also shows its target, linked to its definition on the Bake page, and its header has **Open in Bake** and a button that bakes the target again, such as **Bake api Again**.

### Efficiency

A build that succeeded shows an **Efficiency** card above the tabs: the image's efficiency score, wasted space, size and how many suggestions it has, read from its layers like the image's [Efficiency tab](/docs/image-details#efficiency), which **Details** opens. Under 90%, where Dive's CI check fails, the card warns and says how much space is wasted. Below that, the card compares it with the previous successful build of the same tag: the score in points, and the change in wasted space and size. When there's no earlier build, or the earlier build's image has since been removed, the card says so instead. In a window shorter than 760 pixels the card folds away with the build's facts, into one line that opens them both, and focus mode folds it away with the header.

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
