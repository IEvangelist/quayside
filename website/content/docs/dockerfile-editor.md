---
title: Dockerfile editor
description: Create a Dockerfile from a starter that fits your project, write it with completion for instructions, flags, variables, base images and tags from the registries you use, see Quayside's checks as you type, and validate, optimize and secure it before you build.
share: Write Dockerfiles with completion from your registries and checks as you type
---

The Dockerfile editor is where you write and change Dockerfiles in Quayside. Open a Dockerfile from the Builds page, or create one there with **+**. The editor takes most of the page, with a multi-stage Dockerfile's stages above it and a panel under it with the **Findings**, **Optimize**, **Security**, **Validate** and **Learn** tabs.

::shot dockerfile-editor | The editor with the card for two warnings on a RUN instruction, each with Fix and Explain

<!-- df-new -->
## Create a Dockerfile

Choose **+** at the top of the Builds page, **New Dockerfile…** in its Dockerfiles section, or **New Dockerfile…** in the command palette. The dialog asks for a folder, a starter and the file's name, and **Create** writes the file and opens it in the editor.

::shot dockerfile-new | New Dockerfile for C:\src\catalog, with the Express on Node.js starter Quayside drafted from what it found there, its preview and no problems or warnings

**Folder** is where the Dockerfile goes. Type its full path, choose it with **Choose Folder…**, or pick one of **Recent folders**: the last folder you created a Dockerfile in, and the folders of the Dockerfiles listed on the Builds page.

Quayside reads the folder the way [Containerize a folder](/docs/containerize) does. When it finds a project it knows, the first starter is the Dockerfile Containerize drafts for it, labeled with what it found, such as *Express on Node.js*, and the files that told it so. A folder that holds projects in its subfolders lists them, and choosing one reads that folder instead.

The other starters are there for every folder:

| Starter | What it writes |
|---|---|
| Node.js, Python, Go, .NET, Java, Rust, PHP, Ruby | The Dockerfile Containerize drafts for a typical project in that language, such as `npm ci` and `node server.js` on port 3000 for Node.js |
| Static site | The files in `public/`, served by unprivileged nginx on port 8080 |
| Multi-stage build | A build stage and a final stage that copies only what the build puts in `/out`, with the commands for you to replace |
| Empty file | Nothing, for a Dockerfile you write yourself |

::shot dockerfile-new-language | A folder with no project Quayside knows, with the static site starter chosen: nginx serves public/ as a user that isn't root, and the checks find no problems or warnings

The preview shows the chosen starter and what Quayside's checks find in it, with what's in the folder taken into account. Every starter but the empty file passes them with no problems or warnings, and some keep notes, such as pinning the base image to a digest.

