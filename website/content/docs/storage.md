---
title: Storage
description: See how much disk your images, containers, volumes and build cache take, clean up one kind at a time, shrink WSL's disks and move engine data to another drive.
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

Each row has its own cleanup button. Quayside reads what the cleanup would take before anything goes, and the confirmation lists it: each image, container or volume with its size, largest first, and a total. What the cleanup leaves comes after, each with the reason, such as *Pinned, so it stays* or *In use by shop-db-1, so it stays*. Confirming removes exactly what the list shows. Anything that was pinned or put to use in the meantime stays, and the notification names it.

::shot cleanup-stopped | Remove 3 stopped containers? lists node-test-run at 186 MB, db-migrate at 2.4 MB and scratchpad at 41 kB, then k3d-quayside-server-0 with Part of Quayside's Kubernetes cluster, so it stays, and a total of 189 MB

| Button | Removes | Keeps |
|---|---|---|
| Images: **Remove Unused** | Every image no container uses, tagged ones included. You pull or build them again to use them | Images containers use, [pinned images](/docs/images#pin-an-image), and the version an update replaced while Quayside keeps it for [Roll Back](/docs/image-details#roll-back) |
| Containers: **Remove Stopped** | Every stopped container and the files it wrote | Their images and volumes, the containers of Quayside's Kubernetes cluster so it can start again, and a Podman pod's infra container, which goes with its pod |
| Volumes: **Remove Unused** | Every anonymous volume no container uses, with its data | Volumes containers use, named volumes, and the parts of Quayside's Kubernetes cluster |
| Build cache: **Clear Cache** | Cached build steps, so your next builds run every step again | Images you built |

When a cleanup is done, a notification gives the count and the space freed, such as *Removed 3 images, freed 387 MB*. **Clear Cache** says what the engine reports it freed. A button is disabled when there's nothing for it to remove, and when everything left stays, a notification says why instead of asking.

The sizes are the engine's own. Podman and WSL Containers don't measure volumes, and Apple's containers don't measure what a container wrote, so those rows have no size and the confirmation has no total. An image's size counts every layer in it, so images that share layers free less than their sizes add up to.

**Clear Cache** works on Docker Engine and WSL Containers, the engines that build with BuildKit. Podman builds with Buildah, which keeps cached steps as images, so **Remove Unused** on the Images row clears them.

> [!WARNING]
> Removing unused volumes deletes their data and can't be undone.

To remove only untagged images, use **Clean Up** on the [Images](/docs/images) page. The [Volumes](/docs/volumes) page lets you look inside a volume, or export it, before you remove anything.

## WSL Containers

WSL Containers' own CLI has no `system df`, so Quayside works the numbers out itself: it adds up the image sizes and each container's writable layer. WSL Containers doesn't report volume sizes, so the Volumes row shows *Size not reported*. The build cache row comes from the Docker Engine that WSL Containers' session runs.

WSL Containers keeps everything in one virtual disk file, and a note at the bottom of the page names that file and its size. Cleaning up frees space inside the virtual disk for new images and containers, but the file itself doesn't shrink on its own. [Compact](#compact) under **WSL disks** gives that space back to the drive.

## WSL disks

On Windows, **WSL disks** lists every virtual disk WSL keeps on this PC: WSL Containers' session disk, each WSL 2 distro's own disk, the data disks Quayside made for Docker Engine and its cluster, and Docker Desktop's data disk. Each row shows what the file takes on the drive, how much is used inside it, and about how much compacting would free. In the bar, what's used inside is filled and what compacting frees is hatched.

::shot storage-wsl-doctor | WSL disks: WSL Containers' session disk takes 18.6 GB on the drive for 4.6 GB used inside, with Compact, and your own distros with Shrink It Yourself

A WSL disk grows as files are written and keeps its size after they're deleted. The sizes on the drive show at once, and what's used inside fills in from a look into each running distro with `df`, which can take a few seconds. A stopped distro shows what was used when Quayside last looked, or nothing until you start it. Quayside measures when the page opens and on **Refresh**, not on a timer. It never looks inside Docker Desktop's distros.

### Compact

**Compact…** shows the plan before anything stops, with about how much it frees and each step's command.

::shot storage-wsl-compact | Compact WSL Containers' session disk: Frees about 13.5 GB. WSL Containers stops while it runs. A note says it needs administrator rights, then the steps with their commands

1. Windows asks for administrator approval, which compacting a virtual disk needs. Nothing stops until you approve, and declining changes nothing.
2. `fstrim` runs inside the engine, so the disk learns which blocks deleted files left free.
3. The engine stops and WSL lets go of the disk. A data disk is unmounted and detached, and a session disk is let go with its session. A distro's own disk is held until WSL shuts down, which stops every running distro: the plan names each one, and Quayside starts its own engines again after.
4. `Optimize-VHD` compacts the disk, or `diskpart` when Hyper-V's PowerShell module isn't installed. This step can't be stopped once it starts.
5. The engine starts again, and a notification says how much was freed.

**Compact When Idle** compacts the disk the next time the engine in use runs none of your containers, and Windows asks for approval then. The row says it's waiting, and **Don't Compact** takes it back.

Quayside compacts only its own engines' disks. For your own distros and Docker Desktop's disk, **Shrink It Yourself** lists the commands to run: `wsl --shutdown`, `wsl --manage <distro> --set-sparse true` for a distro, and `Optimize-VHD` or `diskpart` as administrator. Quayside never runs them.

### Make Sparse

A sparse disk gives space back on its own as files are deleted, so it doesn't need compacting again. **Make Sparse…** on an engine's system disk runs `wsl --manage <distro> --set-sparse true`. WSL changes the setting only with the disk let go, so WSL shuts down and every running distro stops; the plan names them, and Quayside starts its own engines again after. WSL calls sparse disks experimental. Older versions of WSL refuse without `--allow-unsafe`, which Quayside never passes: update WSL with `wsl --update` instead.

When one of Quayside's engines has a disk several times larger than what it holds, the AI page shows **WSL disk can shrink**, and its **Compact…** opens the plan. It uses what Storage last measured, within half an hour.

## WSL memory

**WSL memory** shows how much of this PC's memory each WSL VM holds: WSL's own (`vmmemWSL`), which every distro shares, and WSL Containers' (`vmmem` followed by its session's name). The bar marks the part that's file cache, and WSL's row lists each running distro with the memory it uses.

