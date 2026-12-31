---
title: Dockerfile editor
description: Create a Dockerfile from a starter that fits your project, write it with completion for instructions, flags, variables, base images and tags from the registries you use, see Quayside's checks as you type, and validate, optimize and secure it before you build.
share: Write Dockerfiles with completion from your registries and checks as you type
---

<!-- df-editor: the introduction -->
The Dockerfile editor is where you write and change Dockerfiles in Quayside. Open a Dockerfile from the Builds page, or create one there with **+**.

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

<!-- df-insights -->
## Security

The Security tab collects what puts the image or its build at risk.

<!-- df-insights -->
## Validate with BuildKit

The Validate tab runs BuildKit's own checks on the text in the editor.

<!-- df-editor -->
## Save and build

Save with Ctrl+S, and choose **Build…** to build the image.
