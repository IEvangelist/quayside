---
title: Diagnostics
description: Health checks for your engine and registries, timings for everything Quayside runs, a searchable call log and tools for reporting a problem.
share: See every command Quayside runs, and how long it took
---

The Diagnostics page shows every engine command, registry request and app call Quayside makes, how long each took and how it ended. It also runs health checks and has the tools for reporting a bug. Open it from **Diagnostics** in the sidebar, from **Open Diagnostics** in the command palette or the status bar's recent log, or from **Diagnostics** in Settings > About. Nothing on this page leaves your PC unless you turn on [OpenTelemetry](/docs/opentelemetry) export.

The page has five tabs: **Overview** with health checks and troubleshooting tools, **Calls** with the call log, **Performance** with timings per operation, **Network Doctor**, which checks the way out from a container to the internet, and **OpenTelemetry**. Links from elsewhere in the app, such as a failed call in the status bar's recent log, open the tab they're about.

::shot diagnostics | Health checks for the engine, four registries, the data folder, disk space and logs, with one registry slow

The header counts the calls recorded so far and how many failed. **Engine Compatibility** opens the compatibility page, and **Open Log Folder** opens the folder of log files. The **Calls** tab shows how many calls failed, and **OpenTelemetry** shows **Sending** while telemetry goes out.

## Engine compatibility

The compatibility page lists every workflow in the [engine compatibility](/docs/compatibility) matrix with its status on each engine, read from the same matrix as this site. Each engine has a card with how many workflows passed on a real engine, its status, and **In use** for the engine Quayside is using, whose column is highlighted. Selecting a workflow shows how it was checked. **Differences** shows workflows the engines don't agree on, and **Not Verified Everywhere** shows the ones with a gap on any engine. Open it from **Engine Compatibility** here, **Open Engine Compatibility** in the command palette, or **Engine compatibility** in Settings > About.

::shot compatibility | WSL Containers, Docker Engine and Podman with their verified counts, and the workflow table

## Health

The **Overview** tab starts with health checks. Each check is a tile with a lamp, a word (Healthy, Needs attention, Failing or Info), a one-line result and how long the check took. **Run Checks** runs them again.

