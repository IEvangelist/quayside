---
title: Labs
description: Features that change your system, need administrator rights, open a listener or run in the background stay off until you turn them on in Settings > Labs.
share: Features you turn on yourself
---

Some features change your system, need administrator rights, open a listener or run in the background. Quayside ships each one off, in **Settings** > **Labs**, and turns it on only when you do. Every feature says what it changes before it changes anything.

::shot settings-labs | Labs, with each feature's PREVIEW chip, what it does, What changes, its docs and its switch

## Turn a feature on

Open **Settings** > **Labs**, or type "Turn On" and the feature's name in the [command palette](/docs/command-palette). Each feature shows its name with a **PREVIEW** chip, a sentence on what it does, and **What changes**, which lists each change with an icon, such as "Listens on 127.0.0.1 and ::1, ports 80 and 443" or "Asks for administrator rights once". **Docs** opens its own page on this site.

::shot settings-labs-confirm | Turning on the change timeline the first time: what it changes, with Cancel and Turn On

The first time you turn a feature on, a card under it repeats what changes, with **Cancel** and **Turn On**. **Cancel** has focus, so <kbd>Enter</kbd> and <kbd>Esc</kbd> both leave the feature off. After that first time, the switch turns it on and off without asking, and so does the palette.

A feature that needs a restart says "Restart Quayside to finish turning it on" until you do, and keeps working the way it did when Quayside started.

## Turn a feature off

Turning a feature off stops it at once. A feature that records something, such as the change timeline, keeps what it recorded and asks whether to delete it, with **Keep It** focused and **Delete Recorded Changes**. Turning it off from the palette offers **Review What It Kept**, which opens the same card.

::shot settings-labs-kept | The change timeline just turned off: how much it still keeps, with Keep It and Delete Recorded Changes

## A switch that won't move

| The row says | Because |
|---|---|
| Set by your organization | Your organization's [managed settings](/docs/managed-settings) turn the feature on or off. Hover the lock to see where |
| Turned on by QUAYSIDE_FEATURES | Quayside started with the `QUAYSIDE_FEATURES` variable, which holds the feature on |
| Windows only, or another reason | The feature can't run on this computer, and the row says why |

An organization can also hide a feature. Labs then says how many it hides.

## Agents

A feature's [MCP server](/docs/mcp-server) tools are listed only while it's on. An agent that calls one while it's off is told the feature is off and that you can turn it on in Labs, and nothing runs. `get_engines` lists the Labs features that are on.

## QUAYSIDE_FEATURES

Test and CI runs can start Quayside with features on, without touching Settings:

| Value | Turns on |
|---|---|
| `all` | Every feature in Labs |
| `<id>,<id>` | The features you name, by the id on each one's page |

The variable never overrides managed settings. While it's set, Labs names the features it holds on, and [Diagnostics](/docs/diagnostics) shows it under **Labs**, with any name it doesn't recognize.

## Features in Labs