::shot storage-wsl-memory | WSL holds 7.9 GB of this PC's memory, 4.3 GB of it file cache, with Reclaim Now, and the .wslconfig settings below

Linux keeps files it has read in memory, and WSL holds on to that memory until the cache is dropped. **Reclaim Now** drops it from inside one of Quayside's own distros (Docker Engine's, the cluster's or Podman's machine) or WSL Containers' session, and the notification says how much the VM held before and after. Nothing stops. When WSL holds far more than its containers use, the AI page shows **WSL holding memory** with **Reclaim Memory**.

Below the VMs are the memory settings in `.wslconfig`, which **Settings** > **WSL memory** has too:

| Setting | In `.wslconfig` |
|---|---|
| Memory for WSL | `memory` under `[wsl2]`. WSL's default is half this PC's memory |
| Give memory back to Windows | `autoMemoryReclaim` under `[experimental]`: `gradual`, `dropCache`, or `disabled` when it's off. WSL's default is `dropCache`, all at once when WSL has been idle a while |

**Review and Save…** shows the change as a diff before it's written. Quayside changes only those lines and keeps your comments and every setting it doesn't know; without a `.wslconfig`, it creates one in your user folder. WSL reads the file when it starts, so a change applies after WSL restarts: **Restart WSL…** names every distro that stops before it runs `wsl --shutdown`, and starts Quayside's own engines again after. WSL Containers has settings of its own, in **Settings** > **Engine resources**, and keeps running.

