# Test sessions

Backlog id `w2-testcontainers`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | `testcontainers-control` (keeping containers and stable ports only) |
| Depends on | [w0-flags-policy](w0-flags-policy.md), [w0-test-perf-infra](w0-test-perf-infra.md) |
| Touches | dockerapi |

Why: Testcontainers Desktop sells freezing cleanup and fixed ports; [rancher-sandbox/rancher-desktop#2609](https://github.com/rancher-sandbox/rancher-desktop/issues/2609).
- The Docker API proxy (`dockerapi/proxy.rs`, after parsing a request and before forwarding it) records sessions from the `org.testcontainers.sessionId`, language and version labels and the client's User-Agent, in memory and in `testcontainers.json` (the last 50 sessions).
- Tests page (`#/tests`): sessions with a language icon, the folder when known, start time, duration, container count and outcome (Running, Finished, Cleaned Up, Left Behind). A session opens to a swimlane timeline, one lane per container with created, started, healthy and removed as lamps on a time axis, plus merged logs and ports.
- Keep Containers (flag): the proxy holds back removal and kill requests for that session's containers, Ryuk's included, until you press Release.
- Stable Ports (flag): a container port from an image you pick also listens on a fixed loopback port, forwarded to the random one.
- Tests: proxy hook unit tests; the Testcontainers samples in live tests, with and without Keep; flows; DOM. Performance: the hook adds under 0.5 ms per request. Docs: a new `testcontainers` page. Shots `tests-sessions`, `tests-swimlane`. CHANGELOG.

## As built

- **Recording** (`src-tauri/src/testsessions/`). `hook::seen` reads each request's headers, method and path before it goes to the engine; request bodies pass through untouched, since the proxy's handlers take `Request<Incoming>`. A session is `x-tc-sid` (Java, Go, .NET, Python) or, for Node.js, which sends none, the session label on its containers' inspect answers. The library is the `tc-<lang>/<version>` token in `User-Agent`. `Seen::done` reads the small JSON answers that matter (a create's ID, an inspect's labels, image, ports and health) and hands them back byte for byte. The engine's event stream (`streams::watch_events`) gives starts, exits, health and removals, Ryuk's included. Nothing is read while recording is off.
- **Folder:** Go sends `x-tc-pp`. For the others, the folder the client process runs in: the PID comes from the pipe or socket (`GetNamedPipeClientProcessId`, `SO_PEERCRED`), and the working directory from the process's parameters block on Windows or `/proc/<pid>/cwd` on Linux, stepping out of `bin\<configuration>\<framework>` for `dotnet test`. Runs from WSL distros come through the relay, so they have no process and go by their language and ID.
- **Ready:** a health check's healthy, a followed log stream the tests closed early (a log wait strategy), or else the last inspect, log read, exec or copy before the tests moved on to anything else.
- **Ending:** when Ryuk is removed; without Ryuk, when the test process exits; a session with neither is checked with one container list after 2 quiet minutes. The Tests page lists containers once as it opens (`tests_check`, with the engine) and on Check Again.
- **Keep Containers** holds stop, kill, remove and prune requests for a session's containers as pending futures, each session's on its own, until Release or the switch, the flag or recording goes off. A client that disconnects leaves its hold to Release, which then removes the container itself. Ryuk is held with a connection of Quayside's own to its published port, sending the session's filters, so it waits however the tests end; that needs an engine on this computer.
- **Stable ports** listen on `127.0.0.1` only, for host ports from 1024, at most 50 rules, and carry bytes to the published port. One listener holds a stable port for as long as any container wants it. When another test container already has the port, the next one gets it once that one goes: the listener stays, new connections reach the next container, and connections already open finish on the old one. When another program holds it, the forward says why and tries again, every few seconds, while a container wants the port.
- **Command line:** `quayside tests` (`--json` prints the sessions) and `quayside tests release <session>|--all`, exit code 6 while the flag is off. **MCP:** the `tests` toolset, `list_test_sessions` and `release_test_session` (Labs, asks first).
- **Measured:** the hook's cost per request in `testsessions::tests::the_hook_adds_well_under_half_a_millisecond_per_request` and the `test_sessions` benches ([performance.md](../performance.md#test-sessions)). Live: `dockerapi::testcontainers::<lang>::<engine>` and `::keep::<engine>`, which also check each run was recorded.