| Feature | Id | What it does |
|---|---|---|
| [Change timeline](/docs/app-details#timeline) | `change-timeline` | Records engine events and Quayside's own actions, so the Timeline tab of each app and container shows what changed, when and who did it. Keeps up to 5 MB per app or container in Quayside's data folder, for 30 days |
| [Log alert rules](/docs/container-details#alert-rules) | `log-alerts` | Checks the logs of the containers your rules name and notifies you when a rule fires. Follows those logs in the background while they run, watches the pods of a Kubernetes app with a rule through kubectl, and calls a rule's webhook over HTTPS when it has one. Off, nothing follows and the rules stay saved |
| [Resource saver](/docs/engines#resource-saver) | `resource-saver` | Stops the engine in use after it sits idle, 10 minutes unless you choose another time, and starts it again when Quayside, a Docker client, an agent or the command line needs it |
| [Energy estimates](/docs/container-details#energy) | `energy` | Estimates the power engines and containers use from their CPU time and a model of this computer's processor, on each container's Stats tab. On battery, reads the engines' processes every 10 seconds to note one that keeps a CPU busy with no container running. Off, nothing reads |
| [Organization reporting](/docs/managed-settings#organization-reporting) | `org-reporting` | Sends Quayside's version, engines, counts and vulnerability totals to the collector your organization's policy names, on the schedule it sets. Needs a collector in the policy; **Settings** > **Organization** shows each report it sent |
| [Local models](/docs/local-models) | `local-models` | Lists the model servers on this computer and their models, asking each on 127.0.0.1 only while the Models page or AI setup is open. Pulls the models you choose and the ones a compose file declares, and runs Ollama in a container for apps with models where Docker Model Runner isn't running. Off, nothing asks the servers, and apps start without their models |
| [Parallel stacks](/docs/apps#parallel-stacks) | `parallel-stacks` | Runs a compose file in a linked git worktree as a stack of its own, named after its branch, with its own host ports on 127.0.0.1, networks and volumes, so branches run side by side. Off, a worktree's file runs as written, and stacks you have keep their names and ports until you remove them |
| [Keep test containers and stable ports](/docs/testcontainers#keep-containers) | `testcontainers-control` | Holds back removals from Testcontainers runs until you release them, so their containers stay to look inside, and listens on the `127.0.0.1` ports you pick for test containers. Off, every held removal goes on to the engine and the ports close |
| [Local domains and HTTPS](/docs/local-domains) | `local-domains` | Opens each container that publishes a web port at a name such as `web.shop.localhost`, over HTTPS. Listens on 127.0.0.1 and ::1, ports 80 and 443, keeps a certificate authority's key in the credential store, and adds it to your trusted roots once you choose **Trust**. Off, nothing listens, and the certificate authority stays until you remove it |
| [Linux machines](/docs/machines) | `linux-machines` | Lists the WSL distros, Lima instances, Apple container machines and Podman machines on this computer on a **Machines** page, makes new ones from root file systems pinned to their SHA-256, and keeps snapshots in Quayside's data folder. Off, nothing lists or changes them, and machines and snapshots stay as they are |
| [USB devices](/docs/usb-devices) | `usb-devices` | Gives containers this computer's USB and serial devices: on Windows through usbipd-win and WSL, which it can install, and on Linux as they are. Adds the **Devices** page and the Run dialog's **Devices** field. Sharing a device asks for administrator rights once. Windows and Linux only |
| [Windows containers](/docs/engines#windows-containers) | `windows-containers` | Runs Windows containers beside your Linux engine, with Docker's Windows engine as a service of Quayside's own. Setting it up downloads the engine, about 52 MB, and asks for administrator rights once, to turn on Windows' Containers feature and install the service. Windows only |
| [Quayside extensions](/docs/extension-api) | `quayside-extensions` | Runs extensions built for Quayside, each with only the permissions you allow, and installs your own from a folder in dev mode. Serves their pages on 127.0.0.1 and [::1] once one opens, and pulls the extension images you install. Off, no extension runs and agents can't reach their tools; what's installed stays |
| [microVM sandboxes](/docs/sandboxes#microvms-on-windows) | `microvm-sandboxes` | On x64 Windows, runs a sandbox in a small VM of its own on Windows Hypervisor Platform, with no container engine. Downloads a pinned runtime of about 69 MB from GitHub when you ask, and asks for administrator rights only to turn on Windows Hypervisor Platform. Off, no microVM starts and agents can't use them; a running one keeps running until you stop it, and each keeps its disk |
| [MCP gateway](/docs/mcp-gateway) | `mcp-gateway` | Runs MCP servers from the MCP Registry in sandboxes, or connects to remote ones, and offers their tools to agents connected with `quayside mcp --gateway`, each tool off, asking first or allowed. A server starts on its first call and stops after it sits idle. Off, no server runs, agents see none of their tools, and the servers you added stay saved |
| [Preview languages](/docs/settings#language) | `preview-languages` | Lists machine-translated languages under **Appearance** before native speakers have checked them: Deutsch, Español, Français, 日本語, Português (Brasil) and 中文（简体）, with a pseudo-locale that shows where longer text gets cut off. Off, the window is in English and keeps your choice for when you turn it on again |
