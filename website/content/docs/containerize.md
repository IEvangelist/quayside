---
title: Containerize a folder
description: Point Quayside at a project folder and it drafts a Dockerfile, a .dockerignore and a compose.yaml that pass its own checks, shows what it found in the project and where, writes the files when you say so, then builds and runs the app with Watch on.
share: A Dockerfile, .dockerignore and compose.yaml for your project, checked before they're written
---

Containerize a Folder reads a project folder, says what it found and which file told it so, and drafts the files the project needs to run in a container: a multi-stage `Dockerfile`, a `.dockerignore` and a `compose.yaml` with watch rules. Nothing is written until you choose **Write Files**, and a file that's already in the folder is only replaced after you've seen how it changes.

Open it with **Containerize a Folder…** on the [Builds](/docs/builds) page, in the command palette, or on the [Apps](/docs/apps) page when it has no apps yet. Dropping a folder without a Dockerfile on the Builds page offers **Containerize This Folder** too.

::shot containerize-detect | What Quayside found in an Express project, with the file each fact came from, and the base image and port to choose

## Projects it knows

| Stack | What Quayside reads | What it drafts |
|---|---|---|
| Node.js | `package.json` and its lockfile (npm, pnpm, Yarn or Bun); Express, NestJS, Fastify, Koa, Hono, Next.js, Vite and Create React App | Production dependencies in their own stage, or a build stage and only what the app needs to run. A Vite or Create React App front end is built, then served by unprivileged nginx on port 8080 |
| Python | `pyproject.toml`, `requirements.txt`, `Pipfile`, `uv.lock` or `poetry.lock`; FastAPI, Django and Flask | A virtual environment built in its own stage with pip, uv or Poetry, copied into a slim image. FastAPI runs under Uvicorn, and Django and Flask under Gunicorn when it's in your dependencies (the page says when it isn't) |
| Go | `go.mod` and the `main` package it finds, like `cmd/api` | A static binary built with the newest Go release, since `go.mod`'s `go` line is the oldest Go that builds the module, on distroless, or on Alpine when you want a shell |
| .NET | A `.csproj`, a `.sln` or `.slnx` and the projects it lists, or a C# file that runs on its own (`dotnet run app.cs`); ASP.NET Core or a worker | `dotnet publish` on the SDK, with every project the app references restored first (a single C# file publishes without native AOT), run on the ASP.NET or .NET runtime image as its app user |
| Java | `pom.xml`, `build.gradle` or `build.gradle.kts`; Spring Boot | The jar built with Maven or Gradle, run on a JRE |
| Rust | `Cargo.toml` and `Cargo.lock` | A release build, run on Debian slim or distroless |
| PHP | `composer.json`; Laravel | Composer's install in its own stage, served by Apache as `www-data` on port 8080 |
| Ruby | `Gemfile` and `Gemfile.lock`; Rails | Gems installed in their own stage, with assets precompiled for Rails |

Quayside reads the folder at most four levels deep and up to 20,000 entries, follows its `.gitignore` and `.dockerignore`, and never opens folders like `node_modules`, `.git`, `target` or `.venv`. A folder that holds several projects, such as an `api` and a `web` folder side by side, lists them, and each one gets its own files. A .NET solution with several apps in it, such as an API and a worker, lets you choose which one under **App**; libraries and test projects aren't offered.

## The steps

The page runs from top to bottom: the project, your choices, the files, writing them, then building and running the app. A mark beside each step says whether it's done or next.

### The project

Each fact Quayside found sits in a tile with where it came from: the stack and framework, the runtime version, the package manager, what the container runs and the port it listens on. A fact that comes from a file names it, like *from package.json*. One Quayside had to choose says *Quayside's default*, such as Node.js 26 for a `package.json` that doesn't ask for a version.

**Evidence** lists what each file said, in a few words. Anything worth knowing before you build shows below, such as a server that listens only on `localhost`, which nothing outside its container could reach, or a missing lockfile.

### Your choices

**App** appears when the folder holds more than one .NET app, with each one's project file or C# file. **Base image** sets what the final stage starts from, with what each choice means: Debian slim or Alpine for Node.js and Python, distroless or Alpine for Go, slim or distroless for Rust. **Port** starts at the one the app listens on; change it if Quayside found none or found the wrong one, and a button with the detected port, like **Use 3000**, puts it back. The files are drafted again as you choose.

