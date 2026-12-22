---
title: Diagnostics
description: Health checks for your engine and registries, timings for everything Quayside runs, a searchable call log and tools for reporting a problem.
share: See every command Quayside runs, and how long it took
---

The Diagnostics page shows every engine command, registry request and app call Quayside makes, how long each took and how it ended. It also runs health checks and has the tools for reporting a bug. Open it from **Diagnostics** in the sidebar, from **Open Diagnostics** in the command palette or the status bar's recent log, or from **Diagnostics** in Settings > About. Nothing on this page leaves your PC unless you turn on [OpenTelemetry](#opentelemetry) export.

::shot diagnostics | Health checks for the engine, four registries, the data folder, disk space and logs, with one registry slow

The header counts the calls recorded so far and how many failed. **Engine Compatibility** opens the compatibility page, **Open Log Folder** opens the folder of log files, and **Run Checks** runs the health checks again.

## Engine compatibility

The compatibility page lists every workflow in the [engine compatibility](/docs/compatibility) matrix with its status on each engine, read from the same matrix as this site. Each engine has a card with how many workflows passed on a real engine, its status, and **In use** for the engine Quayside is using, whose column is highlighted. Selecting a workflow shows how it was checked. **Differences** shows workflows the engines don't agree on, and **Not Verified Everywhere** shows the ones with a gap on any engine. Open it from **Engine Compatibility** here, **Open Engine Compatibility** in the command palette, or **Engine compatibility** in Settings > About.

::shot compatibility | WSL Containers, Docker Engine and Podman with their verified counts, and the workflow table

## Health

Each check is a tile with a lamp, a word (Healthy, Needs attention, Failing or Info), a one-line result and how long the check took.

| Check | Looks at |
|---|---|
| The engine, by name | Whether it's installed and ready, with its version and the path to its CLI |
| Engine response | How long the engine takes to list containers. Over 2 seconds needs attention |
| Docker Hub, GitHub Container Registry, Quay, Microsoft Artifact Registry | Whether each registry answers, and how fast. Over 1.5 seconds needs attention, and no answer within 6 seconds fails |
| Quayside data folder | Whether Quayside can save its settings there |
| Free disk space | Free space on the drive with Quayside's data. Under 5 GB needs attention, since pulls and builds may fail |
| Quayside logs | How many log files there are, their size, and how many days and megabytes Quayside keeps |

When a registry can't be reached, its tile tells you to check your connection, proxy or VPN.

## Troubleshoot

| Tool | What it does |
|---|---|
| **Export…** | Saves a diagnostics bundle: a zip with Quayside's version, your operating system, every engine Quayside can find, the health checks, recent calls and the daily log files. Secrets are masked. Attach it to a bug report |
| **Clear Logs** | After you confirm, deletes the call log on this page and Quayside's log files. Engines and their own logs aren't affected |
| **Reset…** | After you confirm, puts appearance, notifications, startup and remembered choices back to their defaults, and forgets which engine and registries you used. Your engines, containers, images, volumes and registry sign-ins aren't touched. Quayside reloads afterward |

::engines Troubleshooting: diagnostics bundle

## OpenTelemetry

