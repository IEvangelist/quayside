---
title: Images
description: The images on your engine with their sizes and usage, and how to pull, tag, push, save, load and clean them up.
share: Pull, tag, push and clean up your images
---

The Images page lists every image on the active engine with its tag, size, age and how many containers use it. Open it from **Images** in the sidebar, with <kbd>Ctrl</kbd> <kbd>2</kbd>, or with **Go to Images** in the [command palette](/docs/command-palette). Open a row to see the image's [details](/docs/image-details).

::shot images | The Images page with ten images and an untagged previous build

## The list

| Column | Shows |
|---|---|
| Image | The repository, with a registry host like `ghcr.io/` set apart. An image with no name shows as *Untagged* |
| Tag | The tag, or a dash when there isn't one |
| Runs Here | On [Windows containers](/docs/engines#windows-containers): whether the image's Windows build runs on this PC, *Runs here*, *Needs Hyper-V* (*Hyper-V only* once Hyper-V is on) or *Won't run here*, with the release it was built for and the reason on hover |
| Updates | Once images have been checked: *Up to date*, *Update available* with how long ago it was published, *Built here*, or *Can't check* with the reason on hover |
| ID | The image ID |
| Size | The image's size on disk |
| Created | How long ago the image was built, with the exact time on hover |
| In Use | How many containers use the image, or *Unused* |

Every column sorts. <kbd>Ctrl</kbd> <kbd>F</kbd> filters by name, tag or ID, and **All**, **In Use**, **Unused** and **Has Update** narrow the list to the images containers use or don't, or the ones with a newer image published.

The list follows the engine's events and reads itself again when you come back to Quayside from another window, if it's more than 30 seconds old, so images you pull or load in a terminal show up. Beside the header's refresh button is when the list was last read; the button, or <kbd>F5</kbd>, reads it again now, and says **Refreshed** when it's done even if nothing changed. On pages without the button, <kbd>F5</kbd> says so in a short notification. The Containers, Apps, Pods, Volumes, Networks and Security pages have the same button.

The **Run** button on a row opens the Run a Container dialog (see [Containers](/docs/containers)). The row menu holds **Run…**, **Pull Again**, **Check for Update** (**Review Update** once one is found), **Copy Reference** (**Copy ID** for an untagged image), **Tag…**, **Push**, **Save to File…** and **Remove…**. Tagging, pushing and saving need a name, so an untagged image can't use them. Tick the checkboxes to **Update…**, **Save to File…** or **Remove…** several images at once.

On Windows containers, an image built for an older Windows build than this PC's runs only with Hyper-V isolation, and one built for a newer build doesn't run at all. Quayside reads each image's build once, from the engine, and keeps it.

::shot windows-images | Images on Windows containers, with whether each one's Windows build runs on this PC

::engines Image list, remove, prune

## Pull an image

**Pull Image** in the header, <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>D</kbd> anywhere in the app, or **Pull an Image…** in the command palette opens the Pull an Image dialog. Type two or more characters to search Docker Hub, Quay and Microsoft's registry together. With **All** chosen, each registry shows its top four results and **Show all** lists the rest. Choose one registry to search only that one; Quayside remembers the choice. Docker Hub results mark official images, and results show stars and pulls where the registry reports them.

::shot pull-dialog | Searching for redis on Docker Hub and Quay

Choosing a result lists its tags under the search box, with a filter once there are more than 12. The pull button names exactly what it pulls, like **Pull redis:7-alpine**. If you leave the tag off and the repository has no `latest` tag, as with most of Microsoft's, Quayside pulls the newest tag instead and says which.

**Pull and Run** beside it starts the same pull and opens the [Run a Container](/docs/containers#run-a-container) dialog at once, so you can set the name and ports while the image downloads. **Run Container** waits for the pull to finish before it starts the container.

For any other registry, type the full name, like `ghcr.io/org/app`, and the dialog lists its tags. GitHub's registry has no search, but typing `ghcr.io/owner/` lists that user's or organization's container packages. That uses your GitHub CLI sign-in with the `read:packages` scope; without it, the dialog shows the `gh` command to run, with a copy button.

::engines Image search in Pull

### Follow a pull

The [Activity](/docs/activity) panel opens as a pull starts, and you can close it and keep working (<kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>A</kbd> brings it back). It shows the percentage done, the bytes downloaded out of the total, and a bar for each layer as it waits, downloads, verifies and extracts. The cancel button beside the pull stops it. When the pull finishes, its notification offers **Run…** for the image. When a registry refuses a pull because it needs a sign-in, the notification offers **Sign In…**.

::shot activity | Pulling node:24-alpine, with a bar for each layer

::engines Image pull with live

## Check for updates

A tag such as `postgres:17` moves when its publisher ships a fix, but the copy on your engine stays where it was pulled. **Check for Updates** in the header asks each tagged image's registry which digest the tag names now and compares it with the one your copy was pulled as. Nothing is downloaded: Quayside reads the tag's manifest with a `HEAD` request (Docker Hub doesn't count those against its pull limit), four images at a time, and on Docker Hub asks its API when the tag was pushed. Answers are kept for 6 hours, so checking again soon after reads them from disk.

::shot images-updates | The Images page after a check, with updates for postgres, nginx and a Chainguard image, and the rest up to date or built here

Results fill in the **Updates** column as they arrive:

| Word | Means |
|---|---|
| *Up to date* | The tag still names the image you have |
| *Update available* | The tag names a newer image, published the time shown under it |
| *Built here* | The image was built or loaded on this computer, so there's no registry copy to compare with |
| *Can't check* | The registry wants a sign-in, no longer has the tag, or didn't answer. Hover for which, and sign in under [Settings](/docs/settings) > Registries when it asks |

**Has Update** keeps only the images with an update. **Review Update** in a row's menu, or the lamp itself, opens the image's [Updates tab](/docs/image-details#updates), which shows what the update changes and who signed it before you take it. Selecting several images and choosing **Update…** pulls each new image and keeps the previous one; containers keep running on the current image until you recreate them from each image's Updates tab.

A container whose image has an update shows **UPDATE** beside its image on the [Containers](/docs/containers) page, and [insights](/docs/ai#insights) mention updates that fix critical vulnerabilities or drop a signature the current image has.

Quayside checks only when you ask, unless you turn on automatic checks under [Settings](/docs/settings#images) > Images: daily or weekly, while the window is idle, as a job in [Activity](/docs/activity) that tells you about updates it hadn't seen before. In a terminal, `quayside images updates` runs the same check and prints the results, or JSON for scripts (see [Command line](/docs/command-line#check-images-for-updates)).

::engines Image updates

## Tag and push

**Tag…** opens Tag an Image, which adds another name for the same image without copying anything. To push, the new name needs the registry and your account in it, like `ghcr.io/you/app:1.0`, or `you/app:1.0` for Docker Hub.

**Push** uploads the image with a bar for each layer in Activity. Docker Hub only accepts images under your own account, so pushing a name like `nginx:latest` stops before it starts and offers **Tag…** instead. Sign in to registries in [Settings](/docs/settings) under Registries. A push the registry refuses also offers **Sign In…**.

::engines Tag and push

## Save, load and import

**Save to File…** writes one image, or all the selected ones, to a single `.tar` archive. When it's done, **Show in Folder** opens it in File Explorer. The **Import** menu in the header reads archives back in:

| Choice | Takes | Makes |
|---|---|---|
| **Load Image Archive…** | A `.tar`, `.gz` or `.tgz` made with Save | The images in the archive, with their names and layers |
| **Import Filesystem Tarball…** | A root filesystem, such as one exported from a container | A single-layer image, named from the file unless you change it |

Saving, loading and importing run in Activity, where you can cancel them.

::engines Save, load and import

## Remove and clean up

**Remove…** asks first and reminds you that you can pull the image again later. An image a container uses can't be removed, so its menu item is disabled and marked *In use*. Removing several selected images lists each one with its size. Pinned images and images a container uses stay in that list with the reason, such as *In use by shop-api-1, so it stays*, and aren't removed. If none of the selection can go, a notification says so instead.

**Clean Up** in the header removes images in bulk:

| Choice | Removes | Keeps |
|---|---|---|
| **Remove Untagged Images…** | Images with no name or tag, such as earlier builds of an image | Tagged images, anything a container uses, and the version an update replaced while it's kept for Roll Back |
| **Remove Unused Images…** | Every image no container uses, tagged or not | Images that containers use, pinned images, and the version an update replaced while it's kept for Roll Back |

The confirmation lists every image the choice would remove, each with its size and the total, then the images it leaves, each with the reason. Confirming removes exactly the images listed, and the notification gives how many went and the space freed, such as *Removed 3 images, freed 387 MB*. An image's size counts every layer in it, so images that share layers free less than their sizes add up to.

::shot cleanup-images | Remove 3 unused images? lists an untagged build at 170 MB, node:22-alpine at 146 MB and python:3.12-slim at 71.2 MB, then the pinned Aspire dashboard and the images containers use, each with why it stays, and a total of 387 MB

With no untagged images, **Remove Untagged Images…** is greyed out and marked *None untagged*. With no images at all, **Clean Up** stays dimmed in its place, and its tooltip says why.

The [Storage](/docs/storage) page shows how much space unused images take.

## Pin an image

Pin an image you want to keep, such as a base image you build on, and Quayside won't delete it. Choose **Pin** from its **More actions** menu, or from the menu on its details page. A pin mark appears beside its name, and the details page says *Pinned*.

A pin covers the whole repository on every engine, so `postgres:17` and `postgres:18` are both kept, and a newer pull stays pinned. While an image is pinned, its **Remove…** item is disabled and marked *Pinned*. **Remove Unused Images…**, here and on the [Storage](/docs/storage) page, lists it with *Pinned, so it stays* and keeps it. Removing several selected images skips it. [Ask Quayside](/docs/ai) and agents connected over [MCP](/docs/mcp-server) can't remove it, and **Free Up Space** doesn't suggest it.

Quayside pins `mcr.microsoft.com/aspire/nightly/dashboard` itself, because it runs the Aspire dashboard to show its own traces, logs and metrics. Its mark reads *Pinned by Quayside*. You can still choose **Unpin**: Quayside asks first, then lets cleanups remove it. **Pin** puts it back.

**Unpin** lets Remove and Clean Up delete an image again. Pins are saved in `pins.json` in Quayside's data folder.

### The version an update replaced

When you update an image, Quayside keeps the version it replaced for 7 days so you can [roll back](/docs/image-details#roll-back). It usually shows as *Untagged*, with a pin mark that says until when it's kept and which update it belongs to. Cleanups leave it alone, **Remove…** is disabled, and agents can't remove it. **Stop Keeping…** in its menu asks first, then lets it go: rolling back still works afterwards, by pulling that version again from its registry.
