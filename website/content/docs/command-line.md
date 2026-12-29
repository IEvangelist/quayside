---
title: Command line
description: Check on Quayside, its engine and your containers from a terminal, and script them with JSON and exit codes.
card: settings-command-line
share: quayside status, ps and logs in any terminal, with JSON for scripts
---

`quayside` is Quayside's own command. It asks the Quayside that's running, so it works with whichever engine Quayside uses, WSL Containers and Apple's containers included, and it starts Quayside when it isn't running. Every command takes `--json` and ends with an exit code a script can check.

```text
> quayside status
● Quayside 0.12.0 is running.
● WSL Containers answers: 3 of 3 containers running.
MCP server off · Docker API on
```

::shot settings-command-line | Settings > Command line, with quayside on the PATH and the line that sets up Tab completion in PowerShell

## Put it on your PATH

The setup.exe adds `%LOCALAPPDATA%\Quayside\bin` to your user `PATH`, so a terminal you open after installing finds `quayside`. Uninstalling takes that entry out and leaves the rest of your `PATH` as it was. If you remove it in Settings, updates leave it off.

**Settings** > **Command line** shows what a new terminal runs when you type `quayside`, and adds it where an installer didn't:

| Installed with | Getting `quayside` |
|---|---|
| setup.exe | It's on your `PATH` after installing |
| MSI | **Add to PATH** adds `C:\Program Files\Quayside\bin` to your user `PATH` |
| macOS | **Add to PATH** adds a link at `/usr/local/bin/quayside`. macOS asks for your password when that folder needs it |
| `.deb` or `.rpm` | The package installs `/usr/bin/quayside` |
| AppImage | **Add to PATH** adds a link at `~/.local/bin/quayside` to the AppImage |
| Flatpak | Run it through Flatpak: `flatpak run io.github.ievangelist.Quayside status` |

::shot settings-command-line-mac | On a Mac, Add to PATH asks before it adds the link

Open a new terminal afterwards: one that was already open keeps its old `PATH`. When the row says another `quayside` comes first, a new terminal runs that one instead. Remove it, or put its folder after Quayside's.

## Commands

