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
