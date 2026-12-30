---
title: Test sessions
description: See each Testcontainers run that goes through Quayside's Docker API, with every container it made on a timeline, keep a run's containers to look inside them, and give test containers fixed ports.
share: Every Testcontainers run, container by container
---

The **Tests** page lists every run of Testcontainers that goes through Quayside's [Docker API](/docs/docker-api), newest first. Each run is a test session, with the containers it made and whether it removed them when it was done. Open it from **Tests** in the sidebar.

::shot tests-sessions | Tests page with five sessions: orders running in Java, inventory finished in Go, payments cleaned up by Ryuk, a Python run from Ubuntu that left a container behind, and web finished in Node.js

## Record a session

There's nothing to set up beyond pointing Testcontainers at Quayside's Docker API, as [Testcontainers](/docs/docker-api#testcontainers) on that page describes. Testcontainers for Java, Go, .NET, Node.js and Python name themselves in their requests, so each session shows its library and version.

A session goes by its project's folder. Testcontainers for Go sends the folder. For the other libraries Quayside reads the folder the test process runs in, on Windows and Linux; `dotnet test` runs from its build output, so `C:\src\payments\bin\Debug\net9.0` counts as `payments`. A run from a [WSL distro](/docs/wsl-integration) comes through a relay that hides its process, so it goes by its language and the start of its ID, such as Python session 5d2c4a1e, and says which distro it came from.

**Settings** > **Test sessions** turns recording off and on. While it's off, Quayside reads nothing from Docker requests, and the page keeps the sessions it has.

## A session's timeline

::shot tests-swimlane | The inventory session's timeline: Ryuk and three containers on one time axis, each with when it was created, started, became healthy or ready, stopped and was removed, and a dashed line where the tests ended

Each container gets a lane, with a lamp where it was created, started, became ready, stopped and was removed. A container with a health check is ready when it reports healthy. One the tests watched the logs of is ready when they stopped reading, which is when they saw the line they waited for. For any other container, ready is the last time the tests checked on it before they moved on. A dashed line marks where the tests ended, and Ryuk's lane goes on past it while it cleans up.

The table under the lanes has how long each container took to be ready after it started, and whether the tests, Ryuk, Quayside or something else removed it. **Logs** follows every container of the session that's still there, merged into one view. **Ports** lists the ports each container published.

## Traces from your tests

When a test runs inside an OpenTelemetry trace and its Docker client sends the W3C `traceparent` header, each request Testcontainers makes through Quayside is recorded in that trace, under the test's span, with the engine commands it caused under the request. With [OpenTelemetry export](/docs/opentelemetry#a-clients-trace) on, a collector such as the Aspire dashboard shows a slow fixture's container work inside the test that waited for it. The table under a session's lanes then has a **Trace** column: the trace each container was created in, with **Copy trace ID**, and **Open trace in the dashboard** while export can open one.

::shot tests-container-traces | A Go run that sent its trace: each container's trace ID beside how long it took to be ready, with Copy and Open in the dashboard

Whether a library sends the header depends on its HTTP client, so each sample in `samples/testcontainers` sets tracing up the way its language does, and the [client matrix](/docs/docker-api#each-clients-form-of-a-pipe) records what reached Quayside:

| Library | What makes it send `traceparent` |
|---|---|
| Testcontainers for Go | OpenTelemetry's W3C propagator, `otel.SetTextMapPropagator(propagation.TraceContext{})`, and the test's context passed to Testcontainers. Docker's Go client wraps its transport in `otelhttp` already |
| Testcontainers for Python | `opentelemetry-instrumentation-requests`, turned on with `RequestsInstrumentor().instrument()`. docker-py sends its requests with `requests` |
| Testcontainers for Node.js | `@opentelemetry/instrumentation-http`, registered before Testcontainers loads, with a context manager such as `AsyncLocalStorageContextManager`. dockerode sends its requests with Node.js's `http` |
| Testcontainers for .NET | A handler. Docker.DotNet sends requests over the pipe or socket through a handler of its own, which .NET's propagation never sees, so an `Activity` alone doesn't reach it. A `DelegatingHandler` that writes `Activity.Current` into each request does, set where [every builder starts from](#the-handler-in-net) |
| Testcontainers for Java | Nothing: docker-java sends Testcontainers' requests through its own copy of Apache HttpClient, which the OpenTelemetry Java agent doesn't instrument, so they carry no `traceparent` with the agent or without it |
| docker CLI | Nothing: it sends no `traceparent`, whatever `TRACEPARENT` or OpenTelemetry variables are set |

### The handler in .NET

Testcontainers for .NET keeps one Docker client for each endpoint, made the first time a builder needs one, from `TestcontainersSettings.OS`. A builder's own `WithDockerEndpoint` doesn't reach a client that already exists, so set the handler there once, before the first builder, for instance in a test fixture's setup:

```csharp
var found = TestcontainersSettings.OS.DockerEndpointAuthConfig;
var traced = new DockerEndpointAuthenticationConfiguration(found.Endpoint, new TraceContext(found.AuthProvider));
TestcontainersSettings.OS = OperatingSystem.IsWindows() ? new Windows(traced) : new Unix(traced);
```

`TraceContext` in `samples/testcontainers/dotnet/Program.cs` is the handler. It keeps the endpoint's own settings, such as TLS, and every request after it carries the current `Activity`'s trace, Ryuk's included.

### Node.js on Windows

Testcontainers for Node.js reads no pipe from `DOCKER_HOST`. It parses the variable as a URL, which drops the `.` from `//./pipe/`, and then tries Windows' default pipe, so it reaches Quayside only while Quayside serves that pipe; with Docker Desktop installed, it reaches Docker Desktop. Leave `DOCKER_HOST` unset for it. **Copy for…** in **Settings** > **Docker API** says whether Quayside serves the default pipe now. In a WSL distro with [Docker inside WSL distros](/docs/wsl-integration) on, and on a Mac or Linux, it reads Quayside's socket from `DOCKER_HOST` like any other client.

## Outcomes

| Outcome | Meaning |
|---|---|
| Running | The tests are still sending requests, or their process still runs |
| Finished | The tests removed every container they made |
| Cleaned up | Ryuk, Testcontainers' reaper, removed what the tests left |
| Left behind | Containers are still there after the tests ended |

A session ends when the engine removes its Ryuk, or, without Ryuk, when its test process exits. A run from a WSL distro ends once it has been quiet for a few minutes. Testcontainers for Node.js reuses a Ryuk that's still running, with its session ID, so a Node.js run that starts within about 10 seconds of the previous one, or while Keep Containers keeps one, is part of that session. **Refresh** in the header (<kbd>F5</kbd>) asks the engine which containers are still there, and the page asks once as it opens; nothing on the page polls. While [Resource saver](/docs/engines#resource-saver) rests the engine, that question waits for the engine to wake rather than waking it. **Remove Leftovers** on a session that left containers behind removes them, with their anonymous volumes.

## Keep containers

Keep Containers holds back a run's removals so you can look inside its containers, after a failing test for example. It's part of **Keep test containers and stable ports** in [Labs](/docs/labs). Turn that on, then switch on **Keep containers** on the Tests page or in **Settings** > **Test sessions**.

While it's on, Quayside holds every request to stop, kill, remove or prune a session's containers. The tests wait at their first removal, and the containers stay as they are for you to open, connect to or read logs from. Quayside also keeps a connection open to the session's Ryuk, so Ryuk removes nothing meanwhile. The Tests page says how many removals it holds, and a session's page lists each one.

::shot tests-kept | The orders session kept, with 1 removal held, Ryuk waiting, and Release

**Release** on a session lets its held requests go on to the engine, and **Release All** on the Tests page does the same for every session. The tests carry on from where they waited, and Ryuk cleans up as usual. A held request never holds up another session's requests, and turning Keep Containers off releases everything it holds.

When the tests give up waiting and close their connection, the session's page says so, and Release removes those containers itself.

## Stable ports

Testcontainers publishes each port on a random host port, so a database tool has to be pointed somewhere new every run. A stable port gives a container port from an image a fixed address: while a test container from that image runs, Quayside also listens on `127.0.0.1` at the port you picked and forwards to the random one.

Add one from a session's **Ports** tab with **Keep at a Fixed Port…**, or in **Settings** > **Test sessions**. An image without a tag matches every tag of it. The port has to be from 1024 to 65535, and Quayside keeps up to 50 stable ports. When something else holds the port, the **Ports** tab says why it can't listen, and Quayside keeps trying for as long as a container wants the port. Stable ports are part of the same Labs feature as Keep Containers, and need an engine on this computer.

While two test containers from the image run at once, the first keeps the port and the **Ports** tab says so for the second. When the first goes, the port stays open and new connections reach the second; a database tool already connected finishes on the container it reached.

## From a terminal

`quayside tests` lists the sessions, newest first, with how each one ended. `quayside tests release <session>` releases one, named by its folder or the start of its ID, and `--all` releases every session. Both take `--json`. [Command line](/docs/command-line) has the exit codes.

## For agents

The `tests` toolset of Quayside's [MCP server](/docs/mcp-server) has `list_test_sessions`, which lists the sessions or one session's containers, with how long each took to be ready and what removed it. While the Labs feature is on, `release_test_session` releases a kept session after asking you.

## Saved sessions

Quayside keeps the last 50 sessions in `testcontainers.json` in its data folder, with everything this page shows about them, each container's trace ID included. Recording never looks at request bodies, so the environment variables and passwords tests send aren't kept. **Clear History** forgets every session that ended.

## Limits

- Only requests through Quayside's Docker API are recorded. Tests that use another Docker endpoint don't show up.
- On a [remote engine](/docs/engines#remote-engines), Ryuk runs on the other computer, so Keep Containers holds only the removals the tests send, and stable ports are off.
- On macOS, sessions other than Go's go by their language and ID, since Quayside reads a test process's folder only on Windows and Linux.