## Move data to another drive

**Where data lives**, at the bottom of the page, lists Quayside and each installed engine with the folder its data is in, how much room it takes, and how much space is left on each drive. It covers every installed engine, not only the one in use.

**Move…** asks for a folder and moves that data there. The engine stops while it moves and starts again from the new folder with its images, containers and volumes. Quayside's own row holds build history, scanners, the AI runtime, downloads and the layer cache; once moved, **Use Default Folder** puts them back. A Docker Engine that Docker Desktop hosts has no **Move…** button, because Docker Desktop sets where its disk goes. The move runs in [Activity](/docs/activity), and [Engines](/docs/engines#engine-data-on-disk) covers how each engine moves.

### Permissions on Quayside's folders

A folder you choose on another drive, such as `D:\Containers`, often lets every account on the computer change what's in it, since that's how Windows sets up a new drive. So the folders Quayside makes in it (`builds`, `tools`, `ai`, `downloads`, `layers`, `sboms`, `microvm`, and Linux machines' `machines` and `snapshots`) let only you, SYSTEM and administrators in, and don't take the drive's permissions. Quayside makes them that way and, for folders made before, changes them the next time it starts. The folder you chose keeps its own permissions. On macOS and Linux, the folders are readable only by you (mode 0700). A drive formatted FAT32 or exFAT, such as many USB drives, has no permissions to set, so keep Quayside's data off one when others use the computer.

Programs Quayside downloads into `tools` and `ai`, such as the Docker CLI, the scanners and the AI runtime, run as they are while those folders let in only you, SYSTEM and administrators, since only they could change them. When Quayside can't close a folder up, as on a FAT32 or exFAT drive or a network share, it checks each program against the SHA-256 it recorded when it downloaded it, the first time the program runs after Quayside starts. A folder Quayside closes up on its first start after an update was open until then, so it checks every program recorded there once, in the background. One that changed is deleted rather than run, its download shows again, and running it says why until you download it again. A program a Quayside before 0.12 downloaded has no record to check against, so if other accounts could change its folder before you updated, download it again.

## Engine disks

On Windows, **Engine disks** lists Docker Engine (when it runs in a WSL distro) and Quayside's [Kubernetes cluster](/docs/kubernetes), with how full each one's disk is, how much is free and how large it can grow. A stopped engine shows only how large its disk can grow; start it to see how full it is.

Until you move it, an engine's data sits on its distro's system disk, next to the Linux system itself. **Move to Its Own Disk** puts the data on a data disk of its own, `quayside-data.vhdx` in the distro's folder:

- Docker Engine keeps `/var/lib/docker`, `/var/lib/containerd` and `/etc/docker` there: images, containers, volumes, build cache and its daemon settings.
- The cluster keeps `/var/lib/rancher`, `/var/lib/kubelet` and `/etc/rancher` there. Its images aren't copied, so it pulls them again; load any images from a local engine into it again after the move.

The engine stops while its data is copied and starts from the data disk. Quayside removes the old copy only once Docker Engine shows the same images, containers and volumes from the new disk, and puts everything back if any step fails or you cancel it. A new cluster gets a data disk when you set it up.

The data disk is a dynamic virtual disk, so its file takes only the space its data needs. It starts with a limit of 32 GiB, or twice what the engine holds when its data moves, whichever is larger. **Raise Limit…** sets a new limit in GiB, up to 64 TiB. The engine stops for a moment while the limit goes up, and a limit can't be lowered. When a data disk gets close to its limit, the AI page shows **Data disk almost full**.

Quayside attaches a data disk to WSL each time it starts the engine, which needs no administrator rights but needs a current WSL: run `wsl --update` if Windows 10's built-in WSL says it can't attach disks. After Windows restarts, Docker Engine waits for Quayside: until you start it from Quayside, `docker` commands inside the distro say the daemon isn't running, and Quayside shows Docker Engine as stopped, with **Start**. **Move…** under **Where data lives** takes the data disk along with the distro.
