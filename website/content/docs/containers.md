---
title: Containers
description: The Containers list, with state lamps, ports, live CPU and memory, Compose groups, bulk actions, row menus, the Run a Container dialog, and renaming, duplicating, committing and exporting a container.
share: Every container, its health and its ports in one list
---

The Containers page lists every container on the active engine with its state, published ports and live CPU and memory use. Open it from **Containers** in the sidebar, with <kbd>Ctrl</kbd> <kbd>1</kbd>, or with **Go to Containers** in the [command palette](/docs/command-palette). Select a row to open that container's [details](/docs/container-details). **Run…** at the top right starts a new container (see [Run a container](#run-a-container)).

::shot containers | The shop app's containers grouped together, with a standalone Aspire dashboard and a stopped container below

## Columns

| Column | Shows |
|---|---|
| State | The container's lamp and the engine's status line |
| Name | The container name, with its Compose service and the first eight characters of its ID underneath, and a **GPU** chip when it has [GPUs](/docs/gpus) |
| Image | The image it runs, with **UPDATE** beside it when a [check](/docs/images#check-for-updates) found a newer image under its tag. **UPDATE** opens the image's Updates tab |
| Ports | The first two published ports and a count of the rest. While the container runs, each port is a link that opens it on `localhost` in your browser |
| CPU | Current CPU use of a running container |
| Memory | Current memory use of a running container. Hover to see it against the memory limit |
| Created | How long ago the container was created. Hover for the exact time |

In a narrow window, columns drop out in this order: Created, CPU, Ports, Memory, then Image. Drag the edge of a column header to resize it, and double-click the edge to go back to the fitted width. Without dragging, right-click a column header, or press <kbd>Shift</kbd> <kbd>F10</kbd> on it, for **Wider**, **Narrower** and **Fit to Content**. Quayside remembers the widths you set either way.

::shot column-menu | The Containers table's Image column with its header menu open: Wider, Narrower and Fit to Content

::engines List containers

## Lamps

A lamp pairs an icon shape with a word, so you can tell states apart without relying on color.

| Lamp | Shape | When |
|---|---|---|
| Running | Filled circle | Running, with no health check |
| Healthy | Circle with a check mark | Running and passing its health check |
| Starting | Spinning circle | Running, with a health check that hasn't passed yet |
| Unhealthy | Warning triangle | Running and failing its health check |
| Paused | Pause bars | Paused |
| Restarting | Spinning circle | The engine is restarting it |
| Created | Dashed circle | Created but never started |
| Exited | Empty circle | Stopped |
| Dead | Circle with an X | The engine reports it as dead |

While Quayside works on a container, its lamp spins and says what's happening, such as *Stopping…* or *Removing…*.

## Compose apps

Containers from the same Compose project sit together in a group named after the project, with a count such as *3 of 5 containers running*. The group header has **Start All**, **Stop All** and **View App**, which opens the project on the [Apps](/docs/apps) page. Select the project name to fold the group away; Quayside remembers which groups you folded. Containers that aren't part of a project come last, under **Standalone**.

## Filtering and sorting

Type in the filter box (<kbd>Ctrl</kbd> <kbd>F</kbd>) to match containers by name, image, ID, Compose project or service. **All**, **Running** and **Stopped** narrow the list by state, and **Running** includes paused and restarting containers. Select a column header to sort by it. The list starts sorted by state, with running containers first.

## Selecting containers

Tick a row's checkbox, or press <kbd>Space</kbd> on a focused row, to select it. The checkbox in a table's header selects every container in that table. A bar appears at the bottom of the page with **Start**, **Stop**, **Restart** and **Remove…** for the selection, and <kbd>Esc</kbd> clears it.

Each bulk action skips containers it doesn't apply to, so **Start** leaves running containers alone. **Remove…** lists the selected containers, one row each with its image, and asks first, then stops the running ones before removing them. If some fail, the notification lists each with the engine's error.

::engines Start, stop, restart

## Row actions

Each row has a start or stop button and a **More actions** menu, which also opens when you right-click the row or press <kbd>Shift</kbd> <kbd>F10</kbd>.

::shot containers-row-menu | A container's row menu, with Pause unavailable on WSL Containers

| Action | Does |
|---|---|
| View Logs | Opens the container's Logs tab |
| Restart | Restarts a running container |
| Pause or Resume | Freezes the container's processes, or lets them carry on |
| Kill | Ends a running container at once, without a graceful stop |
| Rename… | Gives the container a new name; see [Rename](#rename) |
| Duplicate… | Makes a copy of the container on free ports; see [Duplicate](#duplicate) |
| Commit to Image… | Saves the container's files as an image; see [Commit to an image](#commit-to-an-image) |
| Export Filesystem… | Writes the container's files to a `.tar` file; see [Export its files](#export-its-files) |
| Copy ID | Copies the full container ID |
| Remove… | Deletes the container and its writable layer after you confirm, and keeps named volumes and the image. A running container is stopped first, and the confirm button reads **Stop and Remove** |

When [AI](/docs/ai) is on, a container that stopped with an error or fails its health check also offers **Explain Why It Stopped** or **Explain Why It's Unhealthy**.

**Remove Stopped** in the page header lists every stopped container with the space its files take, and the total, then deletes them once you confirm. Their images and volumes stay. The containers of Quayside's [Kubernetes cluster](/docs/kubernetes) stay too, so a stopped cluster can start again, and the list says why. When it's done, a notification gives how many went and the space freed. With none stopped, it stays dimmed in its place, and its tooltip says *No stopped containers* when you point at it or tab to it.

> [!NOTE]
> WSL Containers can't pause containers, so on that engine **Pause** is greyed out with *Not on WSL Containers* beside it. Docker Engine and Podman can pause and resume.

::engines Pause and resume

**Rename…**, **Duplicate…**, **Commit to Image…** and **Export Filesystem…** also sit under **More** in a container's [details](/docs/container-details) header. In the [command palette](/docs/command-palette), the container whose page is open offers them first; type part of a name to find them for any other container.

## Rename

**Rename…** gives a container a new name. It keeps its ID, settings and files, and a running container keeps running. For a container that belongs to an app, the dialog warns that the app finds its containers by name, so starting the app again makes another container under the old name.

Apple's containers use their name as their ID, so on that engine **Rename…** is greyed out with *Not on Apple Containers*. WSL Containers goes on listing a renamed container under its first name; Quayside remembers the rename and shows the new one.

::engines Rename a container

## Duplicate

**Duplicate…** makes a new container with the original's settings: its image, environment, command, mounts, networks, limits, GPUs, restart policy, health check and the rest of what it was created with. Before anything changes, the dialog shows the copy:

| Part | Starts as |
|---|---|
| Name | The original's name with `-copy`, or `-copy-2` and on when that's taken |
| Ports | Each published port keeps its address, such as `127.0.0.1`, and moves to the next free host port. Change any of them, or leave one empty for whatever port is free. A port the original uses is refused |
| Volumes and folders | A named volume is shared. **Copy** gives the copy a new volume with the original's files, and **Empty** a new empty one, each under a name you can change. Folders from this computer are shared, and memory mounts and anonymous volumes start empty |
| Comes along | Everything else the copy keeps, such as its environment, user and restart policy |
| Left out | What the copy doesn't get, and why: Compose's labels, since the copy isn't part of the app, network aliases, which stay with the original, and settings Quayside doesn't carry to a new container, such as `--publish-all`, a fixed address or `--pid host` ([the list](/docs/image-details#update-and-recreate)) |

::shot container-duplicate | Duplicating the Aspire dashboard: both ports move to free host ports, and its keys volume is shared

**Start it after creating it** is ticked when the original is running. The copy is made in Activity, and the notification links to it. If a step fails, Quayside removes the copy and any volume it made for it. Sandboxes can't be duplicated, since a sandbox keeps to what you reviewed.

From a container's [Portability tab](/docs/container-details#portability), **Duplicate with This Changed…** opens the same dialog with what another engine needs under *Changed for*: its ports published on 127.0.0.1, a setting that engine refuses taken out, or a restart policy it can apply. The copy gets the changes you leave ticked.

> [!WARNING]
> Two running containers that share a volume both write to it, and two databases on one volume corrupt it. Choose **Copy** or **Empty** for a database's volume.

::engines Duplicate a container

## Commit to an image

**Commit to Image…** saves the container's files as a new image you can run, tag or push. The name starts as the container's with a `snapshot` tag, and a message and an author are optional; both show in the image's history. **Pause while saving** freezes the container while the image is written, so no file changes halfway, and it carries on after. Volumes and mounted folders aren't in the image.

::shot container-commit | Committing shop-api-1 as shop-api-1:snapshot, with a message and an author

When an image already has the name, the name moves to the new image and the old one stays under its ID. The commit runs in Activity, and the notification opens the image. Apple's containers keep no message or author, and save a running container without pausing it, so on that engine the dialog asks only for the name.

::engines Commit a container

## Export its files

**Export Filesystem…** asks where to save, then writes the container's files to a `.tar` file. The export runs in Activity, where the bar fills as bytes are written against the container's size, and **Cancel** stops it and leaves no file behind. Volumes and mounted folders aren't included. **Show in Folder** in the notification opens the folder.

::shot container-export | Exporting the Aspire dashboard's files, with the bytes written so far in Activity

To make an image from the file, use **Import Filesystem Tarball…** on the [Images](/docs/images) page. Apple's engine doesn't report a container's size, so there the bar slides while it counts the bytes written.

::engines Export a container's files

## From a terminal

[`quayside container`](/docs/command-line) renames, duplicates, commits and exports a container by its name or ID:

```sh
quayside container rename web web-old
quayside container duplicate db --volumes copy
quayside container commit web web:debug -m "With curl added"
quayside container export web web.tar
```

`duplicate` lists what the copy gets, as the dialog shows it, and asks. It takes the copy's name with `--name`, what it does with each named volume with `--volumes share`, `copy` or `empty`, and `--start` or `--no-start`; its ports move to free ones. `commit` takes the image's name, `-m` for a message, `--author` and `--no-pause`. `export` writes to the `.tar` file you name and asks before replacing one that's there. Duplicate, commit and export print what the engine does as they go, and <kbd>Ctrl</kbd> <kbd>C</kbd> cancels them.

## Run a container

**Run…** at the top right of Containers starts a new container. It lists the images already on the engine, newest first; type to narrow them, or to search Docker Hub, Quay and Microsoft's registry as the [Pull an Image](/docs/images#pull-an-image) dialog does. Choosing an image that's here opens the **Run a Container** dialog for it. For one that isn't, **Pull and Run** starts the pull in [Activity](/docs/activity) and opens the dialog at once; **Run Container** then waits for the pull to finish. With no containers yet, the middle of the page offers **Run…** and **Templates**.

::shot run-picker | Run… on Containers, listing the images on WSL Containers, newest first

::shot containers-empty | Containers with no containers yet, offering Run… and Templates

The same dialog opens from **Run…** in an image's row menu or on its page in [Images](/docs/images), on a repository in [Explore](/docs/explore), on the notification a finished pull shows, and from **Run** and an image's name in the [command palette](/docs/command-palette).

::shot run-dialog | Running nginx:1.29-alpine: a name, its published port, and More Options closed

The dialog shows **Name** and **Ports**. **More Options** holds the other sections and, while it's closed, lists them. A section that holds something shows on its own and stays: editing a container that has variables or a restart policy shows those sections without opening More Options, and a variable you add stays in view when you close it again.

::shot run-dialog-more | More Options open on the Run dialog, with environment variables, volumes, the command, limits, GPUs and the restart policy

| Field | Notes |
|---|---|
| Name | Leave it empty for a generated name |
| Ports | Filled in with the ports the image exposes. Leave the host port empty to get a free one. Quayside warns when a running container already publishes that host port or another program listens on it, and refuses a port Windows reserved, naming the range (see [Ports](/docs/ports#ports-windows-reserves)) |
| Environment variables | Names use letters, numbers and `_`, and can't start with a number |
| Volumes | A named volume or a folder on this computer, such as `C:\projects\app` on Windows, mounted at an absolute path like `/data`, or `C:\data` in a Windows container. Tick the box under **Read-only** to keep the container from writing to it |
| Command | Arguments after the image. Leave it empty for the image's default, which the dialog shows |
| Limits | CPUs, like `0.5` or `2`, and memory in whole megabytes, at least 6. Empty means no limit |
| GPUs | **None**, **All**, or **Choose** where the engine can pass GPUs one at a time, with a sentence on what **All** gives on this engine. See [GPUs](/docs/gpus) |
| Devices | While [USB devices](/docs/usb-devices) is on in Labs: a device from where the engine runs, such as a serial port at `/dev/ttyUSB0`, and where the container sees it. The devices Quayside found are a press away |
| Isolation | On [Windows containers](/docs/engines#windows-containers): **Process**, or **Hyper-V** once Hyper-V is on. The dialog says when the image's Windows build needs Hyper-V, and starts on **Hyper-V** for it when it can. A GPU reaches only a container with process isolation |
| Restart | **Never**, **On Failure**, **Unless Stopped** or **Always** |

Ports, variables and volumes each get a label over every column once they have a row, such as **Host port** and **Container port**, and the labels stay put while you type. A screen reader names each field by its column and its row's number, such as "Host port 2".

**Run Container** starts it, and the notification links to the new container. If the engine refuses, the dialog stays open with the engine's error. **Edit…** on a container's page opens the same fields for an existing container.

::engines Publish ports

::engines Bind mounts
