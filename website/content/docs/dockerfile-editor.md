---
title: Dockerfile editor
description: Create a Dockerfile from a starter that fits your project, write it with completion for instructions, flags, variables, base images and tags from the registries you use, see Quayside's checks as you type, and validate, optimize and secure it before you build.
share: Write Dockerfiles with completion from your registries and checks as you type
---

<!-- df-editor: the introduction -->
The Dockerfile editor is where you write and change Dockerfiles in Quayside. Open a Dockerfile from the Builds page, or create one there with **+**.

<!-- df-new -->
## Create a Dockerfile

Choose **+** on the Builds page to create a Dockerfile in a folder you pick.

<!-- df-editor -->
## Edit a Dockerfile

The editor highlights Dockerfile syntax and has search and replace, folding and the shortcuts below.

<!-- df-editor -->
### Keyboard shortcuts

Shortcuts for the editor are listed here.

<!-- df-completion -->
## Completion

Suggestions open as you type and fit where the cursor is. <kbd>Ctrl</kbd> <kbd>Space</kbd> opens them anywhere, and on a Mac <kbd>Option</kbd> <kbd>I</kbd> does too. <kbd>↑</kbd> and <kbd>↓</kbd> move through them, <kbd>Enter</kbd> takes the one selected and <kbd>Esc</kbd> closes the list. The panel beside the list says more about the selected suggestion: what an instruction does, what a flag sets, an image's description and pull count, or when a tag was pushed, its size and its platforms.

::shot dockerfile-completion-images | Completion on a FROM line: a stage, images on the engine, official images and Docker Hub's answers, each saying where it came from

| Where | What completes |
|---|---|
| The start of a line | Instructions, and snippets: a multi-stage build in an empty file, `RUN` with a cache mount for the package manager the file uses, `USER` with the base image's non-root user, `HEALTHCHECK`, and `CMD` and `ENTRYPOINT` in exec form |
| `#` on the first lines | Parser directives: `syntax=`, `escape=` and `check=`, with BuildKit's check names after `check=skip=` |
| `--` | The instruction's flags, each once, except `--mount` and `--exclude`, which can repeat |
| A flag's value | Platforms for `--platform=`, stages and images for `--from=`, keys and values for `--mount=` (with the cache folders of the package manager the file uses first), and the values `--network=` and `--security=` take |
| `$` and `${` | The ARG and ENV the line can use, nearest first, then BuildKit's own ARGs. A stage declares `TARGETARCH` and the other platform ARGs with `ARG` before it can use them, and their suggestions say so |
| FROM, and `--from=` | Stages defined above, then images |
| After `image:` | Tags |
| After `image@` | The digest of the tag before it, or of `latest` |
| COPY and ADD sources | Files and folders in the build folder, one folder at a time. The ones `.dockerignore` leaves out are marked and come last |
| EXPOSE, USER, SHELL, STOPSIGNAL | `/tcp` and `/udp` after a port; the base image's non-root user; the usual shells, PowerShell first on a Windows base; signal names |

### Images, tags and digests

Image suggestions come from:

- The images on the engine in use.
- Quayside's own list of official and widely used bases, so completion works without a network.
- Docker Hub search for a name without a registry, and Microsoft Artifact Registry or Quay search for a name that starts with `mcr.microsoft.com/` or `quay.io/`.
- GitHub packages, once a name starts with `ghcr.io/` and a user or organization, through the GitHub CLI's sign-in as [Explore](/docs/explore) uses it.
- The repositories of each registry your engine signed in to, once you type its host. The host is a suggestion too, so `con` offers `contoso.azurecr.io/`.

Among names that match equally well, the file's stages come first, then images on the engine, then official images and images from registries you signed in to, then the rest. Each suggestion says where it came from.

Tags start with the ones on the engine, then the registry's: tags for this computer's platform before the others, each variant (`-alpine`, `-slim`) together, and versions newest first. Each tag says when it was pushed and its size, and the panel lists its platforms. After `@`, completion offers the digest of the tag you typed, which keeps the build on the image the tag points at today.

::shot dockerfile-completion-tags | Tags for node: the one on the engine first, then Docker Hub's, newest first, with when each was pushed and its size

Quayside asks a registry 150 ms after you stop typing, one request at a time, and keeps each answer for 10 minutes, so going back over a name doesn't ask again. A registry that can't be reached, or turns Quayside away, adds nothing to the list, the list says so under its suggestions, and Quayside waits a minute before asking that registry again.

Hover an image on a FROM line for when its tag was pushed, its size and platforms, whether the engine has it, and the counts from its latest [scan](/docs/security). Hover a variable for where it's declared and its default.

### Turn registry suggestions off

**Settings** > **Builds** > **Suggest images from registries while you type** is on unless you turn it off. Off, completion suggests the engine's images, Quayside's list and the file's stages, and asks no registry anything. The [privacy page](/docs/privacy#services-quayside-contacts) says what goes to each registry. An organization can set or lock it with the `imageSuggestions` key in [managed settings](/docs/managed-settings#settings-a-policy-can-set).

<!-- df-editor -->
## Checks as you type

Quayside checks the text in the editor as you type and shows what it finds on its lines.

<!-- df-insights -->
## Optimize

The Optimize tab collects advice that makes builds faster and images smaller.

<!-- df-insights -->
## Security

The Security tab collects what puts the image or its build at risk.

<!-- df-insights -->
## Validate with BuildKit

The Validate tab runs BuildKit's own checks on the text in the editor.

<!-- df-editor -->
## Save and build

Save with Ctrl+S, and choose **Build…** to build the image.
