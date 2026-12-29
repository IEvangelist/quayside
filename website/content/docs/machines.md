---
title: Linux machines
description: List the WSL distros, Lima instances, Apple container machines and Podman machines on your computer, make new ones from pinned images, and keep snapshots you can restore in place or as a new machine.
share: Your Linux machines and their snapshots, on one page
---

A Linux machine is a whole Linux system with a disk and users of its own: a WSL distro on Windows, a Lima instance on macOS and Linux, one of Apple's container machines on a Mac, or the machine Podman runs its containers in. **Machines** lists all of them on one page, makes new ones from Ubuntu, Debian, Fedora and Alpine images pinned to their checksums, and keeps snapshots of them that you can restore in place or as a new machine.

Machines is in **Settings** > **Labs** as **Linux machines**, off until you turn it on, because it downloads root file systems and creates, changes and removes machines. Turned on, **Machines** joins the sidebar.

::shot machines | The Machines page: four WSL distros and Podman's machine, with what isn't on this computer under them

## The list

Machines groups them by kind. Each row has a lamp, what Linux runs in it, what its disk takes on the drive, its snapshots, and **Start** or **Stop**, **Terminal** and a menu with the rest. An action that doesn't apply is off: point at it to see why, or click it to open the machine, whose page lists every reason under **Not available here**.

| Kind | Where | Quayside can |
|---|---|---|
| WSL distros | Windows | Start, stop, open a terminal and its files, make it the default, duplicate, delete, and take and restore snapshots |
| Lima instances | macOS, and Linux with `limactl` | Start, stop, open a terminal, duplicate a stopped one, delete, and take and restore snapshots of QEMU instances |
| Apple's container machines | macOS 26 on Apple silicon | Start, stop, open a terminal, make one the default, and delete |
| Podman machines | Windows and macOS | Start, stop and open a terminal. `podman machine` makes, changes and removes them |

Distros that other programs run for themselves are listed with whose they are, and Quayside leaves them as they are: Docker Desktop's, Podman's machine on Windows (listed with the Podman machines), and `quayside-k3s`, where Quayside's own [Kubernetes cluster](/docs/kubernetes) runs. A distro an engine you use runs in, such as Docker Engine's, says **Engine**; Quayside won't delete it or restore it in place while the engine runs there.

The list reads WSL's registry entries and asks `wsl --list --running` which distros run, so opening the page starts nothing. A running distro's Linux comes from its `/etc/os-release`, read once.

