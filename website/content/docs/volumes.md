---
title: Volumes
description: List, create and remove volumes, browse the files in them, see which containers use them, and export, import or clone their data.
share: Browse, back up and clone your container data
---

Volumes keep data when the containers that use them are removed or recreated. The Volumes page lists every volume on the active engine. Open it from **Volumes** in the sidebar, with <kbd>Ctrl</kbd> <kbd>3</kbd>, or with **Go to Volumes** in the [command palette](/docs/command-palette).

::shot volumes | Five volumes, including the shop app's database and cache volumes

## The list

| Column | Shows |
|---|---|
| Name | The volume's name, and under it where it came from: the app that made it, *Part of Quayside's Kubernetes cluster*, or *Anonymous* |
| Driver | The volume driver |
| Mount Point | Where the engine stores the volume |
| Created | How long ago it was created, when the engine reports it |

The filter box matches names, drivers and mount points, and every column sorts. Each row's **More actions** menu, also on right-click, has **Copy Name**, **Take Save Point…**, **Back Up…** and **Delete…**. Deleting asks first, and the engine refuses to delete a volume a container still uses. Select a row to open the volume.

Tick the checkboxes to delete several volumes at once. **Delete…** first checks which containers use each volume, then lists every selected volume, an anonymous volume's 64-character name by its first 12 characters. A volume in use stays in the list with the containers using it, such as *In use by shop-db-1, so it stays*, and isn't deleted. A part of Quayside's Kubernetes cluster that nothing uses is deleted if you go ahead, and its row says the cluster can't start without it. If every selected volume is in use, a notification says so instead.

::shot volumes-bulk-delete | Deleting eight anonymous volumes, with shop_pgdata kept because shop-db-1 uses it

**Create Volume** asks for a name that starts with a letter or number and continues with letters, numbers, `_`, `.` or `-`, up to 128 characters. Mount the new volume with `-v name:/path`, or pick it under Volumes in the [Run a Container](/docs/containers) dialog.

**Remove Unused** lists the anonymous volumes no container uses, with the space each takes where the engine measures it, and deletes them, with their data, once you confirm. Named volumes stay until you delete them, even when nothing uses them, and so do the parts of Quayside's Kubernetes cluster. The list shows those too, each with why it stays. Every engine works this way in Quayside, though Podman's own `volume prune` also takes named volumes. When it's done, a notification gives how many went and, on engines that measure volumes, the space freed. With nothing to remove, the button stays dimmed in its place, and its tooltip says so.

### The app each volume came from

| It says | When |
|---|---|
| *Volume of the app shop* | Compose made it for the app shop. **Open App** in the row's menu, or the app's name on the volume's page, opens the app |
| *Its app has no containers* | After the app's name, when none of its containers is left. Its data stays until you delete the volume |
| *Part of Quayside's Kubernetes cluster* | It holds data for the [cluster Quayside runs in containers](/docs/kubernetes). **Open Kubernetes** in the row's menu opens the Kubernetes page. Deleting the volume by hand asks first and says the cluster can't start without it |
| *Anonymous* | A container made it for a path its image declares, and named it with 64 hex digits. The list shows the first 12, with the whole name on hover, and the container that made it while that container exists, which **Open Container** in the row's menu opens |

As with networks, the app comes from Compose's `com.docker.compose.project` label, or where an engine keeps no labels, from a name like `<app>_<volume>` that matches an app Quayside knows. A volume's page says the same under its name.

::shot leftovers-volumes | The registry's anonymous volume, three anonymous volumes nothing uses, a volume whose app has no containers, and the cluster's volumes

> [!WARNING]
> Deleting a volume deletes its data, and it can't be undone. Take a [save point](#save-points) or a [backup](#backups) first if you might need it.

::engines Volume list, create

## Volume details

The volume's page shows its driver, how many containers use it and when it was created, with the mount point ready to copy. The header has **Export…**, **Import…** and **Clone…**, **Take Save Point…**, and a delete button. If containers still use the volume, the delete confirmation says so and tells you to remove them first.

### Files

::shot volume-files | Browsing PostgreSQL's data folder inside the shop_pgdata volume

The Files tab browses what's in the volume. Quayside reads it through a short-lived helper container that mounts the volume, using `busybox` or `alpine` when you already have one and pulling `busybox:1.37` otherwise, and removes the helper when it's done.

Each entry shows its size, when it changed and who can read it, and empty folders are marked *Empty*. Open a file to preview it, and use **Upload** to copy files or a folder in. Each row's menu has **Download…** and **Delete…**, and deleting asks first. The keys match a container's Files tab: <kbd>Ctrl</kbd> <kbd>L</kbd> types a path, <kbd>Backspace</kbd> goes up a level, <kbd>Alt</kbd> <kbd>←</kbd> and <kbd>Alt</kbd> <kbd>→</kbd> go back and forward, and <kbd>[</kbd> and <kbd>]</kbd> step through the files in a folder.

