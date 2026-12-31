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

The editor suggests instructions, flags, variables, base images and tags as you type.

<!-- df-editor -->
## Checks as you type

Quayside checks the text in the editor as you type and shows what it finds on its lines.

<!-- df-insights -->
## Optimize

The Optimize tab collects advice that makes builds faster and images smaller.

The findings about the build cache and the image's size come first, each with why it matters and a snippet to copy. **Fix** on a finding makes the change in the editor, where Undo takes it back, and a fix that also writes `.dockerignore` shows the diff first. When Quayside can make more than one, a button such as **Review 3 Fixes…** shows them all as one diff before anything changes.

**Last build** reads the build history for the most recent build of this Dockerfile: whether it succeeded, how long it took, how many steps came from the build cache, and its slowest steps as bars, each with a button that moves the cursor to its line. The editor shows the same times at the end of each line that ran, with `cached` for steps the cache answered. A step that took at least 2 seconds and a quarter of the time the steps ran is marked in amber. A line you've changed since that build shows no time, and the times come back after the next build of the file finishes.

::shot dockerfile-insights-optimize | The Optimize tab with the last build's slowest steps, and each step's time at the end of its line in the editor

**Smaller base images** looks up smaller images of the same version as the one the final stage starts from, as the [workbench's base image advice](/docs/builds#base-image) does, and **Use This Image** changes the `FROM` line.

<!-- df-insights -->
## Security

The Security tab collects what puts the image or its build at risk: credentials written into the Dockerfile, keys and `.env` files copied into the image, downloads that skip their certificate check, steps that run with extra privileges, and base images past their end of life. [The checks](/docs/builds#the-checks) lists every rule.

::shot dockerfile-insights-security | The Security tab with a legacy Dockerfile's findings, a copied .npmrc first

A finding about a credential shows the value masked. Removing the line isn't enough once the file has been shared: revoke the credential where it was issued, then pass a new one to the build with `RUN --mount=type=secret`, which BuildKit never saves in a layer.

Below the findings, **Base image** looks at the image the final stage starts from:

- When its runtime or Linux distribution stops getting security fixes, from a table of endoflife.date's dates that ships with Quayside and says the day it was taken. Node.js, Python, Go, .NET, Java, PHP, Ruby, Debian, Ubuntu and Alpine are covered. **Fix** moves the `FROM` line to the newest supported version of the same variant, such as `node:16-alpine` to `node:26-alpine`.
- Debian keeps fixing a release through Debian LTS for about two years after regular support ends, and the official images get those fixes, so a Debian release in LTS is a note naming the current release, and a warning once LTS ends too. Ubuntu counts until its standard support ends, since the official images don't get Ubuntu's Expanded Security Maintenance.
- Whether it's pinned to a digest. **Pin to Digest** looks up the digest its tag points to now and adds it to the `FROM` line, so every build starts from the same image.
- Its vulnerabilities, with Trivy or Grype installed. The tab shows the last scan of that image. Nothing is scanned until you choose **Scan Base Image**, which pulls the image first when the engine doesn't have it. Without a scanner, the tab offers to install one, as the [Security page](/docs/security) does.

::shot dockerfile-insights-base-image | The base image's end of life, its pin and its last scan, under the security findings

<!-- df-insights -->
## Validate with BuildKit

The Validate tab runs BuildKit's own checks on the text in the editor, as `docker build --check` does, without building anything. Choose **Validate**. The check shows in Activity too, **Cancel** stops it, and it gives up after 2 minutes. BuildKit looks up each base image in its registry, so the first check of a file can take a few seconds.

Each warning shows its rule, what BuildKit says about the line, a link to Docker's page about the rule and a button that moves the cursor to the line. **Quayside agrees** marks the warnings one of Quayside's own checks found as well. A Dockerfile BuildKit can't read shows the error and its line instead.

::shot dockerfile-insights-validate | BuildKit's warnings, each marked Quayside agrees

The result stays with the text it checked. After you change the file, the tab says the text changed since the check, and **Validate Again** checks the new text.

Validate needs Docker with Buildx 0.15 or later. Podman and Apple's containers don't build with BuildKit, and neither the Buildx in WSL Containers nor Docker's Windows engine can run its checks, so on those engines the tab says why instead. Quayside's own checks still run as you type on every engine.

::shot dockerfile-insights-validate-small | A Dockerfile BuildKit can't read, in the smallest window

<!-- df-editor -->
## Save and build

Save with Ctrl+S, and choose **Build…** to build the image.
