---
title: Privacy
description: What Quayside keeps on your PC, which services it contacts and when, and what it never collects.
share: Quayside collects nothing about you
---

Quayside has no accounts, no telemetry, no analytics and no crash reporting. It doesn't send anything about you or how you use it to David Pine, the Quayside project or anyone else. It will not transfer any information to other networked systems unless specifically requested by the user or the person installing or operating it. This page lists everything it keeps on your PC and every service it contacts.

This policy covers the Quayside desktop app and this website. Last updated December 28, 2026.

## Data on your PC

Quayside keeps its settings, the registries you've used and its own logs in its data and log folders, listed under [Files Quayside keeps](/docs/install#files-quayside-keeps). The logs record each engine command and registry request with its duration and outcome, and keep the last week. Quayside masks passwords, tokens, environment variables, build arguments and URL parameters before it writes a log line, as [Diagnostics](/docs/diagnostics) describes. Which [Labs](/docs/labs) features you turned on is in `features.json` in the data folder.

When your organization manages Quayside, the policy it deploys ([managed settings](/docs/managed-settings)) stays on your computer. Quayside reads it and doesn't send it anywhere. **View Policy** and support bundles show it with its secret values masked.

[Organization reporting](/docs/managed-settings#organization-reporting) is off until you turn it on in Labs, or your organization's policy turns it on. Then Quayside sends a summary to the collector the policy names, on its schedule: Quayside's version, the OS and processor, the engines and their versions, counts of containers, images, volumes and apps, how many images and containers fall outside the policy, the Labs features turned on, and vulnerability totals per image digest, with a random ID for this install. Your computer's name, your user name and image names go only when the policy sets `reporting.includeNames`. Quayside keeps the last 10 reports, each exactly as it went, in `org-reports.json` in the data folder, and **Settings** > **Organization** shows them; the headers' values aren't kept.

When your organization requires [signed images](/docs/managed-settings#signed-images), `org-signatures.json` in the data folder keeps the images cosign verified for 7 days: each one's reference, digest, signer and when it was checked. An [offline bundle](/docs/offline) you install records what it put where in the data folder's `offline` folder, which also keeps the bundle's downloads and images.

Keys you give Quayside, such as an AI provider's API key or a proxy's password, go to your operating system's credential store (Windows Credential Manager on Windows). Registry sign-ins stay with the engine and Docker's credential helpers; Quayside borrows a token for each request and doesn't save it.

[Network settings](/docs/network-settings) keep the proxy mode, proxy addresses and the proxy's user name in `network.json` in Quayside's data folder, and certificates you add as files beside it. Certificates are public, so they aren't in the credential store.

A [debug shell](/docs/container-details#debug-shells) that copies BusyBox into a container keeps the BusyBox it downloaded in Quayside's tools folder, and notes what it has to remove later in `debug-shells.json` in the data folder: the engine, the container's ID and the folder, until they're gone.

When you turn Docker on in a [WSL distro](/docs/wsl-integration), Quayside writes its relay and a few settings files into that distro, lists each one first, and records them in `wsl-integration.json` in its data folder so turning the distro off removes them. The relay passes requests from the distro to Quayside on your PC and doesn't connect anywhere else.

When another program holds Quayside's [Docker API pipe](/docs/docker-api#a-pipe-someone-else-holds), Quayside serves on a pipe named with a random suffix and keeps that suffix in `docker-pipe.json` in the data folder. Settings names who holds a pipe; Quayside's log records only what kind of holder it is, never the account's or the program's name.

[Templates](/docs/templates) list what you launched in `templates.json` in the data folder: the engine, names, ports, volumes and the values that aren't secret. The passwords Quayside makes for a launch, and a token you paste in, go to the credential store. A template that runs as an app keeps its Compose file in the data folder's `templates` folder, without them.

A [Podman secret](/docs/podman#secrets) you create in Quayside goes to Podman on its standard input and nowhere else: Quayside doesn't save it, log it or show it again. Kubernetes YAML you play on Podman goes to Podman in a file only you can read, in the `tmp` folder of Quayside's data folder, and Quayside deletes it when the play ends, however it ends. For Podman on a [remote engine](/docs/engines#remote-engines), it goes over the SSH connection instead, with no file.

[Parallel stacks](/docs/apps#parallel-stacks) keep each stack with its app in `apps.json` in the data folder: the repository's and the worktree's folders, the branch, the host ports it was given, and its networks and volumes. **Copy Compose Command** writes a stack's Compose override to the data folder's `stacks` folder, with the same names, ports and folders. **Remove Stack and Its Volumes** deletes both, and nothing about a stack leaves your PC.

The [change timeline](/docs/app-details#timeline), once you turn it on in Labs, keeps a file for each app and container in the `timeline` folder of Quayside's data folder, in a folder for each engine and each remote engine you use: up to 5 MB each, with entries for 30 days. An entry holds what happened, when and who did it: the container, app and service names, image references and IDs, exit codes, the name an agent gave, and compose file diffs with environment values masked. For each app it also keeps a copy of the compose file as Quayside last read and applied it, masked the same way, to show what changed since. While the change timeline is off, Quayside records nothing. Turning it off offers to delete what it kept, **Clear…** on a Timeline tab deletes one timeline, and deleting the `timeline` folder deletes them all.

[Save points and backups](/docs/volumes#save-points) are listed in `savepoints.json` in the data folder: each save point's volume, size and why it was taken, where each backup went, the schedules, and an id for each backup passphrase you kept. The passphrases themselves go to the credential store. A backup's manifest and a registry backup's annotations hold the volume's name, labels and sizes, never a passphrase.

[Remote engines](/docs/engines#remote-engines) you add are listed in `remote-engines.json` in the data folder: each one's name, host, user and port, the path of the key file when you chose one, never the key itself, and the apps whose ports you keep forwarded to this computer. Host keys you trust go to Quayside's own `known_hosts` file in the data folder's `remote` folder. For your terminal, Quayside writes a Docker context or a Podman connection for each engine where Docker and Podman keep theirs, and removes it with the engine.

[Saved queries](/docs/container-details#saved-queries) are in `log-queries.json` in the data folder: each query's name, its text and the app or container it belongs to. Queries themselves run on your PC, over the lines a Logs tab holds, and log lines aren't written anywhere.

[Alert rules](/docs/container-details#alert-rules), with **Log alert rules** on in Labs, are in `log-alerts.json` in the data folder: each rule's name, query, threshold, what it watches (an app, a container, a pod, a Kubernetes app, or a dev container by its folder and configuration file), and its webhook's host. A webhook's whole address goes to the credential store, since it usually holds a secret. What rules matched and when they fired stays in memory and goes when Quayside closes. While the flag is off, nothing follows logs for rules.

[Energy estimates](/docs/container-details#energy), with **Energy estimates** on in Labs, read counters this computer keeps: the name and CPU time of each running process, of which Quayside keeps only the engines', the battery's charge and discharge rate, and the processor's or a process's energy where the OS counts it. Quayside reads them as your user, keeps the last hour of figures in memory and writes nothing down. While the flag is off, nothing is read.

[Local domains](/docs/local-domains), once you turn them on in Labs, keep their certificate authority's certificate and when it was made in `local-domains.json` in the data folder, and the certificate again as `local-domains-ca.pem`. Its key goes to the credential store and is never written to a file. Quayside adds the certificate to your system's trusted roots only when you select **Trust…** and agree, and **Remove…** takes it out of them, then deletes its key and its certificate. Certificates for each name are signed in memory and never saved.

[Quayside's cluster](/docs/kubernetes#quaysides-cluster) keeps how you set it up in `kube-cluster.json` in the data folder: where it runs, its k3s version, its engine, agents and ports. The k3d and Helm it downloads go in Quayside's tools folder, and charts Helm reads for a preview or a values check are cached in the data folder's `helm-charts` folder. Helm keeps its own repository list and cache where it always does.

To measure [WSL's disks and memory](/docs/storage#wsl-disks), Quayside reads each disk's size and runs `df` and reads the memory figures inside the running distros, except Docker Desktop's and other programs' own distros, as your user and changing nothing. It writes `.wslconfig` in your user folder only when you save a change you've seen as a diff. While **Compact Now** runs, it keeps the step it's on in the data folder's `wsl-compact` folder, and disks waiting for **Compact When Idle** are kept in Quayside's window storage on your PC.

[Resource saver](/docs/engines#resource-saver) keeps its idle times and switches in `resource-saver.json` in the data folder. It notes the program that woke the engine, such as `docker`, from the process that opened the Docker API's pipe or socket, and keeps the last ten wakes in memory only.

The folders you open as [dev containers](/docs/dev-containers), and the ones you rebuild, are listed in `devcontainers.json` in the data folder: each folder, its devcontainer.json and when you opened it, up to 30. **Forget** takes one off. Quayside reads a dev container's devcontainer.json to show it, and never reads or sends the values of the environment variables it sets.

[Sandboxes](/docs/sandboxes) are listed in `sandboxes.json` in the data folder: each one's name, image, hosts, folders, ports, limits and snapshots, and the names of the keys it gets. The keys themselves go to the credential store. Each sandbox's flight record is a file of up to 4 MB in the data folder's `sandboxes` folder: the commands run in it with the end of their output, agents' calls to its tools, the hosts it reached through its gateway with the bytes, the names of files changed in its writable folders, and its CPU and memory. Key values are masked before anything is written, and deleting the sandbox deletes its record. A sandbox's own requests go through its gateway to the hosts you listed; Quayside reads the gateway's log on your PC and sends it nowhere.
[Quayside extensions](/docs/extension-api), with **Quayside extensions** on in Labs, are listed in `quayside-extensions/registry.json` in the data folder: each one's manifest, where it came from (its folder, or its image and digest), the permissions you allowed and whether it's on. Quayside copies the files of an extension installed from an image into that folder's `installed` folder; one installed from a folder is read where it is. What an extension's page stores, it keeps in its own browser storage, apart from Quayside's and every other extension's. Each call its page makes to Quayside is in the call log with secrets masked, as Quayside's own calls are.

A [microVM sandbox](/docs/sandboxes#microvms-on-windows) keeps its disk, its snapshots and its VM's log in the data folder's `microvm` folder, and the runtime Quayside downloaded for it in `microvm\runtime`. Deleting the sandbox deletes its disk, snapshots and log, and **Remove Runtime** deletes the runtime. Its requests go through a proxy inside Quayside, on 127.0.0.1, to the hosts you listed, and the proxy's record of them stays in the sandbox's flight record.

[Test sessions](/docs/testcontainers) are in `testcontainers.json` in the data folder, the last 50 of them: each run's library, its folder, and each container's name, image, published ports and times, with the stable ports you added. To name a run by its folder, Quayside asks Windows or Linux which folder the test process runs in, and reads nothing else from it. Recording never looks at the bodies of Docker requests, so the environment variables and passwords tests pass to containers aren't kept. **Settings** > **Test sessions** turns recording off, and **Clear History** forgets the runs that ended.

[Linux machines](/docs/machines), with **Linux machines** on in Labs, lists your machines by reading WSL's registry entries and asking `wsl`, `limactl`, `podman machine` and `container machine` for theirs, and reads a running distro's `/etc/os-release`. It keeps in `machines.json` in the data folder what it made (each machine's image, user and when), the snapshots it took with their notes and SHA-256 hashes, and how many each machine keeps. Root file systems it downloads stay in the data folder's `machines\downloads` folder, the disks of distros it made in `machines\wsl`, and snapshots, which hold every file in the distro, in `snapshots`. In a data folder you chose, those folders are readable only by you, SYSTEM and administrators (see [Storage](/docs/storage#permissions-on-quaysides-folders)). Deleting a snapshot or a machine deletes its files; turning the flag off leaves them.

Quayside records the SHA-256 of each program it downloads into its `tools` and `ai` folders in `programs.json` in the data folder, to check the program against it when another account could have changed it, and notes there any it deleted because one did.

In the [Flatpak](/docs/install#flatpak), **Start Quayside when you sign in** asks your desktop's Background portal over the desktop's own message bus, which stays on your PC. Quayside keeps the portal's last answer in `flatpak-startup.json` in the data folder: on, off or refused, and nothing else.

[Windows containers](/docs/engines#windows-containers) note how they were set up in `windows-engine.json` in the data folder: the engine's version and SHA-256, its folders, the Windows account allowed to start its service, and whether Windows still has to restart. The engine keeps its images, containers and volumes in `C:\ProgramData\Quayside Windows Engine`.

Your containers, images, volumes and networks belong to your container engine. Quayside reads and changes them only when you ask it to, and they leave your PC through Quayside only when you back a volume up to a registry.

When a container publishes more than one port, the one you pick for **Open in Browser** is kept with the container's name in Quayside's window storage on your PC.

The Builds page remembers the Dockerfiles and the [Bake](/docs/builds#bake) files you opened, by their paths, with how many findings, targets and groups each had, in the same window storage. **Remove from list** forgets one.

A support bundle from Diagnostics is a file saved on your PC. It goes to someone only if you attach it to a bug report yourself.

[OpenTelemetry](/docs/opentelemetry) export is off until you turn it on. Then Quayside sends its call log, masked the same way, to the Aspire dashboard it runs on your PC or to the collector you name, and nowhere else.

## Services Quayside contacts

Quayside connects to these services only to do something you turned on or asked for:

| Service | When | What it sends |
|---|---|---|
| GitHub (`github.com`, `api.github.com`) | Checking for and downloading [updates](/docs/updates); downloading Trivy, Grype, Syft, cosign, the AI runtime, the dictation model, or k3d and k3s for [Quayside's cluster](/docs/kubernetes#quaysides-cluster); downloading the [microVM runtime](/docs/sandboxes#microvms-on-windows) from NVX's release, and a signed OpenVMM from Quayside's own; checking engine versions | Standard HTTPS requests. With a GitHub sign-in, your token for that request |
| Container registries (Docker Hub, `ghcr.io`, `mcr.microsoft.com`, `quay.io`, `registry.k8s.io` and any you add) | Browsing, pulling or pushing images and reading manifests in [Explore](/docs/explore); launching a [template](/docs/templates), whose images your engine pulls; setting up Quayside's cluster in containers or turning on its metrics-server, whose pinned images your engine and the cluster pull; [checking images for updates](/docs/images#check-for-updates), which reads each tag's manifest with a `HEAD` request, and previewing an update, which reads both images' manifests, configs and SBOMs; **Check Images** on a [Portability tab](/docs/app-details#remote-engines), which reads each image's manifest list to see which processors it comes for, and keeps the answer in memory for an hour | Your sign-in for that registry, if you have one, and the image names and tags being checked |
| The registries a devcontainer.json names | [Rebuilding a dev container](/docs/dev-containers#rebuild): the Dev Container CLI, which you install, pulls its image and features (usually from `mcr.microsoft.com` and `ghcr.io`) through your engine | What the CLI and your engine send for a pull. Quayside sends nothing itself |
| Docker Hub's registry (`registry-1.docker.io`) | Opening a [debug shell](/docs/container-details#debug-shells): your engine pulls the toolbox image, or Quayside downloads BusyBox for Copy In, once. Taking a [save point](/docs/volumes#save-points) or a backup the first time, when your engine pulls the BusyBox image that copies the data. The first [Network Doctor](/docs/diagnostics#network-doctor) run pulls the same BusyBox image, after asking. Starting a [sandbox](/docs/sandboxes): your engine pulls its image, the egress gateway's pinned Squid image when it has listed hosts, and the pinned BusyBox image when it has a port | Standard HTTPS requests for the pinned image or file |
| The registry you [back a volume up to](/docs/volumes#backups) | **Back Up…** to a registry, **Check Access**, and importing a backup from it | The volume's archive, encrypted when you chose a passphrase, with its name, labels and sizes, and your sign-in for that registry |
| The host you check with [Network Doctor](/docs/diagnostics#network-doctor) (`registry-1.docker.io` unless you name another) | Running Network Doctor | From a helper container and from your PC: a name lookup, a connection, a TLS handshake, one `GET` request for the address you gave, and pings of falling sizes to measure the largest packet that gets through. Nothing from your containers |
| Registry [mirrors](/docs/settings#mirrors) you or your organization set | Reading an image from a registry that has mirrors, and checking that each mirror answers when Settings > Registries opens | The names of the images Quayside reads through it, and your sign-in for the mirror, if you have one. Never your sign-in for the registry it mirrors |
| Docker Hub (`hub.docker.com`) | Searching images and the [extensions](/docs/extensions) catalog; when an update check finds a newer image there, asking when its tag was pushed | Your search terms, or the image name and tag |
| Sigstore (`tuf-repo-cdn.sigstore.dev`, `rekor.sigstore.dev` and its transparency logs) | Checking who signed an image on its [Updates tab](/docs/image-details#trust), through cosign, and before a container starts when your organization requires [signed images](/docs/managed-settings#signed-images) | The image's digest and signature, to check them against Sigstore's public trust root and transparency log. Keyless checks need these services; a check against a public key whose signatures aren't logged doesn't |
| Kubernetes (`dl.k8s.io`) | Downloading `kubectl` for [Kubernetes apps](/docs/kubernetes) | Standard HTTPS requests |
| Alpine Linux (`dl-cdn.alpinelinux.org`) | Setting up Quayside's cluster in a WSL distro | Standard HTTPS requests for the pinned file |
| Ubuntu (`releases.ubuntu.com`), Debian (`salsa.debian.org`), Fedora (`download.fedoraproject.org`) and Alpine Linux (`dl-cdn.alpinelinux.org`) | Making a WSL distro on the [Machines](/docs/machines) page from that Linux, the first time | Standard HTTPS requests for the pinned file. Lima downloads the images its templates pin, and Apple's `container` pulls its machine image from Docker Hub |
| Docker (`download.docker.com`) | Setting up [Windows containers](/docs/engines#windows-containers), which downloads Docker's Windows engine | Standard HTTPS requests for the pinned file |
| k3s (`update.k3s.io`) | Opening the k3s version picker when you set up Quayside's cluster, to say whether k3s has newer releases than Quayside knows | Standard HTTPS requests |
| Helm (`get.helm.sh`) | **Get Helm** in Settings > Kubernetes or in the cluster browser's Helm releases | Standard HTTPS requests for the pinned file |
| Artifact Hub (`artifacthub.io`) | Searching for a chart in [Install Chart…](/docs/kubernetes#helm) | Your search terms |
| Helm chart repositories and OCI registries you choose | Adding a repository, and reading, installing or upgrading a chart from it with Helm | Standard HTTPS requests from Helm. For an OCI chart, your sign-in for that registry, if you have one |
| The AI provider you choose | Asking the assistant something, once you've turned [AI](/docs/ai) on | Your question and the details of what's on screen. With **Preview requests before sending** on, you see each request first |
| Microsoft or Apple speech recognition | [Dictating](/docs/ai#dictation) a question with **Windows Speech** or **macOS Speech** | The audio of what you say. The **On-Device Model** keeps audio on your PC |
| The hosts of [remote engines](/docs/engines#remote-engines) you add | Testing one, opening the engine switcher or **Settings** > **Remote engines**, which read each one's state at most once a minute, and while one is in use. A move to or from one, while it lasts | SSH connections, signed in with your agent or the key file you chose. The engine's commands, API calls and their output go over them, and so do the files you build from, upload or copy into its containers, the images and volumes you move, and the connections to ports you forward to this computer. A test also reads the engine's `info`, and Quayside keeps what it says about the host, its processor, cgroups, runtimes and GPUs, with the engine in `remote-engines.json` |
| The webhook an alert rule names | An [alert rule](/docs/container-details#alert-rules) with a webhook fires, or you press **Send Test** | The rule's name, query and threshold, how many lines matched, when, and what it fired on: the app, pod or dev container and its folder, or the Kubernetes app with its namespace, context and pod, and the container. The matching lines, with secrets masked, only if the rule says to send them | 
| Your organization's collector (`reporting.endpoint` in its policy) | [Organization reporting](/docs/managed-settings#organization-reporting) is on: 2 minutes after Quayside starts, then on the schedule the policy sets, and when you press **Send Now** | The summary above, as OpenTelemetry metrics, with the headers the policy names |
| Your organization's tool mirror (`tools.mirror` in its policy) | Downloading the docker CLI, the scanners, cosign or Kubernetes' tools, in place of GitHub and the other hosts above | Standard HTTPS requests for the pinned files |
| Model libraries: Ollama's at `ollama.com`, Docker Hub and Hugging Face | Pulling a model on the [Models](/docs/local-models) page, or starting an app whose compose file declares models, with **Local models** on in Labs | Nothing from Quayside: Ollama or Docker Model Runner downloads the model you named. For an app with models on an engine without Model Runner, your engine also pulls Ollama's image from Docker Hub |
| The hosts a [Quayside extension](/docs/extension-api#permissions) may reach | Its page calls `net.fetch`, to a host its `network:fetch` permission names | What the extension's page puts in the request. Quayside refuses any other host, including one a redirect leads to |

::diagram privacy-services | Each service Quayside contacts, when, and what it gets

Each of these services handles requests under its own privacy policy. A local model keeps AI requests on your PC.

With [Local models](/docs/local-models) on, Quayside asks the model servers on this computer, at `127.0.0.1` and `::1` only, which models they keep, and only while the Models page or AI setup is open. **Test** sends one fixed prompt to the model you chose, on this computer. Quayside stores nothing for it: **Use for Quayside AI** saves the server and model in AI settings, as choosing them there would.

Every connection in the table goes through the proxy your network settings choose, except SSH to remote engines, which goes where `ssh` and your SSH config send it. The connection test in **Settings** > **Network**, and its check for HTTPS inspection, contact Docker Hub's registry, GitHub Container Registry and the update feed, which are already in the table. When your system's proxy settings detect a proxy automatically, finding it asks your network for a setup script, as your browser does.

Image update checks run only when you ask, unless you turn on automatic checks under **Settings** > **Images**; with them off, Quayside asks no registry about updates. What a check learned (digests, dates and results) stays in `image-updates.json` in the data folder, and signers you name for an image in `image-signers.json`.

Trivy and Grype download their vulnerability databases from their makers when they scan. Extensions you install and containers you run are separate software that can make their own network requests; Quayside doesn't control them. A [Quayside extension's](/docs/extension-api) page is the exception: it may connect only to its own address, so its requests to other hosts go through Quayside, to the hosts you allowed.

Quayside finds your [GPUs](/docs/gpus) on your PC, from Windows' list of graphics adapters, `nvidia-smi` and `/dev/dri`, and sends nothing. **Check GPU** pulls NVIDIA's CUDA image from Docker Hub only when you press **Pull and Check**, which shows its size first.

[USB devices](/docs/usb-devices) are read on your PC, from usbipd-win on Windows and `/sys` on Linux, and Quayside sends nothing about them. Installing usbipd-win contacts winget's sources, or GitHub to download its installer when you choose it, only when you press **Install**. usbipd-win's firewall rule lets computers on your local network attach a device you shared, on TCP port 3240. Which devices attach automatically stays in `usb-devices.json` in the data folder.

The [MCP server](/docs/mcp-server) listens only on your PC. An agent you connect to it sends what it reads to whichever model that agent uses.

While the [Ports](/docs/ports) page is open, Quayside connects to the ports your containers and port-forwards publish, on your PC's loopback address only, to see what answers. Those connections don't leave your PC and don't go through a proxy.

A port you [forward from a remote engine](/docs/engines#forward-ports-to-this-computer) listens on your PC's loopback addresses, `127.0.0.1` and `::1`, only, so programs on other computers can't reach it. Quayside doesn't log what goes through it.

With [local domains](/docs/local-domains) on, Quayside listens on ports 80 and 443 (or 8080 and 8443) of your PC's loopback addresses, `127.0.0.1` and `::1`, so programs on other computers can't reach it. It passes each request to the port a container publishes, on the same loopback address, and logs nothing about the requests. **Check** in **Settings** > **Local domains** opens one name through it, on your PC.

## This website

The website is static pages on GitHub Pages. It uses Google Analytics to count visits and see which pages people read: each page loads Google's tag, which sets cookies and sends Google the page address, the page you came from, your browser, your screen size and your IP address, as Google's [privacy policy](https://policies.google.com/privacy) describes. If your browser sends Do Not Track or Global Privacy Control, the tag never loads. The Quayside app has none of this. Your browser's local storage keeps your light or dark theme and your recent searches, and they stay in your browser. GitHub receives each page request, including your IP address, as its [privacy statement](https://docs.github.com/site-policy/privacy-policies/github-general-privacy-statement) describes.

## Bug reports and contributions

Issues, discussions and pull requests on [GitHub](https://github.com/IEvangelist/quayside) are public. **Report a bug** in Settings > About fills in Quayside's version, your engine and your platform, and you can edit or remove them before you submit.

## Changes and contact

Every change to this policy is in the [page's history](https://github.com/IEvangelist/quayside/commits/main/website/content/docs/privacy.md) on GitHub. Ask questions about it in a [GitHub issue](https://github.com/IEvangelist/quayside/issues).