### Used By

::shot volume-users | shop-db-1 mounts shop_pgdata at /var/lib/postgresql/data

The Used By tab lists each container that mounts the volume, with the path it's mounted at, whether it's running and whether the mount is read-only. Select a container to open it.

### Inspect

::shot volume-inspect | The shop_pgdata volume's inspect output, with its Compose labels

The Inspect tab shows the engine's JSON description of the volume, including its labels.

## Export, import and clone

These run as jobs in [Activity](/docs/activity), so you can keep working while they copy.

| Button | Does |
|---|---|
| Export… | Saves everything in the volume to a `.tar` file you choose. The notification has **Show in Folder** |
| Import… | Adds the files from a `.tar` file to the volume after you confirm. Files with the same names are overwritten, and everything else stays |
| Clone… | Copies everything into a new volume, keeping owners and permissions. The name starts as the volume's name with `-copy` on the end. Containers keep using the original until you point them at the copy |

::engines Volume browse, export

## Save points

::shot volume-save-points | The Save Points tab of shop_pgdata: one taken before Apply Changes to shop, with shop_redis-data, one kept by a restore, one taken by hand with a note, and one taken before an image update

A save point is a copy of a volume kept on the same engine, in a hidden volume named `quayside-sp-<volume>-<time>`. It takes seconds and restores in place, so it's the quick way back after a change goes wrong. A copy on the same disk doesn't survive that disk; for that, make a [backup](#backups).

**Take Save Point…** on the volume's page, or on its row in the list, asks what to do with the containers using it while it copies:

| Choice | What happens |
|---|---|
| Stop while copying | They stop, and start again once the copy is done. The safest copy of a database |
| Pause while copying | Their processes freeze for the seconds the copy takes, and nothing restarts. WSL Containers and Apple's containers can't pause, so it's off there |
| Keep running | Nothing waits, but a file written during the copy may come out half old, half new |

A note, such as "Before the orders migration", shows on its row. The copy keeps owners, permissions, times, hard links and special files. BusyBox, which makes the copy, doesn't keep extended attributes, and a row says how many files had them.

The Save Points tab lists the volume's save points, newest first, with why each was taken, its size and how long the copy took. Save points taken together, such as an app's volumes, say which volumes they were taken with, and they restore together.

**Restore…** names everything it replaces and which containers stop while the data is copied back. **Keep a save point of what's there now** is ticked, so the restore itself can be undone. Containers that were running start again after. **Delete…** in a row's menu removes a save point and frees its room; the volume stays as it is.

The Volumes list, **Remove Unused** and the volume pickers in other dialogs leave save points out. `docker volume ls` (or `wslc volume list`) still lists them, labelled `dev.quayside.savepoint`, and a save point Quayside has no record of shows on its volume's tab as found on the engine.

### An app's save point

The save point button on an [app's page](/docs/app-details) copies every named volume its containers mount, together, so the app goes back to one moment in a single restore. It stops the whole app while it copies unless you choose to pause it or keep it running.

### Before risky changes

Quayside takes a save point on its own before something recreates a container that uses a volume:

- An app's **Apply Changes**, when it recreates a service with a volume.
- An image update that recreates the containers using it. **Roll Back** on the image's [Updates tab](/docs/image-details#roll-back) can put these back for you.
- An agent's `apply_app_changes` or `rebuild_service` through the [MCP server](/docs/mcp-server).

A notification says so, with **Restore…** to go straight back. When it skips a volume, it says why: the volume holds more than the limit, or the copy would leave too little room on the disk.

::shot volume-save-point-restore | Restore shop_pgdata?, naming the save point's size and time, that shop-db-1 stops while the data is copied, and Keep a save point of what's there now, ticked

The limits are in [Settings > Save points and volume backups](/docs/settings#save-points-and-volume-backups):

| Setting | Starts at | Does |
|---|---|---|
| Take save points on their own | On | Turns automatic save points off. The ones you take stay |
| Automatic save points to keep for each volume | 3 | Older automatic ones go. The ones you take stay until you delete them |
| Skip volumes larger than | 1 GB | A volume over it gets no automatic save point |
| Room for save points | 10 GB | All save points on an engine together. When a new automatic one won't fit, the oldest automatic ones go first, and each volume keeps its newest |

No save point, automatic or not, is taken when it would leave less than 5% of the engine's disk free, at least 2 GB and at most 10 GB. Quayside checks the engine's own disk and the drive on your PC it lives on.

::engines Volume save points

## Backups

::shot volume-backups | The Backups tab of shop_pgdata: a daily encrypted schedule to C:\Users\dev\Backups that last ran 15 hours ago, then two scheduled backups and one in ghcr.io

A backup leaves the engine: a compressed archive in a folder, or an artifact in a registry. A short-lived helper reads the volume, so nothing is half copied when it finishes, and the archive streams to its destination without a copy on your disk first.

**Back Up…** on the Backups tab, or on the volume's row in the list, writes one now:

- To a folder: `<volume>-<time>.tar.zst` and a `.json` manifest beside it with the volume's labels, sizes and the archive's SHA-256 checksum. Nothing is overwritten; a second backup in the same second gets `-1` on its name.
- To a registry: an OCI artifact of type `application/vnd.quayside.volume.v1.tar+zstd`, tagged with the volume's name and the time unless you give a tag. Quayside signs in with your Docker credentials or the registry's own CLI, as [Settings > Registries](/docs/settings#registries) does. **Check Access** starts an upload and cancels it, so nothing is sent.

::shot volume-back-up | Back Up a Volume, sending shop_pgdata to a folder, encrypted with the passphrase kept for it, and stopping shop-db-1 while it's read

**Encrypt with a passphrase** encrypts the archive with [age](https://age-encryption.org), so it can't be read without the passphrase. **Keep it in Windows Credential Manager** (the keychain on a Mac, the Secret Service on Linux) lets restores on this PC read it without asking; Quayside never writes the passphrase anywhere else. Keep a copy of it somewhere safe too: without it, the backup can't be read. **Stop *container* while it's read** gives a database a consistent copy.

### Import a backup

**Import Backup…** reads a backup from a file or a registry: a `.tar.zst` or `.tar.zst.age` from Back Up, its `.json` manifest, or a `.tar` from **Export…**. It shows the volume it came from and when it was taken, checks the manifest's checksum or the registry's digest as it reads, and asks for the passphrase only when this PC doesn't keep it. It goes into a new volume, or replaces what's in this one, with a save point of what was there first. **Restore…** on a row of the tab starts the same import from that backup.

### On a schedule

**Set Up Schedule…** backs the volume up to a folder every hour, day or week, keeping the newest 3, 7, 14 or 30 of the backups it made and deleting older ones. Backups you made yourself stay. An encrypted schedule keeps its passphrase in the credential store so it can run on its own.

Schedules run while Quayside is open, in the window or [in the tray](/docs/settings#startup); a run that came due while it was closed starts a minute after it opens. Each run is a job in [Activity](/docs/activity). A missing folder, such as an unplugged drive, skips the run and says so, and a failed run tells you why. The schedule's row shows its last run, and its menu has **Change…**, **Turn Off** and **Remove…**. **Run Now** runs it at once.

::engines Volume backups

## From a terminal

[`quayside volumes`](/docs/command-line) lists each volume with how many save points it has and why the newest was taken. A volume that's gone shows as gone while its save points last. `quayside volumes list <volume>` lists one volume's save points by name.

```text
> quayside volumes
VOLUME           SAVE POINTS  NEWEST      WHY
shop_pgdata      4 · 312 MB   26 min ago  before Apply Changes to shop
shop_redis-data  1 · 2.1 MB   26 min ago  before Apply Changes to shop
wiki_data        none
Save points use 314 MB on WSL Containers. Automatic save points are on.
```

`quayside volumes save-point <volume>` takes a save point. `--stop` or `--pause` holds the containers using the volume while it copies, and `--note` adds a note. `quayside volumes back-up <volume>` writes a backup `--to <folder>` or `--registry <repository>`. With `--encrypt`, it uses the passphrase in the `QUAYSIDE_BACKUP_PASSPHRASE` environment variable, or else the one this PC keeps for the volume. Restoring an encrypted backup whose passphrase this PC doesn't keep reads the passphrase from that variable too.

`quayside volumes restore <volume>` puts back the volume's newest save point, the one `--save-point <name>` names, or a backup file or registry reference given with `--backup`. It says what it replaces and which containers stop, then asks:

```text
> quayside volumes restore shop_pgdata
Restoring shop_pgdata replaces everything in it with its save point from 26 min ago (before Apply Changes to shop, 78 MB).
shop-db-1 stops while the data is copied, and starts again after.
Quayside keeps a save point of what's there now first, so this can be undone.
Restore shop_pgdata? [y/N]
```

`--yes` goes ahead without asking, and a script with no terminal to ask in needs it. A backup restored for a volume that isn't there, as on a new PC, makes the volume. Each command takes `--json`.
