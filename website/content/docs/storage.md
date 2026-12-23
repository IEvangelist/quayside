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

## Engine disks

On Windows, **Engine disks** lists Docker Engine (when it runs in a WSL distro) and Quayside's [Kubernetes cluster](/docs/kubernetes), with how full each one's disk is, how much is free and how large it can grow. A stopped engine shows only how large its disk can grow; start it to see how full it is.

Until you move it, an engine's data sits on its distro's system disk, next to the Linux system itself. **Move to Its Own Disk** puts the data on a data disk of its own, `quayside-data.vhdx` in the distro's folder:

- Docker Engine keeps `/var/lib/docker`, `/var/lib/containerd` and `/etc/docker` there: images, containers, volumes, build cache and its daemon settings.
- The cluster keeps `/var/lib/rancher`, `/var/lib/kubelet` and `/etc/rancher` there. Its images aren't copied, so it pulls them again; load any images from a local engine into it again after the move.

The engine stops while its data is copied and starts from the data disk. Quayside removes the old copy only once Docker Engine shows the same images, containers and volumes from the new disk, and puts everything back if any step fails or you cancel it. A new cluster gets a data disk when you set it up.

The data disk is a dynamic virtual disk, so its file takes only the space its data needs. It starts with a limit of 32 GiB, or twice what the engine holds when its data moves, whichever is larger. **Raise Limit…** sets a new limit in GiB, up to 64 TiB. The engine stops for a moment while the limit goes up, and a limit can't be lowered. When a data disk gets close to its limit, the AI page shows **Data disk almost full**.

Quayside attaches a data disk to WSL each time it starts the engine, which needs no administrator rights but needs a current WSL: run `wsl --update` if Windows 10's built-in WSL says it can't attach disks. After Windows restarts, Docker Engine waits for Quayside: until you start it from Quayside, `docker` commands inside the distro say the daemon isn't running, and Quayside shows Docker Engine as stopped, with **Start**. **Move…** under **Where data lives** takes the data disk along with the distro.