| Command | What it does |
|---|---|
| `quayside status` | Whether Quayside is running and its engine answers, with the MCP server and Docker API. It never starts Quayside |
| `quayside engines` | The engines on this computer, each with its state and version, and the one in use. A [remote engine](/docs/engines#remote-engines) in use gets a row of its own, with its host |
| `quayside engine use <engine>` | Switches Quayside to `wslc`, `docker`, `podman` or `apple` on this computer, or to a [remote engine](/docs/engines#remote-engines) by its name or ID, as the engine switcher does |
| `quayside engine rest` | Stops the engine in use while no container runs on it, as **Rest Now** in **Settings** > **Resource saver** does, and says how much memory that freed. `quayside engine wake` starts it again. Both need [Resource saver](/docs/engines#resource-saver) on in [Labs](/docs/labs); other commands that need a resting engine wake it first |
| `quayside ps` | The running containers, with their image, status and ports. `-a` adds stopped ones, `-q` prints only IDs |
| `quayside images updates [<image>]` | Whether a newer image is published under each tagged image's tag, as **Check for Updates** on the [Images](/docs/images#check-for-updates) page finds it, with the containers on each. Given an image, the digest you have, the one its tag names now, and until when an update you took can be rolled back. Answers less than 6 hours old are reused; `--refresh` asks the registries again |
| `quayside ports [<port>]` | Every published port with what answers there, where it goes and the program holding it, as the [Ports](/docs/ports) page shows them. Given a port, what publishes it, what listens on it and whether Windows reserved it |
| `quayside domains` | The names that open containers, such as `web.shop.localhost`, each with the container and port it opens and its address, as **Settings** > **Local domains** lists them. It's a [Labs](/docs/labs) feature: while [local domains](/docs/local-domains) are off, the command exits with code 6 and says how to turn them on |
| `quayside templates` | Lists the [templates](/docs/templates) and what you've launched. `launch <template>` says what it creates, asks, then launches it and prints how to connect, with the passwords masked |
| `quayside init [<path>]` | Drafts a Dockerfile, a `.dockerignore` and a `compose.yaml` for a project folder, as [Containerize a folder](/docs/containerize) does, and writes them once you agree. `--overwrite` replaces files that differ after showing how, and `--dry-run` prints the drafts instead. It works without Quayside running |
| `quayside cluster` | Where [Quayside's cluster](/docs/kubernetes#quaysides-cluster) runs, its state, its k3s version and how kubectl reaches it. `setup`, `start`, `stop`, `upgrade [<version>]`, `reset` and `remove` do what **Settings** > **Kubernetes** does with it, `load <image>` copies an image from the engine into it, and `versions` lists the k3s versions it can run, without Quayside running |
| `quayside convert [<app>]` | What changes when an app's compose file becomes Kubernetes objects, as [Preview for Kubernetes](/docs/compose-to-kubernetes#from-a-terminal) says it. `--out <folder>` saves them as a Kustomize folder, and `--deploy --context <context>` shows what the cluster's dry run says changes, asks, then deploys. It converts without Quayside running |
| `quayside logs <container>` | A container's last 1000 lines. `-f` follows new ones, `-n <n>` starts that many from the end (at most 10000), `-t` adds when each was written |
| `quayside timeline <name>` | What changed on an app or a container and who did it, newest first, as its **Timeline** tab shows. `-n <n>` shows that many (50 unless you say), and `--app` reads the name as an app's when a container has it too. It's a [Labs](/docs/labs) feature: while it's off, the command exits with code 6 and says how to turn it on |
| `quayside models` | The [models](/docs/local-models) on the model servers that answer on this computer, with each one's size, context, GPU lamp and whether it's loaded, and a warning for a server open to your network. `--all` adds the servers that don't answer, and `--json` prints everything. Like `timeline`, it's a [Labs](/docs/labs) feature |
| `quayside tests` | The [test sessions](/docs/testcontainers) Testcontainers ran through Quayside, newest first, with how each ended. `release <session>` lets a run that Keep Containers holds go on, named by its folder or the start of its ID, and `--all` releases every one. Keep Containers is a Labs feature: while it's off, `release` exits with code 6 |
| `quayside volumes` | Each volume with how many [save points](/docs/volumes#save-points) it has and why the newest was taken. `list <volume>` lists one volume's save points, `save-point <volume>` takes one, `back-up <volume>` writes a [backup](/docs/volumes#backups) to a folder or a registry, and `restore <volume>` puts back a save point or a backup. [Volumes](/docs/volumes#from-a-terminal) has the options |
| `quayside storage` | On Windows, each [WSL disk](/docs/storage#wsl-disks) with what it takes on the drive, what's used inside and about how much compacting frees, then the memory WSL's VMs hold |
| `quayside check [<app>]` | How an app runs on each engine, as its [Portability tab](/docs/app-details#portability) shows. Give an app's name, its compose file or the folder it's in; the folder you're in unless you say. A file or folder is checked without Quayside running, so it fits a CI job. `--engine <engine>` lists what to change on that engine and exits with 1 when something stops the app there |
| `quayside pods [<pod>]` | [Podman](/docs/podman)'s pods, each with its status, containers and ports. Given a pod, its containers and the namespaces they share. Other engines have no pods and say why |
| `quayside energy` | About how many watts each engine's processes and the active engine's busiest containers use, as [energy estimates](/docs/container-details#energy) work them out, and which engines keep a CPU busy with no container running. `--json` adds where the figures come from. It's a [Labs](/docs/labs) feature: while it's off, the command exits with code 6 and says how to turn it on |
| `quayside machines` | The [Linux machines](/docs/machines) on this computer, each with its kind, state, disk and snapshots. `start <machine>` and `stop <machine>` start or stop one, waking one Resource saver rested, and `snapshot <machine>` takes a snapshot, with `--note <text>`, and `--stop` to stop it while it copies. Making, restoring and deleting machines stay on the Machines page. It's a Labs feature: while it's off, the command exits with code 6 and says how to turn it on |
| `quayside open [<page>]` | Shows Quayside's window, on a page such as `containers`, a Settings section such as `settings/updates`, one item such as `containers/web`, or a `quayside://` link |
| `quayside diagnose` | Quayside's checks of its engine, the network and this computer. `--bundle <path>` also saves the zip a bug report asks for |
| `quayside reset <engine>` | Restarts an engine's system, as **Reset** in **Settings** > **Engines** does. `--everything` deletes its containers, images, volumes, networks and build cache first |
| `quayside sandbox` | Lists [sandboxes](/docs/sandboxes). `presets` lists the agent presets and `new <name>` makes a sandbox, from one or not. `start`, `stop` and `exec` work on one by name, `expose <name> <port>` opens one of its ports on 127.0.0.1, and `record <name>` prints its [flight record](/docs/sandboxes#flight-recorder). [Sandboxes](/docs/sandboxes#from-a-terminal) has the options |
| `quayside update check` | Whether a newer Quayside is out. `--channel preview` checks preview builds |
| `quayside features` | Lists [Labs](/docs/labs) features. `on <feature>` and `off <feature>` turn one on or off |
| `quayside policy check <image>` | Whether your organization's [allowed registries](/docs/managed-settings#allowed-registries) let Quayside pull an image on the engine in use, and why not. It exits with code 7 when they don't. `policy templates <folder>` writes the [templates for IT](/docs/managed-settings#templates-for-it) there, without Quayside running |
| `quayside bundle` | [Offline bundles](/docs/offline). `show <file>` lists what one holds without Quayside running, `create <file>` makes one (`--include` chooses the parts, such as `cosign,helpers`), and `install <file>` checks every file, then installs it |
| `quayside completions <shell>` | Prints the script that sets up Tab completion |
| `quayside version` | This command's version and the version of the Quayside that's running |

`quayside help <command>` shows a command's options and examples, and a mistyped command gets the nearest one back: `quayside stauts` asks if you meant `quayside status`. On its own, `quayside` opens Quayside's window.

```text
> quayside ps
NAME                       IMAGE                                              STATE      STATUS       PORTS
quayside-aspire-dashboard  mcr.microsoft.com/aspire/nightly/dashboard:latest  ● running  Up 26 hours  127.0.0.1:18888->18888/tcp, 127.0.0.1:18890->18890/tcp
shop-cache-1               redis:8-alpine                                     ● running  Up 26 hours  127.0.0.1:16379->6379/tcp
shop-web-1                 nginx:1.29-alpine                                  ● running  Up 26 hours  127.0.0.1:18080->80/tcp
```

A container can be named by its name, its ID or the start of its ID. A word that's only part of a name, such as `web`, gets the containers it's part of suggested, such as `shop-web-1`. In a terminal, a table fits its width and states have lamps; piped into another program, the lamps go and only the words stay. Set `NO_COLOR` to turn color off.

### Commands that ask first

`quayside reset` says what it's about to do and waits for `y`. With `--everything`, it first counts what goes, such as 12 containers, 31 images (9.4 GB) and the build cache. `quayside volumes restore` names the save point or backup it puts back and the containers that stop while it copies. `quayside sandbox start` lists what a sandbox can reach before you approve it the first time, `quayside templates launch` says what it creates and asks you to accept a template's licenses, and `quayside features on` says what a feature changes before turning it on. `quayside init` names the files it's about to write, with how each one it replaces changes. `quayside cluster setup` lists the downloads, containers, volumes and ports it makes, and `quayside cluster upgrade`, `reset` and `remove` say what happens to the cluster's workloads and data. `quayside convert --out` names the files it would replace, and `--deploy` prints what changes in the cluster, object by object, before it asks.

Add `--yes` (`-y`) to go ahead without being asked, and `--accept-license` to accept a template's licenses. When there's no terminal to ask in, as in a script, these commands do nothing without them and exit with code 2. A feature your organization manages stays as its policy sets it.

### Run a command in a sandbox

```sh
quayside sandbox exec untrusted-pr -- npm test
```

The output arrives as it's written, with the command's standard error on standard error, and `quayside` exits with the command's own exit code. `-w <path>` runs it in a folder inside the sandbox.

### Check images for updates

```text
> quayside images updates
IMAGE               STATUS              USED BY     NOTES
postgres:17-alpine  i update available  shop-db-1   published 2026-12-20
nginx:1.29-alpine   ✓ up to date        shop-web-1
shop-api:latest     ○ built here        shop-api-1
1 image has an update.
An image's page in Quayside shows what its update changes and takes it: quayside open images/postgres:17-alpine
```

The check reads each tag's manifest and downloads no layers. Taking an update stays in Quayside's window, where the image's [Updates tab](/docs/image-details#updates) shows what it changes and who signed it first. With `--json`, each image has the fields the MCP tool `check_image_updates` gives: its `status` (`updateAvailable`, `upToDate`, `local`, `needsSignIn`, `notFound` or `error`), its `current` and `latest` digests, `published` and `reason`. It also lists the `containers` on the image and, for 7 days after you take an update, `rollBackUntil`:

```sh
quayside images updates --json | jq -r '.images[] | select(.status == "updateAvailable") | .image'
```

## Scripts and JSON

Every command takes `--json`. A list prints one JSON array, and in a terminal the JSON is indented. `quayside logs` prints one object per line, with `stream`, `timestamp` and `text`, plus `level`, `message` and `fields` when Quayside can read them from the line, as the Logs tab does. An error goes to standard error as JSON too:

```json
{"error":{"code":"notFound","message":"There's no container named web.","hint":"Run quayside ps --all to see every container."}}
```

`quayside status --json` answers whether Quayside is running or not, so a script can wait for it:

```json
{"running":true,"version":"0.12.0","pid":37224,"engine":{"kind":"wslc","name":"WSL Containers","answering":true,"containers":{"running":3,"total":3}},"mcp":{"enabled":false,"listening":false,"agents":0},"dockerApi":{"enabled":true}}
```

In PowerShell, `quayside ps --json | ConvertFrom-Json` gives you objects to filter. With `jq`:

```sh
quayside ps --all --json | jq -r '.[] | select(.state == "exited") | .name'
```

### Exit codes

| Code | Meaning |
|---|---|
| 0 | It worked |
| 1 | It failed, a check in `quayside diagnose` failed, `quayside images updates` couldn't check the image it was given, or `quayside check --engine` found a blocker |
| 2 | The command line was wrong: an unknown command or option, a missing argument, or a question with no terminal to ask in and no `--yes` |
| 3 | Quayside isn't running: from `quayside status`, or any command with `--no-launch` |
| 4 | No engine is chosen, or the engine isn't ready or doesn't answer |
| 5 | There's no container, image, volume, sandbox, test session, engine or page by that name, or Quayside's cluster isn't set up |
| 6 | The engine or this OS can't do it, or the Labs feature is off |
| 7 | You answered no, or your organization's policy doesn't allow it |
| 130 | It was cancelled before it finished |

`quayside sandbox exec` exits with the command's exit code instead. <kbd>Ctrl</kbd> <kbd>C</kbd> stops `quayside` as it stops any program, and your shell reports that its own way, such as 130 in bash.

## Tab completion

Tab completes commands, options and engine names, and while Quayside runs, the names of your containers, images, volumes, sandboxes and Labs features, and the k3s versions Quayside's cluster can run. Add the line for your shell to its profile, then open a new terminal:

| Shell | Line | Where |
|---|---|---|
| PowerShell | `quayside completions powershell \| Out-String \| Invoke-Expression` | `$PROFILE` |
| bash | `eval "$(quayside completions bash)"` | `~/.bashrc` |
| zsh | `eval "$(quayside completions zsh)"` | `~/.zshrc`, after `compinit` |
| fish | `quayside completions fish \| source` | `~/.config/fish/config.fish` |

**Settings** > **Command line** shows the line for the shell your OS starts with, and a button to copy it.

## Starting Quayside from a terminal

`quayside status` says Quayside isn't running and exits with code 3. Commands that need Quayside start it first, without its window, print "Starting Quayside…" on standard error and carry on once it answers. Closing the terminal leaves Quayside running. Add `--no-launch` to fail with code 3 instead.

## The connection to Quayside

`quayside` reaches the running app the way the [MCP server](/docs/mcp-server) does, through a channel only your account can open: a named pipe on Windows, or a socket in a private folder on macOS and Linux. Nothing listens on the network. Before it sends anything, `quayside` checks that the channel belongs to Quayside running as you, and on Windows not to a sandboxed program running as you that made a pipe by the same name. Each command that needs Quayside is one request, and the app answers it with the same code its window runs. Stopping a command with <kbd>Ctrl</kbd> <kbd>C</kbd> cancels what it asked for, such as following a container's logs or a command in a sandbox.

Each request shows in **Diagnostics** > **Calls** as `CLI · <method>`, with the calls it made to the engine nested under it.

## Troubleshooting

### quayside isn't recognized as a command

Open a new terminal: one that was open before installing still has the old `PATH`. If a new one doesn't find it either, check **Settings** > **Command line**, and choose **Add to PATH** if it offers it.

### Another quayside comes first

**Settings** > **Command line** names the program a new terminal runs instead. Remove it, or move its folder after Quayside's on your `PATH`.

### The Quayside that's running doesn't have a command yet

The `quayside` on your `PATH` is newer than the Quayside that's running, which happens while an update waits for a restart. Restart Quayside to finish the update, then run the command again. `quayside version` shows both versions.

### Terminate batch job (Y/N)?

On Windows, `quayside` runs through a small batch file, and Command Prompt asks this when you press <kbd>Ctrl</kbd> <kbd>C</kbd>. The command has already stopped; answer either way.
