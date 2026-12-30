---
title: Extensions
description: Install Docker Desktop extensions from Docker Hub's Marketplace or any image, and run them on WSL Containers, Docker Engine, Podman or Apple's containers.
share: Docker Desktop extensions on every engine Quayside runs
---

Quayside runs Docker Desktop extensions: the same images Docker Desktop installs from its Marketplace, built with Docker's Extensions SDK. Each one gets a page under **Extensions** in the sidebar, and its UI shows inside Quayside. They work on every engine, WSL Containers included.

Quayside has extensions of its own too, which you can build in a folder and which get only the permissions you allow. They're in [Labs](/docs/labs), and [Extension API](/docs/extension-api) covers them.

::shot extensions-marketplace | The Marketplace, with Docker Hub's extensions and their pull counts

## Install an extension

**Extensions** > **Marketplace** lists every extension in Docker Hub's catalog, most pulled first, with each one's [pull count](#pull-counts). A check mark means Docker reviewed it. **Install** pulls the image, copies its UI and settings out of it without running it, and shows what the extension gets before anything is kept:

- whether it has a backend, and the images that backend runs
- whether the backend mounts the engine's Docker socket, which lets it control every container
- privileged containers and published ports; host namespaces (`pid`, `ipc`, `network_mode: host`), added capabilities, devices, `security_opt` and folders mounted from the host count as privileged
- programs it runs on this PC

**Install** in that dialog keeps it and starts its backend; **Cancel** deletes what was copied. To install an extension that isn't in the catalog, such as one you built, type its image in **Install from an image**. Installing an extension that's already there updates it.

Quayside refuses to install an extension whose Compose file reads files on this PC (`build`, `env_file`, `include`, `extends` from another file, or `secrets` and `configs` with a `file`), whose backend socket or service names aren't plain names, or whose UI page is outside its UI folder.

Extensions reach the engine through [Quayside's Docker API](/docs/docker-api), so it has to be on. The page offers to turn it on when it's off. The first install also downloads the docker CLI and Compose, if Quayside doesn't have them yet.

## Pull counts

Each card shows how many times the extension's image was pulled from Docker Hub. Docker Hub's catalog rounds these counts, and the most pulled extensions all read "100K+", so Quayside reads each extension's exact count from Docker Hub once the Marketplace loads, four at a time. For example, Disk Usage's card reads 2.5M pulls. Hover a count for the whole number, which is also what screen readers hear.

::shot marketplace-pulls | Exact pull counts in the Marketplace, with the whole number for Disk Usage in its tooltip

Until a card's exact count arrives, it shows the catalog's figure as Docker Hub writes it, such as "10K+ pulls". A card keeps that figure when Docker Hub has no count for the extension's repository, and shows no count when the catalog has none either. Quayside keeps the exact counts for a day, so opening the Marketplace again within a day shows them at once and asks Docker Hub nothing.

**Most Pulled** orders the cards by their exact counts, and by the catalog's figure where there's no exact count yet. Cards keep their places while counts arrive, so nothing moves under the pointer. They reorder the next time you open the Marketplace or choose a sort, or when you select **Sort Again**, which appears once the counts that arrived would change the order. **Name** sorts them alphabetically.

Docker Hub limits how many requests each network address makes in a minute. Quayside leaves 30 of them for searches in [Explore](/docs/explore), and when Docker Hub says the limit is reached, it reads no more counts until the time Docker Hub gives. The cards it didn't read keep the catalog's figure, and the Marketplace says so beside the sort. If Docker Hub can't be reached at all, every card keeps its rounded figure.

::shot marketplace-pulls-limited | Docker Hub limiting requests: the counts Quayside read are exact, and the rest keep the catalog's rounded figure

## Extension details

Select an extension's card in the Marketplace to open its page. The page shows its publisher, pull count, newest version and last update, with **Install** (or **Open** once it's installed) and **View on Docker Hub**. Below them, **Overview** has the image name, categories, the Extensions SDK version it asks for, a link to its source, screenshots, the publisher's long description and links such as documentation and support. **What's New** has the changelog for the version Install would pull, and **Versions** lists recent tags with their sizes and dates. Quayside reads all of it from Docker Hub and the labels on the extension's image, without pulling the image.

Publishers write the description and changelog in HTML. Quayside shows them as plain text, so nothing in a label runs or loads in the app. Screenshots come from Docker's own copy of each one on `desktop.docker.com`, the host Docker Desktop's Marketplace loads them from. A publisher who added no screenshots, description or changelog leaves those parts empty, and the page says so.

## Use an extension

**Installed** shows each extension with **Open**, **Restart** for one with a backend, and **Remove**. Opening one shows its UI in Quayside. An extension whose UI is a web server in its backend, like Portainer, also has **Open in Browser**.

::shot extensions-view | The Disk Usage extension open in Quayside

The calls an extension makes through `ddClient` go to Quayside:

| Call | In Quayside |
|---|---|
| `docker.cli.exec`, `listContainers`, `listImages` | Run against the engine selected in Quayside, through the Docker API. Commands that read or write files on this PC are refused: `cp` to or from a local path, builds, `save`/`export` with `--output`, `load --input`, `import` from a file, and `--config` |
| `extension.vm.cli.exec` | Runs in the extension's backend container |
| `extension.vm.service` | An HTTP request to the socket the backend listens on |
| `extension.host.cli.exec` | Runs one of the programs the extension ships for Windows, and nothing else |
| `desktopUI.toast` | A Quayside notification |
| `desktopUI.navigate` | Opens the container, image or volume in Quayside |
| `desktopUI.dialog.showOpenDialog` | Windows' file or folder picker |
| `host.openExternal` | Opens the link in your browser |

**Remove** stops the backend, deletes its volumes and the extension's files, and removes its image.

## Backends

A backend is the Compose file in the extension's image, run with Docker Compose against Quayside's Docker API. Mounts of `/var/run/docker.sock` get the engine's socket, as on Docker Desktop, and published ports reach Windows on every engine. Quayside adds a volume at `/run/guest-services` for the socket the backend listens on, and a small `alpine/socat` container that shares it. `vm.service` calls run `socat` in that container through the Docker API to reach the socket, so nothing listens on this PC for other programs or web pages to call. The backend is a Compose project named `quayside-ext-` and the extension's name, so it also shows on the [Apps](/docs/apps) page.

::diagram extension-backend | How a vm.service call reaches the backend

Each extension's UI comes from its own address, `http://<name>.localhost` on a port Quayside picks, so one extension can't read another's storage. Its frame can't open new windows or reach Quayside's own commands; everything goes through the calls above, and Quayside checks each against the extension that made it.

## Limits

- Extensions that read Docker Desktop's sign-in or change its settings don't work, since Quayside has neither.
- WSL Containers refuses privileged backends and other options it can't run, with the reason, as it does for any container.
- `/var/run/docker.sock.raw`, a path in Docker Desktop's VM, becomes the engine's socket. Other paths from that VM aren't there.
