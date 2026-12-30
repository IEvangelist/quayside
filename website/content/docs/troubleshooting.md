---
title: Troubleshooting
description: Fixes for an engine Quayside can't reach, a stuck WSL Containers session, a port Windows reserved, a Docker pipe another account holds, a remote engine that won't connect, a view that crashed, a failed update, the Flatpak, a corporate proxy, and collecting details for a bug report.
share: Get Quayside and your engine talking again
---

For a closer look at what Quayside is doing, open **Diagnostics** from the sidebar or with **Open Diagnostics** in the command palette. It runs health checks on the engine, registries, disk and logs, and keeps a call log of every engine command; [Diagnostics](/docs/diagnostics) covers it.

::shot diagnostics | Diagnostics, with health checks above the troubleshooting tools

## SmartScreen warns about the installer

The installers aren't code-signed yet, so Windows may show "Windows protected your PC" the first time you run one. Choose **More info**, then **Run anyway**. Updates don't show this prompt; see [Install](/docs/install).

## No engine is ready on the welcome screen

The welcome screen appears when Quayside has no engine to open with. Each card shows what Quayside found and one button for the next step: **Get** to install a missing engine, **Update** for one that's too old, **Start** or **Set Up** for Podman, or **Check Again**. If Docker Engine is installed in a WSL distro, start that distro, then press **Check Again**: Quayside doesn't start stopped distros on its own. [Choose an engine](/docs/engines) explains each state.

If the welcome screen says "Quayside couldn't check for engines", detection itself failed. Press **Try Again**.

## Can't reach the engine

When the engine in use stops answering, a bar above the page says **Can't reach** and the engine's name, with the reason. The lists on screen may be out of date while Quayside keeps trying to reconnect in the background.

Press **Try Again** to reconnect now instead of waiting for the next attempt. If that doesn't help, **Restart Engine** restarts the engine's VM or service. It asks first and tells you how many running containers will stop. Containers with a restart policy start again on their own; the others stay stopped until you start them.

While the engine restarts, the bar reads **Restarting** and the engine's name. Quayside reconnects as soon as the engine answers.

## The engine's session is stuck

WSL Containers sometimes reports "The group or resource is not in the correct state to perform the requested operation". Quayside shows this as "The engine's session is stuck. Restarting the engine usually fixes it." and makes **Restart Engine** the main button in the **Can't reach** bar. Press it, and Quayside ends the WSL Containers session, starts it again, and restarts once more if the session is still stuck.

## WSL Containers says a plug-in returned a fatal error

"A fatal error was returned by plugin 'DefenderforEndpointPlug-in'" means a WSL plug-in failed while WSL started a WSL Containers session. Your other WSL distros keep working, because they don't start that session. Quayside reads which plug-ins WSL loads and this PC's name, and the engine list says what went wrong, with the fix as the engine's button:

