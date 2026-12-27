---
title: Install
description: Download Quayside for Windows (x64 or Arm64), macOS or Linux, choose an installer or the Flatpak, and remove it again.
share: Quayside on your PC in one download
---

Quayside runs on Windows (x64 and Arm64), with preview builds for macOS (Apple silicon and Intel) and Linux (x64 and Arm64). Download it from the [latest release](https://github.com/IEvangelist/quayside/releases/latest) on GitHub; on Windows, run the installer and open Quayside from the Start menu. The first time it opens, Quayside looks for a container engine and asks you to choose one.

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

## macOS and Linux previews

Each release also has builds for macOS and Linux. They're previews: the Linux build passes Quayside's live engine tests with Docker Engine and Podman, the macOS build hasn't run against a live engine yet, and neither has had install and upgrade checked, so expect rough edges and please [report them](https://github.com/IEvangelist/quayside/issues).

| File | For | Install |
|---|---|---|
| `Quayside_x.y.z_aarch64.dmg` | macOS 11 or later on Apple silicon | Open it and drag Quayside to Applications |
| `Quayside_x.y.z_x64.dmg` | macOS 11 or later on Intel | Open it and drag Quayside to Applications |
| `Quayside_x.y.z_amd64.AppImage` | Any x64 Linux with WebKitGTK 4.1 | Make it executable (`chmod +x`), then run it |
| `Quayside_x.y.z_amd64.deb` | Ubuntu, Debian and their relatives | `sudo apt install ./Quayside_x.y.z_amd64.deb` |
| `Quayside-x.y.z-1.x86_64.rpm` | Fedora, openSUSE and their relatives | `sudo dnf install ./Quayside-x.y.z-1.x86_64.rpm` |
| `Quayside_x.y.z_aarch64.AppImage` | Any Arm64 Linux with WebKitGTK 4.1 | Make it executable (`chmod +x`), then run it |
| `Quayside_x.y.z_arm64.deb` | Ubuntu, Debian and their relatives on Arm64 | `sudo apt install ./Quayside_x.y.z_arm64.deb` |
| `Quayside-x.y.z-1.aarch64.rpm` | Fedora, openSUSE and their relatives on Arm64 | `sudo dnf install ./Quayside-x.y.z-1.aarch64.rpm` |

> [!WARNING]
> The macOS app isn't signed or notarized yet, so macOS says it can't check it for malicious software. Control-click Quayside in Applications and choose **Open**, then **Open** again; macOS remembers your choice.

The AppImage and the macOS app update themselves like the Windows app. The `.deb` and `.rpm` packages update through a new download from the release.

### Flatpak

Each release also has a Flatpak bundle: `Quayside_x.y.z_x86_64.flatpak` for x64 and `Quayside_x.y.z_aarch64.flatpak` for Arm64. It runs Quayside in Flatpak's sandbox on any Linux distribution with Flatpak, on the GNOME runtime from [Flathub](https://flathub.org). Install it for your account:

```sh
flatpak install --user Quayside_x.y.z_x86_64.flatpak
```

The first install also downloads the GNOME runtime from Flathub, unless another app already uses it. Then open Quayside from your desktop's applications, or run `flatpak run io.github.ievangelist.Quayside`.

The sandbox has no engine of its own, so Quayside runs the `docker`, `podman` and `kubectl` already on your computer through `flatpak-spawn --host`. The Flatpak can read and write your home folder, where your Compose files, `~/.quayside`, `~/.docker` and `~/.kube` are, and it can reach the Docker and Podman sockets. Keep Compose projects and the folders you mount into containers in your home folder: paths outside it may not exist inside the sandbox.

A bundle can't update itself. When a new version is out, the update dialog has **Download Bundle** for the new release's bundle and the command that installs it over the one you have ([Updates](/docs/updates#flatpak)).

::shot update-dialog-flatpak | The update dialog in the Flatpak, with Download Bundle and the command that installs the new bundle

**Start Quayside when you sign in** isn't available in the Flatpak. Add Quayside to your desktop's startup applications instead, such as **Autostart** in KDE's System Settings or **Startup Applications** in GNOME Tweaks.

Quayside keeps its data in `~/.quayside` in the Flatpak too, so it shares its settings with a `.deb`, `.rpm` or AppImage copy, and only one of them runs at a time. Its own logs are in `~/.var/app/io.github.ievangelist.Quayside/data/dev.quayside.app/logs`.

## Get an engine

Quayside doesn't include a container engine, so you install one of these yourself:

| Engine | Version Quayside needs |
|---|---|
| WSL Containers | 2.9.3 or later |
| Docker Engine | 24 or later, through the `docker` CLI (on Windows, also inside a WSL distro) |
| Podman | 5.0 or later, with a Podman machine (on Linux, Podman itself) |

You can install Quayside first: the welcome screen shows which engines it found, and for a missing engine its button opens that engine's install page. [Choose an engine](/docs/engines) covers each engine and how Quayside picks between them, including what the macOS and Linux previews use.

## Files Quayside keeps

Quayside keeps its settings and data in `.quayside` in your user folder (`%USERPROFILE%\.quayside` on Windows, `~/.quayside` on macOS and Linux). Set the `QUAYSIDE_HOME` environment variable to an absolute path to keep them somewhere else. Its own logs are in `%LOCALAPPDATA%\dev.quayside.app\logs`, `~/Library/Logs/dev.quayside.app` on macOS and `~/.local/share/dev.quayside.app/logs` on Linux. The **Diagnostics** page shows both folders in its health checks, under **Quayside data folder** and **Quayside logs**.

Versions before this one kept settings in `%APPDATA%\dev.quayside.app` (`~/Library/Application Support/dev.quayside.app` on macOS, `~/.config/dev.quayside.app` on Linux). The first launch moves them to `.quayside`. Quayside's own Kubernetes cluster stays where it is, because WSL registered its disk there.

Containers, images and volumes belong to the engine, so installing, updating or removing Quayside doesn't touch them.

Only one copy of Quayside runs at a time. Opening it again brings the running window to the front, including when it's hidden in the notification area. To start it when you sign in, turn on **Start Quayside when you sign in** in [Settings](/docs/settings) under Startup.

## Uninstall

Quit Quayside first: right-click its icon in the notification area and choose **Quit Quayside**, or close the window if it isn't set to keep running there. Then open Windows **Settings** > **Apps** > **Installed apps**, find Quayside and choose **Uninstall**.

The setup.exe uninstaller also offers to delete Quayside's application data, which removes your settings and logs. Your engines and everything in them stay where they are.

On macOS, quit Quayside from its menu bar icon and move it from Applications to the Trash. On Linux, remove the package with `sudo apt remove quayside` or `sudo dnf remove quayside`, or delete the AppImage. Remove the Flatpak with `flatpak uninstall --user --delete-data io.github.ievangelist.Quayside`, which deletes its logs too. Either way, delete the folders above to remove your settings and logs too.
