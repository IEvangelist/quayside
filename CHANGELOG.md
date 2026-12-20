# Changelog

Each release's section becomes its GitHub release notes and the "What's new" text in Quayside's update dialog, so write for people using the app: what they can do now, in plain words.

## [Unreleased]

### Added

- **Start Watching** and **Stop Watching** in the command palette, for the app whose page is open.

### Changed

- A running build's log now streams onto the Builds page as the build prints it, instead of being read again every second.

### Fixed

- Watch removes files you deleted even when Windows couldn't keep up with a burst of changes, like switching Git branches. The full copy that follows now also takes out what's gone, and the same happens when a watched folder comes back.
- Opening an app's page right after it was started by an agent or from outside Quayside no longer says "This app isn't here anymore". Quayside checks for the app again before saying it's gone.
- A container's Stats charts take in every sample, even while its usage holds steady or another view also reads live usage, and start fresh after you switch engines.

## [0.2.1] - 2026-12-20

- Move to another engine: bring apps, containers, volumes and images from Docker Desktop, Docker Engine, Podman or WSL Containers to another engine from Settings › Engines › Move. Volumes and images an app or container uses come along, databases keep their data, and standalone containers come back with their ports, environment, mounts and restart policy. Nothing is deleted from the engine you moved from; what moved is only stopped there.
- Choose where data lives: Storage › Where data lives shows the folder and drive Quayside and each installed engine keep their data on, how much each takes and how much room each drive has left, and moves any of them to another folder. Every engine moves the same way from there: WSL Containers' session disks, Docker Engine's WSL distro and Podman's machine move with their images, containers and volumes, and the engine starts again from the new folder. Quayside's build history, scanners, AI runtime, downloads and layer cache can move too, and come back with Use Default Folder. A Docker Engine hosted elsewhere, like Docker Desktop's, says where to change it instead.
- Docker Engine and Podman are now tested end to end, every workflow, the same way as WSL Containers. Along the way: pushing to a registry on your PC works on Podman, Podman finds its volume and trace helper images instead of pulling them again, Podman changes a restart policy without recreating the container (Podman 5.1 and later), and a rejected registry token is recognized on every engine.
- Install and update engines from Settings › Engines. Quayside shows each engine's version (and its daemon's or machine's, when they differ), checks for new releases once a day, and tells you once when an update is out. Podman updates with its own installer, checked against its published checksums; Docker Engine installs and updates inside a WSL distro; WSL Containers updates with WSL.
- Docker Engine in WSL keeps running while it's your engine, including while Quayside restarts or updates. WSL used to stop the distro, and every container in it, seconds after Quayside's last command; a stopped distro now shows a Start button instead of reading as missing.
- New Podman machines are set up rootful, so memory and CPU limits and memory stats work on WSL. An existing machine can switch with the new Rootful switch in Settings › Engine resources, and the Run dialog explains when limits aren't available. Engine resources also show Podman's `DOCKER_HOST` for Docker tools.
- An engine that answers its version but can't run anything (like WSL Containers stopped by a broken Microsoft Defender for Endpoint plug-in) now shows as Not responding with the engine's own error, instead of opening and retrying forever. When the engine in use stops answering, the banner also offers Choose Another Engine.

## [0.2.0] - 2026-12-20

