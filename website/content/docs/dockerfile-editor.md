---
title: Dockerfile editor
description: Create a Dockerfile from a starter that fits your project, write it with completion for instructions, flags, variables, base images and tags from the registries you use, see Quayside's checks as you type, and validate, optimize and secure it before you build.
share: Write Dockerfiles with completion from your registries and checks as you type
---

The Dockerfile editor is where you write and change Dockerfiles in Quayside. Open a Dockerfile from the Builds page, or create one there with **+**. The editor takes most of the page, with a multi-stage Dockerfile's stages above it and the **Findings**, **Optimize**, **Security**, **Validate** and **Learn** tabs beside it. In a window narrower than 1,180 pixels the tabs move below the editor, which keeps at least 12 lines.

::shot dockerfile-editor | The editor with the card for two warnings on a RUN instruction, each with Fix and Explain

<!-- df-new -->
## Create a Dockerfile

Choose **+** on the Builds page to create a Dockerfile in a folder you pick.

## Edit a Dockerfile

The editor colors instructions, flags, base images with their tags and digests, stage names, variables, strings, comments, heredocs and parser directives such as `# syntax=`. The status row under the text shows the cursor's line and column and whether the file ends its lines with LF or CRLF. Saving keeps the file's line endings and byte order mark.

Rest the pointer on an instruction's keyword, or press <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>Space</kbd> with the cursor on it, to read what the instruction does, its forms and what catches people out, with a link to Docker's reference. <kbd>Esc</kbd> closes it.

::shot dockerfile-editor-help | FROM's help in the editor: what it does, its forms and what catches people out

Each stage folds from its `FROM` line, a heredoc from the line that opens it, and an instruction of three lines or more from its first line. Select a stage above the editor to fold all the others, and select it again to unfold them.

<kbd>Shift</kbd> <kbd>Alt</kbd> <kbd>F</kbd> formats the Dockerfile: instruction keywords in upper case, no trailing spaces, the lines that continue an instruction indented alike, and one line break at the end. Heredoc bodies stay as they are, and <kbd>Ctrl</kbd> <kbd>Z</kbd> takes the formatting back.

When you leave the page with unsaved changes, Quayside keeps the text and its undo history until it closes, for up to 20 Dockerfiles, and Recent Dockerfiles marks those files **Unsaved**.

### Keyboard shortcuts

<kbd>Tab</kbd> indents. To move focus out of the editor, press <kbd>Esc</kbd> and then <kbd>Tab</kbd>, or press <kbd>Ctrl</kbd> <kbd>M</kbd> so that <kbd>Tab</kbd> moves focus until you press it again.

| Keys | Does |
|---|---|
| <kbd>Ctrl</kbd> <kbd>S</kbd> | Save |
| <kbd>Ctrl</kbd> <kbd>Space</kbd> | Show suggestions |
| <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>Space</kbd> | Show what the instruction at the cursor does |
| <kbd>F8</kbd> and <kbd>Shift</kbd> <kbd>F8</kbd> | Go to the next or previous problem |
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

When you stop typing, Quayside checks the editor's text with the same checks as [Check a Dockerfile](/docs/builds#check-a-dockerfile), on this computer and without AI. Each problem and warning underlines what it's about, wavy in its lamp's color, and puts its lamp's shape in the gutter: a circle for a problem, a triangle for a warning and a square for a note. The status row counts them, and the **Findings** tab lists them.

Rest the pointer on an underline to open its card. The card says what Quayside found. **Fix** makes the fix when Quayside can, and **Explain** opens the finding in the **Findings** tab. For checks that come from Docker's build checks, **Skip This Check** adds the check to the file's `# check=skip=` line. From the keyboard, <kbd>F8</kbd> moves the cursor to the next problem and <kbd>Shift</kbd> <kbd>F8</kbd> to the one before, and a screen reader says which problem it is. **Fix This** in the **Findings** tab makes the same fixes as **Fix**.

A fix changes the editor's text as one edit, so <kbd>Ctrl</kbd> <kbd>Z</kbd> takes it back, and **Save** writes it. **Review Fixes…** in the **Findings** tab shows several fixes as a diff before it makes them. A new `.dockerignore` is a file of its own, so Quayside writes it when you make the fix rather than when you save.

Checks that look at the build folder, such as what `.dockerignore` leaves out, read the folder at most every 15 seconds while you type, and again after you save.

<!-- df-insights -->
## Optimize

The Optimize tab collects advice that makes builds faster and images smaller.

<!-- df-insights -->
## Security

The Security tab collects what puts the image or its build at risk.

<!-- df-insights -->
## Validate with BuildKit

The Validate tab runs BuildKit's own checks on the text in the editor.

## Save and build

<kbd>Ctrl</kbd> <kbd>S</kbd> or **Save** writes the editor's text to the file. A file that ended with a line break still does.

Quayside saves only if the file hasn't changed on disk since the editor read it. When it has, nothing is written, and a banner says so. **Compare** shows what's on disk now as removed lines and the editor's text as added lines. **Reload From Disk** replaces the editor's text with the file's, and <kbd>Ctrl</kbd> <kbd>Z</kbd> brings yours back. **Overwrite** replaces the file with the editor's text.

::shot dockerfile-editor-conflict | A banner saying api/Dockerfile changed on disk since the editor read it, with Compare, Reload From Disk and Overwrite

When you come back to Quayside after the file changed on disk, a banner says so. Without changes in the editor, **Reload** shows the file as it is now. With them, **Compare** shows both, and **Save** asks before it writes over the file.

**Build…** saves the editor's text first, then opens the Build an Image dialog for the Dockerfile and its folder. **Open in VS Code** opens the file at the selected finding's line.

Closing Quayside's window while a Dockerfile has unsaved changes asks first, with **Close Without Saving**. With **Keep running when the window closes** on in [Settings](/docs/settings), closing the window doesn't ask, and the text is still there when you open the window again. **Quit Quayside** from the icon in the notification area doesn't ask, and unsaved text is lost.
