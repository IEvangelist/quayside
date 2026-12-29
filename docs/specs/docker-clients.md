# Docker clients: their trace context and every pipe address

Backlog id `docker-clients`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | None |
| Depends on | [Test sessions](w2-testcontainers.md), the Docker API endpoint (`dockerapi/`), OpenTelemetry export (`otel.rs`) |
| Touches | `dockerapi/proxy.rs`, `telemetry.rs`, every parser of a Docker host address, Settings > Docker API, `docker-api.md`, `testcontainers.md` |

Why, from a user's question: when a test fixture is slow to start, Testcontainers' create and start requests already show as spans in Quayside, with the engine commands they ran underneath. But the endpoint starts a new trace for every client request (`telemetry::Scope::begin()` in `dockerapi/proxy.rs` has no caller), so the spans don't sit under the test's own span. And the same pipe has two spellings: the docker CLI, Go, Java and Python read `npipe:////./pipe/quayside-docker`, .NET's Docker client (Docker.DotNet, so Testcontainers for .NET) reads `npipe://./pipe/quayside-docker` and rejects the four slashes, and Testcontainers for Node.js can't read a pipe from `DOCKER_HOST` at all. The maintainer's direction: support whatever each client takes as standard, two slashes or four.

## A client's trace context

- A request to the Docker API endpoint that carries a W3C `traceparent` header (and `tracestate`, passed along) becomes a child of that span: its span takes the header's trace id and names the header's span as its parent, and everything it causes (engine commands, the Testcontainers recording, the org policy's checks) nests under it as now. Parse it with the strict parser the window's calls use (`telemetry::parse_traceparent`); a malformed header is ignored, as a missing one is.
- Exported spans (`otel.rs`) keep the parent, so a collector such as the Aspire dashboard shows a test's container work under the test.
- The Tests page's swimlane shows a request's trace id when it came from the client, with Copy.
- Find out, with the samples in `samples/testcontainers`, which clients send the header: Testcontainers for .NET (Docker.DotNet talks to the pipe through its own HTTP handler, which may skip .NET's propagation), Java with and without the OpenTelemetry Java agent, Go, Python and Node.js. Where a client doesn't send it, `testcontainers.md` says how to make it (a handler, the agent, a transport), or that it can't.

## Every pipe address form

- Everywhere Quayside reads a Docker host address, it takes every form clients use for a pipe: `npipe:////./pipe/<name>`, `npipe://./pipe/<name>`, `npipe://localhost/pipe/<name>`, with either slash, and gives the same `\\.\pipe\<name>`. That covers `DOCKER_HOST` in Quayside's own environment and in a dev container's or a terminal's, Docker contexts, `podman info`'s output, k3d's host, and anything a person pastes, such as a remote engine's API socket. One parser, in one place, with the others calling it.
- Everywhere Quayside gives a client an address, it gives that client's form. **Where clients connect** in Settings > Docker API gets a **Copy for** menu per pipe: docker CLI, Go, Java and Python (four slashes), .NET (two), Node.js (which says to use Windows' default pipe, and whether Quayside serves it now). The variables Quayside writes for others (dev containers, WSL distros' `DOCKER_HOST`, the Testcontainers properties if any are written) use the form the reader takes.
- Evidence, not belief: a test per client that connects to Quayside's pipe with each form and records which it accepts, from the samples, on Windows. The table in `docker-api.md` is built from what those tests found, and a test fails if the docs and the findings differ. Run them where a Windows runner can (`live.yml`'s Windows job serves Quayside's endpoint in front of the runner's engine; a version call or a ping is enough to prove a form, no Linux container needed), and on this PC where the language's tools are installed.

## Tests

- Rust: a request with a valid `traceparent` nests under it, through the real proxy path; a malformed one and a missing one start their own trace; `tracestate` passes through; the parser takes every pipe form above and refuses what isn't a pipe (`npipe://host/pipe/x` naming another computer, paths with `..`).
- Vitest and DOM: the Copy for menu and its values; the swimlane's trace id.
- Live: the client matrix above, and one Testcontainers run per language that sends a `traceparent` (where the client can), checking the exported spans' parent.

## Performance

| Measure | Budget |
|---|---|
| Reading the header | Within the hook's existing budget (0.5 ms per request, `the_hook_adds_well_under_half_a_millisecond_per_request`) |
| Address parsing | No change to any measured path |

## Docs

- [docker-api.md](../../website/content/docs/docker-api.md): the address table by client, from the evidence; the Copy for menu.
- [testcontainers.md](../../website/content/docs/testcontainers.md): trace context per language, and the Node.js note.
- [diagnostics.md](../../website/content/docs/diagnostics.md) or wherever OpenTelemetry export is documented: client spans as parents.
- Shots: `settings-docker-api-copy-for`, light and dark. `CHANGELOG.md` under Unreleased.
