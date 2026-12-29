# Testcontainers against Quayside

The same program in five languages, each running Testcontainers through Quayside's Docker API and printing which checks pass:

| Folder | Client | Run it |
|---|---|---|
| `dotnet` | Testcontainers for .NET 4.17 | `dotnet run` |
| `node` | Testcontainers for Node.js 12.2 (TypeScript, run by Node.js 22.18 or later) | `npm ci`, then `node index.ts` |
| `java` | Testcontainers for Java 2.0 | `./mvnw -q compile exec:java` (`mvnw.cmd` on Windows) |
| `go` | Testcontainers for Go 0.45 | `go run .` |
| `python` | Testcontainers for Python 4.15 | `uv run main.py` |

Each program checks:

- a container on a random host port with an HTTP wait, then copying a file in, exec, reading the file back (except Node.js) and logs
- the Redis and PostgreSQL modules (Java has no Redis module, so it uses a generic container)
- a network with aliases
- a bind mount of a folder on the host
- an image built from a Dockerfile
- a container reaching a port on the host (`host.testcontainers.internal`; Python has no host port exposure, so it uses `host.docker.internal`)

Ryuk, Testcontainers' clean-up container, removes everything when the program ends.

## Pointing it at Quayside

With Quayside serving Windows' default pipe (the default when Docker Desktop isn't installed), every client finds it with nothing set. For Quayside's own pipe:

```powershell
$env:DOCKER_HOST = "npipe:////./pipe/quayside-docker"   # Java, Go, Python
$env:DOCKER_HOST = "npipe://./pipe/quayside-docker"     # .NET
```

Testcontainers for Node.js can't read a pipe from `DOCKER_HOST`, so on Windows it only works through the default pipe. On a Mac or Linux, set `DOCKER_HOST` to the `unix://` address in Quayside's **Settings** > **Docker API**.

## Probes and traces

Each folder also has a `probe`, which connects the way its Testcontainers library does, asks for the engine's version and prints it: `go run ./probe`, `dotnet run -- probe`, `uv run probe.py`, `node probe.ts`, and `dev.quayside.Probe` for Java. Quayside's client matrix (`src-tauri/src/dockerapi/clients.rs`) runs each one against Quayside's pipe with every way of writing its address, and records which ones it reads in `src-tauri/tests/golden/docker-clients.json`; the docs table and Settings' **Copy for…** follow that file.

With `QUAYSIDE_TRACEPARENT` set to a W3C trace context, a probe runs its requests in that trace, set up the way OpenTelemetry is for its language: the W3C propagator in Go, `opentelemetry-instrumentation-requests` in Python, `@opentelemetry/instrumentation-http` in Node.js (`tracing.ts`), and the OpenTelemetry Java agent for Java. Java's requests carry nothing even then: docker-java sends them through its own copy of Apache HttpClient, under another package, which the agent doesn't instrument. .NET's Docker client sends its requests through a handler of its own, so an `Activity` doesn't reach them; `dotnet run -- probe handler` adds the trace with `TraceContext`, a `DelegatingHandler` in `Program.cs`, and the main program sets it on `TestcontainersSettings.OS` before its first builder, so every request of the run carries the trace.

## In the live suite

From `src-tauri`, `cargo test --lib -- --ignored dockerapi::testcontainers --test-threads=1` runs every program against a private Quayside endpoint on each engine installed. `dockerapi::testcontainers::go::podman` runs one client on one engine. A missing engine or toolchain is skipped unless `QUAYSIDE_LIVE_STRICT=1` is set. The **Live engines** workflow runs them on Docker Engine and Podman, and the **Apple containers** workflow runs them on a self-hosted Mac.

On Windows, `cargo test --lib -- --ignored dockerapi::clients::windows --test-threads=1` runs the probes, and `QUAYSIDE_GOLDEN=update` records what they found. The **Live engines** workflow's `windows` engine runs them too.
