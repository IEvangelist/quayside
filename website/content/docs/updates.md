---
title: Updates
description: How Quayside checks for, downloads and installs signed updates on the Stable or Preview channel, how to choose when it does, and how the Flatpak updates.
share: Signed updates on the Stable or Preview channel
---

Quayside updates itself from signed releases on GitHub. Open **Settings** (<kbd>Ctrl</kbd> <kbd>,</kbd>) and go to **Updates** to check now, choose when updates install, and pick a channel. The [command palette](/docs/command-palette) (<kbd>Ctrl</kbd> <kbd>K</kbd>) has **Check for Updates** too.

::shot settings-updates | Updates in Settings after a check found a newer version

## Check for updates

**Check Now** asks the channel you're on for a newer version. The line under it says either that you're on the latest version and when Quayside last checked, or which version is available and which one you have. When you check by hand and there's nothing new, a toast says Quayside is up to date.

Once an update is found, the button changes with it: **Get** and the version number while it's available, **Downloading…** while it downloads, and **Restart to Update** once it's ready. The command palette's entry changes to **Update to** the new version and then **Restart to Update**. Both open the update dialog.

## Choose when updates install

**Install updates** decides how much Quayside does without asking:

| Setting | Checks | Then |
|---|---|---|
| **Automatic** (the default) | 10 seconds after Quayside starts, then every 6 hours | Downloads in the background, then asks once with a toast and a **Restart to update** item in the status bar |
| **Notify Me** | On the same schedule | A toast says a new version is out, with **View Update** to open the dialog |
| **Manual** | Only when you press **Check Now** or use the command palette | Nothing until you check |

Scheduled checks stay quiet when they can't reach the update server. A check you start yourself shows the error.

## Channels

**Channel** chooses which releases you get. **Stable**, the default, gets new features once they've settled. **Preview** gets them first, as soon as they're built. Changing the channel forgets anything the old channel found, and the next check asks the new one.

## The update dialog

Every update installs through the update dialog. It shows the version you have and the new one, the date it was released, and its release notes, which come from the same changelog as [Release notes](/docs/release-notes).

::shot update-dialog | The update dialog, with the current and new versions, the release date and the notes

**Update Now** downloads the update with a progress bar, and **Cancel Download** stops it. When the download finishes and is verified, Quayside closes, installs the new version and opens again, and your containers keep running. A `.deb` or `.rpm` copy asks for your password first, since installing a package needs administrator rights.

::diagram update-flow | From the check to the restart

If a pull, build, scan or other task is still running, Quayside waits for it to finish before it restarts, and the dialog says how many tasks it's waiting on. **Restart Now** restarts right away instead. When you open the dialog with an update already downloaded, its button is **Restart and Update**.

**Later** closes the dialog, and the update stays available in Settings and the command palette. If the download or install fails, the dialog says why, nothing is installed and you stay on the version you have. **Try Again** downloads it again.

## After an update

When Quayside opens on a new version, a toast names it, with **What's New** to open that release on GitHub. **Settings** > **About** shows **Up to date** beside the version, or the available version as a button, and an **Update history** table. Each row names the version, links it to its release notes, shows the version you updated from and when you installed it, and has **Changes** to open every change between the two on GitHub. The version you're running and preview builds are marked.

## Flatpak

Quayside installed from a Flatpak bundle doesn't install updates itself, because Flatpak owns its files. It still checks for new versions on your channel and tells you about them. In **Settings** > **Updates**, a note says the bundle can't update itself, and **Install updates** becomes **New versions**, with **Notify Me** and **Manual**. When a check finds a new version, the update dialog shows its release notes, **Download Bundle** opens the new release's bundle on GitHub, and the command under it installs that bundle over the one you have, keeping your settings:

```sh
flatpak install --user Quayside_x.y.z_x86_64.flatpak
```

::shot settings-updates-flatpak | Updates in Settings for the Flatpak, after a check found a newer version

See [Install](/docs/install#flatpak) for the Flatpak itself.

## Signed updates

Quayside installs an update only if it was signed with Quayside's release key, and checks the signature on every download. The installers on GitHub aren't code-signed yet, so the first install can show a SmartScreen prompt (see [Install](/docs/install)), but updates don't, because Quayside downloads them itself.
