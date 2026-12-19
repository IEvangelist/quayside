# Changelog

Each release's section becomes its GitHub release notes and the "What's new" text in Quayside's update dialog, so write for people using the app: what they can do now, in plain words.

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