| Check | Looks at |
|---|---|
| The engine, by name | Whether it's installed and ready, with its version and the path to its CLI |
| Engine response | How long the engine takes to list containers. Over 2 seconds needs attention |
| Docker Hub, GitHub Container Registry, Quay, Microsoft Artifact Registry | Whether each registry answers, and how fast. Over 1.5 seconds needs attention, and no answer within 6 seconds fails |
| Proxy | The proxy mode, and the proxy Docker Hub, GitHub Container Registry and Quayside's updates connect through. Needs attention when finding a proxy fell back to connecting directly |
| HTTPS inspection | Whether Docker Hub's certificate comes from a public authority. When the network signs HTTPS with an authority nothing here trusts, it fails and names the authority |
| Quayside data folder | Whether Quayside can save its settings there |
| Free disk space | Free space on the drive with Quayside's data. Under 5 GB needs attention, since pulls and builds may fail |
| Quayside logs | How many log files there are, their size, and how many days and megabytes Quayside keeps |
| Managed settings | Shown when your organization has a policy for Quayside: how many keys it sets and where, how long reading it took, and any key Quayside skipped and why. See [Managed settings](/docs/managed-settings) |
| Labs | Shown while `QUAYSIDE_FEATURES` is set: which [Labs](/docs/labs) features it turns on, and any name it doesn't recognize |
| Resource saver | Shown while [Resource saver](/docs/engines#resource-saver) is on: how the engine in use rests, and how long its last wake took, with the last ten wakes and what woke each. A WSL distro that took over 5 seconds, or a Podman machine over 15, needs attention. While the engine rests, its own tile says so instead of waking it to check |

When a registry can't be reached, its tile says why in words, such as a proxy that asks for a sign-in or a proxy that doesn't answer. [Network settings](/docs/network-settings) has the fixes.

## Troubleshoot

| Tool | What it does |
|---|---|
| **Export…** | Saves a diagnostics bundle: a zip with Quayside's version, your operating system, every engine Quayside can find, the health checks, which Labs features are on, any managed settings, recent calls and the daily log files. Secrets are masked. Attach it to a bug report |
| **Clear Logs** | After you confirm, deletes the call log on this page and Quayside's log files. Engines and their own logs aren't affected |
| **Reset…** | After you confirm, puts appearance, notifications, startup and remembered choices back to their defaults, and forgets which engine and registries you used. Your engines, containers, images, volumes and registry sign-ins aren't touched. Quayside reloads afterward |

::engines Troubleshooting: diagnostics bundle

## Network Doctor

**Network Doctor** checks the way out from a container to a host on the internet, one hop at a time: the container, where the engine runs, this computer, the proxy and the host. Open the **Network Doctor** tab, or **Run Network Doctor…** in the command palette. **Run Network Doctor** also appears on a pull that failed on the network in [Activity](/docs/activity), where [Explore](/docs/explore) couldn't reach a registry, and on a failed [trace](/docs/networks#through-the-host) to a host outside your containers; those fill in the host and start at once.

::shot network-doctor | A new container reaches registry-1.docker.io: each hop passed, with its steps under it

**From** is a new container on the engine's default network, which is how most pulls and new containers reach out, or a running container, to check from inside its network. **To** takes a host, `host:port` or URL, and checks `registry-1.docker.io` when left empty. Select **Run Network Doctor**.

| Hop | Steps |
|---|---|
| The container | Start a probe in its network, read its proxy variables, look up the host, connect, check TLS and its certificate chain, and measure the largest packet that gets through (the path MTU) |
| Where the engine runs | Look up the host from the engine's VM or WSL session, with the DNS servers it asks and whether WSL's DNS tunnel answers, and read the proxy the engine pulls through |
| This computer | Look up the host, connect and check TLS. On Windows, read WSL's networking mode, DNS tunneling and the Hyper-V firewall in front of WSL's VMs, and check published ports against the ranges Windows reserved. Everywhere, check this computer's routes, VPNs included, against the engine's networks |
| The proxy | Whether this computer and the container reach the proxy Quayside uses for the host |
| The host | Request the address, from Quayside and from the container |

The path across the top has a station for each hop with its lamp, and the first hop where the way out breaks says **Breaks here**. Selecting a station moves to its steps. Each step opens to what it found and the command to check it yourself, and failed steps open on their own. Steps that don't depend on each other run at the same time, and none waits more than 5 seconds for an answer.

The verdict reads *The way out works*, *The way out works, with a warning* or *The way out is broken*, with one sentence about why, then the fixes:

| Fix | What it does |
|---|---|
| **Trust…** | For a network that re-signs HTTPS with its own authority: adds the certificate the run found to Quayside's, turns on **Trust added certificates in new containers**, then opens the engine's **Apply…**. Trust it only if it's your organization's |
| **Apply…** | Gives the engine Quayside's proxy, as **Settings** > **Network** does |
| **Turn On…** | Passes the proxy to new containers |
| **Create a Network…** | For a subnet a VPN route overlaps: opens [Create a Network](/docs/networks#picking-a-subnet), and the fix names the subnet **Suggest a Free Subnet** found |
| **Open Ports** | For a published port inside a range Windows reserved |
| A setting to copy | DNS servers that answer, WSL's DNS tunneling, a smaller MTU, or what to ask whoever runs the firewall |

Each fix that changes something first lists what will change, and nothing changes until you approve. Quayside never asks for administrator rights: where Windows won't show a setting without them, the step says so and gives the command to run yourself.

::shot network-doctor-interception | A network that re-signs HTTPS with Contoso TLS Inspection Root breaks the way out at the container, with Trust… as the fix

The container's checks run in a helper container from the pinned `busybox:1.37` image, about 2 MB, which the first run pulls after saying so. Helpers are removed when the run ends or you cancel it. A run is a job in [Activity](/docs/activity), so it keeps going when you leave the page, and **Copy Report** copies it as Markdown. On Apple's containers, each container runs in a VM of its own, so the doctor starts from a new container.

From a terminal, [`quayside doctor [<target>]`](/docs/command-line#find-where-a-request-stops) runs the same checks, from a new container or one you give with `--from`, and prints each step as it settles, then the hops with their lamps and the verdict with its fixes. It asks before pulling the helper, `--json` gives the whole report, and it exits with code 1 when the way out is broken. The fixes that change something stay in the window, where you see what they change first.

::engines Network Doctor

## OpenTelemetry

The **OpenTelemetry** tab sends the call log to the Aspire dashboard, which Quayside can run for you, or to a collector of your own. [OpenTelemetry and Aspire](/docs/opentelemetry) covers what it sends and how to read it.

## Performance

The **Performance** tab groups calls by operation, such as `wslc container list` or `GET hub.docker.com`, and shows the number of calls, how many failed, the median, 95th percentile and slowest durations, and a trend: a line of the 95th percentile from the first call to now, with a red mark under it where calls failed. It sorts by the 95th percentile, slowest first, and you can sort by any column. Times of a second or more are highlighted. Streams such as followed logs are left out, because they run for as long as you watch them. In a narrow window the trend column goes first.

The table holds still while you read it. It shows the calls up to the time beside its title, and **Update** brings in the ones recorded since, with their count on the button.

## Call log

The **Calls** tab lists each call, newest first, with its time, operation, duration and result. The result reads OK, an exit code, an HTTP status, Rejected, Failed, Cancelled or Timed out. Select a row to see the full command line or request with a copy button, the error if there was one, when it started and how long it took in milliseconds. A call made for another one shows **Called by** with a link to it: an engine command run for a Docker client's request, an agent's tool call, or one of the window's own calls, such as `containers_list` when the Containers page refreshes. The request shows **Calls it made** as a waterfall: a bar for each call on the request's own timeline, so you can see which command took the time and which ones ran at once. **Trace ID** is the ID to search for in an OpenTelemetry collector, and **Open in Dashboard** opens the trace there when Quayside's [Aspire dashboard](/docs/opentelemetry) or a trace viewer is set up. A failed call also shows its exit code and everything it printed: a command's full error output, an app call's details, or the stack trace of an error in Quayside's own window (with the component stack when a view crashed). Long output scrolls in place and has its own copy button, and Quayside keeps the last 16 KB of it. Under a failed call, **Diagnose** asks the [assistant](/docs/ai) why it failed and what to do (while AI is on), and **Report Bug** opens a new GitHub issue with the command, exit code, error and the end of the output already filled in, masked the same way, for you to add what you were doing.

Narrow the list with the toolbar:

| Control | Options |
|---|---|
| Filter | Matches the command, URL, error, status or output, and the word Background for the calls Quayside made on its own |
| Kind | **All**, **Engine** (CLI commands), **Streams** (logs, events, pulls, builds), **Network** (registry and API requests), **App** (Quayside's own calls), **Agents** (requests through the [MCP server](/docs/mcp-server)) and, while [Quayside extensions](/docs/extension-api) are on, **Extensions** (calls from extensions' pages, allowed or refused) |
| Show | **Everything**, **Failed** or **Slow** (a second or longer) |

The list holds still while you read it. New calls wait behind **Show N New** in the header until you select it. Turn on **Live** to have them appear as they happen. The list shows the latest 50 calls that match, and **Show More** adds 50 at a time, up to 250. For older ones, narrow the filters or open the log folder.

The page reads the log every 3 seconds, every second while **Live** is on, and not at all while Quayside is in the tray or minimized or [live updates are paused](/docs/accessibility#live-updates). Coming back reads what it missed at once.

A call Quayside made on its own carries a **Background** chip, and opening it says so. These are the reads [metrics export](/docs/opentelemetry#metrics) makes when the window hasn't read what it needs, and the Ports page's look inside Podman's containers. Type `background` in the filter to list only them. They're kept in the call log and its files like every other call, and aren't sent to OpenTelemetry.

::shot diagnostics-calls | The call log filtered to background calls, with a wslc volume list call opened to say Quayside made it on its own

Quayside masks passwords, tokens, the value of every environment variable and build argument, passwords in URLs and connection strings, and URL parameters before it records a call, so commands keep their shape without the secrets. Output from failed calls is masked the same way, and your home folder reads as `~`.

::engines Diagnostics: call log

## Log files

Quayside writes the call log to one file per day, named like `quayside-2026-12-19.jsonl`, in `%LOCALAPPDATA%\dev.quayside.app\logs`. By default it keeps 7 days and up to 100 MB. Change both under **Quayside's own logs** in [Settings](/docs/settings) > Logs. Older days go first, and today's file is always kept.

The status bar's recent log shows the same calls from any page. See [Activity and notifications](/docs/activity).

> [!TIP]
> To report a problem, select **Clear Logs**, reproduce it, then **Export…** a bundle and attach it to your issue. [Troubleshooting](/docs/troubleshooting) covers common problems and their fixes.
