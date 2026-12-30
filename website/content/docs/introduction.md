---
title: Introduction
share: Containers on your desktop, with the engine you already have
description: Quayside runs containers on Windows, macOS and Linux on top of WSL Containers, Docker Engine, Podman or Apple's containers, without Docker Desktop, an account or telemetry.
---

Quayside is a desktop app for running containers on Windows, with preview builds for macOS and Linux. It works with an engine you already have (WSL Containers, Docker Engine, Podman, or Apple's containers on a Mac), or with Docker Engine or Podman on another computer over SSH, and shows what's running, its logs, a shell and its files in one window. It doesn't need Docker Desktop or an account, and it sends no telemetry.

::shot containers | Quayside's Containers page with a Compose app and its five services

## Highlights

- The [Containers](/docs/containers) page shows each container's state, health, ports, CPU and memory, with Compose projects grouped together.
- Open a `compose.yaml` and [Apps](/docs/apps) draws its services, networks and start order, with live health on every node.
- [Container details](/docs/container-details) puts the logs, a shell, the file system, request traces and live charts one tab apart.
- The [Engines](/docs/engines#every-engine-at-once) page shows every engine at once, on this computer and remote, and moves apps between them after [Portability](/docs/app-details#portability) says what won't run there.
- [Sandboxes](/docs/sandboxes) run coding agents on a kernel of their own, with only the hosts and folders you allow and a flight recorder of what they did.
- Each feature says whether your engine supports it, and why not when it doesn't. [Engine compatibility](/docs/compatibility) has the full list.
- Features that change your system or run in the background, such as Windows containers, local domains and USB devices, wait in [Labs](/docs/labs) until you turn them on, and an organization can set them with [managed settings](/docs/managed-settings).

## Under the window

The window, the [Docker API endpoint](/docs/docker-api) and the [MCP server](/docs/mcp-server) all go through one core. It runs each call on the engine in use and records it in the [call log](/docs/diagnostics#call-log), with secrets masked.

::diagram architecture | Three ways in, one engine at a time, and optional telemetry out

## Getting started

1. [Install Quayside](/docs/install). On Windows the setup installs per user with no admin prompt; macOS and Linux have a DMG, an AppImage and packages.
2. [Choose an engine](/docs/engines). Quayside finds the engines you have, uses the one that's ready, and asks you to choose when several are.
3. Open [Containers](/docs/containers), or press <kbd>Ctrl</kbd> <kbd>K</kbd> to reach any action from the keyboard.

> [!NOTE]
> These docs follow the `main` branch, so a few features described here ship in the next release. [Release notes](/docs/release-notes) lists them under **Coming in the next release**.
