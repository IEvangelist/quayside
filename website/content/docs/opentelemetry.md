---
title: OpenTelemetry and Aspire
description: Send everything Quayside does to the Aspire dashboard it runs for you, or to your own OpenTelemetry collector, as traces, logs and metrics.
share: Watch Quayside work in the Aspire dashboard
---

Quayside can send everything in its [call log](/docs/diagnostics#call-log) out as OpenTelemetry: a trace for every engine command, stream, registry request, Docker client request, agent tool call and app call, a log record for every failure and every change you or an agent make, and metrics for its calls, its engine and your containers. The quickest place to read it is the Aspire dashboard, which Quayside runs for you with one button. Nothing leaves your computer until you turn this on.

## Start the Aspire dashboard

Open **Diagnostics**, choose the **OpenTelemetry** tab and select **Start Dashboard**. Quayside runs the nightly build of Microsoft's Aspire dashboard (`mcr.microsoft.com/aspire/nightly/dashboard`) as a container named `quayside-aspire-dashboard` on the engine you're using, waits for it to answer, and starts sending to it. The first start downloads the image. **Open Dashboard** then opens it in your browser, already signed in.

A dashboard Quayside started before 0.8.3 runs the older `mcr.microsoft.com/dotnet/aspire-dashboard` image, which stopped at 9.5.2. Select **Stop**, then **Start Dashboard**, and Quayside replaces it with the nightly build.

The card shows whether the dashboard is running and receiving, a bar for each of the last 30 minutes with how much went out, and counts of spans, logs and metric exports. A minute when the dashboard couldn't be reached shows in red. Quayside keeps up to 4,096 spans it hasn't sent and tries again, waiting longer each time up to a minute.

::shot diagnostics-opentelemetry | The Aspire dashboard running and receiving, with the last half hour of exports

**Stop** stops the container and stops sending. The dashboard keeps what it received in memory only, so stopping it clears its history.

The dashboard listens only on this computer, at `http://localhost:18888` for its pages and port 18890 for telemetry. Quayside makes a sign-in token and an API key for it, keeps both in the credential store (Windows Credential Manager, the macOS Keychain or the Linux Secret Service), and gives them to the container, so other programs on your computer can't read or send telemetry without them. Quayside protects the dashboard's image from deletion, so pruning images or cleaning up storage leaves it in place.

## Reading it in Aspire

### Traces

Every call is a span. Calls Quayside made for another one are its children: when a Docker client restarts a container through the [Docker API endpoint](/docs/docker-api), the trace shows the request with the `wslc inspect` and `wslc restart` commands under it, on one timeline. The same goes for an agent's tool call through the [MCP server](/docs/mcp-server), and for the window's own calls: refreshing the Containers page is a `containers_list` span in `quayside-ui`, with the command's own span in `quayside` under it, and the `wslc container list` it ran under that.

::diagram otel-trace | A Docker client's restart and the two engine commands it caused, nested in one trace

::shot aspire-traces | Traces from Quayside and from the engine CLI it ran, with a failed command highlighted

Each engine CLI is its own resource in Aspire, named after the program: `wslc`, `docker`, `podman`, `kubectl`, `trivy`. The window's calls are the `quayside-ui` resource. Quayside's own work, such as the commands the window calls, registry requests, Docker client requests and agent tool calls, is the `quayside` resource. All of them share the `service.namespace` `quayside`.

Larger steps inside a command get spans of their own, so the time they take is visible between the command and the CLI calls they make:

| Span | What it covers |
|---|---|
| `engine.detect` | Finding an engine and checking it's ready |
| `layers.read` | Reading an image's layers, from the cache or the engine |
| `insights.detect` | Gathering what the Insights page needs |
| `netdiag.topology` | Mapping containers, networks and ports for network diagnostics |
| `preflight.facts` | Checking an app's paths and ports before it starts |
| `dashboard.ready` | Waiting for the Aspire dashboard to answer |

Select a span to see its details. Command spans carry `rpc.system` `tauri` and `rpc.method`, the command's name. Engine commands carry `process.executable.name`, `process.command_line` and `process.exit.code`. Network requests carry `http.request.method`, `url.full`, `server.address` and `http.response.status_code`, and Docker client requests carry `http.route`. A failed span has an `exception` event with the error and everything the command printed.

::shot aspire-trace | A Docker client's restart request and the engine commands it ran, with the restart command's details open

To jump from Quayside to a trace, open a call on the **Calls** tab and select **Open in Dashboard** next to its trace ID.

### A client's trace

A Docker client that sends a W3C `traceparent` header, as a test with OpenTelemetry set up does, has its requests to the [Docker API endpoint](/docs/docker-api) recorded in its own trace: each request's span names the client's span as its parent, and the engine commands under it follow. When the test exports to the same dashboard, Testcontainers' requests show inside the test that made them, beside the test's own spans. [Test sessions](/docs/testcontainers#traces-from-your-tests) says what each Testcontainers library needs to send the header.

### Structured logs

Every call that fails or times out is also a log record at Error or Warning level, under the resource that ran it. Its message is the operation and the error; its attributes hold the command line or URL, the exit code or status, and the output. Each record links to its trace.

::shot aspire-logs | Three failed engine commands as error logs, one open with its command line, output and trace

Quayside also logs what happened, under the `quayside` resource, with the name in `event.name`. A change someone asked for logs at Information when it worked and at Warning, with the reason, when it didn't. Records made during a call link to its trace, so a removed container's log opens the trace of the click that removed it.

| Event | When |
|---|---|
| `quayside.started` | Quayside starts, with its version, operating system and architecture |
| `engine.selected` | You switch engines |
| `engine.unreachable` and `engine.answering` | The engine you're using stops answering, and answers again |
| `container.action` | A container is started, stopped, restarted, paused or resumed |
| `object.removed` | A container, image, volume or network is removed |
| `prune` | Unused objects are cleaned up |
| `image.pulled`, `image.pushed` and `image.built` | A pull, push or build finishes |
| `registry.signed_in` and `registry.signed_out` | You sign in to or out of a registry. Only the server is logged |
| `mcp.agent_connected` | An agent connects to the MCP server, with its name and version |
| `mcp.consent` | An agent's tool call is allowed, denied or times out waiting for you |
| `docker_api.endpoint` | The Docker API endpoint starts listening, or can't |
| `dashboard.started` and `dashboard.stopped` | The Aspire dashboard starts or stops |

Warnings in the call log, such as a settings file Quayside couldn't read, are Warning records too.

### Metrics

| Metric | Resource | What it measures |
|---|---|---|
| `quayside.calls` | `quayside` | Calls by kind, operation and result, counted since Quayside started |
| `quayside.call.duration` | `quayside` | How long calls took, in seconds, as a histogram by kind, operation and result. Streams are left out. Each export carries the slowest call as an exemplar, a dot on the chart that opens its trace |
| `quayside.containers` | `quayside` | Containers on the engine you're using, by state |
| `quayside.engine.up` | `quayside` | 1 while the engine you're using answers, 0 when it doesn't |
| `quayside.images` and `quayside.images.size` | `quayside` | Images on the engine you're using, and their total size in bytes |
| `quayside.volumes` | `quayside` | Volumes on the engine you're using |
| `quayside.docker_api.connections` and `quayside.docker_api.requests` | `quayside` | Docker clients connected to the [Docker API endpoint](/docs/docker-api), and the requests they've made |
| `quayside.mcp.agents` | `quayside` | Agents connected to the [MCP server](/docs/mcp-server) |
| `quayside.exporter.queued` and `quayside.exporter.dropped` | `quayside` | Spans and logs waiting to be sent, and those dropped because the collector couldn't take them in time |
| `process.uptime` and `process.memory.usage` | `quayside` | How long Quayside has been running, and the memory it uses (Windows and Linux) |
| `container.cpu.utilization` | the container | Share of one CPU the container used: 1 is a whole CPU |
| `container.memory.usage` and `container.memory.limit` | the container | Memory in use and the most it may use, in bytes |
| `container.network.io` | the container | Bytes received and sent |
| `container.disk.io` | the container | Bytes read and written |
| `container.pids` | the container | Processes running in the container |

::shot aspire-call-duration | How long Quayside's calls took, with exemplars that open the trace of a slow call

Each container is its own resource in Aspire, named after the container, with `container.name`, `container.id`, `container.image.name` and `quayside.engine` on it.

Metrics come from what the window already reads: its container list, the stats the Containers page and a container's **Stats** tab sample, and the engine's events, which say when something changed. Quayside reads the rest itself, one read at a time and at most twice a minute: stats once a minute while a container runs, and the container list, images and volumes when an event changes them or every 5 minutes. They show in the [call log](/docs/diagnostics#call-log) marked **Background**, and aren't sent as spans. Container CPU and memory are at most a minute old while nothing on screen samples them, and a value Quayside hasn't read lately is left out rather than sent as current.

::shot aspire-container-memory | Memory use of one container over five minutes

## Choose what to send

**What to send** applies wherever the telemetry goes.

| Setting | What it does |
|---|---|
| **Signals** | Traces, metrics and logs, each on or off |
| **Details** | Command lines, URLs, tool arguments and failure output. They're masked the same way as in the call log: passwords, tokens, environment and build-argument values and credentials in URLs never leave Quayside. Turn it off to send only operation names, timings, results and error messages |
| **Calls** | Which kinds of call go out: engine commands, streams, network requests, Docker clients, agents, Quayside's own work, and app calls (the window's own requests to Quayside) |

Docker clients' constant health checks (`/_ping` and list requests that succeed) count toward the metrics but don't get spans, so they don't bury the rest of the traces.

## Use your own collector

**Your own collector** sends to Jaeger, an OpenTelemetry Collector, or an Aspire dashboard you run yourself. Quayside sends OTLP over HTTP with JSON.

| Setting | What it does |
|---|---|
| **Send to this collector** | Turns sending to this collector on or off. Turning it on stops sending to Quayside's dashboard |
| **Endpoint** | The collector's OTLP/HTTP address, such as `http://localhost:4318`. Quayside adds `/v1/traces`, `/v1/metrics` and `/v1/logs`. **Test Connection** sends one span and says whether the collector took it |
| **Headers** | Headers sent with every request, written as `name=value` and separated by commas, such as `x-otlp-api-key=your-key`. They're kept in the credential store, never in a settings file |
| **Trace viewer** | Where **Open in Dashboard** goes. Paste an Aspire dashboard's address, such as `http://localhost:18888`, or a link with `{traceId}` in it (and `{spanId}`, if your viewer takes one) for Jaeger or another viewer |

## Environment variables

Quayside reads the standard OpenTelemetry variables when it starts:

| Variable | Effect |
|---|---|
| `OTEL_EXPORTER_OTLP_ENDPOINT` | Turns sending on and sets the endpoint, whatever the settings say. An Aspire AppHost that starts Quayside sets this to point it at its own dashboard |
| `OTEL_EXPORTER_OTLP_HEADERS` | The headers to send, in the same `name=value` format |
| `OTEL_SDK_DISABLED=true` | Turns sending off |

While `OTEL_EXPORTER_OTLP_ENDPOINT` is set, the OpenTelemetry tab says so and the switches that would contradict it are off.

> [!NOTE]
> Quayside sends telemetry only to the dashboard it runs or the collector you name. See [Privacy](/docs/privacy).
