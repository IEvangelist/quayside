---
title: Dockerfile editor
description: Create a Dockerfile from a starter that fits your project, write it with completion for instructions, flags, variables, base images and tags from the registries you use, see Quayside's checks as you type, and validate, optimize and secure it before you build.
share: Write Dockerfiles with completion from your registries and checks as you type
---

The Dockerfile editor is where you write and change Dockerfiles in Quayside. Open a Dockerfile from the Builds page, or create one there with **+**. The editor takes most of the page, with a multi-stage Dockerfile's stages above it and the **Findings**, **Optimize**, **Security**, **Validate** and **Learn** tabs beside it. In a window narrower than 1,180 pixels the tabs move below the editor, which keeps at least 12 lines.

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

The editor suggests instructions, flags, variables, base images and tags as you type.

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