When [Resource saver](/docs/engines#resource-saver) has stopped the distro or Podman machine an engine runs in, its lamp reads **Resting**. **Wake** starts it through Resource saver, which then knows the engine is awake again.

## Make a machine

**New Machine** asks what to start from, a name, and for a WSL distro, the user you work as. Quayside offers these, each pinned to one file and its SHA-256 in this version of Quayside:

| Linux | WSL download | Lima template |
|---|---|---|
| Ubuntu 24.04 LTS | 389 MB from releases.ubuntu.com | `ubuntu-24.04` |
| Debian 13 | 89 MB from salsa.debian.org | `debian-13` |
| Fedora 45 | 171 MB from download.fedoraproject.org | `fedora-45` |
| Alpine 3.25 | 4 MB from dl-cdn.alpinelinux.org | `alpine-3.25` |

Apple's machines boot an image's own init system, so Quayside offers Alpine there, pinned by its digest. **Review** then lists each step with the command it runs, before anything changes.

::shot machine-new | New Machine's review: every step and command, before anything changes

For a WSL distro, **Create Distro**:

1. Downloads the file into Quayside's data folder, or uses the one it downloaded before. A download that stalls for a minute stops, and **Cancel** stops it at any point.
2. Checks the file's SHA-256 against the pinned one. When they differ, Quayside deletes the file and stops before importing anything, and the step names both hashes.
3. Imports it with `wsl --import` as WSL 2, into a folder of its own in Quayside's data folder, or the empty folder you chose with **Choose Where Its Disk Goes**. Quayside feeds WSL the file itself and checks its SHA-256 again as it goes, holding back the end until it matches, so a file swapped after the check is never imported whole.
4. Makes your user, with `sudo` that doesn't ask for a password (give it one later with `passwd`), and makes the distro start as that user. Leave the user empty to start as root.

Each step shows how long it took, and the download shows its bytes, speed and time left. The run keeps going when you close the dialog: **Activity** shows it with **Cancel**, and the machine's row shows how far it got. When a step fails or you cancel, Quayside removes the half-made distro and its folder.

::shot machine-create | ubuntu made, with Open Terminal and Turn On Docker

**Turn On Docker** opens [Settings > WSL distros](/docs/wsl-integration), where Docker inside the new distro can use the engine selected in Quayside. A Lima instance is made with `limactl create` from its template and started, which downloads the image the template pins; Apple's with `container machine create`.

## Use a machine

A machine's page has its facts, its snapshots, and a terminal. The **Terminal** tab opens a shell as `wsl -d <name>`, `limactl shell`, `podman machine ssh` or `container machine run` does; opening one in a stopped WSL distro starts it. **Open Files** shows a WSL distro's files in File Explorer, through `\\wsl.localhost`. **Make Default** makes a distro the one `wsl` opens, or an Apple machine the one `container machine run` uses.

**Duplicate** copies a WSL distro into a new one that starts as the same user, piping `wsl --export` into `wsl --import` without a file between them; Lima clones a stopped instance. **Delete** names the disk it removes, and asks first. A WSL distro's snapshots stay unless you check the box that deletes them too, so they can make a new distro later. Deleting a distro that had Docker turned on in Settings > WSL distros also forgets that switch.

## Snapshots

A snapshot of a WSL distro is the distro's files, exported with `wsl --export` and compressed with zstd as they stream, so nothing uncompressed lands on the drive. Snapshots go in `snapshots\wsl\<distro>` in Quayside's data folder, named for when they were taken, with your note. The box that stops the distro while it copies stops it first and starts it again after, so a program writing meanwhile can't leave half a change in the copy.

::shot machine-snapshots | A distro's snapshots, newest first, with how many it keeps

Each machine keeps the newest five snapshots unless you choose otherwise: 1, 3, 5, 10 or all of them, on its Snapshots tab or for every machine in **Settings** > **Linux machines**. The slots beside the choice fill as snapshots are taken, and the one that goes next says so. Removing a snapshot deletes its file. A snapshot an agent takes only ever pushes out another agent's: when the slots are full of yours, Quayside keeps them all and says how many it has over the count.

**Restore** puts a snapshot back:

| Choice | Does |
|---|---|
| As a new WSL distro | Imports the snapshot under a new name. The distro you took it from stays as it is |
| In place | Removes the distro's disk and imports the snapshot under the same name, in the same folder, as the same user and the default again if it was. The box that keeps a snapshot of it as it is now, checked by default, takes one first; if the restore fails, Quayside puts that one back |

::shot machine-restore | Restoring in place, keeping a snapshot of the distro as it is now

Quayside keeps each snapshot's SHA-256, taken as it wrote the file, in `machines.json`, and checks it when you restore: in place, before it removes anything, and again as WSL reads the file. A snapshot whose file changed since, such as one another account on the computer swapped, isn't restored, and the step says so. Take a new one, or restore another. Snapshots taken before Quayside kept a hash restore as before.

::shot sec-review-4-changed | Restoring in place stops at its first step, Check the snapshot, since the file changed after Quayside took it, and skips the rest

Docker inside a distro, turned on in Settings > WSL distros after the snapshot was taken, isn't in the snapshot's files. Restoring in place turns the switch off and says so, so turn it on again there.

Lima keeps its own snapshots inside each QEMU instance (`limactl snapshot`), and restores them in place only; instances on Apple's Virtualization framework (vz) have none. Quayside removes only the ones it took when it keeps the newest, and the tag of one an agent took ends in `-agent`, so an agent's snapshot pushes out only another agent's there too. Apple's container machines and Podman machines have no snapshots.

## From the command line and agents

`quayside machines` lists them, and starts, stops or snapshots one by name:

```sh
quayside machines
quayside machines start Ubuntu-24.04
quayside machines snapshot Ubuntu-24.04 --note "Before the upgrade" --stop
```

Agents connected to the [MCP server](/docs/mcp-server) get `list_machines` and `machine_action` (start, stop or snapshot) in the `machines` toolset, while the flag is on. Quayside asks you about each action on its own, so allowing an agent to start a machine for the session doesn't let it stop one or take a snapshot. When an agent's snapshot would push out an older one an agent took, the prompt names the one it deletes and asks every time. A snapshot an agent takes says so on the machine's rail. [Command line](/docs/command-line) and [MCP server](/docs/mcp-server) have the details.

::shot sec-review-4-agent-prompt | An agent asks to take a snapshot of Ubuntu-24.04, and the prompt says it deletes the snapshot from 18 December, which an agent took, with Deny focused and no choice to allow it for the session

## Files Quayside keeps

| What | Where, in Quayside's data folder |
|---|---|
| Downloaded root file systems | `machines\downloads` |
| Disks of distros Quayside made | `machines\wsl\<name>` |
| Snapshots | `snapshots\wsl\<name>` |
| What it made, its snapshots, each one's SHA-256 and how many each keeps | `machines.json` |

When you choose a data folder in [Storage](/docs/storage#permissions-on-quaysides-folders), the `machines` and `snapshots` folders Quayside makes in it are readable only by you, SYSTEM and administrators, since a snapshot holds everything in a distro, keys included.

Turning the flag off leaves your machines and snapshots as they are. Delete snapshots from a machine's page, or with the machine.