### The files

Each file has a tab that says whether it's *New*, *In folder* (already there as drafted) or *Differs* from the one in the folder.

::shot containerize-preview | The drafted Dockerfile with its two stages, each line Quayside checks, and the notes beside it

The Dockerfile tab is the [Dockerfile workbench](/docs/builds#check-a-dockerfile) for the draft: its stages, its findings beside the lines they're about, and what each instruction does when you press its keyword. Every draft passes Quayside's checks with no problems or warnings. The only notes left are that a version tag isn't pinned to a digest, since the digest comes from the registry when you're ready to pin it.

Every Dockerfile Quayside writes follows the same rules:

- Dependencies install in their own stage from the manifests alone, so changing your code doesn't reinstall them.
- Package downloads stay in BuildKit cache mounts between builds.
- The final stage runs as a user that isn't root.
- A Node.js, Python, PHP or Ruby server gets a health check that runs inside the container with what the image already has, like `node` or `python`, and so does nginx. Go, .NET, Java and Rust images don't get one; add a `HEALTHCHECK` that asks your app, if its image has a tool to ask with.
- A Node.js server whose `package.json` lists no dependencies copies its files and installs nothing.

The `.dockerignore` leaves out Git history, `.env` files, editor folders, dependencies and build output, plus anything else in your folder that Quayside's `dockerignore-gaps` check would flag. When the folder already has one, Quayside keeps every line of it and adds its own under `# Added by Quayside`.

The `compose.yaml` builds the folder, publishes the port, reads an `.env` file when there is one, and has `develop.watch` rules. **Watch rules** under it says what each rule does when you save: a change to a manifest rebuilds the image, and other files are copied into the running container, which restarts to load them, or the image is rebuilt for compiled languages.

### Write the files

New files are listed with *Creates*. A file already in the folder shows how the draft changes it, beside a box to tick: it's replaced only when ticked, and otherwise yours stays as it is. **Write Files** writes what's listed, and only if no file changed since Quayside read the folder; if one did, nothing is written and the page says which.

### Build and run

Once the folder has a Dockerfile and a compose file, **Build and Run** opens the compose file as an [app](/docs/apps), builds the image, starts the app on the active engine and turns on [Watch](/docs/app-details#watch), so saving a file updates the running container. The app's graph opens while it builds; the build's progress is in [Activity](/docs/activity).

::engines Containerize a folder

## Refine with AI

With [AI](/docs/ai) turned on, **Refine with AI** beside the files sends the assistant what Quayside found and the three drafts. It changes them where the project needs something the drafts can't know, such as a health endpoint the app already serves, a system package a dependency needs at run time, or files to leave out of the image, and says why for each change.

::shot containerize-refine | Refine with AI's changes to the Dockerfile and compose.yaml as diffs, with Quayside's check of the result

The changes show as diffs, with what Quayside's checks find in the Dockerfile with them made. **Use These Changes** puts them in the drafts, marked *Refined*, where you can read them in each tab; **Back to Quayside's Draft** takes them out. A follow-up question builds on the last answer's changes. Nothing reaches the folder until **Write Files**, and secrets in the drafts are hidden before anything is sent.

## Agents

The `craft` [toolset](/docs/mcp-server#tools-load-as-the-agent-needs-them) gives agents the same drafts. `propose_container_files` reads a folder and returns what Quayside found, the base images to choose from, the three files and the Dockerfile's findings, and writes nothing. `write_container_files` writes them after you see each file's diff and allow it. It leaves a file that's already there alone unless the agent sets `overwrite`, and replacing one asks every time. Each file it writes is listed in **Recent file changes** in the [Agents section](/docs/mcp-server#undoing-file-changes), where **Undo Change** puts back what was there.

## From a terminal

[`quayside init`](/docs/command-line) drafts the same files for the folder you're in, or one you name. It says what Quayside found, the image the Dockerfile starts from and what Quayside's checks find, then writes the new files once you agree. A file that's already there and differs stays as it is unless you add `--overwrite`, which prints how each one changes before asking. `--port` and `--base` change the drafts, `--dry-run` prints them without writing anything, and `--json` gives a script the whole draft. Reading a folder needs no engine, so Quayside doesn't have to be running.
