---
title: Choose an engine
description: How Quayside finds WSL Containers, Docker Engine and Podman, picks the one to open with, starts a stopped engine and switches between them.
share: One app over WSL Containers, Docker Engine and Podman
---

Quayside runs Linux containers on an engine you already have: WSL Containers, Docker Engine or Podman. The first time it opens, the welcome screen shows a card for each engine with whether it's ready and the next step for it. After that, the engine switcher at the top of the sidebar names the engine in use and lets you change it, and **Settings** > **Engines** lists all of them.

::shot welcome | The welcome screen, with a card for each engine and whether it's ready

## The engines

| Engine | What Quayside needs | Status on Windows |
|---|---|---|
| WSL Containers | `wslc` 2.9.3 or later, which comes with WSL | Verified on 3.1.0 |
| Docker Engine | Docker Engine 24 or later, without Docker Desktop | Built |
| Podman | Podman 5.0 or later and a Podman machine | Built |

### WSL Containers

WSL Containers starts on demand, so it never needs a **Start** button. If `wslc` isn't on your PC, its card offers **Get WSL Containers**, which opens Microsoft's install page. A version older than 2.9.3 shows **Update**.

### Docker Engine

Quayside first looks for a `docker` CLI on Windows and uses whichever engine it's configured for. If that one isn't ready, it tries the `docker` CLI inside each running WSL distro, skipping Docker Desktop's own distros. It never starts a stopped distro just to look, so if Docker Engine is installed in a distro that isn't running, start that distro and press **Check Again**.

Quayside can't start the Docker service for you. Start it where it's installed (for example, `sudo service docker start` in its WSL distro), then check again.

### Podman

Podman runs Linux containers inside a Podman machine. If you have no machine yet, Podman shows **Setup needed** and its button is **Set Up**, which runs `podman machine init --now`. If the machine is stopped, the button is **Start**, which runs `podman machine start`. Quayside runs these only when you press the button, and their output appears in [Activity](/docs/activity).

## Detection and readiness

Quayside asks each engine for its version and whether it answers: `wslc version` and `wslc info`, `docker version`, or `podman --version`, `podman machine list` and `podman info`. It checks every engine at startup, when you press **Check Again**, and after you start or switch one. Each state comes with the button for its next step:

| Lamp | Meaning | Button |
|---|---|---|
| Ready | The engine answered | **Use** and the engine's name |
| Stopped | The Podman machine is stopped | **Start** |
| Setup needed | Podman has no machine | **Set Up** |
| Update needed | The installed version is older than Quayside needs | **Update**, which opens the engine's install page |
| Not installed | Quayside didn't find the engine | **Get** and the engine's name |
| Not responding | The engine was found but didn't answer; the card shows why | **Check Again** |

The engine in use shows **In use** instead of a button. The status bar also shows its name, version and lamp, and the lamp reads **Reconnecting…** while Quayside has lost contact with it. [Troubleshooting](/docs/troubleshooting) covers what to do when an engine stops answering.

::engines Detect engine

::engines Start a stopped engine

## The engine Quayside opens with

At startup Quayside opens with the engine you last used, if that engine is ready. If it isn't, Quayside shows the welcome screen instead of picking another engine. When you haven't chosen yet, it opens with the only ready engine, and asks when more than one is ready or none is.

## Switch engines

Select the engine switcher at the top of the sidebar to open **Container engines**. Each engine is a card, and the whole card is the button for its next step: **Use Docker Engine** on a ready engine, **Start** on a stopped Podman machine. **Check Again** at the bottom detects every engine again.

::shot engine-switcher | The engine switcher, with WSL Containers in use, Docker Engine ready and Podman stopped

You can also switch from **Settings** > **Engines**, which has a row for each engine with its lamp and the same button, or from the [command palette](/docs/command-palette) (<kbd>Ctrl</kbd> <kbd>K</kbd>), which offers **Switch to** each other engine that's ready.

::shot settings-engines | Engines in Settings: WSL Containers in use, Docker Engine ready and Podman stopped

Each engine keeps its own containers, images and volumes, so after a switch every page shows what the new engine has. A Compose app's Watch stops when you switch, because it follows one engine's containers. If a request was still running against the old engine, it stops with "The active engine changed before this request finished. Try again."

## Built and verified

WSL Containers is verified: every workflow marked Yes in the [engine compatibility](/docs/compatibility) matrix has run against a real engine. Docker Engine and Podman are built, which means Quayside implements them against each engine's documented output and covers them with unit tests, but they haven't run on hardware yet.

When the engine in use can't do something, Quayside disables that action and says why. On WSL Containers, for example, Pause is off because `wslc` has no pause command.