- **AI that solves problems, in one click.** Once a provider is set up, **Diagnose** (on failed jobs, troubled containers and apps, and failed traces) and **Fix with AI** start right away, with nothing to send by hand. The assistant investigates with Quayside's own tools: it reads logs, inspects containers, checks memory and CPU, reads the app's compose file and Dockerfiles, runs the app's checks and looks at builds and scan reports, showing each step in plain words. When it finds the cause it proposes the fix. Anything that changes something (restarting, rebuilding, removing, or editing a compose file or Dockerfile) appears as a card with exactly what will happen, including the diff, and nothing happens until you press Approve. After a change it checks again and tells you whether it worked. Ask follow-ups in the same panel, stop at any time, and open **What was sent** to see the facts the model saw and how many secrets were hidden. Showing each request before sending is now off by default and is a setting on the AI page.
- **Ask Quayside.** Ask anything from anywhere: press Ctrl+J, select the sparkle next to search, use the field on the AI page, or type a question in the command palette. The conversation stays in a panel beside the page while you move around, and each question carries the page and the container, app, image, volume, network or build in view, so "Why is this slow?" or "Free up 10 GB" just works.
- **Improvements, not just answers.** **Optimize Dockerfile** on a build proposes a smaller, better-cached Dockerfile and .dockerignore, rebuilds and reports the size before and after. **Harden This App** adds health checks, restart policies, limits, pinned images and start-order conditions to the compose file, then checks the app again. **Free Up Space** on Storage lists what's safe to delete with the evidence and removes each item as you approve it. **Why Is It Slow?** on a container's Stats tab compares its use with its limits and recommends the change.
- **Insights.** Quayside now notices problems on its own, on this PC, from data it already reads: restart loops, crashes, out-of-memory kills and failing health checks; memory near its limit or growing, and CPU maxed out; space you can get back; images with fixable vulnerabilities; apps whose checks fail; unpinned `latest` images; and port conflicts. Each insight shows the evidence and a recommendation, offers the app's own fix (like Clear Cache or Restart) even with AI off, and with AI on, **Fix with AI**. Dismiss or snooze one for a day. Problems show as a count on AI in the sidebar and a mark on the row they're about. The AI page now reads Ask Quayside, Insights, Recent sessions, Provider and Agents.
- **New MCP tools** for any agent: `get_container_stats`, `get_disk_usage`, `get_image_history`, `list_builds`, `get_build`, `list_app_files` and `read_app_file` answer right away; `restart_service`, `rebuild_service` and `rebuild_image` ask first; `edit_app_file`, `remove_image`, `remove_volume` and `prune_build_cache` ask every time. File tools only reach an app's or build's compose files, Dockerfiles, `.dockerignore` and `.env` files inside its own folders, `.env` values are always hidden and can't be edited, and an edit's diff always shows every value the model wrote.
- **A faster command palette.** Opening and closing it no longer re-renders the page underneath, and each keystroke paints before the list filters. On a slow or busy PC it opens about twice as fast and closes up to three times as fast.

## [0.1.2] - 2026-12-19

