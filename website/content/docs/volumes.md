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
| Name | The volume's name |
| Driver | The volume driver |
| Mount Point | Where the engine stores the volume |
| Created | How long ago it was created, when the engine reports it |

The filter box matches names, drivers and mount points, and every column sorts. Each row's **More actions** menu, also on right-click, has **Copy Name** and **Delete…**. Deleting asks first, and the engine refuses to delete a volume a container still uses. Select a row to open the volume.

**Create Volume** asks for a name that starts with a letter or number and continues with letters, numbers, `_`, `.` or `-`, up to 128 characters. Mount the new volume with `-v name:/path`, or pick it under Volumes in the [Run a Container](/docs/containers) dialog.

**Remove Unused** deletes every volume that no container uses, with all of its data, once you confirm with **Delete Unused Volumes**.

> [!WARNING]
> Deleting a volume deletes its data, and it can't be undone. Use **Export…** on the volume's page first if you might need it.

::engines Volume list, create

## Volume details

The volume's page shows its driver, how many containers use it and when it was created, with the mount point ready to copy. The header has **Export…**, **Import…** and **Clone…**, and a delete button. If containers still use the volume, the delete confirmation says so and tells you to remove them first.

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
