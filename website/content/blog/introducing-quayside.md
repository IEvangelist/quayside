---
title: Introducing Quayside, a desktop app for containers without Docker Desktop
description: Why I built a free desktop app that runs your containers on WSL Containers, Docker Engine, Podman or Apple's containers, and a tour of what it does.
share: Your containers, without Docker Desktop
date: 2026-12-21
author: David Pine
tags: Containers, WSL, Podman, Docker, Aspire
cover: containers
---

I wanted one free app that does everything I used Docker Desktop for and runs on whatever container engine is already on the machine. Quayside is that app.

Docker Desktop needs a paid subscription for professional use at larger companies, and that's one reason some teams look at other engines: WSL Containers on Windows, Podman, Docker Engine on its own, or Apple's `container` on a Mac. Each of them runs containers well. Podman has its own desktop app in Podman Desktop, while WSL Containers, Docker Engine on its own and Apple's `container` are driven from the command line. Switch engines and you also switch tools.

Quayside gives you one window over all of them, on Windows, macOS and Linux, so what's running, its logs, a shell and the inside of an image look the same whichever engine you picked. This post is a tour of what it does, with plenty of screenshots.

## A desktop app on the engine you already have

Quayside is a free, open source (MIT) desktop app for containers. It runs on top of an engine you already have: it finds the engines on your machine, tells you which ones are ready and uses the one you pick. You don't create an account, and it sends no telemetry.

Windows is the main platform today, with preview builds for macOS and Linux. On a Mac with Apple silicon, Quayside also runs Apple's containers.

The first time you open it, the welcome screen shows a card for each engine with its state and the next step for it, whether that's **Use**, **Start**, **Set Up** or **Get** when the engine isn't installed yet.

::shot welcome | The first run: a card for each engine, with whether it's ready to use

From then on, the engine switcher at the top of the sidebar is one click away. Each engine keeps its own containers, images and volumes, and every page follows the engine you switch to.

::shot engine-switcher | WSL Containers in use, Docker Engine ready to switch to and Podman waiting to start

## On a Mac, Apple's containers too

On a Mac with Apple silicon, Quayside adds Apple's `container` to the list next to Docker Engine and Podman. Apple's engine boots each Linux container in its own lightweight VM and has no Docker daemon, so Quayside answers the Docker API for it and turns each request into `container` commands. The screens you'd use on Windows are the same on the Mac: the container list, logs, a terminal, the file browser, image layers and request traces, with ⌘ in place of Ctrl.

::shot welcome-mac | The first run on a Mac, with Apple's containers ready beside Docker Engine and Podman

::shot engine-switcher-mac | Apple's containers in use, and Docker Engine one click away
Engines aren't identical, and I didn't want Quayside to pretend they are. WSL Containers can't pause a container, for example, because `wslc` has no pause command. Rather than give you a button that fails, Quayside turns Pause off on WSL Containers and tells you why. The [engine compatibility](/docs/compatibility) page tracks every workflow on every engine, and the ones marked Verified have run against a real engine in a live test suite.

::shot compatibility | Engine compatibility, with the verified workflows counted for each engine

## Leaving Docker Desktop behind

Switching tools is easier when your stuff comes with you. **Move to Another Engine** brings apps, containers, volumes and images from one engine to another. Start Docker Desktop one last time, choose it as the source, choose WSL Containers, Podman or Apple's containers as the target and tick what to bring. Quayside copies the images and the data in each volume, starts your Compose apps on the target and recreates standalone containers with their ports, environment, mounts and limits. Nothing is deleted from Docker Desktop, so if you change your mind, start it there again.

Your tools come along too. Quayside serves the Docker Engine API on a named pipe, so the `docker` CLI, Docker Compose, Testcontainers and VS Code's container tools all talk to whichever engine is selected. That includes WSL Containers and Apple's containers, which have no Docker API of their own. No `docker` CLI on your machine? Quayside downloads the CLI, Compose and Buildx for you and checks each one against a pinned checksum.

::shot settings-docker-api | Settings > Docker API, with both pipes listening and the docker CLI a click away

## Everything about a container, one tab apart

The Containers page groups Compose projects together and shows health, published ports and live CPU and memory for each container. Open one and its logs, a shell, its files, its network and its stats are each a tab.

The log viewer is the part I use most. It merges stdout and stderr, parses JSON and logfmt lines, keeps ANSI colors and folds each stack trace into the entry that logged it. Filtering structured logs by level, or by any field in them, beats piping `docker logs` through `grep` every time.

::shot container-logs | Structured logs from a Node.js API, with level filters and an error expanded to show its stack

When a request from one container to another fails, **Trace a Request** walks the path for you. It looks up the name, checks for a shared network, looks for a listener, connects and reads the HTTP response, then tells you in one sentence what's wrong.

::shot network-trace | Tracing a request from web to api, one step at a time

## Compose files, drawn

Open a `compose.yaml` and Quayside draws it: every service, the networks they share and the order they start in, with live health on each node. You can bring the whole app up or down from there, sync code changes into running containers with Watch, and export the graph as PNG, SVG or Mermaid for your README.

::shot app-graph | A Compose app as a graph, with what each service waits for, its ports, volumes and networks

## Inside your images

The Layers tab lists every build step beside the files it added, changed or removed. It works on remote tags too, downloading only the layers you open, which is handy when you want to know what's in an image before you pull it.

::shot image-layers | Each layer of an image next to the files it added

Vulnerability scans stay on your machine. Quayside downloads Trivy or Grype, runs it locally and groups each image's findings by severity, marking the ones that have a fix.

::shot security | Scan results for every image, by severity, with the fixable ones counted

## Aspire apps, from AppHost to Compose

I work on [Aspire](https://aspire.dev), so this one is close to home. Quayside's **Deploy** page takes an Aspire AppHost, runs `aspire publish` and opens the Compose file Aspire writes as an app in Quayside. Start it on your own engine, WSL Containers included, and you're looking at exactly what will ship before you hand off to `aspire deploy`. If the Aspire CLI isn't installed, the page shows the command to get it.

::shot deploy | The Deploy page, from installing the Aspire CLI to publishing an AppHost

## Ask why, and let your agent look

When a container exits, a build fails or a scan finds a serious vulnerability, an **Explain** button sits next to the problem. Pick GitHub Copilot, an OpenAI-compatible endpoint or a model running on your PC, and Quayside shows you exactly what it will send before anything leaves your machine.

::shot ai-answer | GitHub Copilot explaining a vulnerability in plain words, and the command that fixes it

Turn on the MCP server and the agent you already use can read your containers as well. Anything that changes something, like restarting a container, first asks you in a Quayside dialog that names the agent and what it wants to do.

::shot mcp-confirm | An agent in VS Code wants to restart a container, and Quayside asks you first

## Give it a spin

Quayside is free, MIT licensed and [on GitHub](https://github.com/IEvangelist/quayside). [Install it](/docs/install), pick an engine and point your `docker` CLI at it. If your engine does something Quayside doesn't expect, [open an issue](https://github.com/IEvangelist/quayside/issues/new) and I'll take a look.
