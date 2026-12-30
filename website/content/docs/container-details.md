---
title: Container details
share: Logs, a shell, files and live stats for every container
description: One page per container, with its logs, a shell, its files, networks, mounts, live usage and raw inspect output.
---

Open any container from the [Containers](/docs/containers) list to see its details. The header tells you whether it's running, which image it came from, which ports you can open and the command it started with. The tabs below it hold the logs, a shell, the files, how it runs on other engines and the rest.

::shot container-logs | The api container's details, following its logs

## The header and facts

The header shows the container's lamp and state, how long it has been up and when it was created. Its actions change with the state: **Start** when the container is stopped, **Stop** and **Restart** while it runs, and **Open in Browser** when it publishes a web port. With more than one port, **Open in Browser…** asks once which to open and remembers it, as [Ports](/docs/ports#open-in-browser) describes. **Edit…** changes its ports, environment, volumes, command, limits or GPUs, and **More** beside it renames, duplicates, commits or exports the container, as its row menu does on the [Containers](/docs/containers#rename) page.

Under the header is a row of facts about the container:

| Fact | Shows |
|---|---|
| Image | The image it runs, linked to that image's page |
| Endpoints | Each published port as `localhost:18089 → 80/tcp`, which opens in your browser while the container runs. Ports the image exposes that you haven't published are dashed |
| Command | The command it runs, or *Image default* |
| Container ID | The ID in groups of four, with a copy button |
| Restart policy | When the engine restarts it, with an edit button |
| Limits | CPU and memory limits, with an edit button |
| GPUs | For a container with GPUs, which ones and what they give it, such as *Every GPU · CUDA and DirectX 12*, with an edit button. See [GPUs](/docs/gpus) |
| Compose | The app and service it belongs to, if any |

In a window shorter than 760 pixels, the facts fold into one line under the header, so the tabs start higher and the Logs tab shows its newest lines without scrolling. The line reads each fact's name and value, as far as it fits. Click anywhere on it, or its chevron, to open the facts, and again to fold them.

::shot small-window-container | shop-api-1 in a 960 by 640 window, its facts folded into one line above the tabs

> [!TIP]
> Press <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>F</kbd> to fold the header away so the current tab fills the window, and <kbd>Esc</kbd> to bring it back. Each tab remembers it: leave a container's Logs tab in focus mode and every container's Logs opens that way, while its other tabs don't, until you bring the header back. In a 960 by 640 window, focus mode shows 15 lines of a log.

### Editing a container

Most engines can't change a running container's ports or environment in place, so Quayside recreates the container with your changes. It stops and removes the old container, then runs a new one with the same name. Data in named volumes survives, and if the new container fails to start, Quayside puts the old one back.

::engines Edit ports, env, volumes

## Logs

The Logs tab follows the container as it writes, with stdout and stderr merged in the order the lines arrived. Turn **Timestamps** and **Wrap Lines** on or off from the toolbar.

Structured lines get parsed for you. JSON, logfmt, syslog and systemd output (from pino, Serilog, ECS, slog, .NET, OpenTelemetry, journald and others) shows each line's level and message, and you can open a line to see its other fields. Choosing a field's value adds it to the query. ANSI colors come through, a stack trace folds into the entry that logged it, and **Levels to show** hides the levels you don't care about.

Press <kbd>F8</kbd> to jump to the next error and <kbd>Shift</kbd> <kbd>F8</kbd> to go back to the previous one.

When a container writes faster than the window can show, such as a health check logging in a loop, the Logs tab takes at most 5,000 lines every tenth of a second. It keeps the newest, and a row marks where it left lines out, such as **Skipped 12,345 lines to keep up**. That row shows under any query or level filter, since the lines it stands for could have matched, and the footer adds up how many were skipped. The engine still has every line: `quayside logs -f` prints them all.

::shot logs-skipped | The api container's logs after its health check flooded them, with the health checks hidden: a row where 12,345 lines were skipped to keep up, between the requests before and after it

::engines Follow logs with timestamps

### Queries

::shot logs-query | The api container's logs narrowed to checkout requests that took over 100 ms, with checkout marked in each line