- One place for AI and agents: the new AI page (Ctrl+I, under Deploy in the sidebar) says whether AI is ready and with which provider and model, and lists everything Quayside could explain right now, each with its Explain button: containers that stopped with an error or fail their health check, failed jobs and builds, apps that are unhealthy, partly running or failed their checks, and the most serious vulnerabilities in your scans. Your last 20 answers stay there to read again, copy or ask again (the facts that were sent aren't kept). It also has the MCP server: its switch, the agents connected, what they've asked for and what you answered, and how to add Quayside to VS Code, the Copilot CLI or Claude. Searching Settings for AI, Copilot, models or MCP leads there, and while AI or the MCP server is on, a small sparkle in the status bar opens it.
- AI that explains, when you want it: choose GitHub Copilot, an OpenAI-compatible endpoint (OpenAI, Azure OpenAI, Microsoft Foundry) or a model on this PC (Ollama, Foundry Local) on the AI page, and quiet buttons appear next to the facts they explain: Explain This Failure on failed pulls, builds and app actions; Explain Why It Stopped or Why It's Unhealthy on a container that crashed, ran out of memory, keeps restarting or fails its health check; Explain on an app that's unhealthy or only partly running, on error and warning lines in logs, and on each vulnerability in an image's scan; Why? on a failed network trace; and Suggest a Fix on an app's checks, which shows the compose change as a diff and applies it only after you confirm. The command palette lists what can be explained on screen. AI is off until you turn it on, you see exactly what will be sent before it goes (secrets, keys and environment values already hidden), keys stay in Windows Credential Manager, and nothing goes to GitHub unless you chose Copilot. The runtime it uses is a one-time download the first time you need it.
- Let your agent see your containers: turn on the MCP server on the AI page and GitHub Copilot (in VS Code or the CLI), Claude or any MCP client can list containers, images, apps and their graphs, read recent logs, run preflight and network checks, and read scan reports. When an agent wants to start, stop, restart or remove something, pull an image, start or remove an app, trace a request or scan an image, Quayside asks you first, naming the agent and exactly what will happen; removing anything asks every time. Secrets stay masked, nothing listens on the network, and every agent call is listed on the AI page and in Diagnostics under Agents.
- Watch and rebuild: apps with `develop.watch` rules in their compose file get a Watch switch. While it's on, Quayside copies what you save into the running containers in a moment, restarts them or runs a command when a rule says to, and rebuilds the image (shown in Builds and Activity) when files like package.json change, on WSL Containers too. The app's new Watch tab lists the rules and everything Watch did, with times and any errors. No rules yet? Add Watch Rules suggests them from each Dockerfile and can add them to the compose file for you, comments and all. Watch stops when you stop the app and picks up again when you start it from Quayside.
- Logs read themselves: JSON, logfmt, syslog and systemd lines (pino, Serilog, ECS, slog, .NET, OpenTelemetry, journald and more) show their level and message, with fields you can open and filter by. Colors come through, stack traces fold into the entry they belong to, and F8 jumps to the next error.
- Trace a request from one container to another: Quayside checks the name, the networks they share, what the target listens on, the connection and the HTTP response, then says in one sentence what's wrong and how to fix it.
- Quayside spots common networking mistakes on its own, like a service using `localhost` to reach another one, ports that don't match, and nginx upstreams that are only looked up at startup.
- Apps understand init and sidecar containers. A one-time step others wait on (like a database migration) shows as Completed or Failed with its exit code, and a service that shares another's network (`network_mode: service:web`) sits under it in the graph and now runs that way. An app counts as running once its services are up and its init steps finished.
- Before an app starts, Quayside checks it: missing variables and env files, bind-mounted files and folders that don't exist, ports already taken, services that don't wait for a health check, images built for another processor, undefined secrets, networks and volumes. Problems ask before going ahead, and the app's new Checks tab lists everything with a fix to copy.
- See where an app's data lives: the new Storage tab on apps and containers lists every folder, volume and in-memory mount with the path it lands on, who else mounts it, whether the folder is really there, and a volume's size on request. Graph nodes show their folders too.
- Look inside any image without running it. The Layers tab on an image lists every build step with its size, and shows the files each layer adds, changes and removes, or the whole filesystem up to that layer. Filter by path, sort by size, preview text, images and binaries, and save any file. Remote images work too: Browse Files on a tag in Explore reads the registry directly, downloading only the layers you open.
- Much lighter when idle: far fewer engine calls, nothing polled while the window is in the tray or minimized, and a faster start.
- Release builds no longer block some colors and styles, and the About card's accent no longer spills past its corner.
- Tables keep names, port links and times whole: when space runs short, long image names shorten first and less important columns step aside.
- Opening a file from an image, container or volume shows it rather than running it: scripts and programs open in Notepad, and Windows treats every copy as a download.
- Code you can copy (agent setup, fixes, watch rules) is highlighted, and the Quayside name and logo stay bright when the window isn't focused.

## [0.1.1] - 2026-12-18

- Opening Quayside while it's already running (say, hidden in the tray) now brings the open window forward instead of failing to start.
- If Quayside ever can't keep running, it tells you why instead of disappearing.

## [0.1.0] - 2026-12-18

The first release.

- Run and manage containers, images, volumes and networks on WSL Containers, Docker Engine or Podman.
- Compose apps with a dependency graph, logs and one-click start, stop and apply.
- Build images from a Dockerfile or folder, with live steps and history.
- Scan images for vulnerabilities with Trivy or Grype.
- Publish Aspire apps to Docker Compose and run them here.
- Updates itself: automatically, when you're told, or only when you check, on the Stable or Preview channel.
