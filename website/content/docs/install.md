---
title: Install
description: Download Quayside for Windows (x64 or Arm64), macOS or Linux, choose an installer or the Flatpak, and remove it again.
share: Quayside on your PC in one download
---

Quayside runs on Windows (x64 and Arm64), with preview builds for macOS (Apple silicon and Intel) and Linux (x64 and Arm64). On Windows, get it from the [Microsoft Store](https://apps.microsoft.com/detail/9NGZ6NBPP5SG) or download an installer from the [latest release](https://github.com/IEvangelist/quayside/releases/latest) on GitHub, then open Quayside from the Start menu. The first time it opens, Quayside looks for a container engine and asks you to choose one.

::shot welcome | The first-run screen, asking you to choose a container engine

## Microsoft Store

[Quayside in the Microsoft Store](https://apps.microsoft.com/detail/9NGZ6NBPP5SG) installs for your Windows account with no SmartScreen prompt, and the Store installs its updates. From a terminal, `winget install 9NGZ6NBPP5SG --source msstore` installs the same copy. It's an x64 package; Arm64 PCs run it through emulation until the Store has an Arm64 one.

The Store's copy works like the installers', with a few differences:

- When a new version is out, **Settings** > **Updates** says so and the Store installs it, sometimes a day after the release.
- `quayside` works in a new terminal as soon as it's installed. To turn it off, turn off `quayside.exe` in Windows **Settings** > **Apps** > **Advanced app settings** > **App execution aliases**.
- Starting Quayside when you sign in is a Windows startup app, so you can also turn it off in Task Manager's **Startup apps**. Once you do, only Task Manager turns it on again.

It keeps its settings in the same `.quayside` folder as the installers, so switching between them keeps your settings. Uninstall one before you install the other.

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

Each release also has builds for macOS and Linux. They're previews: the Linux build passes Quayside's live engine tests with Docker Engine and Podman, and the macOS build hasn't run against a live engine yet, so expect rough edges and please [report them](https://github.com/IEvangelist/quayside/issues). Every installer in a release, for x64 and Arm64 and for Apple silicon and Intel Macs, is installed, started, upgraded from the release before and uninstalled on GitHub's Windows, Ubuntu, Fedora and macOS runners.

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

The AppImage, the `.deb` and `.rpm` packages and the macOS app update themselves like the Windows app. Installing a `.deb` or `.rpm` needs administrator rights, so Linux asks for your password before the update installs.

### Flatpak

Each release also has a Flatpak bundle: `Quayside_x.y.z_x86_64.flatpak` for x64 and `Quayside_x.y.z_aarch64.flatpak` for Arm64. It runs Quayside in Flatpak's sandbox on any Linux distribution with Flatpak, on the GNOME runtime from [Flathub](https://flathub.org). Install it for your account:

```sh
flatpak install --user Quayside_x.y.z_x86_64.flatpak
```

The first install also downloads the GNOME runtime from Flathub, unless another app already uses it. Then open Quayside from your desktop's applications, or run `flatpak run io.github.ievangelist.Quayside`.

The sandbox has no engine of its own, so Quayside runs the `docker`, `podman` and `kubectl` already on your computer through `flatpak-spawn --host`. The Flatpak can read and write your home folder, where your Compose files, `~/.quayside`, `~/.docker` and `~/.kube` are, and it can reach the Docker and Podman sockets. Keep Compose projects and the folders you mount into containers in your home folder: paths outside it may not exist inside the sandbox.

A bundle can't update itself. When a new version is out, the update dialog has **Download Bundle** for the new release's bundle and the command that installs it over the one you have ([Updates](/docs/updates#flatpak)).

::shot update-dialog-flatpak | The update dialog in the Flatpak, with Download Bundle and the command that installs the new bundle

**Start Quayside when you sign in**, in **Settings** > **Startup**, works in the Flatpak too. A Flatpak can't add itself to your desktop's startup applications, so Quayside asks your desktop's Background portal to add it, and your desktop may ask you first. If it refuses, the switch goes back off and says your desktop didn't allow it: let Quayside run in the background in your desktop's app settings, then turn the switch on again. On a desktop without the Background portal the switch stays off. Add Quayside to your desktop's startup applications yourself instead, such as **Autostart** in KDE's System Settings or **Startup Applications** in GNOME Tweaks.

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

On Windows, if you set up Quayside's own Kubernetes cluster, remove it first with **Settings** > **Kubernetes** > **Remove…**, which unregisters its WSL distro and deletes its disk. If you let Quayside download the docker CLI, choose **Remove** in **Settings** > **Docker API**, which also takes it out of Docker's `config.json` and, on Windows, off your `PATH`. If you turned Docker on in your WSL distros, turn it off in each one under **Settings** > **WSL distros**, which removes the relay and undoes what Quayside changed there. If you added `quayside` to your `PATH` in **Settings** > **Command line**, choose **Remove** there too. Uninstalling Quayside leaves all of these in place, except the `PATH` entry the setup.exe added, which it takes out.

Quit Quayside: right-click its icon in the notification area and choose **Quit Quayside**, or close the window if it isn't set to keep running there. Then open Windows **Settings** > **Apps** > **Installed apps**, find Quayside and choose **Uninstall**.

On macOS, quit Quayside from its menu bar icon and move it from Applications to the Trash. On Linux, remove the package with `sudo apt remove quayside` or `sudo dnf remove quayside`, or delete the AppImage. Remove the Flatpak with `flatpak uninstall --user --delete-data io.github.ievangelist.Quayside`, which deletes its logs too.

Your engines and everything in them stay where they are.

### Remove your settings and data

Uninstalling keeps your settings and data, Quayside's logs and what its window stored, so installing it again picks up where you left off. To remove them, run the command for your system once Quayside is uninstalled. If you set `QUAYSIDE_HOME`, delete that folder instead of `.quayside`.

On Windows, in PowerShell:

```powershell
Remove-Item -Recurse -Force -ErrorAction SilentlyContinue "$env:USERPROFILE\.quayside", "$env:LOCALAPPDATA\dev.quayside.app", "$env:APPDATA\dev.quayside.app", "HKCU:\Software\David Pine\Quayside"
```

The setup.exe's uninstaller offers to delete the application data as well. That removes everything above except `.quayside`, where your settings are.

On macOS:

```sh
rm -rf ~/.quayside ~/Library/Logs/dev.quayside.app ~/Library/Caches/dev.quayside.app \
  ~/Library/WebKit/dev.quayside.app ~/Library/HTTPStorages/dev.quayside.app \
  ~/Library/Application\ Support/dev.quayside.app ~/Library/Preferences/dev.quayside.app.plist \
  ~/Library/Saved\ Application\ State/dev.quayside.app.savedState
```

On Linux:

```sh
rm -rf ~/.quayside ~/.local/share/dev.quayside.app ~/.config/dev.quayside.app ~/.cache/dev.quayside.app
```

The `.deb` and `.rpm` packages register Quayside for `quayside://` links in the desktop file they install, so uninstalling the package takes its links with it. The AppImage has no installer to do that, so each time it starts it registers itself in your account: it writes `~/.local/share/applications/quayside-handler.desktop` and names that file in `~/.config/mimeapps.list` and in `mimeinfo.cache` beside it. Packages up to 0.11.2 did the same, and later versions remove those files when they start.

For the AppImage, or a package up to 0.11.2 that you uninstalled before a later version started, also run:

```sh
rm -f ~/.local/share/applications/quayside-handler.desktop
for list in ~/.config/mimeapps.list ~/.local/share/applications/mimeinfo.cache; do
  [ -f "$list" ] && sed -i -E 's/quayside-handler\.desktop;?//; /^x-scheme-handler\/quayside=$/d' "$list"
done
```