Type in the query field (<kbd>Ctrl</kbd> <kbd>F</kbd>) to narrow the lines. A few words find the entries that have all of them, and the query language reaches into the structure Quayside reads from each line:

| Write | To find |
|---|---|
| `timeout` | Entries with the word anywhere: the line, its message, its fields or its stack trace, in any case |
| `"connection refused"` | Entries with the phrase |
| `-health` | Entries without the word |
| `level>=warn` | Warnings, errors and fatal entries. The levels, lowest first, are trace, debug, info, warn, error and fatal |
| `req.url:/checkout` | Entries whose field holds the text. A number matches only the same number, so `status:50` doesn't find 500 |
| `status=500` | Entries whose field is exactly the value. `*` stands for any text, as in `status=5*` |
| `status!=200` | Entries whose field is something else, or that don't have it |
| `msg~^time(d)?out` | Entries whose field matches a regular expression, in any case. `!~` finds the rest |
| `responseTime>500` | Entries whose field is a number above 500. `>=`, `<` and `<=` work too |
| `stream:stderr` | Lines the container wrote to stderr |
| `@-15m` | Entries written in the last 15 minutes. `@-2h..-1h` is a window; the units are s, m, h, d and w |
| `timeout OR refused` | Either one. A space means both, and parentheses group: `(timeout OR refused) -health` |

A field is found by its name in any case, or by the last part of a dotted name, so `url:` finds `req.url`. `message:` searches the message alone and `text:` the raw line. A word with a colon that isn't a field on that line, like `localhost:8080`, is searched for as text.

As you type, the field suggests the fields the lines have, with how many entries have each, and after `:` or `=` a field's most common values. <kbd>↓</kbd> and <kbd>↑</kbd> pick one, <kbd>Enter</kbd> or <kbd>Tab</kbd> takes it, and <kbd>Esc</kbd> closes the list and then clears the field. The help button in the field lists examples; choosing one tries it. A query that doesn't read is underlined where it goes wrong, with what to fix under the field, and the lines stay filtered by the last query that read.

The query runs in Quayside's backend, over every line the tab holds (the newest 50,000 by default, set in [Settings](/docs/settings#logs)) and then over each new line as it arrives, so following carries on while it filters. The footer counts the lines that match and says how long the query took: well under 100 ms for 100,000 lines on a typical PC.

From a terminal, [`quayside logs <container> -q <query>`](/docs/command-line) prints the entries a query matches, each with the lines that continue it, over the lines `-n` takes from the end and then, with `-f`, over each new one. A query that doesn't read is marked where it goes wrong, and `--json` prints each line with its level and fields:

```text
> quayside logs shop-api-1 -q "level>=error @-15m"
fail: Shop.Checkout[0]
      Checkout failed for order 4127
      System.TimeoutException: The operation has timed out.
         at Shop.Payments.ChargeAsync(Order order)
```

### Summary

::shot logs-summary | The shop app's logs from the last 15 minutes with the summary open: entries per 15 seconds stacked by level, the most common services, and the spread of responseTime with its percentiles

**Summary** opens a panel over the lines with what the query matches:

| Part | Shows |
|---|---|
| Over time | How many entries match, per minute or whatever step fits, stacked by level. A bar's tooltip says what it holds |
| Top values | The most common values of a field, with how many entries have each. It starts with the service in an app's logs, or a field with a handful of values; pick another from its menu |
| Spread | A numeric field's values from smallest to largest, with the median and the 90th, 95th and 99th percentiles. It starts with a duration when the lines have one |

Choose a bar to narrow the query to its time, a value to add `field=value`, or a percentile to add `field>=` that number. <kbd>←</kbd> and <kbd>→</kbd> move between the bars that have entries. The panel catches up with new lines every two seconds while it's open.

### Saved queries

**Saved** keeps queries you come back to, by name. Name the query in the field at the bottom of the list and choose **Save**; choose a saved query to run it. A container in an app shares the app's saved queries, so the app's logs and each of its containers' Logs tabs list the same ones. Saving a name that's already there replaces its query.

Removing a saved query takes it off the list at once and leaves **Undo** in its place, which puts it back where it was. Undo stays for 10 seconds, and the time holds while the pointer or focus is on it.

