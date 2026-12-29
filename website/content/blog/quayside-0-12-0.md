---
title: Quayside 0.12.0, the biggest release yet
description: Quayside 0.12.0 is the largest Quayside release so far, built from a competitive analysis of Docker Desktop, Podman Desktop, Rancher Desktop and OrbStack. Remote engines over SSH, sandboxes for coding agents, image updates you can verify and roll back, Kubernetes on every OS and a dozen new Labs features.
share: The biggest Quayside release yet
date: 2026-12-29
author: David Pine
tags: Release, Engines, Sandboxes, Kubernetes, Labs
cover: engine-switcher
---

Quayside 0.12.0 is the largest Quayside release so far: 320 commits since 0.11.2, more than 40 new features in the [release notes](https://ievangelist.github.io/quayside/docs/release-notes) and 19 new pages in the docs. Quayside now runs engines on other computers, gives coding agents a sandbox with a flight recorder, checks image updates before you take them and runs Kubernetes on Windows, macOS and Linux.

Most of it started in one research session. On December 27 I asked GitHub Copilot to compare Quayside with Docker Desktop 4.103, Podman Desktop 1.31, Rancher Desktop 1.25 and OrbStack 2.3.2, feature by feature, and to find what they do that Quayside doesn't and what none of them do yet. I turned its report into a backlog, with a spec for each item covering the evidence, the design, tests, a performance budget and docs. The [strategic backlog](https://github.com/IEvangelist/quayside/blob/main/docs/backlog.md#strategic-backlog) is in the repo.

This release is a partial sweep of that backlog. Some items are still planned: an MCP gateway that runs other MCP servers under Quayside's approvals, every string through the translation catalog, an accessibility conformance report and a final pass over the docs. The competitor details come from the research as of December 27; I didn't test the other tools by hand.

## Engines on other computers

Docker Engine or Podman on another computer, such as a Linux build server, can be the engine now. **Add Remote Engine…** takes a host from your SSH config, tests each step of the connection, and trusts a host only after you've compared its key's fingerprint. See [Remote engines](https://ievangelist.github.io/quayside/docs/engines#remote-engines).

**Forward to This Computer** brings a remote engine's published ports to `localhost` here, and **Forward This App's Ports** keeps a whole app's ports forwarded. The new [Ports](https://ievangelist.github.io/quayside/docs/ports) page lists every published port on your computer, with [a remote engine's ports](https://ievangelist.github.io/quayside/docs/ports#a-remote-engines-ports) beside the rest.

The Engines page shows [every engine at once](https://ievangelist.github.io/quayside/docs/engines#every-engine-at-once), on this computer and remote, with what runs on each and what it uses. **Find on every engine** searches all of them for an image or a container, and **Move Here** brings one over to the engine in use.

## Sandboxes for coding agents

The report's biggest opening was sandboxes for coding agents that need no account: Docker's need a Docker sign-in, and [docker/desktop-feedback#466](https://github.com/docker/desktop-feedback/issues/466) and [orbstack/orbstack#2295](https://github.com/orbstack/orbstack/issues/2295) ask for them. **New Sandbox** now starts from presets for Claude Code, Codex CLI, GitHub Copilot CLI, OpenCode, Gemini CLI and Aider, and the **Flight Recorder** tab shows commands, tool calls, network requests and changed files over time. When an agent tries a host that isn't on its list, Quayside asks you while the sandbox keeps running. See [Sandboxes](https://ievangelist.github.io/quayside/docs/sandboxes).

With [microVM sandboxes](https://ievangelist.github.io/quayside/docs/sandboxes#microvms-on-windows) on in Labs, a sandbox on Windows runs in a small virtual machine of its own and boots in a second or two, so WSL Containers and Docker Desktop get sandboxes too.

## Image updates you can check first

[Check for Updates](https://ievangelist.github.io/quayside/docs/images#check-for-updates) asks each image's registry which image its tag names now, without downloading anything. An image's [Updates](https://ievangelist.github.io/quayside/docs/image-details#updates) tab compares the two: the packages that change, the vulnerabilities fixed and added, and the settings that differ. **Trust** checks who signed the newer image with cosign, and **Roll Back** puts the old image and its containers back for seven days after an update.

## Kubernetes on every OS

Quayside's cluster runs on macOS and Linux now, on Docker Engine or Podman with k3d, and you choose its k3s version. [Helm](https://ievangelist.github.io/quayside/docs/kubernetes#helm) releases upgrade, roll back and install with a diff from a dry run before anything changes. [Compose to Kubernetes](https://ievangelist.github.io/quayside/docs/compose-to-kubernetes) turns a Compose app into Kubernetes objects and lists each Compose feature whose meaning changes on the way. See [Kubernetes](https://ievangelist.github.io/quayside/docs/kubernetes).

## Parity with the other tools

The report also listed what stops people moving to Quayside, and this release covers much of that list:

- [Network settings](https://ievangelist.github.io/quayside/docs/network-settings): proxies and certificates that reach engines and containers, plus registry mirrors.
- [GPUs](https://ievangelist.github.io/quayside/docs/gpus) for containers, with a check that proves it.
- A [debug shell](https://ievangelist.github.io/quayside/docs/container-details#debug-shells) for images without one.
- [Docker inside your WSL distros](https://ievangelist.github.io/quayside/docs/wsl-integration), pointed at the engine you picked in Quayside.
- [Templates](https://ievangelist.github.io/quayside/docs/templates) for the services an app talks to, and [Containerize a Folder](https://ievangelist.github.io/quayside/docs/containerize) for the app itself.
- [Bake](https://ievangelist.github.io/quayside/docs/builds#bake) and BuildKit [builders](https://ievangelist.github.io/quayside/docs/builds#builders).
- [Podman](https://ievangelist.github.io/quayside/docs/podman) pods, Kubernetes YAML, Quadlet units and secrets.
- [Dev containers](https://ievangelist.github.io/quayside/docs/dev-containers) as apps, beside Compose and Kubernetes.
- [Test sessions](https://ievangelist.github.io/quayside/docs/testcontainers) for every Testcontainers run.
- [Save points and backups](https://ievangelist.github.io/quayside/docs/volumes#save-points) for volumes.
- [Network Doctor](https://ievangelist.github.io/quayside/docs/diagnostics#network-doctor) and [WSL disks](https://ievangelist.github.io/quayside/docs/storage#wsl-disks) and memory.
- [Portability](https://ievangelist.github.io/quayside/docs/app-details#portability) checks before you switch engines.
- The [`quayside` command line](https://ievangelist.github.io/quayside/docs/command-line).

Organizations get [managed settings](https://ievangelist.github.io/quayside/docs/managed-settings), a registry allowlist, signed-image checks and [offline bundles](https://ievangelist.github.io/quayside/docs/offline).

## In Labs

[Labs](https://ievangelist.github.io/quayside/docs/labs) features change your system, open a listener or run in the background, so each one is off until you turn it on in **Settings** > **Labs**. New in 0.12.0:

- [Local domains with HTTPS](https://ievangelist.github.io/quayside/docs/local-domains), such as `web.shop.localhost`.
- [Resource saver](https://ievangelist.github.io/quayside/docs/engines#resource-saver), which rests an idle engine.
- [USB devices](https://ievangelist.github.io/quayside/docs/usb-devices) for containers.
- [Linux machines](https://ievangelist.github.io/quayside/docs/machines) and their snapshots.
- [Local models](https://ievangelist.github.io/quayside/docs/local-models) from Ollama, Docker Model Runner, LM Studio and others.
- [Parallel stacks](https://ievangelist.github.io/quayside/docs/apps#parallel-stacks), one per git worktree.
- Quayside's own [extensions](https://ievangelist.github.io/quayside/docs/extension-api).
- Windows containers beside your Linux engine, energy estimates, a change timeline and preview languages.

The [release notes](https://ievangelist.github.io/quayside/docs/release-notes) list everything in 0.12.0.
