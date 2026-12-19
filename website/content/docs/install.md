---
title: Install
description: Download Quayside for Windows on x64 or Arm64, choose a per-user or per-machine installer, and remove it again from Windows Settings.
share: Quayside on your PC in one download
---

Quayside is a Windows app for x64 and Arm64 PCs; macOS and Linux versions are planned. Download the installer from the [latest release](https://github.com/IEvangelist/quayside/releases/latest) on GitHub, run it, and open Quayside from the Start menu. The first time it opens, Quayside looks for a container engine and asks you to choose one.

::shot welcome | The first-run screen, asking you to choose a container engine

## Pick an installer

Each release has a setup.exe and an `.msi` for each processor. Use the setup.exe unless you manage PCs for other people.

| File | Installs | Administrator prompt |
|---|---|---|
| `Quayside_x.y.z_x64-setup.exe` or `Quayside_x.y.z_arm64-setup.exe` | For your Windows account only, in `%LOCALAPPDATA%\Quayside` | No |
| The `.msi` for x64 or Arm64 | For every account on the PC, in Program Files | Yes |

Both installers update Quayside from then on, as [Updates](/docs/updates) describes.

> [!WARNING]
> The installers aren't code-signed yet, so Windows SmartScreen may warn you the first time you run one. Choose **More info**, then **Run anyway**. Updates don't show this prompt: Quayside downloads them itself and installs only builds signed with its own key.

## Get an engine

Quayside doesn't include a container engine, so you install one of these yourself:

| Engine | Version Quayside needs |
|---|---|
| WSL Containers | 2.9.3 or later |
| Docker Engine | 24 or later, through the `docker` CLI on Windows or inside a WSL distro |
| Podman | 5.0 or later, with a Podman machine |

You can install Quayside first: the welcome screen shows which engines it found, and for a missing engine its button opens that engine's install page. [Choose an engine](/docs/engines) covers each engine and how Quayside picks between them.

## Files Quayside keeps

Quayside keeps its settings in `%APPDATA%\dev.quayside.app` and its own logs in `%LOCALAPPDATA%\dev.quayside.app\logs`. The **Diagnostics** page shows both folders in its health checks, under **Quayside data folder** and **Quayside logs**.

Containers, images and volumes belong to the engine, so installing, updating or removing Quayside doesn't touch them.

Only one copy of Quayside runs at a time. Opening it again brings the running window to the front, including when it's hidden in the notification area. To start it when you sign in, turn on **Start Quayside when you sign in** in [Settings](/docs/settings) under Startup.

## Uninstall

Quit Quayside first: right-click its icon in the notification area and choose **Quit Quayside**, or close the window if it isn't set to keep running there. Then open Windows **Settings** > **Apps** > **Installed apps**, find Quayside and choose **Uninstall**.

The setup.exe uninstaller also offers to delete Quayside's application data, which removes your settings and logs. Your engines and everything in them stay where they are.