::shot saved-query-undo | The shop app's saved queries, with Undo where Errors without health checks was

### Alert rules

::shot logs-alert-rule | A new alert rule for the api container: at least 2 lines matching level>=warn within 1 minute, with a dry run over the lines the tab holds and a webhook that answered a test call

With **Log alert rules** on in [Labs](/docs/labs), **Rules** in the Logs tab watches the logs for you. A rule is a query and a threshold: at least a number of lines match within some minutes (5 errors in 5 minutes), or no line matches for some minutes (a heartbeat that stopped).

**Rules** is on every Logs tab with a query field, and a rule watches what its tab shows:

| Logs tab | A rule there watches |
|---|---|
| A container's | That container, or every container in its app when you pick the app |
| An app's | Every container in the app, so it carries on when Apply Changes or Watch replaces one |
| A [Podman pod's](/docs/podman#pods) | Every container in the pod, each read on its own, so `service:` matches a container's name |
| A [dev container's](/docs/dev-containers) | The dev container's container, whichever one it is now, so the rule carries on after **Rebuild** makes a new one |
| A [Kubernetes app's](/docs/kubernetes) | Every container in the app's pods, in the context the Apps page shows |

While a rule's containers run, Quayside follows their logs in the background from the moment the rule starts; lines written before that don't count. Rules don't take a time range in their query, since they count within their own minutes. A dev container's rule made before Quayside covered dev containers names its container, and keeps watching that container by name.

::shot logs-alert-rule-kube | Alert rules for the payments app on a Kubernetes cluster: Worker crash follows 2 containers in 2 pods on kind-quayside and fired on the worker container in its crash-looping pod

A rule on a Kubernetes app watches the app's pods with one `kubectl get pods --watch` and follows each container in them with `kubectl logs -f` from the time it started following. The pods a rollout or a restart brings in are followed as they start, and a pod that goes away stops its follow. When the cluster can't be reached, the rule says **Can't follow** with kubectl's reason, and Quayside tries again, waiting longer each time up to a minute. A rule for no lines doesn't fire while Quayside can't read the logs. Choosing another context on the Apps page moves every rule on a Kubernetes app to it.

The editor tries the rule on the lines the tab holds and says how often it would have fired. When a rule fires, Quayside shows a notification with **View Logs**, which opens the Logs tab with the rule's query, and a desktop notification while Quayside is in the background and notifications are on in [Settings](/docs/settings#notifications). It adds an insight on the [AI page](/docs/ai) for an hour, with the lines that matched and, while the [change timeline](/docs/app-details#timeline) records, what changed just before. Then it calls the rule's webhook, when it has one.

After firing, a rule that counts lines waits out its minutes before it can fire again, and a rule for no lines fires once per quiet stretch.

#### Webhooks

A rule can call an HTTPS webhook when it fires, such as a Slack or Teams incoming webhook. Quayside posts this JSON:

```json
{
  "text": "Checkout errors: 3 lines matched level>=error service:api within 10 minutes on shop-api-1.",
  "source": "Quayside",
  "rule": { "id": "6f0d2a9c41b7e358", "name": "Checkout errors", "query": "level>=error service:api", "when": "at least 3 matches in 10 minutes" },
  "engine": "docker",
  "firedAt": "2026-12-21T16:27:00Z",
  "matches": 3,
  "minutes": 10,
  "app": "shop",
  "container": "shop-api-1"
}
```

The matching lines go with it only when you turn on **Send the matching lines**, as a `lines` list of up to 5, with secrets masked. The address goes to your operating system's credential store (Windows Credential Manager on Windows), not to Quayside's files, and only its host shows in Quayside. Quayside calls it through your [proxy and certificate settings](/docs/network-settings), gives it 10 seconds, and doesn't follow a redirect. **Send Test** posts a test message marked `"test": true`. The rule shows how its last call went.

A rule on a pod sends `pod` in place of `app`, and a rule on a dev container sends `devContainer` and its `folder`. A rule on a Kubernetes app sends the app's `namespace`, the `context` and the `pod` that matched, and no `engine`, since a cluster isn't one of your engines.

**Settings** > **Alert rules** lists every rule, where you can turn each one off or open its Logs tab. Turning the Labs flag off stops every follow and watch at once and keeps the rules for when you turn it back on.

## Timeline

::shot container-timeline-logs | Logs Around This for the api container: its logs a minute either side of when it became healthy

The Timeline tab shows what happened to the container and who did it: what the engine reported, such as a crash with its exit code or a health check turning unhealthy, and changes made through Quayside or an agent, such as Apply Changes recreating it with a new image. It appears once the change timeline is on in [Labs](/docs/labs). Quayside keeps a container's timeline under its name, so it carries on after Apply Changes or Watch replaces the container. [App details](/docs/app-details#timeline) describes the entries, **Logs Around This**, **Diagnose From Here** and how long Quayside keeps them.

## Terminal

The Terminal tab opens a shell inside the container. It runs in a pseudo-console, so colors, resizing and exit codes all work. Quayside uses `bash` when the image has it and `sh` when it doesn't. When an image has no shell at all, the tab offers a debug shell instead.

::shot container-terminal | A shell in the api container

Copy with <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>C</kbd> and paste with <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>V</kbd>. Quayside's shortcuts that use <kbd>Ctrl</kbd> or <kbd>Alt</kbd> go to the shell while you type in it, so <kbd>Ctrl</kbd> <kbd>K</kbd> deletes to the end of the line rather than opening the command palette. <kbd>F6</kbd> moves focus out of the terminal and back to the rest of the page, where they work again. The cursor blinks unless **Motion** is **Reduce** in [Settings](/docs/settings#appearance) > Appearance or your OS asks for reduced motion, and an open terminal follows a change to either at once.

::engines Interactive exec terminal

### Debug shells

Distroless and hardened images ship without a shell. When the Terminal tab finds none, it says **This image has no shell** and offers **Open Debug Shell**, with a choice of how BusyBox's tools reach the container:

| Way | What it does | Engines |
|---|---|---|
| Toolbox | Runs BusyBox in a container beside this one, sharing its processes and network. The container's files are at `/target`, and nothing is written into the container. | Docker Engine, Podman |
| Copy In | Copies BusyBox (1.2 MB) into the container at `/.quayside-debug` while the shell is open, and removes it when the shell closes. | Every engine |

::shot container-debug-shell-choose | rates-api has no shell, and on WSL Containers, which can't run a toolbox, Copy In is chosen

Quayside picks Toolbox wherever the engine can run one. A way that can't work for a container stays in the list, turned off, with the reason. WSL Containers has no `--pid` that would let a toolbox join another container's processes. Docker Engine's copy can't write into a container whose root folder is read-only, so only the toolbox works there. On Podman, Copy In uses an in-memory folder mounted with `exec` (such as `--tmpfs /debug:exec`) when the root is read-only. Apple's containers take copied files through the container's own `tar`, so there Copy In works only for an image that has `tar`, which an image without a shell rarely does.

A debug shell's toolbar carries a **DEBUG** chip and says where the container's files are. **Tools** lists what BusyBox has, grouped by what each tool is for, and `busybox --list` prints the rest. The shell runs as root.

::shot container-debug-shell | A toolbox shell in rates-api, listing the container's files at /target, its processes and the port it listens on

For network work, pick **netshoot** as the toolbox image instead of BusyBox. It's about 160 MB, with `curl`, `dig`, `tcpdump`, `nmap`, `iperf3` and more.

::shot container-debug-shell-tools | Tools lists BusyBox's commands by what they're for

A container that has a shell can still get a debug shell, for tools its image leaves out: **Debug Shell…** in the terminal's toolbar, **Debug Shell** in the container's row menu on the Containers page, or **Open Debug Shell in** and the container's name in the command palette.

Nothing is downloaded until you open a debug shell. Toolbox images are pulled the first time, pinned by digest (`busybox:1.37` and `nicolaka/netshoot:v0.17`), and the pull's progress shows under the terminal. Copy In's BusyBox comes from the official `busybox:1.37-musl` image on Docker Hub, through your [network settings](/docs/network-settings), and is checked against its SHA-256 before Quayside keeps it. If Quayside quits, or the container stops, before BusyBox is removed, Quayside removes it the next time it connects to the engine or the container starts.

::engines Debug shell through a toolbox
::engines Debug shell by copying BusyBox in

From a terminal, [`quayside debug <container>`](/docs/command-line) opens the same shell in the terminal you typed it in, the way that works for the container unless `--way` names one, with `--netshoot` for the network tools. It says what it does before it starts, and asks before copying BusyBox in. When you leave the shell, Quayside removes the toolbox or the copy, and `quayside` exits with the shell's exit code.

## Files

The Files tab lists the container's file system. Filter the current folder, type a path with <kbd>Ctrl</kbd> <kbd>L</kbd>, and go back and forward with <kbd>Alt</kbd> <kbd>←</kbd> and <kbd>Alt</kbd> <kbd>→</kbd>. Opening a file previews it, whether it's text, an image or a binary, and with focus in the tab, <kbd>[</kbd> and <kbd>]</kbd> step to the previous and next file in the folder, as the arrows beside the file do. They're [single-key shortcuts](/docs/settings#keyboard), which you can turn off.

**Upload** copies files and folders into the container, and downloading copies them out to your machine. Deleting asks first and names exactly what it will remove.

::shot container-files | Browsing files inside a container

::engines Browse container files
::engines Download and upload files

## Network

The Network tab lists the networks the container is on, with its address and aliases on each one and the ports it publishes.

You can also trace a request from here. Enter a target such as `db`, `db:5432` or `http://web/health`. From this container's side, Quayside resolves the name, checks for a shared network, looks for a listener, opens a connection and reads the HTTP response. The trace finishes with a sentence that says what's wrong and how to fix it.

::shot container-network | Tracing a request from api to the database

::engines Trace a request

## Storage

The Storage tab lists every folder, volume and in-memory mount the container uses. For each one you can see where it's mounted inside the container, where it comes from on your machine, which other containers mount it and whether a bound folder exists. A volume's size is one click away.

::shot container-storage | The mounts of the db container

## Stats

The Stats tab charts CPU, memory, network in and network out as they change, with the current value, the peak and the running totals. Quayside only polls for usage while the tab is on screen. **Pause Live Updates** under the charts holds them still until **Resume Live Updates**, and the status bar says they're paused (see [Live updates](/docs/accessibility#live-updates)).

::shot container-stats | Live CPU, memory and network usage

::shot a11y-gaps-1-paused | The same charts paused, with Resume in the status bar

::engines Live CPU, memory

A container with an NVIDIA GPU also gets a chart of the GPU's use and one of its memory, read every 2 seconds while the tab is open. See [GPU use](/docs/gpus#gpu-use).

### Energy

::shot stats-energy | The Stats tab on battery: Energy (estimated) charts what this container's CPU time costs in watts, beside what WSL Containers' VM draws in all

With **Energy estimates** on in [Labs](/docs/labs), the Stats tab adds two charts. **Energy (estimated)** is the power this container's CPU time costs, with its peak and, on battery, the share of the battery it takes in an hour at this rate. The chart beside it is its engine's processes on this computer, such as WSL Containers' VM, with the CPU they keep busy and how much of that is this container. A line under them says where the figures come from. Quayside reads them every 10 seconds while the tab is open.

Every figure is an estimate unless it says measured. Quayside estimates power from CPU time and a model of this computer's processor:

- A processor's power follows its load along the curve Teads measured across server processors, the one Boavizta uses: 12% of its rated power at idle, 32% at 10% load, 75% at half load and 102% at full load ([Teads Engineering, 2021](https://medium.com/teads-engineering/building-an-aws-ec2-carbon-emissions-dataset-3f0fd76c98ac)).
- The rated power is 28 W on a computer with a battery, the base power of Intel's [Core Ultra 7 155H](https://www.intel.com/content/www/us/en/products/sku/236847/intel-core-ultra-7-processor-155h-24m-cache-up-to-4-80-ghz/specifications.html) and the default TDP of AMD's [Ryzen AI 7 PRO 350](https://www.amd.com/en/products/processors/laptop/ryzen-pro/ai-300-series/amd-ryzen-ai-7-pro-350.html). Without a battery it's 65 W, the base power of Intel's [Core i5-14400](https://www.intel.com/content/www/us/en/products/sku/236788/intel-core-i5-processor-14400-20m-cache-up-to-4-70-ghz/specifications.html).
- A container or an engine costs its share, by CPU time, of the power the computer's work adds over idle. Idle power is left out.

Where this computer measures power, Quayside uses that, without asking for administrator rights:

| OS | Measured | Needs |
|---|---|---|
| Windows | The processor's rated power, from how the battery's discharge rate follows the load | Running on battery, with enough change in load to tell the processor from the screen and the rest |
| macOS | Each engine VM's energy, as macOS counts it for every process (`proc_pid_rusage`) | Nothing |
| Linux | The processor's power, from its energy counter (RAPL, in `/sys/class/powercap`) | Read access for your user. Most distros keep it for root since [CVE-2020-8694](https://nvd.nist.gov/vuln/detail/CVE-2020-8694) |

Without a measured source, the line under the charts says the figures come from CPU time and the model, and why nothing measures them, such as no battery to measure with. See [Energy figures stay estimates](/docs/troubleshooting#energy-figures-stay-estimates).

A [remote engine](/docs/engines#remote-engines)'s containers run on another computer, so their Stats tab says Quayside can't estimate their energy.

### On battery

::shot status-energy | On battery, the status bar notes Docker Engine busy while idle, and its popover lists what each engine's processes draw

On battery, Quayside also reads every 10 seconds when no Stats tab is open, to find an engine that keeps a CPU busy with no container running. Once one has used at least 3% of a CPU that way for 2 minutes, the status bar names it, such as **Docker Engine busy while idle**. The note's popover lists each engine's processes with what they use and the battery's draw, and **Open Insight** opens the insight about it. Quayside knows what runs on the engine in use, and on another engine for 30 minutes after it last listed that engine's containers, such as when you switched from it. On mains power, Quayside checks the power source every 30 seconds and reads engines' processes only while a Stats tab is open.

::shot insight-engine-idle | The insight on the AI page: Docker Engine's side of WSL's VM used 6% of a CPU for 14 minutes while no container ran

On Windows and macOS, where engines run in a VM, the same finding is an [insight](/docs/ai#insights) on the AI page: a warning on battery and a note on mains power. For the engine in use, it recommends turning on [Resource saver](/docs/engines#resource-saver), which stops an idle engine and starts it again when something needs it; while Resource saver is on, that engine gets no insight. For another engine, it recommends stopping the engine while you don't need it. Docker Engine and Podman in WSL share WSL's VM with your other WSL distros, so their insight says to check those distros too.

## Portability

::shot container-portability | The Aspire dashboard's Portability tab, with WSL Containers chosen and two remote engines among the cards

The Portability tab checks the container against every engine the way an [app's Portability tab](/docs/app-details#portability) checks a compose file, with the same cards, verdicts and table. It reads the container's settings from the engine once, when the tab opens, and nothing on the page asks again until **Check Again**. Each [remote engine](/docs/engines#remote-engines) you've added has a card of its own.

A container has no compose file to change. When a finding is about a setting [Duplicate](/docs/containers#duplicate) can change, the finding has **Duplicate with This Changed…**, which opens Duplicate with the change filled in under *Changed for*: its ports published on 127.0.0.1, a setting the other engine refuses taken out, such as `privileged: true`, or a restart policy WSL Containers can apply. Clear a change there to copy that setting as it is. Other findings say what to change when you create the container again.

::shot container-portability-duplicate | Duplicate with This Changed on the Aspire dashboard: its copy publishes its ports on 127.0.0.1

Podman's own inspect doesn't list a container's kernel parameters, so for a container made with `podman run --sysctl`, Quayside reads them from the command that made it. A container made through Podman's API keeps no command, so its `sysctls` row says *Not checked* on Podman.

## Inspect

The Inspect tab shows the engine's full JSON description of the container, formatted and searchable. Use it for anything the other tabs don't cover.

::shot container-inspect | Inspect output for a container

## Tabs from extensions

A [Quayside extension](/docs/extension-api) can add tabs to every container's page, after **Inspect**, each marked with a puzzle piece and named for the extension it comes from. The tab shows the extension's page, told which container it's on.
