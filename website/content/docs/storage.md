---
title: Storage
description: See how much disk your images, containers, volumes and build cache take, clean up one kind at a time, and move engine data to another drive.
share: Find what's filling your disk and clear it
---

The Storage page shows how much disk the active engine uses and how much of that you can get back. Open it from **Storage** in the sidebar, press <kbd>Ctrl</kbd> <kbd>5</kbd>, or type "Storage" in the command palette. The header shows the total used and how much is reclaimable, and **Refresh** measures again.

::shot storage | Disk use split into images, containers, volumes and build cache, with a cleanup button for each

## Disk usage

The bar across the top splits the total into images, containers, volumes and build cache, and shades the part of each that's reclaimable. The legend below it gives each size.

Under the bar is a row for each kind, with how many there are, how many are in use or running, its size, and how much is reclaimable:

| Row | Counts as in use | Reclaimable |
|---|---|---|
| Images | Images a container uses | Images no container uses |
| Containers | Running containers | The writable layers of stopped containers |
| Volumes | Volumes a container mounts | Volumes no container mounts |
| Build cache | | Cached build steps |

The build cache row appears when the engine reports one. When an engine doesn't report a size, the row says *Size not reported*.

::engines Disk usage and targeted cleanup

## Clean up

Each row has its own cleanup button, and its confirmation says what goes:

| Button | Removes | Keeps |
|---|---|---|
| Images: **Remove Unused** | Every image no container uses, tagged ones included. You pull or build them again to use them | Images containers use, and [pinned images](/docs/images#pin-an-image) |
| Containers: **Remove Stopped** | Every stopped container and its writable layer | Named volumes and images |
| Volumes: **Remove Unused** | Every volume no container uses, with all of its data | Volumes containers use |
| Build cache: **Clear Cache** | Cached build steps, so your next builds run every step again | Images you built |

A button is disabled when there's nothing for it to remove. **Clear Cache** works on Docker Engine and WSL Containers, the engines that build with BuildKit. Podman builds with Buildah, which keeps cached steps as images, so **Remove Unused** on the Images row clears them.

> [!WARNING]
> Removing unused volumes deletes their data and can't be undone.

To remove only untagged images, use **Clean Up** on the [Images](/docs/images) page. The [Volumes](/docs/volumes) page lets you look inside a volume, or export it, before you remove anything.

## WSL Containers

WSL Containers' own CLI has no `system df`, so Quayside works the numbers out itself: it adds up the image sizes and each container's writable layer. WSL Containers doesn't report volume sizes, so the Volumes row shows *Size not reported*. The build cache row comes from the Docker Engine that WSL Containers' session runs.

WSL Containers keeps everything in one virtual disk file, and a note at the bottom of the page names that file and its size. Cleaning up frees space inside the virtual disk for new images and containers, but the file itself doesn't shrink on its own.

## Move data to another drive

**Where data lives**, at the bottom of the page, lists Quayside and each installed engine with the folder its data is in, how much room it takes, and how much space is left on each drive. It covers every installed engine, not only the one in use.

**Move…** asks for a folder and moves that data there. The engine stops while it moves and starts again from the new folder with its images, containers and volumes. Quayside's own row holds build history, scanners, the AI runtime, downloads and the layer cache; once moved, **Use Default Folder** puts them back. A Docker Engine that Docker Desktop hosts has no **Move…** button, because Docker Desktop sets where its disk goes. The move runs in [Activity](/docs/activity), and [Engines](/docs/engines#engine-data-on-disk) covers how each engine moves.
