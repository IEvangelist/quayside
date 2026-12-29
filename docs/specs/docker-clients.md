# Docker clients: their trace context and every pipe address

Backlog id `docker-clients`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | None |
| Depends on | [Test sessions](w2-testcontainers.md), the Docker API endpoint (`dockerapi/`), OpenTelemetry export (`otel.rs`) |
| Touches | `dockerapi/proxy.rs`, `telemetry.rs`, every parser of a Docker host address, Settings > Docker API, `docker-api.md`, `testcontainers.md` |

Why, from a user's question: when a test fixture is slow to start, Testcontainers' create and start requests already show as spans in Quayside, with the engine commands they ran underneath. But the endpoint starts a new trace for every client request (`telemetry::Scope::begin()` in `dockerapi/proxy.rs` has no caller), so the spans don't sit under the test's own span. And the same pipe has two spellings: the docker CLI, Go, Java and Python read `npipe:////./pipe/quayside-docker`, .NET's Docker client (Docker.DotNet, so Testcontainers for .NET) reads `npipe://./pipe/quayside-docker` and rejects the four slashes, and Testcontainers for Node.js can't read a pipe from `DOCKER_HOST` at all. The maintainer's direction: support whatever each client takes as standard, two slashes or four.

## A client's trace context

- A request to the Docker API endpoint that carries a W3C `traceparent` header (and `tracestate`, passed along) becomes a child of that span: its span takes the header's trace id and names the header's span as its parent, and everything it causes (engine commands, the Testcontainers recording, the org policy's checks) nests under it as now. `telemetry::Scope::continuing` parses it with the strict parser the window's calls use (`telemetry::parse_traceparent`, now lowercase hex only, with nothing after the flags in version 00); a malformed header is ignored, as a missing one is. Both headers reach the engine unchanged.
- Exported spans (`otel.rs`) keep the parent, so a collector such as the Aspire dashboard shows a test's container work under the test.
- Test sessions record the trace id of the request that created each container (`TestContainer.traceId`). The Tests page's containers table has a Trace column with Copy trace ID and, when the Aspire dashboard runs, Open trace.
- Which clients send the header, from the probes in `samples/testcontainers` run through Quayside's pipe on Windows: Go (Docker's Go client wraps its transport in otelhttp, so a registered propagator is enough), Python (OpenTelemetry's instrumentation for requests) and Node.js (OpenTelemetry's instrumentation for http) do; the docker CLI doesn't; .NET's Docker client sends over the pipe or socket with a handler of its own, so it takes a `DelegatingHandler` (the sample's `TraceContext`) set on `TestcontainersSettings.OS` before the first builder. Testcontainers for .NET keeps one Docker client per endpoint, and the first builder makes it from there (for its port forwarding container), so a builder's own `WithDockerEndpoint` never reaches the client: the first traced sample, which used one, left every container untraced on GitHub's Linux runner. Testcontainers for Java sends none, with the OpenTelemetry Java agent or without it: docker-java's zerodep transport has its own copy of Apache HttpClient, under another package, which the agent doesn't instrument (measured on GitHub's Windows runner; this PC has no JDK). `testcontainers.md` has the table and the setup per language.

## Every pipe address form

- `dockerapi/address.rs` reads every form clients use for a pipe: `npipe:////./pipe/<name>`, `npipe://./pipe/<name>`, `npipe://localhost/pipe/<name>`, `npipe://\\.\pipe\<name>` and `npipe:\\.\pipe\<name>`, with either slash, as the same `\\.\pipe\<name>`, and refuses a pipe on another computer and a name with `..`. Everything that read an address calls it: `DOCKER_HOST` in Quayside's environment, Docker contexts, `podman info`, k3d's host, a remote engine's paths, and the check for whether an address is the endpoint's own.
- Everywhere Quayside gives a client an address, it gives that client's form (`Address::for_client`). **Where clients connect** in Settings > Docker API has a **Copy for…** popover per pipe: docker CLI, Go, Java and Python (four slashes), .NET (two), and Node.js, which says to leave `DOCKER_HOST` unset and whether Quayside serves Windows' default pipe now. The Tests page's Connect section shows the same list. The docker CLI Quayside runs gets four slashes when the `DOCKER_HOST` it inherits is a pipe in another form, such as .NET's. Dev containers and WSL distros read Unix sockets, so no pipe form reaches them.
- Evidence: `dockerapi::clients::windows` runs each client's probe against a stand-in engine behind Quayside's real pipe listener and proxy, with each form, and records what it read and whether it carried `QUAYSIDE_TRACEPARENT` in `src-tauri/tests/golden/docker-clients.json` (`QUAYSIDE_GOLDEN=update`). `the_docs_table_is_what_the_clients_did` fails when the table in `docker-api.md` differs from the findings, and `src/test/dockerClients.test.ts` fails when Copy for gives a client a form it wasn't seen to read. `live.yml`'s Windows job installs every toolchain and runs them.

## Tests

- Rust: a request with a valid `traceparent` nests under it, through the real proxy path; a malformed one and a missing one start their own trace; `tracestate` passes through; the export keeps the client's span as the parent; the parser takes every pipe form above and refuses what isn't a pipe; a traced create request records its trace id on the container within the hook's budget; the persisted shape with `traceId` loads (`tests/fixtures/v0.12.0/testcontainers-traced.json`).
- Vitest and DOM: the Copy for popover and its values, the Node.js note in each state, and the Tests page's Trace column.
- Flows: `e2e/flows/docker-clients.mjs`, with the a11y routes for Copy for and the traced Tests page (`?scenario=docker-clients-traced`).
- Live: the client matrix above, and `dockerapi::testcontainers`, where each sample that can carry a trace runs in one and checks that a container it made has the trace's id and that its requests export under the program's span.

## Performance

| Measure | Budget |
|---|---|
| Reading the header | Within the hook's existing budget (0.5 ms per request, `the_hook_adds_well_under_half_a_millisecond_per_request`, now with a traced create request): measured median 4.7 µs |
| Address parsing | No change to any measured path |

## Docs

- [docker-api.md](../../website/content/docs/docker-api.md): the address table by client, from the evidence; the Copy for popover; the forms Quayside reads.
- [testcontainers.md](../../website/content/docs/testcontainers.md): trace context per language, and the Node.js note.
- [opentelemetry.md](../../website/content/docs/opentelemetry.md): a client's span as the parent.
- Shots: `settings-docker-api-copy-for` and `tests-container-traces`, light and dark. `CHANGELOG.md` under Unreleased.