- When the PC's name has a character outside ASCII, such as an em dash in `Contoso—PC`, the button is **Rename This PC…**. The Microsoft Defender for Endpoint plug-in for WSL can't write that name ([microsoft/WSL#42539](https://github.com/microsoft/WSL/issues/42539)). Quayside suggests the closest ASCII name, Windows asks for permission, and **Restart Windows** finishes the rename.
- For other plug-in failures, when Windows Installer can repair the plug-in, the button is **Repair Plug-in**. Windows asks for permission. If your organization manages the plug-in, ask IT to repair or update it instead.

Meanwhile, **Choose Another Engine** switches to Docker Engine or Podman. Press **Check Again** once the fix is done.

## Moving an engine's data stops early

Docker Engine and Podman live in WSL distros, and WSL keeps a stopped distro's disk open until its virtual machine shuts down, about a minute after the last distro stops. When other distros are running, the VM doesn't shut down, so the move stops and names them. Stop them, or run `wsl --shutdown`, and move again.

## A WSL disk stays large after you delete files

A WSL disk grows as files are written and keeps its size after they're deleted, so pruning images frees room inside the disk but not on the drive. **Storage** > **WSL disks** shows each disk's size on the drive beside what's used inside it, and **Compact…** gives the difference back. **Make Sparse…** on an engine's own disk makes it give space back on its own from then on. [Storage](/docs/storage#wsl-disks) has the details.

If a disk still looks large after compacting, its engine wasn't running when it was compacted, so Quayside couldn't trim it first: start the engine and compact again.

## Compact Now or Make Sparse fails

- "Windows didn't get administrator approval, so nothing changed." Compacting needs administrator rights, and Windows' prompt was declined or closed. Nothing stopped; run **Compact…** again and approve the prompt.
- "WSL still has the disk open" after **Make Sparse…**: another program started a distro while WSL was shutting down. Close it, or run `wsl --shutdown`, and try again.
- "This version of WSL keeps sparse disks off for now": run `wsl --update`. **Compact…** frees the space meanwhile.
- Compacting uses `Optimize-VHD` from Hyper-V's PowerShell module, or `diskpart`, which comes with Windows. When neither is there, the disk's row says so and **Compact…** is off.

## WSL holds memory after containers stop

Linux keeps files it has read in memory as cache, and WSL holds on to that memory until the cache is dropped, so `vmmemWSL` in Task Manager can hold gigabytes while little runs. **Reclaim Now** in **Storage** > **WSL memory** gives the cache back now, and **Give memory back to Windows** in **Settings** > **WSL memory** keeps WSL doing it on its own. **Memory for WSL** caps what it can take; both apply after WSL restarts. [Storage](/docs/storage#wsl-memory) has the details.

## Energy figures stay estimates

[Energy estimates](/docs/container-details#energy) come from CPU time and a model of a 28 W laptop or 65 W desktop processor until this computer measures power. The line under a container's energy charts says when nothing measures it, and why:

| The line says | Why |
|---|---|
| "This PC has no battery to measure the processor's power with." | A desktop's figures stay estimates |
| "Quayside measures the processor's power from the battery once the load has moved enough to tell it from the screen and the rest." | Readings on battery count only once the computer has been both busy and quiet. Keep working on battery with the Stats tab open |
| "Only root can read the processor's energy counter (RAPL) on this computer." | Most Linux distros keep the counter for root since [CVE-2020-8694](https://nvd.nist.gov/vuln/detail/CVE-2020-8694), and Quayside doesn't run as root |
| "Quayside didn't find Podman's processes on this computer, so only the container is estimated." | Quayside finds an engine by its processes: WSL's and WSL Containers' VMs and Docker Desktop's and Podman's helpers on Windows, the engines' VMs on macOS, and `dockerd`, `containerd` and `conmon` with their containers on Linux. An engine in a VM it doesn't know has no chart of its own |

The status bar's note about an engine busy while idle shows only on battery, after the engine has used at least 3% of a CPU for 2 minutes with no container running. Quayside knows that nothing runs on the engine in use; on another engine, only for 30 minutes after it last listed that engine's containers.

## A request fails after switching engines

"The active engine changed before this request finished. Try again." means you switched engines while something was still running against the old one. Quayside stops that request so it can't act on the new engine, and you can run it again.

## Publishing a port fails though nothing uses it

On Windows, an engine can refuse a port with an error such as `bind: An attempt was made to access a socket in a way forbidden by its access permissions` even though no program shows as using the port. Windows NAT, the network Hyper-V, WSL and Docker share, has reserved a block of ports around it. **Check a Port…** on the [Ports](/docs/ports) page, or in the command palette, names the range and the next free port, and **Ports** > **Reserved by Windows** shows how to free the range. A port outside the range works straight away.

## A port shows No reply

*No reply* on the [Ports](/docs/ports) page means the engine accepted the connection but nothing in the container listens on that port. Check that the program in the container listens on the port you published, and on `0.0.0.0` rather than `127.0.0.1`: a server that listens only on the container's own loopback address can't be reached from outside the container. [Tracing a request](/docs/networks#tracing-a-request) to the container from another one shows which ports it listens on, and on which addresses.

On Podman the line under it can read *Nothing listens inside the container*: Podman's port forwarder accepted the connection, and the container's own TCP tables show nothing listening on that port.

## A worktree's stack won't start from a terminal

**Copy Compose Command** on a [stack's](/docs/apps#parallel-stacks) page copies a `docker compose` command that merges an override file after the app's own files. The override replaces the stack's ports with Compose's `!override` tag, which Docker Compose reads from version 2.24, so an older Compose stops before it starts anything. `docker compose version` shows which one you have. Update it, or start the stack from the Apps page, which doesn't use the override.

## A local domain doesn't open

**Settings** > **Local domains** has a checklist that stops at the step that fails, and **Check** opens a name through Quayside to show what answers. For [local domains](/docs/local-domains):

| You see | Do this |
|---|---|
| The browser warns about the certificate | Your computer doesn't trust Quayside's certificate authority yet: select **Trust…**, or on Linux run the commands the checklist shows. Restart a browser that was open while you trusted it. Firefox on Linux needs the command for its profiles |
| *Quayside couldn't keep the certificate authority's key in the credential store* | On Linux, Quayside keeps the key with a Secret Service, such as GNOME Keyring or KWallet, which has to be running and unlocked. Once it is, select **Make One** |
| Names open at port 8080 or 8443 | Another program holds port 80 or 443, and the first step names it. Close that program, or stop it listening on 80 or 443, then turn local domains off and on again |
| On Linux, HTTP doesn't listen | Linux lets a program use ports below 1024 only with a capability. Run the `setcap` command the first step shows, then turn local domains off and on again |
| *No container answers to* the name | Nothing has that name: the container stopped, publishes no web port, or another container got the name first. **Names** lists every name and what got in the way of others |
| *A label can only name hosts under…* | A `dev.quayside.domain` label names hosts only under its own app's name or its container's, so another app's names stay that app's. Name the host under the container's own app, such as `admin.docs.localhost` for the docs app |
| *Its image sets dev.quayside.domain* | The label is in the image's Dockerfile, which doesn't count. Set it where you run the container: in Compose's `labels:` or with `docker run --label` |
| *isn't answering* | The container has the name, but nothing answered at the port it publishes. Check its logs: the app may still be starting, or listen on another port |
| A program, such as an SDK, can't find the name | It asks the system, which may not know names under `.localhost`. **Show Hosts Lines…** gives the lines for the hosts file and the command that adds them |

## Corporate networks and VPNs

When containers can't reach something your computer can, run [Network Doctor](/docs/diagnostics#network-doctor) from **Diagnostics** > **Network Doctor**, or select **Run Network Doctor** on the pull or Explore error. It follows the way out from a container to the host and stops at the hop that breaks:

| Network Doctor says | Do this |
|---|---|
| Your network signs HTTPS as an authority that isn't public | **Trust…** adds it to Quayside's certificates, passes it to new containers and opens the engine's **Apply…**, after listing each change. Trust it only if it's your organization's |
| Your computer resolves a name, but where the engine runs it doesn't | Give the engine DNS servers that answer: `dnsTunneling=true` in `.wslconfig` for Docker Engine or Podman in WSL, `"dns"` in `daemon.json` for Docker Engine, `dns_servers` in `containers.conf` for Podman, or `--dns` on each WSL Containers container. The fix has the setting to copy |
| A container connects directly, but the network needs the proxy | **Turn On…** passes the proxy to new containers. Recreate containers that already exist |
| Packets over a size go missing on the way | A VPN carries smaller packets than containers send, and TLS handshakes stall. Give the containers' network the MTU the doctor found, with the snippet it shows |
| A VPN's route overlaps a container subnet | **Create a Network…** opens Create a Network with the subnet **Suggest a Free Subnet** found clear of the VPN. For the engine's default network, the fix shows the engine's setting |
| Windows reserved a published port | **Open Ports** shows the reserved ranges and how to free one |
| The Hyper-V firewall blocks WSL's outgoing connections | Ask whoever manages your PC. The step shows the setting and the command an administrator runs; Quayside doesn't ask for administrator rights |

## Containers can't reach addresses behind a VPN

A network whose subnet overlaps a route on your computer takes those addresses for itself: containers on it send traffic for them to each other, not to the VPN or the network the route leads to. Networks the engine picks on its own often land in `172.16.0.0/12`, which corporate VPNs use too. Create the network again on a free subnet: **Suggest a Free Subnet** in [Create a Network](/docs/networks#picking-a-subnet) picks one no network or route here uses, VPN routes included. For a Compose app, set the subnet of its network in the compose file. A VPN you connect after creating the network can take the same addresses, so open the dialog again to see what's in use now.

"Another network already uses addresses in …" means the engine refused a subnet another of its networks has, which `docker` says as "Pool overlaps with other one on this address space". Pick another subnet, or let Suggest find one.

## A page shows "This view hit a problem"

One page crashed while drawing, and the sidebar, title bar, status bar and other pages keep working. **Reload View** tries the page again, as does moving to another page and back. **Copy Details** copies the Quayside version, the page and the error for a bug report.

If the whole window shows "Quayside hit a problem", press **Reload Quayside**. If it keeps happening, use **Copy Details** and include the text in a bug report.

## Quayside closes with "Quayside couldn't keep running"

Quayside shows this message box before it exits after an internal error. If the details mention `0x8007139F`, another copy of Quayside is using its data folder: close it (check the notification area), then open Quayside again. For anything else, report it on [GitHub](https://github.com/IEvangelist/quayside/issues) with the details from the message.

## An update won't download or install

"Couldn't reach the update server. Check your connection." means Quayside couldn't reach GitHub. "There's no release on this channel yet." means the channel you picked has nothing published. A failed download or install leaves your current version in place, and the update dialog's **Try Again** downloads it again. See [Updates](/docs/updates).

## An image says "Can't check"

Hover the lamp in the Images page's **Updates** column, or open the image's [Updates tab](/docs/image-details#updates), for the reason:

| The reason says | Do this |
|---|---|
| The registry wants a sign-in | Sign in under **Settings** > **Registries**, then **Check Again**. Docker Hub answers a private repository the same way it answers one that doesn't exist, so an official image it says isn't there really isn't |
| There's no such tag any more | The publisher removed or renamed the tag. Pull the tag you want instead |
| The registry didn't answer within 30 seconds, or answered with an error | Try again later. Behind a company network, run the connection test in **Settings** > **Network** (below) |
| The registry is limiting requests | Wait a while, or sign in: registries allow signed-in accounts more |

*Built here* isn't a problem: an image you built or loaded has no registry copy to compare with.

## A signature check fails

The Trust panel on an image's Updates tab names the reason under its lamp. "Not signed by the expected signer" names who did sign; if you set the signer yourself with **Expect a Signer…**, check it with the publisher, or **Forget** it to go back to Quayside's list. "Couldn't read its signatures" means the registry refused cosign: sign in to it under **Settings** > **Registries**. For Docker Hardened Images, sign in to both `dhi.io` and `registry.scout.docker.com`, where Docker keeps their signatures. Keyless checks need Sigstore's public services (`tuf-repo-cdn.sigstore.dev` and `rekor.sigstore.dev`), so a network that blocks them fails the check.

*Signed (signer not verified)* means cosign verified a signature, but none of the identities the image's signatures claim checked out by name, so Quayside names no signer. Choose **Expect a Signer…** with the identity and issuer the publisher gives.

## Your organization doesn't allow an image

"Your organization doesn't allow images from docker.io (registries.allow)" means your organization's policy [limits the registries](/docs/managed-settings#allowed-registries) Quayside pulls from, and the image's registry isn't one of them. **Settings** > **Organization** lists the registries it allows, and **Check an image** there tries a name before you pull. Look for the same image on an allowed registry, such as a copy your organization keeps in its own, or ask IT to add the registry. An image already on the engine still runs. "Windows doesn't allow WSL Containers to use images from …" comes from Windows' own list for WSL Containers, which IT sets with Intune or Group Policy; other engines aren't limited by it.

When the policy requires [signed images](/docs/managed-settings#signed-images), a container from an image cosign can't verify doesn't start, and the error says why. An image built on this computer or loaded from a file has no registry signature, so push it to a registry your organization signs from and pull it back.

## The Docker API refuses a request

When your organization's policy [limits registries](/docs/managed-settings#allowed-registries) or requires signed images, Quayside reads each [Docker API](/docs/docker-api) request the way the engine will, and refuses one that would read differently to each: a path that names something else once its encoded `/` is decoded, a `\` in a path, a parameter such as `fromImage` given twice, a `;` in the query, or parameters sent as a form. Send the path as it is and each parameter once, in the query.

A classic build (`DOCKER_BUILDKIT=0`) whose Dockerfile Quayside can't read is refused with the reason: a link where the Dockerfile should be, a context compressed with xz, bzip2 or zstd, or a context from a URL. Send a plain or gzip tar with the Dockerfile in it, build with BuildKit, or build in Quayside.

## An offline bundle won't install

An [offline bundle](/docs/offline) that "doesn't match its checksum" was changed after Quayside made it, or didn't copy whole; Quayside installed nothing. Copy it again, or make a new one.

"This bundle isn't signed, and your organization installs only bundles signed with its key (bundles.publicKey)" means your organization's policy names the key bundles are [signed with](/docs/managed-settings#signed-offline-bundles). Ask whoever made the bundle to make it again with **Sign with a Key…** and that key. "This bundle is signed with key …" names the key it was signed with and the one the policy names. "The bundle's signature doesn't match its manifest" means the manifest changed after it was signed.

A tool or scanner that "isn't the build this Quayside uses" came from another version of Quayside, or was replaced: make the bundle with this version. So was an image that "isn't the image Quayside runs under that name", that "would load under the name …, which isn't its own", or that "isn't the image the bundle's manifest says it is". One under "a name Quayside runs images under" is an image Quayside takes only from its registry, such as `alpine:latest`. Each of these installs nothing.

An image marked **Refused** after the bundle installed is one the engine loaded as something other than the bundle's image, so Quayside removed it. Load it again with **Load Images**, or make the bundle again.

## An agent can't play Kubernetes YAML

"Agents can't play YAML that reaches past its containers" names each setting, such as `hostNetwork: true` or a `hostPath` volume, and the object it's on. Agents can run what `run_container` allows them: named volumes, the pod's own network and ports on 127.0.0.1. Take those settings out of the YAML, or play it yourself with **Play Kubernetes YAML…** on the Pods page, which lists each one before it runs.

## The Flatpak doesn't find Docker Engine or Podman

In the [Flatpak](/docs/install#flatpak), Quayside runs your engine's commands on the host through `flatpak-spawn --host`. Check that the engine answers in a terminal first, with `docker version` or `podman version`, then press **Check Again** on the welcome screen.

If it still finds nothing, the Flatpak may have lost its permission to start programs on the host. `flatpak override --user --reset io.github.ievangelist.Quayside` restores the permissions it shipped with, including talking to `org.freedesktop.Flatpak`.

## A Compose project outside your home folder fails in the Flatpak

The Flatpak sees your home folder, but not other folders such as `/srv` or `/opt`, so Quayside can't read a Compose file there or check a folder you mount from one. Move the project into your home folder, or give the Flatpak that folder too, such as `flatpak override --user --filesystem=/srv/myapp io.github.ievangelist.Quayside`.

## Start at sign-in stays off in the Flatpak

In the [Flatpak](/docs/install#flatpak), **Start Quayside when you sign in** asks your desktop's Background portal. When the switch is off with "Not available in the Flatpak", your desktop doesn't have that portal, which comes with `xdg-desktop-portal` and your desktop's portal backend, such as `xdg-desktop-portal-gnome` or `xdg-desktop-portal-kde`. Install them and sign in again, or add Quayside to your desktop's startup applications yourself with the command `flatpak run io.github.ievangelist.Quayside --minimized`.

When the switch says your desktop didn't allow it, your desktop keeps that answer and refuses again without asking. Allow Quayside to run in the background in your desktop's app settings, or run `flatpak permission-reset io.github.ievangelist.Quayside`, which makes your desktop forget every answer you gave Quayside so it asks again. Then turn the switch on.

## A quayside:// link opens nothing on Linux

Links from the docs open Quayside through the program your desktop registered for `quayside://`. `xdg-mime query default x-scheme-handler/quayside` names it: `Quayside.desktop` for the `.deb` or `.rpm`, and `quayside-handler.desktop` for the AppImage. When it names `quayside-handler.desktop` but you deleted the AppImage, or uninstalled a package up to 0.11.2 before a later version started, run the AppImage's command under [Remove your settings and data](/docs/install#remove-your-settings-and-data). A package version after 0.11.2 removes an old handler itself the next time it starts.

## Behind a corporate proxy

When pulls, Explore, update checks or downloads fail on a company network, open **Settings** > **Network** and press **Test**. It finds the proxy for Docker Hub, GitHub Container Registry and Quayside's updates, connects to each, and says what's wrong:

| The test says | Do this |
|---|---|
| Every address connects directly, and none answers | Your network needs a proxy Quayside doesn't know about. Ask your IT team for the proxy's address or its auto-config script, then choose **Manual** or **PAC Script** |
| Couldn't connect to the proxy, or couldn't find it | Check the proxy's address and port, and that you're on the office network or its VPN |
| The proxy asks for a sign-in | **Sign In to Proxy…** and enter the user name and password it expects |
| The proxy asks for Windows sign-in (NTLM or Kerberos) | Set up a relay, below |
| A certificate signed by an authority this computer doesn't trust | **Add This Certificate**, or add your company's root certificate file with **Add Certificate…** |
| The proxy wouldn't connect to an address | The proxy blocks it. Ask whoever runs the proxy to allow it |

Quayside's own connections can't sign in to a proxy with NTLM or Kerberos. A local relay such as [Px](https://github.com/genotrance/px) can: it listens on your computer, signs in to the company proxy as you, and passes connections along.

1. Install Px and start it. By default it listens on `127.0.0.1:3128` and finds the company proxy the way Windows does.
2. In **Settings** > **Network**, choose **Manual** and enter `http://127.0.0.1:3128` as the HTTP proxy.
3. Press **Test**.

The tools Quayside runs, such as `docker` and `kubectl`, get the relay too. See [Network settings](/docs/network-settings) for every setting.

### Pulls fail after the test passes

The test checks Quayside's own connections, and an engine pulls with settings of its own. When the test passes but pulls still fail, look at the engine's row under **Engines** in **Settings** > **Network**:

| The row says | Do this |
|---|---|
| **Not applied** | **Apply…**, then restart the engine when it asks |
| **Needs restart** | Restart the engine from its row. Running containers stop; ones with a restart policy start again |
| **Differs** | The engine sets its own proxy. Change it where the row says, such as Docker Desktop's **Settings** > **Resources** > **Proxies** |
| **Not supported** | WSL Containers can't take a proxy yet. Pull with Docker Engine or Podman, or on a network without a proxy |

An [insight](/docs/ai#insights) on the AI page names a pull that failed this way and opens Settings > Network. A container that fails to reach the internet itself needs **Pass the proxy to new containers**, and one that fails on a certificate needs **Trust added certificates in new containers**. Both apply to containers made after you turn them on, so recreate the container.

## A debug shell won't open

The Terminal tab's choice between Toolbox and Copy In says why a way can't work for a container. The usual reasons:

| The choice or the terminal says | Do this |
|---|---|
| WSL Containers can't start a container inside another one's processes | Use Copy In, or switch to Docker Engine or Podman for a toolbox |
| The container's root folder is read-only | Use Toolbox. On Podman, a container started with `--tmpfs /debug:exec` can use Copy In too |
| Quayside has no BusyBox for this container's platform | Copy In has BusyBox for `linux/amd64` and `linux/arm64` only. Use Toolbox |
| Apple Containers copy files in with the container's own tar | Copy In on Apple's containers needs `tar` in the image. Run the image's `:debug` tag where it has one, as distroless images do, which comes with a shell, or run the image on Docker Engine or Podman |
| Couldn't open a debug shell: Couldn't reach docker.io | Quayside downloads BusyBox, and your engine pulls the toolbox, from Docker Hub. Check **Settings** > **Network** with **Test**, as above |
| BusyBox didn't match its pinned checksum | Something changed the download on its way, often a proxy that rewrites files. Quayside discarded it; try again on another network |

If Quayside quits while a Copy In shell is open, `/.quayside-debug` stays in the container until Quayside next connects to the engine, or until the container next starts, and then Quayside removes it.

## Docker in a WSL distro doesn't answer

| `docker` in the distro says | Do this |
|---|---|
| Quayside isn't running, or its Docker API is off | Open Quayside, and check that **Settings** > **Docker API** is on |
| Cannot connect to the Docker daemon at `unix:///home/you/.quayside/docker.sock` | The relay isn't running. In a distro without systemd it starts when a shell opens, so open a new one, or run `~/.quayside/bin/quayside-wsl-relay start` |
| This distro can't start Windows programs because WSL interop is off | Remove `enabled=false` from the `[interop]` section of `/etc/wsl.conf`, then run `wsl --shutdown` in Windows |
| Quayside isn't at a path anymore | Quayside moved since you turned the distro on. In **Settings** > **WSL distros**, press **Update Relay** on the distro |

**Test** in **Settings** > **WSL distros** runs the same checks from inside the distro and names the step that fails. The relay keeps a log in the distro, `~/.quayside/relay.log`.

### Testcontainers in a distro can't reach its containers

WSL Containers publishes container ports on Windows' `127.0.0.1`, which a WSL 2 distro on WSL's default NAT networking can't reach, so Testcontainers in the distro times out waiting for Ryuk or for your container's port. Turn on mirrored networking: add `networkingMode=mirrored` under `[wsl2]` in `%UserProfile%\.wslconfig`, then run `wsl --shutdown`. Docker Desktop publishes ports inside WSL's VM, where every distro reaches them.

## Settings says another account holds a Docker pipe

**Settings** > **Docker API** warns when another account on this computer, or a sandboxed program running as you, holds `\\.\pipe\docker_engine` or `\\.\pipe\quayside-docker`. Docker tools that reach that program send it what they would send Quayside, and it can answer in Quayside's place. [A pipe someone else holds](/docs/docker-api#a-pipe-someone-else-holds) describes how Quayside tells.

1. Press **Use Quayside's Context** in the warning, or run `docker context use quayside`. The context always points at a pipe Quayside holds.
2. If you set `DOCKER_HOST` to `npipe:////./pipe/quayside-docker` yourself, set it to the address **Where clients connect** lists instead.
3. Sign the other account out, or close the program the warning names. Quayside takes the pipe within 30 seconds of it coming free, and the warning goes.

Until then, tools that look for `\\.\pipe\docker_engine` by themselves reach the other program, and Quayside can't change that.

## A resting engine doesn't wake

When [Resource saver](/docs/engines#resource-saver) can't wake the engine, the banner says it didn't wake, gives the reason the engine reported and offers **Try Again**. A Docker client's request fails after 30 seconds with the same reason, and a `quayside` command or an agent's tool after a minute.

- When it says the engine didn't wake within 30 seconds, the engine may still be starting. Try the request again in a moment, or select **Wake Now** in Quayside before a long test run.
- For Docker Engine in a WSL distro, run `wsl -d <distro>` in a terminal to see the error that kept the distro from starting.
- For a Podman machine, run `podman machine start` to see why it doesn't start.

To keep an engine up through a long job, set a longer idle time in **Settings** > **Resource saver**, or turn Resource saver off in **Settings** > **Labs**.

## A new Linux machine won't make

[New Machine](/docs/machines#make-a-machine) shows the step that failed with the reason, and removes what it had started, so you can try again with the same name.

- When the step says the download's SHA-256 isn't the pinned one, the file that arrived isn't the one Quayside pins, and Quayside deleted it before importing anything. A proxy or a security product that inspects HTTPS can hand back an error page in its place: check [Network settings](/docs/network-settings), then try again. When it happens on every network, the file at its source changed; a newer Quayside pins the new one.
- When it says the download changed while Quayside imported it, something replaced the file after Quayside checked it, and Quayside stopped the import and deleted the file. Try again to download it afresh, and keep Quayside's data folder somewhere only you can change, as [Storage](/docs/storage#permissions-on-quaysides-folders) describes.
- When it says the download stalled for a minute, nothing arrived for that long. Try again; Quayside starts the file over.
- When `wsl --import` fails, WSL itself can't make the distro. Run `wsl --update`, and check that **Virtual Machine Platform** is on in **Turn Windows features on or off**. The folder you chose for its disk has to be empty, on a drive of this computer.
- For a Lima instance, the step shows what `limactl` said last. Run `limactl start <name>` in a terminal for the whole log.

## A snapshot or restore fails

A snapshot that fails or that you cancel leaves no file behind, and the distro runs again if Quayside stopped it.

- A snapshot needs room for the compressed copy on the drive with Quayside's data folder, about a third of what the distro's files take. Remove older snapshots on its page, or keep fewer.
- When restoring in place fails after Quayside removed the distro's disk, Quayside puts back the snapshot it kept of the distro as it was, and the result says so. If that fails too, the result names the kept snapshot: restore it as a new distro from the same page.
- A distro Docker Engine runs in restores only as a new distro. Choose another distro or engine in **Settings** > **Engines** to restore it in place.
- When it says *This snapshot changed since Quayside took it*, the file no longer matches the SHA-256 Quayside recorded as it wrote it, so Quayside restored nothing and changed nothing. Something replaced or damaged the file: take a new snapshot, or restore another. A snapshot taken before Quayside recorded hashes restores without the check.

## A program Quayside downloaded was deleted

When a scan, the docker CLI or the AI runtime says it *changed since Quayside downloaded it, so Quayside deleted it rather than run it*, the program in Quayside's `tools` or `ai` folder no longer matched the SHA-256 Quayside recorded when it downloaded it. Download it again where Quayside offers it. It happens only where another account could change the folder, as [Storage](/docs/storage#permissions-on-quaysides-folders) describes, so move Quayside's data to a drive with permissions, such as an NTFS drive rather than exFAT.

## A remote engine won't connect

**Test Connection** in Add Remote Engine, or in **Edit…** on the engine in **Settings** > **Remote engines**, names the step that fails. [Remote engines](/docs/engines#remote-engines) describes each step.

| The test says | Do this |
|---|---|
| _host_ offered a host key nothing on this computer trusts yet | Compare the fingerprint it shows with the host's own (`ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub` on the host), then press **Trust and Test Again** |
| _host_'s host key isn't the one this computer trusts for it | If the host was reinstalled, remove its old key from the `known_hosts` file ssh names, then test again. If it wasn't, don't connect |
| _host_ didn't accept the key | Put your public key in `~/.ssh/authorized_keys` on the host, for the user you connect as, or add your key to the agent with `ssh-add` |
| The key needs its passphrase, and Quayside never asks for one | Run `ssh-add` with the key, which asks for the passphrase once, then sign in with **SSH agent** |
| ssh won't use the key because other accounts can read it | On Windows, the test shows an `icacls` command that gives only your account access. On macOS and Linux, run `chmod 600` on the key |
| The login shell on _host_ changed a word Quayside sent | Quayside quotes each word of a command for sh, bash, zsh, dash and fish. Make one of them the account's login shell, for example with `chsh -s /bin/bash`, then test again |
| Windows' OpenSSH Authentication Agent service is disabled | An administrator can start it with the command the test shows. A key without a passphrase works without it, under **Key file** |
| There's no `docker` command on _host_, at least not on the `PATH` SSH sessions get | Install the engine there. SSH runs commands without your login profile, so a `docker` your profile adds to `PATH` isn't found: link it into `/usr/local/bin` |
| The docker CLI there can't open the daemon's socket | Add the user you connect as to the `docker` group (`sudo usermod -aG docker dev`), then test again |
| _host_ won't open more sessions on one connection | Raise `MaxSessions` in the host's `/etc/ssh/sshd_config` |
| Podman's API socket isn't on | Quayside's own calls work without it. For Docker clients too, run `systemctl --user enable --now podman.socket` on the host |
| _host_ didn't answer within 10 seconds | Check that the host is on, that you're on its network or VPN, and that a firewall lets SSH through |

While a remote engine is in use, a connection that drops shows as **Can't reach** with ssh's reason, like any engine, and Quayside keeps trying. **Restart Engine** isn't offered: restart it on the host.

## Windows containers won't set up or start

The [Windows containers](/docs/engines#windows-containers) page names the step that stopped, with what Quayside read for it.

| The page says | Do this |
|---|---|
| Windows Home doesn't have Windows' Containers feature | Windows containers need Windows 10 or 11 Pro, Enterprise or Education, or Windows Server |
| Windows didn't get administrator approval, so nothing changed | Select **Set Up** again and approve Windows' prompt. On a PC your organization manages, ask an administrator to run it |
| Restart Windows to finish turning on its Containers feature | Restart Windows, then use Windows containers, which starts the engine |
| Another account on this PC set up the Windows engine | Select **Set Up** from your own account. The service lets the account that set it up start it and use its pipe |
| Didn't match its pinned checksum, so Quayside discarded it | The file Quayside downloaded isn't the one it pins, and the error names both hashes. Nothing was installed. Try again later, or from another network |
| The engine's service started but didn't answer within 60 seconds | Windows' Event Viewer lists what the engine said under **Windows Logs** > **Application**, with the source `quayside-windows-engine` |

A Windows container that won't start with "The container operating system does not match the host operating system" has an image built for another Windows build. The image's **Runs Here** on [Images](/docs/images) says whether it needs Hyper-V isolation: tick **Also turn on Hyper-V** on the setup page, then choose **Hyper-V** under **Isolation** in the Run dialog, or use the image's tag for this PC's Windows release.

## A forwarded port doesn't open

A port [forwarded from a remote engine](/docs/engines#forward-ports-to-this-computer) shows why on its row on the Ports page and beside it on its container's page.

| It says | Do this |
|---|---|
| _host_ refused the forward: AllowTcpForwarding is off there | Set `AllowTcpForwarding yes` in `/etc/ssh/sshd_config` on the host and restart sshd (`sudo systemctl restart sshd`). If it's on already, remove `no-port-forwarding` or `restrict` from your key's line in `~/.ssh/authorized_keys`, or add the port to its `PermitOpen`. Then select **Try Again** |
| Your SSH config opens forwards of its own for _host_ | Move the host's `LocalForward`, `RemoteForward` and `DynamicForward` lines to a `Host` entry of their own, such as `Host build-box-tunnels` |
| Nothing answers on _host_:_port_ yet | The program in the container listens only on its own loopback, or hasn't started. Have it listen on `0.0.0.0` |
| No port from _port_ up is free on this computer | Stop a program that listens on one of them, then try again |
| Reconnecting | The connection to the host dropped. ssh starts again by itself, a second later at first and up to 30 seconds later after that |

## Docker Hub limits pulls

Docker Hub limits how many images an address or an account can pull in a given time, and a pull over the limit fails with `toomanyrequests`. Signing in to Docker Hub in **Settings** > **Registries** raises the limit. A [mirror](/docs/settings#mirrors), such as `mirror.gcr.io` or a pull-through project in your company's Harbor, takes those pulls instead: add it under **Mirrors** in **Settings** > **Registries**, then use **Apply…** on the engine's row under **Mirrors in engines**, so `docker pull` goes through it too. Quayside's own reads, such as Explore's, use the mirror as soon as you add it.

For Docker Desktop, paste the setting its row shows into Docker Desktop's **Settings** > **Docker Engine**. WSL Containers has no mirror setting, so its pulls still go to Docker Hub.

## A template won't launch

A [template](/docs/templates) that fails removes what it made and keeps the images it downloaded, so trying again doesn't download them twice. The dialog says what happened:

| The dialog says | Do this |
|---|---|
| A name is already a container or app here, or a volume with that name is already here | Choose another name. A volume an earlier launch kept holds its name until you remove it in [Volumes](/docs/volumes) |
| Port _n_ is in use | Type another port from 1024 up, or clear the field and Quayside picks a free one |
| _name_ stopped before it was ready (exit code 1) | Read the log lines under the message. A database that finds files from another version in a kept volume often stops; launch it with another name |
| _name_ reported unhealthy | The health check's output and the last log lines are under the message |
| It's running, but didn't say it was ready | Some images take longer on their first start. The container's logs say how it's getting on |
| SQL Server or the Service Bus emulator stops soon after it starts | SQL Server needs 2 GB of memory. Give your engine's virtual machine more in its own settings |
| MongoDB stops at once on an x64 PC | MongoDB 8 needs a processor with AVX, which some virtual machines don't pass through |
| The download fails | Your engine pulls the images. Behind a proxy, check **Settings** > **Network** with **Test**, as above |

## Something in a sandbox doesn't work

| You see | Do this |
|---|---|
| An install command or a download in a [sandbox](/docs/sandboxes) fails with 403 | The sandbox's list doesn't have the host, so its gateway, or a microVM's proxy, refused the request and Quayside [asks you](/docs/sandboxes#hosts-a-sandbox-asks-for) about it on a card. For a registry, which gets many requests, choose **Always for This Sandbox**. Then use **Run Install** on the sandbox's page, or run the command again. A registry can send downloads to another host, such as a CDN, which the list needs too |
| A server in the sandbox doesn't answer at its port on 127.0.0.1 | The server listens on 127.0.0.1 inside the sandbox, where the port's forwarder can't reach it. Start it on `0.0.0.0`, such as `npm run dev -- --host 0.0.0.0`. A [microVM](/docs/sandboxes#microvms-on-windows) reaches either |
| It takes these limits when it next starts | Its runtime can't change them while it runs. Stop the sandbox and start it again |
| _Dockerfile_ changed since you approved _name_ | Choose **What It Can Reach** in the sandbox's menu, read what it builds and approve it again |
| The agent asks you to sign in | Its key isn't saved, or the engine is Apple's containers or a remote engine, which get no keys. Save the key on the **Ports and Limits** tab and open the terminal again, or sign in inside the sandbox |
| Podman can't unpack the gateway's image, past the user IDs your account maps | Rootless Podman maps 65,536 user IDs unless told more. Map more in `/etc/subuid` and `/etc/subgid`, such as `yourname:100000:1000000`, run `podman system migrate`, then start the sandbox again |
| The call log warns that the flight recorder reads a sandbox through the engine's commands | Quayside couldn't reach the engine's API, as on Linux with Podman's API socket off. The record is the same and costs more CPU. Run `systemctl --user enable --now podman.socket`, then stop the sandbox and start it again |
| Windows Hypervisor Platform is off | **Turn On…** under **microVMs** on the Sandboxes page asks Windows for administrator rights and turns it on. Restart Windows to finish. Turning Windows features on is up to your administrator on a managed PC |
| Windows Hypervisor Platform needs a restart, or no hypervisor runs after one | Restart Windows. If it still says so, turn on virtualization (Intel VT-x or AMD-V) in the PC's firmware settings, then **Check again** |
| The microVM runtime didn't download, and a file didn't match its pinned SHA-256 | Something between this PC and GitHub changed the file, such as a proxy that rewrites downloads. The card shows both hashes. Check the proxy with **Settings** > **Network** > **Test**, then **Try Again**. Quayside never keeps a file that doesn't match |
| A program in a microVM can't reach a host on its list | The VM has no route out and no DNS: only programs that use its `HTTP_PROXY` and `HTTPS_PROXY` settings get out, on ports 80 and 443. Node needs `NODE_USE_ENV_PROXY=1`, which Quayside sets |
| _folder_ and _folder_ overlap | A microVM shares a folder once. Share the outer folder, and reach the inner one through it |

## A container with a GPU won't start

When NVIDIA's container toolkit stops a container from starting, Quayside says why, with the toolkit's own message under it. **Check GPU** in **Settings** > **Engines** shows what the engine can give; see [GPUs](/docs/gpus).

| The toolkit says | Quayside says | Do this |
|---|---|---|
| `WSL environment detected but no adapters were found` | NVIDIA's container toolkit found no NVIDIA GPU in WSL | Docker Desktop got `--gpus all` on a computer without an NVIDIA GPU. Run the container with **GPUs** set to **All** in Quayside, which gives it DirectX 12 there, or on WSL Containers |
| `could not select device driver "" with capabilities: [[gpu]]` | Docker has nothing to give GPUs with | Install NVIDIA's container toolkit and restart Docker, as the engine's row lists |
| `unsatisfied condition: cuda>=12.8` | This image needs CUDA 12.8 or later | Update NVIDIA's driver, or use an image built for an older CUDA |
| `unresolvable CDI devices nvidia.com/gpu=all` | The engine has no CDI spec for that GPU | Generate one with `sudo nvidia-ctk cdi generate --output=/etc/cdi/nvidia.yaml` |
| `driver not loaded` | NVIDIA's driver isn't loaded on this computer | Install or repair NVIDIA's driver |

A service whose compose file asks for an NVIDIA GPU on a computer without one is caught by the app's [checks before starting](/docs/apps#checks-before-starting), which offer DirectX 12 instead where the engine has it.

## A USB device doesn't reach a container

The [Devices](/docs/usb-devices) page shows where each device is. On Windows a device reaches containers only once it's attached to WSL and the engine is Docker Engine or Podman.

| Quayside or Docker says | Do this |
|---|---|
| `error gathering device information while adding custom device "/dev/ttyUSB0": no such file or directory` | The device isn't attached to WSL, or WSL named it differently. Attach it on the Devices page, then use the path its row lists |
| Share the device first. Windows asks for administrator rights once | Press **Share…** on its row. Sharing needs administrator rights once for each device |
| A firewall is blocking WSL from reaching usbipd-win on TCP port 3240 | Allow TCP port 3240 for WSL in your firewall. Third-party firewalls often block it |
| WSL's kernel can't take USB devices | Update WSL with `wsl --update`. usbipd-win needs a WSL kernel with USB/IP |
| No WSL distro is running, and usbipd-win attaches devices through one | Start Docker Engine or Podman, then attach again |
| Windows is still using the device | Close the program using it, or share it with **Share with Force**, which keeps Windows from using it until you stop sharing it and restart Windows |
| The device didn't start in WSL | Unplug it, plug it in again and attach it again. Some devices only work shared with Force |
| usbipd-win's service isn't running | Restart Windows, or reinstall usbipd-win from the Devices page |
| A device attaches again after `usbipd detach` in a terminal | **Attach automatically** is on for it. Turn it off, or detach it on the Devices page, which turns it off for you |

A serial port's number can change when you plug devices in another order. Give the container the device's name under `/dev/serial/by-id/`, which stays the same. On Linux with rootless Podman, a container can open only the devices your user can, so add yourself to the `dialout` group for serial ports.

## A builder won't start or a cache won't save

[Create a Builder](/docs/builds#create-a-builder) shows each step with what it ran and what that printed, and the step that failed opens by itself.

| Quayside says | Do this |
|---|---|
| Nothing answered at `tcp://…` within 20 seconds | Start `buildkitd` there with `--addr tcp://0.0.0.0:1234`, publish or open that port, and check that no firewall blocks it. Then use **Start** from the builder's menu, or **Remove** it |
| BuildKit answered with a certificate this PC doesn't trust | Choose the CA certificate that signed BuildKit's, and set **Server name** when the certificate names another host than the endpoint |
| SSH asks for a password, or the host isn't known | Quayside runs `ssh` with `BatchMode=yes`, so it never types a password or accepts a new host key. Load your key into `ssh-agent` or name it in `~/.ssh/config`, and connect once in a terminal to add the host to `known_hosts`. For Docker Engine in a WSL distro, do both inside that distro |
| The host has no `buildctl` | Install BuildKit on the host, or reach a BuildKit container there with `tcp://` instead |
| Cache export is not supported for the docker driver | Docker Engine's own builder saves a folder or registry cache only with the containerd image store. Turn the store on in Docker's settings, or pick a builder from **Create Builder…** under **Advanced** in the Build dialog |
| Podman takes a repository without a tag | Give the cache a repository such as `quay.io/you/app-cache`; Buildah tags each cached step there itself |

## Bake can't read a file

The Bake page shows what `docker buildx bake` said, with the file and line, such as a variable a tag uses that the file never defines. Fix the file and use **Read Again**. Bake reads relative contexts and Dockerfiles from the definition's folder, the same as `docker buildx bake` run there in a terminal. An older Buildx that can't list every target shows the default group, with a note that Buildx 0.17 or later lists them all.

## A model server doesn't show on Models

The [Models](/docs/local-models) page asks each server at its usual address on this computer. When one that's running doesn't show, or shows under **Not running**:

| Server | Do this |
|---|---|
| Docker Model Runner on Docker Desktop | Turn on host-side TCP support in Docker Desktop's AI settings, on port 12434 |
| Ollama on another port | Set `OLLAMA_HOST` to that address before Quayside starts, and Quayside asks there |
| Foundry Local | Put its `foundry` command on the PATH. Foundry Local picks a new port each time it starts, and Quayside asks the command which |
| LM Studio | Start its server in its Developer tab |
| llama.cpp server | Start `llama-server` on port 8080, where Quayside looks |

A server that asks for an API key shows that it needs one, and Quayside can't list its models. Apps that have the key still reach it.

## An app's model doesn't start

[Models in compose files](/docs/local-models#models-in-compose-files) start before the services that use them, and the app's progress says what went wrong:

| The app says | Do this |
|---|---|
| Ollama's library doesn't have _model_ | Add `x-ollama-model` to the model, with the name Ollama gives the same model, or run the app on Docker Engine with Docker Model Runner running |
| Ollama didn't start answering in _container_ within 90 seconds | The Ollama container's logs say why. A first start on a slow disk can take longer; start the app again |
| The _key_ model couldn't be pulled | The line under it is Ollama's or Model Runner's own message, such as a full disk |
| Local models is off in Labs, so Quayside doesn't provide this app's models | Turn on **Local models** in **Settings** > **Labs**, then start the app again |

## An MCP server won't start or sign in

A server in the [MCP gateway](/docs/mcp-gateway) that didn't start shows **Didn't Start** with the last lines it wrote, on its row and its page. Agents get the same message.

| You see | Do this |
|---|---|
| Your agent doesn't list the gateway's servers | Its configuration runs `quayside mcp` without `--gateway`. Use **Update** next to the agent in the Agents section, or add `--gateway` after `mcp` yourself, and start a new chat |
| npm or pip fails with 403, or `ERR_SSL` | The server's sandbox reaches only the hosts on its list, and its package registry handed the download to another host. Allow the host it asks for on the card that appears, or add it under **Hosts it can reach** in the server's settings. A network that reaches npm only through a mirror needs the mirror's hosts too |
| _name_ didn't answer within 600 seconds | The first start downloads its package through the sandbox's gateway, which can be slow. Start it again from its page: the download picks up where it was |
| Unable to find image | The engine couldn't pull the server's image. Check that the engine reaches its registry, and see [Corporate networks and VPNs](#corporate-networks-and-vpns) |
| _name_ needs _setting_ before it can start | Give the setting a value on the server's **Settings** tab |
| The server's sign-in doesn't offer PKCE | Quayside signs in only with PKCE (S256). Give the server a token in its settings instead, if its entry takes one |
| This server's sign-in doesn't let apps register themselves | The server wants a client registered by hand. Give it a token in its settings instead |
| A tool asks you every time | It's at **Ask First**. Set it to **Allow** on the server's page, or choose **Allow for This Session** when it asks |

## The change timeline credits the engine for something you did

The [change timeline](/docs/app-details#timeline) credits a change to you, Watch, the assistant or an agent when the change went through Quayside. A `docker stop` in a terminal, `docker compose up` from an editor, or a restart policy reaches Quayside only as the engine's event, so the timeline credits **Engine**. What happened while the change timeline was off isn't in it, and a line in the list marks each of those stretches.

## A dev container won't rebuild or open

[Dev containers](/docs/dev-containers) say what stands in the way:

| It says | Do this |
|---|---|
| Rebuild needs the Dev Container CLI | Install it with `npm install -g @devcontainers/cli`, which needs Node.js 22.12 or later, then **Check Again**. Open a new terminal first if npm isn't found |
| Rebuild reaches WSL Containers through Quayside's Docker API, which is off | Turn the API on in **Settings** > **Docker API**. The same goes for Docker Engine in a WSL distro |
| Rebuild reaches WSL Containers through Quayside's Docker API with the docker CLI, which isn't on this computer | Get the docker CLI in **Settings** > **Docker API** |
| devcontainer.json has a mistake on line _n_ | Fix the line the page marks. Comments and a comma before a closing `}` or `]` are fine; a missing comma, quote or bracket isn't |
| A lifecycle command failed, such as postCreateCommand | The dialog shows the command's output. The container is there, so **Open in VS Code** opens it to fix things; then **Rebuild…** again |
| Quayside can't find VS Code | Install VS Code with the Dev Containers extension, or put its `code` command on your PATH from VS Code's command palette (**Shell Command: Install 'code' command in PATH** on a Mac). **Copy VS Code Command** in the dev container's menu copies the command to run |

A dev container that VS Code made but Quayside doesn't list has no container on the active engine. Choose the engine VS Code uses, or **Open Dev Container…** and choose its folder.

## A terminal doesn't find quayside

A terminal that was open before you installed Quayside keeps its old `PATH`, so open a new one. If that doesn't find `quayside` either, **Settings** > **Command line** says what a new terminal runs, and offers **Add to PATH** when Quayside isn't on it. [Command line](/docs/command-line#troubleshooting) covers the rest, such as another `quayside` coming first.

## A save point or backup didn't happen

The notification or the job in [Activity](/docs/activity) says why:

| It says | Do this |
|---|---|
| _volume_ holds more than the limit for automatic save points | Take one yourself with **Take Save Point…**, which has no size limit, or raise **Skip volumes larger than** in [Settings](/docs/settings#save-points-and-volume-backups) |
| A copy would leave less than _n_ Quayside keeps free | Delete save points you don't need on the volume's Save Points tab, or free space on the engine's disk ([Storage](/docs/storage)) or on the drive it lives on |
| Save points on _engine_ use _n_ of the limit | Delete older save points, or raise **Room for save points** in Settings |
| _engine_ can't pause containers | Choose **Stop while copying** or **Keep running** |
| _folder_ isn't there | A scheduled backup skips a folder that's missing, such as one on an unplugged drive. Plug it in, or change the schedule's folder |
| The passphrase doesn't open this backup | Type the passphrase the backup was made with. Nobody can recover a forgotten one, and without it the backup can't be read |
| _registry_ didn't let Quayside push | Sign in with an account that can write there, in **Settings** > **Registries** or with `docker login`, then try **Check Access** again |

## A log query finds less than you expect

A query reads the lines the Logs tab holds, the newest 50,000 by default, so older output is only in the engine. Raise **Container log history** in **Settings** > **Logs**, or run the container's logs through `docker logs` for everything. A word matches across the line, its message, its fields and its stack trace, but a field term reads one field: `status:500` misses a line that writes `"statusCode":500`, so check the field's name in an open entry, or use the word alone. A number matches only the same number, so use `>` or `=5*` for a range.

## An alert rule doesn't fire

The rule's lamp in its Logs tab's **Rules** says why:

| The lamp says | Because |
|---|---|
| Waits for it to run | The container it names isn't running, or the app, pod or dev container has no running container. Rules follow running containers only |
| Paused | The rule's switch is off |
| Can't follow | A rule on a Kubernetes app can't watch its pods: the cluster can't be reached, or your account can't list or watch pods in the app's namespace. The rule shows kubectl's reason, and Quayside tries again. With no context chosen on the Apps page, the rule says to choose one |
| Watching | Quayside follows the logs. It counts lines written since it started following, so a burst from before that doesn't count, and a rule that counts lines waits out its minutes after it fires |

A rule's query is checked as the Logs tab checks it: open the Logs tab, type the rule's query, and **Rules** > the rule's editor shows how often it would have fired on those lines. **Log alert rules** in [Labs](/docs/labs) has to stay on; turning it off stops every rule at once. A rule on a Kubernetes app follows the app in the context the Apps page shows, so after you choose another context it follows the app of that name there.

A webhook that didn't take a call says so under its rule. Quayside calls HTTPS addresses only, through your [proxy and certificate settings](/docs/network-settings), waits 10 seconds and doesn't follow redirects, so use the address the service gives for incoming webhooks rather than one that redirects. **Send Test** in the rule's editor tries it again.

## A test run doesn't show on the Tests page

[Test sessions](/docs/testcontainers) record only what goes through Quayside's Docker API. Testcontainers logs the Docker endpoint it found as it starts: it has to be Quayside's pipe, Windows' default pipe while Quayside serves it, or the `unix://` address **Settings** > **Docker API** shows. A banner on the Tests page says when recording is off in **Settings** > **Test sessions**.

## A test run stops and waits

Keep Containers is holding its first removal, and the test waits for the answer. The Tests page says how many removals it holds; **Release** on the session, or `quayside tests release <session>`, lets them go. A test framework with its own timeout fails the test when the wait runs past it, and Release then removes the containers.

## A stable port doesn't listen

A session's **Ports** tab says why next to the port. Another test container already has it: the port passes to the next container when that one goes, without closing. Another program has it: stop that program, or pick a different port with **Keep at a Fixed Port…**. Quayside tries again every few seconds while a container wants the port, and listens as soon as it's free. Stable ports listen only for an engine on this computer.

## An extension's call is refused

A Quayside extension's page says what Quayside refused, and **Show Calls** on its page lists each call with the reason:

| The reason says | Because |
|---|---|
| wasn't allowed to restart a container: that needs containers:act | The extension wasn't given that permission. Add it to `permissions`; Quayside asks you to allow it before the extension gets it |
| wasn't allowed to reach a host | `network:fetch` doesn't name that host, or a redirect led to one it doesn't name |
| refused a call from an address | The call came from a page that isn't the extension's own, such as a site its frame was led to |
| is calling Quayside too often | The page made more than 30 calls a second. Wait a moment, or call less often |

An agent's call to an extension's tool runs in the extension's page, in Quayside's window. When the page doesn't answer within 60 seconds, the agent gets an error that says so. In dev mode, a page that stays blank usually has a mistake in `quayside-extension.json`, which the extension's page lists, or a script that stops on an error. The SDK's `createMockClient` runs the page's code outside Quayside, in a test or a browser, to find it.

## Quayside's cluster won't set up

[Quayside's cluster](/docs/kubernetes#quaysides-cluster) lists what stops it under **What will change** before it starts, and a setup that fails removes what it made. The dialog says what happened:

| The dialog says | Do this |
|---|---|
| Port _n_ is in use on this computer | Choose another port for the load balancer, or stop the program that has it |
| WSL Containers, or Apple's containers, can't run the privileged containers k3s needs | Switch Quayside's engine to Docker Engine or Podman. On Windows, set it up in a WSL distro of its own instead |
| Docker Engine already has a k3d cluster named quayside | Delete that cluster with `k3d cluster delete quayside`, or keep it and pick its context on the Apps page |
| k3d couldn't create the cluster, so Quayside removed what it had made | The step's message says why. Ports are not available means another program took a port while k3d started; set up again |
| metrics-server started but the metrics API didn't answer within 3 minutes | The cluster runs without it. `kubectl -n kube-system describe deployment metrics-server` says why; turn **Run metrics-server** on again in Settings > Kubernetes once it's fixed |

## The Kubernetes page says nothing answers at 127.0.0.1:6443

kubectl's words for this are "Unable to connect to the server: dial tcp 127.0.0.1:6443: connectex: No connection could be made because the target machine actively refused it." On the `quayside` context it means Quayside's cluster isn't running: its WSL distro stops when WSL stops idle distros, and at every `wsl --shutdown` or restart of Windows. The [Kubernetes page](/docs/kubernetes#a-cluster-that-doesnt-answer) says so and offers **Start Cluster**; tick **Start it when I open Kubernetes** to have the page start it each time it finds it stopped, or turn on **Start the cluster with Quayside** in Settings > Kubernetes.

A cluster in containers whose network a prune removed can't start until the network is back. **Repair** on the Kubernetes page, or `quayside cluster start`, makes it again as k3d made it. When a container or volume of the cluster is gone too, **Reset Cluster…** makes the cluster again, empty.

For any other context, the page says what kubectl's error means. When the address is old, `kind export kubeconfig`, `k3d kubeconfig merge` or `minikube update-context` writes the cluster's current one.

## Quayside's cluster won't start on rootless Podman

k3s in rootless Podman needs cgroup v2 with the cpu, cpuset and io controllers delegated to your user, which most Linux distributions don't do by default. Delegate them, then sign out and in again:

```sh
sudo mkdir -p /etc/systemd/system/user@.service.d
printf '[Service]\nDelegate=cpu cpuset io memory pids\n' | sudo tee /etc/systemd/system/user@.service.d/delegate.conf
sudo systemctl daemon-reload
```

`cat /sys/fs/cgroup/user.slice/user-$(id -u).slice/user@$(id -u).service/cgroup.controllers` lists `cpu cpuset io memory pids` once it's done. k3d reaches Podman through its socket, which `systemctl --user enable --now podman.socket` turns on. Podman's machine on Windows or macOS needs none of this after `podman machine set --rootful`.

## A Helm change fails

Quayside checks each change with a dry run before it makes it, so most failures show under **Review Changes** and nothing has changed:

| The message says | Do this |
|---|---|
| Helm has no repository named _name_ | Add it in **Repositories…**, or use the chart's `oci://` reference |
| A value doesn't meet the chart's schema | The message names the value and what the chart expects. Fix it in **Yours** |
| cannot re-use a name that is still in use | Choose another release name, or upgrade that release |
| An admission webhook denied the request | The cluster refused the change, and its message says why |

## A Podman systemd unit won't start

When **Run it as a service now** fails, Quayside puts the container back as it was and shows the end of systemd's log for the [service](/docs/podman#systemd-units). "Podman's generator didn't make …" means Quadlet couldn't read the file Quayside wrote, so Quayside removed it; the details are what Quadlet printed.

A unit that shows *Not loaded* on **Pods** > **systemd Units** has a mistake Quadlet won't take. `/usr/lib/systemd/system-generators/podman-system-generator --user --dryrun` prints what it is, or the same without `--user` for system units.

A rootless service that fails with `pasta`'s usage text found an older `pasta` than Podman's. systemd's user manager runs units with its own `PATH`, not your shell's: `systemctl --user import-environment PATH` hands it yours, then **Start** the unit again. Rootless units also stop when you log out, unless `loginctl enable-linger` keeps your user manager running.

## Checkpoint is off in a container's menu

**Checkpoint…** and **Restore…** need rootful Podman on Linux with CRIU installed, and the menu says what's missing: *Needs rootful Podman*, *Needs CRIU*, or *Linux only* in a Podman machine, which has no CRIU. **Checkpoint…** is also off while the container isn't running.

## Deploying a Compose app to Kubernetes fails

[Deploy](/docs/compose-to-kubernetes#deploy) asks the cluster for a dry run before it changes anything, so most problems show in the dialog first. Some only show once the cluster runs the app:

| What you see | Do this |
|---|---|
| ‹cluster› didn't answer the dry run | The message is kubectl's. You must be logged in to the server means the context's credentials ran out; sign in with your cluster's own tool, then **Try Again** |
| That preview isn't here any more, or is more than 15 minutes old | Quayside keeps a dry run for 15 minutes, and not across a restart. Open **Deploy to ‹cluster›…** again |
| The StatefulSet is invalid: updates to statefulset spec for fields other than … are forbidden | A claim's size changed, and Kubernetes can't change a StatefulSet's claims. `kubectl delete statefulset ‹name› -n ‹namespace› --cascade=orphan` keeps its pods and claims while the StatefulSet goes; deploying again makes it with the new spec. A claim that's already made keeps its size |
| Pods wait in ImagePullBackOff or ErrImagePull | The cluster can't pull an image built on this computer. Choose **Push to a registry** for **Images built on this PC**, sign in to that registry, and deploy again, or deploy to Quayside's cluster, which takes images straight from the engine |
| A workload isn't ready after 3 minutes | The app is on the cluster, but a workload is still starting. Its page on the Apps page shows its pods and events: a probe that fails, a claim the cluster has no storage class for, or a node short of CPU or memory for its limits |
| A bind mount's item says copying it isn't offered | ConfigMaps hold files only up to 900 KiB in all, and no folders inside folders. Choose **Start empty (emptyDir)** or **Mount the node's path (hostPath)** for it, or build the files into the image |

## Collect details for a bug report

The **Troubleshoot** section of Diagnostics, under the health checks, holds these tools:

| Tool | Button | Does |
|---|---|---|
| Diagnostics bundle | **Export…** | Saves a zip with the Quayside version, your operating system, every engine Quayside can find, the health checks, recent calls and Quayside's log files. Secrets are masked. **Show in Folder** in the toast opens it |
| Quayside's logs | **Clear Logs** | After you confirm, deletes the call log and the log files from the last week, so you can reproduce a problem from a clean start. Engines and their own logs aren't affected |
| Reset Quayside | **Reset…** | After you confirm, returns appearance, notifications, startup and remembered choices to their defaults, and forgets which engine and registries you used. Your engines, containers, images, volumes and registry sign-ins aren't touched |

::engines Troubleshooting: diagnostics bundle

> [!NOTE]
> Quayside doesn't upload the bundle anywhere. Share it only with people you trust.

## Quayside's log files

Quayside writes a log file a day to `%LOCALAPPDATA%\dev.quayside.app\logs`, and the **Quayside logs** health check in Diagnostics shows the exact folder. The recent log in the status bar lists Quayside's latest engine commands and requests, with a **Failed** filter, **Open Log Folder** and **Open Diagnostics**. You choose how many days and megabytes of logs to keep in [Settings](/docs/settings) under Logs.