Quayside can send everything in the call log to an OpenTelemetry collector, such as the [Aspire dashboard](https://aspire.dev/dashboard/standalone/), Jaeger or an OpenTelemetry Collector, using OTLP over HTTP with JSON. Turn on **Send to a collector** in the OpenTelemetry section. It's off until you do.

| Signal | What the collector gets |
|---|---|
| Traces | A span for each call, with its duration and result. Engine commands carry their program, command line and exit code, and requests carry their method, URL and status, under the OpenTelemetry names (`process.command_line`, `url.full`, `http.response.status_code`). A request from a Docker client or an agent is the parent of the engine commands Quayside ran to answer it |
| Metrics | `quayside.calls`, a count of calls by operation and result, and `quayside.call.duration`, a histogram of how long they took in seconds. Both are totals since Quayside started |
| Logs of failures | A log record for each failed or timed-out call, linked to its span, with the error and everything the call printed |

The section has these settings:

| Setting | What it does |
|---|---|
| **Endpoint** | The collector's OTLP/HTTP address, such as `http://localhost:4318`. Quayside adds `/v1/traces`, `/v1/metrics` and `/v1/logs`. **Test Connection** sends one span and says whether the collector took it |
| **Headers** | Headers sent with every request, written as `name=value` and separated by commas, such as the Aspire dashboard's `x-otlp-api-key=your-key`. They're kept in Windows Credential Manager, the macOS Keychain or the Linux Secret Service, never in a settings file |
| **What to send** | Which signals to send, whether to include details (command lines, URLs, tool arguments and failure output), and which kinds of call: engine commands, streams, network requests, Docker clients, agents, Quayside's own work and the app's calls |

Details are masked the same way as in the call log. Leave out details to send only operation names, timings, results and error messages. While the collector can't be reached, the section says so and shows the error. Quayside keeps up to 4,096 spans and tries again, waiting longer each time up to a minute, and counts anything it had to drop. Docker clients' constant health checks (`/_ping` and list requests) count toward the metrics but don't get spans.

Quayside also reads the standard `OTEL_EXPORTER_OTLP_ENDPOINT` and `OTEL_EXPORTER_OTLP_HEADERS` environment variables. When the endpoint variable is set, export is on and uses that address and those headers, so an Aspire AppHost that starts Quayside can point it at its dashboard. `OTEL_SDK_DISABLED=true` turns export off.

To watch Quayside in a standalone Aspire dashboard, start it:

```sh
docker run --rm -it -p 18888:18888 -p 18890:18890 mcr.microsoft.com/dotnet/aspire-dashboard
```

Set **Endpoint** to `http://localhost:18890`, put the API key from the dashboard's output under **Headers** as `x-otlp-api-key=<key>`, and open `http://localhost:18888`. Quayside shows up as the `quayside` resource.

## Performance

The Performance table groups calls by operation, such as `wslc container list` or `GET hub.docker.com`, and shows the number of calls, how many failed, and the median, 95th percentile and slowest durations. It sorts by the 95th percentile, slowest first, and you can sort by any column. Times of a second or more are highlighted. Streams such as followed logs are left out, because they run for as long as you watch them.

## Call log

The call log lists each call as it happens, newest first, with its time, operation, duration and result. The result reads OK, an exit code, an HTTP status, Rejected, Failed, Cancelled or Timed out. Select a row to see the full command line or request with a copy button, the error if there was one, when it started and how long it took in milliseconds. A call made for another one, such as an engine command run for a Docker client's request, shows **Called by** with a link to that request. The request shows **Calls it made** as a waterfall: a bar for each call on the request's own timeline, so you can see which command took the time and which ones ran at once. **Trace ID** is the id to search for in an OpenTelemetry collector. A failed call also shows its exit code and everything it printed: a command's full error output, an app call's details, or the stack trace of an error in Quayside's own window (with the component stack when a view crashed). Long output scrolls in place and has its own copy button, and Quayside keeps the last 16 KB of it. Under a failed call, **Diagnose** asks the [assistant](/docs/ai) why it failed and what to do (while AI is on), and **Report Bug** opens a new GitHub issue with the command, exit code, error and the end of the output already filled in, masked the same way, for you to add what you were doing.

Narrow the list with the toolbar:

| Control | Options |
|---|---|
| Filter | Matches the command, URL, error, status or output |
| Kind | **All**, **Engine** (CLI commands), **Streams** (logs, events, pulls, builds), **Network** (registry and API requests), **App** (Quayside's own calls) and **Agents** (requests through the [MCP server](/docs/mcp-server)) |
| Show | **Everything**, **Failed** or **Slow** (a second or longer) |

**Pause** stops the list from moving while you read, and **Resume** catches it up. The page shows the latest 250 calls that match. For older ones, narrow the filters or open the log folder.

Quayside masks passwords, tokens, the value of every environment variable and build argument, passwords in URLs and connection strings, and URL parameters before it records a call, so commands keep their shape without the secrets. Output from failed calls is masked the same way, and your home folder reads as `~`.

::engines Diagnostics: call log

## Log files

Quayside writes the call log to one file per day, named like `quayside-2026-12-19.jsonl`, in `%LOCALAPPDATA%\dev.quayside.app\logs`. By default it keeps 7 days and up to 100 MB. Change both under **Quayside's own logs** in [Settings](/docs/settings) > Logs. Older days go first, and today's file is always kept.

The status bar's recent log shows the same calls from any page. See [Activity and notifications](/docs/activity).

> [!TIP]
> To report a problem, select **Clear Logs**, reproduce it, then **Export…** a bundle and attach it to your issue. [Troubleshooting](/docs/troubleshooting) covers common problems and their fixes.
