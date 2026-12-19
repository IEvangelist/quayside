# Changelog

Each release's section becomes its GitHub release notes and the "What's new" text in Quayside's update dialog, so write for people using the app: what they can do now, in plain words.

## [Unreleased]

- Logs read themselves: JSON, logfmt, syslog and systemd lines (pino, Serilog, ECS, slog, .NET, OpenTelemetry, journald and more) show their level and message, with fields you can open and filter by. Colors come through, stack traces fold into the entry they belong to, and F8 jumps to the next error.
- Trace a request from one container to another: Quayside checks the name, the networks they share, what the target listens on, the connection and the HTTP response, then says in one sentence what's wrong and how to fix it.
- Quayside spots common networking mistakes on its own, like a service using `localhost` to reach another one, ports that don't match, and nginx upstreams that are only looked up at startup.
- Much lighter when idle: far fewer engine calls, nothing polled while the window is in the tray or minimized, and a faster start.
- Release builds no longer block some colors and styles, and the About card's accent no longer spills past its corner.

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
