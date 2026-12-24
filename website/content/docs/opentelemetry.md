---
title: OpenTelemetry and Aspire
description: Send everything Quayside does to the Aspire dashboard it runs for you, or to your own OpenTelemetry collector, as traces, logs and metrics.
share: Watch Quayside work in the Aspire dashboard
---

Quayside can send everything in its [call log](/docs/diagnostics#call-log) out as OpenTelemetry: a trace for every engine command, stream, registry request, Docker client request, agent tool call and app call, a log record for every failure, and metrics for its calls and your containers. The quickest place to read it is the Aspire dashboard, which Quayside runs for you with one button. Nothing leaves your computer until you turn this on.

## Start the Aspire dashboard

Open **Diagnostics**, choose the **OpenTelemetry** tab and select **Start Dashboard**. Quayside runs the nightly build of Microsoft's Aspire dashboard (`mcr.microsoft.com/aspire/nightly/dashboard`) as a container named `quayside-aspire-dashboard` on the engine you're using, waits for it to answer, and starts sending to it. The first start downloads the image. **Open Dashboard** then opens it in your browser, already signed in.

A dashboard Quayside started before 0.8.3 runs the older `mcr.microsoft.com/dotnet/aspire-dashboard` image, which stopped at 9.5.2. Select **Stop**, then **Start Dashboard**, and Quayside replaces it with the nightly build.

The card shows whether the dashboard is running and receiving, a bar for each of the last 30 minutes with how much went out, and counts of spans, logs and metric exports. A minute when the dashboard couldn't be reached shows in red. Quayside keeps up to 4,096 spans it hasn't sent and tries again, waiting longer each time up to a minute.

::shot diagnostics-opentelemetry | The Aspire dashboard running and receiving, with the last half hour of exports

**Stop** stops the container and stops sending. The dashboard keeps what it received in memory only, so stopping it clears its history.

The dashboard listens only on this computer, at `http://localhost:18888` for its pages and port 18890 for telemetry. Quayside makes a sign-in token and an API key for it, keeps both in the credential store (Windows Credential Manager, the macOS Keychain or the Linux Secret Service), and gives them to the container, so other programs on your computer can't read or send telemetry without them. Quayside protects the dashboard's image from deletion, so pruning images or cleaning up storage leaves it in place.

## Reading it in Aspire

### Traces

Every call is a span. Calls Quayside made for another one are its children: when a Docker client restarts a container through the [Docker API endpoint](/docs/docker-api), the trace shows the request with the `wslc inspect` and `wslc restart` commands under it, on one timeline. The same goes for an agent's tool call through the [MCP server](/docs/mcp-server), and for the window's own calls: refreshing the Containers page is a `containers_list` span in `quayside` with the `wslc container list` it ran under it.

::shot aspire-traces | Traces from Quayside and from the engine CLI it ran, with a failed command highlighted

Each engine CLI is its own resource in Aspire, named after the program: `wslc`, `docker`, `podman`, `kubectl`, `trivy`. Quayside's own work, such as registry requests, Docker client requests and agent tool calls, is the `quayside` resource. All of them share the `service.namespace` `quayside`.

Select a span to see its details. Engine commands carry `process.executable.name`, `process.command_line` and `process.exit.code`. Network requests carry `http.request.method`, `url.full`, `server.address` and `http.response.status_code`, and Docker client requests carry `http.route`. A failed span has an `exception` event with the error and everything the command printed.

::shot aspire-trace | A Docker client's restart request and the two engine commands it caused, with the restart command's details open

To jump from Quayside to a trace, open a call on the **Calls** tab and select **Open in Dashboard** next to its trace ID.

### Structured logs

Every call that fails or times out is also a log record at Error or Warning level, under the resource that ran it. Its message is the operation and the error; its attributes hold the command line or URL, the exit code or status, and the output. Each record links to its trace.

::shot aspire-logs | Three failed engine commands as error logs, one open with its command line, output and trace

### Metrics

| Metric | Resource | What it measures |
|---|---|---|
| `quayside.calls` | `quayside` | Calls by kind, operation and result, counted since Quayside started |
| `quayside.call.duration` | `quayside` | How long calls took, in seconds, as a histogram by kind, operation and result. Streams are left out. Each export carries the slowest call as an exemplar, a dot on the chart that opens its trace |
| `quayside.containers` | `quayside` | Containers on the engine you're using, by state |
| `container.cpu.utilization` | the container | Share of one CPU the container used: 1 is a whole CPU |
| `container.memory.usage` and `container.memory.limit` | the container | Memory in use and the most it may use, in bytes |
| `container.network.io` | the container | Bytes received and sent |
| `container.disk.io` | the container | Bytes read and written |
| `container.pids` | the container | Processes running in the container |

::shot aspire-call-duration | How long Quayside's calls took, with exemplars that open the trace of a slow call

Each container is its own resource in Aspire, named after the container, with `container.name`, `container.id`, `container.image.name` and `quayside.engine` on it. Quayside samples containers every 15 seconds while metrics are on. The commands it runs to sample them don't appear in the call log or as spans.

::shot aspire-container-memory | Memory use of one container over five minutes, with its other metrics listed beside it

## Choose what to send

**What to send** applies wherever the telemetry goes.

| Setting | What it does |
|---|---|
| **Signals** | Traces, metrics and logs of failures, each on or off |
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