**File name** is `Dockerfile`, or, when the folder has one, `Dockerfile.` followed by the starter, such as `Dockerfile.node`. To build a Dockerfile with another name, choose it under **Dockerfile** in the [Build an Image](/docs/builds#start-a-build) dialog; **Build…** in the editor does that for you. A name has to be a Dockerfile's: `Dockerfile`, `Containerfile`, or one of those with more added, such as `Dockerfile.dev` or `api.Dockerfile`, in letters, numbers, dots, dashes and underscores. A name the folder already has says so, and **Open It** opens that file in the editor instead.

::shot dockerfile-new-existing | catalog has a Dockerfile already, so typing Dockerfile as the name says so and offers Open It

When the folder has no `.dockerignore`, Create writes one too, unless you clear the box under the preview. A language's starter gets the one Containerize writes for that language, and the others get one that leaves out Git history, `.env` files, editor folders and `node_modules`. Either way it also leaves out anything else in the folder that the [`dockerignore-gaps`](/docs/builds#check-a-dockerfile) check would warn about. A `.dockerignore` the folder has already stays as it is.

Create never replaces a file, and when the `.dockerignore` can't be written, it doesn't create the Dockerfile either. The new Dockerfile is listed in the Dockerfiles section of the Builds page with what the checks found.

## Edit a Dockerfile

The editor colors instructions, flags, base images with their tags and digests, stage names, variables, strings, comments, heredocs and parser directives such as `# syntax=`. The status row under the text shows the cursor's line and column and whether the file ends its lines with LF or CRLF. Saving keeps the file's line endings and byte order mark.

Rest the pointer on an instruction's keyword, or press <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>Space</kbd> with the cursor on it, to read what the instruction does, its forms and what catches people out, with a link to Docker's reference. <kbd>Esc</kbd> closes it. On a keyword with a finding, the pointer opens the finding's card instead, and <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>Space</kbd> still shows the help.

::shot dockerfile-editor-help | FROM's help in the editor: what it does, its forms and what catches people out

Each stage folds from its `FROM` line, a heredoc from the line that opens it, and an instruction of three lines or more from its first line. Select a stage above the editor to fold all the others, and select it again to unfold them.

<kbd>Shift</kbd> <kbd>Alt</kbd> <kbd>F</kbd> formats the Dockerfile: instruction keywords in upper case, no trailing spaces, the lines that continue an instruction indented alike, and one line break at the end. Heredoc bodies stay as they are, and <kbd>Ctrl</kbd> <kbd>Z</kbd> takes the formatting back.

When you leave the page with unsaved changes, Quayside keeps the text and its undo history until it closes, for up to 20 Dockerfiles, and Recent Dockerfiles marks those files **Unsaved**.

### The panel under the editor

The tabs share a panel under the editor. Drag the bar between them to give either one more room, or focus the bar and use the arrow keys, <kbd>Page Up</kbd> and <kbd>Page Down</kbd>, <kbd>Home</kbd> for the tallest panel and <kbd>End</kbd> for the shortest. The editor always keeps at least 12 lines. **Maximize the Panel** at the end of the tabs makes the panel as tall as those 12 lines allow, and **Restore the Panel** puts it back.

**Hide the Panel** folds the panel down to its tabs, as do <kbd>Enter</kbd> on the bar and <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>M</kbd>. Choosing a tab, **Show the Panel** or <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>M</kbd> opens it again. Quayside remembers the panel's height and whether it was folded for the next Dockerfile you open. A window too short for the panel and 12 lines, such as 960 by 640 pixels, starts with the panel folded, and opening it scrolls the page to show it.

**Findings** lists one finding a line, with its severity, line, title, category and a fix when Quayside has one. The chosen finding is explained beside the list, or under it in a narrow window, with **Fix This**, **Go to Line** and, for Docker's own checks, **Skip This Check**. **Optimize** and **Security** list their findings the same way, and each line opens to say what Quayside found and how to fix it.

### Keyboard shortcuts

<kbd>Tab</kbd> indents. To move focus out of the editor, press <kbd>Esc</kbd> and then <kbd>Tab</kbd>, or press <kbd>Ctrl</kbd> <kbd>M</kbd> so that <kbd>Tab</kbd> moves focus until you press it again.

| Keys | Does |
|---|---|
| <kbd>Ctrl</kbd> <kbd>S</kbd> | Save |
| <kbd>Ctrl</kbd> <kbd>Space</kbd> | Show suggestions |
| <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>Space</kbd> | Show what the instruction at the cursor does |
| <kbd>F8</kbd> and <kbd>Shift</kbd> <kbd>F8</kbd> | Go to the next or previous problem and open its card |
| <kbd>Ctrl</kbd> <kbd>.</kbd> | Move to the buttons of the card for the problems on the cursor's line |
| <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>M</kbd> | Show or hide the panel under the editor |
| <kbd>Ctrl</kbd> <kbd>F</kbd> | Find |
| <kbd>Ctrl</kbd> <kbd>H</kbd> | Find and replace |
| <kbd>Ctrl</kbd> <kbd>G</kbd> | Go to a line |
| <kbd>Ctrl</kbd> <kbd>/</kbd> | Comment or uncomment lines |
| <kbd>Shift</kbd> <kbd>Alt</kbd> <kbd>F</kbd> | Format the Dockerfile |
| <kbd>Ctrl</kbd> <kbd>D</kbd> | Select the next match too |
| <kbd>Ctrl</kbd> <kbd>Alt</kbd> <kbd>↓</kbd> | Add a cursor on the line below |
| <kbd>Alt</kbd> <kbd>↑</kbd> and <kbd>Alt</kbd> <kbd>↓</kbd> | Move lines up or down |
| <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>[</kbd> and <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>]</kbd> | Fold and unfold |

On macOS, <kbd>Cmd</kbd> takes the place of <kbd>Ctrl</kbd>, with a few differences: <kbd>Ctrl</kbd> <kbd>G</kbd> goes to a line, <kbd>Cmd</kbd> <kbd>Alt</kbd> <kbd>F</kbd> finds and replaces, <kbd>Cmd</kbd> <kbd>Alt</kbd> <kbd>[</kbd> and <kbd>]</kbd> fold, <kbd>Alt</kbd> <kbd>`</kbd> shows suggestions, and <kbd>Shift</kbd> <kbd>Alt</kbd> <kbd>M</kbd> switches what <kbd>Tab</kbd> does. Press <kbd>Ctrl</kbd> <kbd>/</kbd> outside the editor for every shortcut, or see [Keyboard shortcuts](/docs/keyboard-shortcuts#dockerfile-editor).

<!-- df-completion -->
## Completion

Suggestions open as you type and fit where the cursor is. <kbd>Ctrl</kbd> <kbd>Space</kbd> opens them anywhere, and on a Mac <kbd>Option</kbd> <kbd>I</kbd> does too. <kbd>↑</kbd> and <kbd>↓</kbd> move through them, <kbd>Enter</kbd> takes the one selected and <kbd>Esc</kbd> closes the list. The panel beside the list says more about the selected suggestion: what an instruction does, what a flag sets, an image's description and pull count, or when a tag was pushed, its size and its platforms.

::shot dockerfile-completion-images | Completion after FROM: the stage above first, then the images on the engine and official images, each saying where it came from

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

## Checks as you type

When you stop typing, Quayside checks the editor's text with the same checks as [Check a Dockerfile](/docs/builds#check-a-dockerfile), on this computer and without AI. Each finding puts its lamp in the gutter: a crossed circle for a problem, a triangle for a warning and an info circle for a note. A problem also underlines its instruction's keyword with a wavy line and a warning with a dotted one, while a note leaves the code as it is. The status row counts problems, warnings and notes, and the **Findings** tab lists every finding.

Rest the pointer on an underlined keyword or a lamp in the gutter to open the finding's card. The card says what Quayside found. **Fix** makes the fix when Quayside can, and **Explain** opens the finding in the **Findings** tab. For checks that come from Docker's build checks, **Skip This Check** adds the check to the file's `# check=skip=` line. From the keyboard, <kbd>F8</kbd> moves the cursor to the next problem and <kbd>Shift</kbd> <kbd>F8</kbd> to the one before, opening its card, and a screen reader says which problem it is. <kbd>Ctrl</kbd> <kbd>.</kbd> moves focus to the card's buttons, and <kbd>Esc</kbd> closes the card. **Fix This** in the **Findings** tab makes the same fixes as **Fix**.

A fix changes the editor's text as one edit, and **Save** writes it. For a few seconds the status row says **Fixed**, and its **Undo** takes the fix back, as does <kbd>Ctrl</kbd> <kbd>Z</kbd> in the editor or in the panel. **Review Fixes…** beside the tabs shows several fixes as a diff before it makes them. A new `.dockerignore` is a file of its own, so Quayside writes it when you make the fix rather than when you save.

Checks that look at the build folder, such as what `.dockerignore` leaves out, read the folder at most every 15 seconds while you type, and again after you save.

<!-- df-insights -->
## Optimize

The Optimize tab collects advice that makes builds faster and images smaller.

The findings about the build cache and the image's size come first, each with why it matters and a snippet to copy. **Fix This**, the wand on a finding, makes the change in the editor, where <kbd>Ctrl</kbd> <kbd>Z</kbd> takes it back, and a fix that also writes `.dockerignore` shows the diff first. When Quayside can make more than one, a button beside the tabs such as **Review 3 Fixes…** shows them all as one diff before anything changes.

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

Each warning shows what BuildKit says about the line, then its rule and a button with the line's number that moves the cursor there. A warning opens to a link to Docker's page about the rule. **Quayside agrees** marks the warnings one of Quayside's own checks found as well. A Dockerfile BuildKit can't read shows the error and its line instead.

::shot dockerfile-insights-validate | BuildKit's warnings, each marked Quayside agrees

The result stays with the text it checked. After you change the file, the tab says the text changed since the check, and **Validate Again** checks the new text.

Validate needs Docker with Buildx 0.15 or later. Podman and Apple's containers don't build with BuildKit, and neither the Buildx in WSL Containers nor Docker's Windows engine can run its checks, so on those engines the tab says why instead. Quayside's own checks still run as you type on every engine.

::shot dockerfile-insights-validate-small | A Dockerfile BuildKit can't read, in the smallest window

## Save and build

<kbd>Ctrl</kbd> <kbd>S</kbd> or **Save** writes the editor's text to the file. A file that ended with a line break still does.

Quayside saves only if the file hasn't changed on disk since the editor read it. When it has, nothing is written, and a banner says so. **Compare** shows what's on disk now as removed lines and the editor's text as added lines. **Reload From Disk** replaces the editor's text with the file's, and <kbd>Ctrl</kbd> <kbd>Z</kbd> brings yours back. **Overwrite** replaces the file with the editor's text.

::shot dockerfile-editor-conflict | A banner saying api/Dockerfile changed on disk since the editor read it, with Compare, Reload From Disk and Overwrite

When you come back to Quayside after the file changed on disk, a banner says so. Without changes in the editor, **Reload** shows the file as it is now. With them, **Compare** shows both, and **Save** asks before it writes over the file.

**Build…** saves the editor's text first, then opens the Build an Image dialog for the Dockerfile and its folder. **Open in VS Code** opens the file at the selected finding's line.

Closing Quayside's window while a Dockerfile has unsaved changes asks first, with **Close Without Saving**. With **Keep running when the window closes** on in [Settings](/docs/settings), closing the window doesn't ask, and the text is still there when you open the window again. **Quit Quayside** from the icon in the notification area doesn't ask, and unsaved text is lost.
