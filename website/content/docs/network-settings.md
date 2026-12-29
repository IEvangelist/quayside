---
title: Network settings
description: Proxies, proxy auto-config scripts, a proxy sign-in and added certificates for Quayside, the tools it runs, its engines and new containers, with a test that says what's wrong and how to fix it.
share: Proxies and company certificates, set once for Quayside and its tools
---

Quayside connects to container registries, GitHub and its update feed. On a company network those connections often have to go through a proxy, and some networks also inspect HTTPS, signing it again with the company's own certificate authority. **Settings** > **Network** sets both up once, for Quayside, the tools it runs, its engines and the containers they run. Your organization can set them for you through [managed settings](/docs/managed-settings); what it locks shows a lock and "Set by your organization".

::shot settings-network | Settings > Network with a manual proxy, its sign-in, the connection test and two added certificates

## Choose a proxy mode

| Mode | Quayside connects |
|---|---|
| **System** (default) | Through the proxy your operating system's settings name. When `HTTP_PROXY`, `HTTPS_PROXY` or `ALL_PROXY` is set, Quayside follows those variables instead, as it did before these settings existed |
| **Manual** | Through the HTTP and HTTPS proxies you enter, except for the addresses under **Skip the proxy for** |
| **PAC Script** | Through whichever proxy the proxy auto-config script at the address you enter picks for each connection, as a browser does. Windows and macOS only |
| **Off** | Directly, whatever the system or the proxy variables say |

Addresses on your computer (`localhost`, `127.0.0.1` and `::1`) always connect directly, so the Aspire dashboard, a registry on your computer and a local AI model work in every mode.

Under the modes, a line says how Docker Hub, GitHub Container Registry and Quayside's updates connect right now, such as "Docker Hub and GitHub Container Registry connect through proxy.contoso.com:8080."

Manual and PAC Script save when you press **Save Proxy** or <kbd>Enter</kbd>. System and Off save as soon as you choose them.

### Skip the proxy for

The list takes host names, domains and networks, separated by commas, spaces or new lines:

| Entry | Skips the proxy for |
|---|---|
| `build01` | That host |
| `contoso.com`, `.contoso.com` or `*.contoso.com` | `contoso.com` and every name under it |
| `10.0.0.0/8`, `10.*` or `192.168.1.20` | That network or address |
| `example.com:8443` | That host on that port only |
| `<local>` | Names without a dot, such as `intranet` |
| `*` | Everything |

### System mode on each platform

On Windows, Quayside reads the proxy settings in Windows Settings under **Network & internet**, including **Automatically detect settings** and **Use setup script**, through WinHTTP.

On macOS, Quayside reads the proxies in your network's settings, including automatic proxy configuration, through CFNetwork.

On Linux, Quayside reads GNOME's proxy settings through `gsettings`, or KDE's from `kioslaverc`. Auto-config scripts aren't supported on Linux yet: when your desktop uses one, Quayside connects directly, and Settings and Diagnostics say so. Choose **Manual** and enter the proxy instead.

Finding the proxy can take a moment when the system has to detect or download a script, so Quayside keeps each answer for five minutes, per address. A lookup that takes longer than two seconds lets that connection go directly, leaves a note in Settings and Diagnostics, and the answer is used as soon as it arrives.

## Sign in to a proxy

For a proxy that asks for a user name and password, **Sign In to Proxy…** saves them, and Quayside sends them with Basic sign-in. The password goes to your system's credential store (Windows Credential Manager, the macOS Keychain or the Secret Service on Linux), never to Quayside's settings file. **Sign Out of Proxy** forgets both.

Quayside's own connections can't do Windows sign-in (NTLM or Kerberos). For a proxy that offers only that, run a local relay such as [Px](https://github.com/genotrance/px), which signs in as you, then choose **Manual** and enter the relay's address. [Behind a corporate proxy](/docs/troubleshooting#behind-a-corporate-proxy) has the steps.

## Test the connection

**Test** finds the proxy for Docker Hub, GitHub Container Registry and Quayside's update feed, then connects to each, and lists every step with how long it took. The verdict says what went wrong and offers the fix:

| The test finds | It offers |
|---|---|
| A proxy that asks for a sign-in | **Sign In to Proxy…** |
| A certificate signed by an authority this computer doesn't trust | **Add This Certificate**, with the certificate's name and fingerprint |
| A proxy that wants Windows sign-in | A link to setting up a relay |
| A proxy that doesn't answer, or a name that doesn't resolve | Which one, and what to check |

While you're changing the Manual or PAC Script fields, the button reads **Test These Settings** and tests what you typed before you save it.

::shot settings-network-test | The test on a network that inspects HTTPS, with Docker Hub failing and the certificate to add

From a terminal, [`quayside proxy`](/docs/command-line) says which proxy mode Quayside uses, which proxy each of these addresses goes through, how many certificates you added, and whether the engine in use and new containers get them. `quayside proxy test` runs **Test** on the settings you saved, printing each connection as it settles and then the verdict, and exits with code 1 when a connection fails. Changing the settings stays here, where locks and sign-ins are shown.

## HTTPS inspection

Some company networks decrypt HTTPS at a proxy and sign it again with their own certificate authority. Quayside checks the certificate Docker Hub's registry presents through your settings. When it doesn't come from a public certificate authority (Mozilla's list, which browsers use too), Settings shows **HTTPS inspection** with the authority's name.

When this computer trusts that authority, connections work. **Add This Certificate** adds it to Quayside's own list as well, so the tools Quayside runs on Linux trust it.

When nothing on this computer trusts it, pulls, Explore and update checks fail with a certificate error. **Add This Certificate** adds the certificate at the top of the chain the network sent. If your IT team gives you the company's root certificate as a file, add that file with **Add Certificate…** instead.

Quayside checks when Settings opens (at most every ten minutes), when a test meets an untrusted certificate, and in [Diagnostics](/docs/diagnostics).

## Add certificates

**Add Certificate…** adds the certificates in a PEM file (`.pem`, `.crt`) or a DER file (`.cer`, `.der`). Quayside trusts them alongside the certificates your system trusts, without changing the system's store. Each one shows its name, who issued it, when it expires and its SHA-256 fingerprint, with a lamp that turns to a warning 30 days before it expires. Quayside refuses a file that holds a private key.

Certificates your organization adds through [managed settings](/docs/managed-settings) are in the same list, marked "Added by your organization". Quayside always trusts them, and they can't be removed here.

## The tools Quayside runs

The `docker`, `kubectl`, `helm`, `trivy`, `grype`, `syft` and `cosign` commands Quayside runs get the same settings through the variables they read, in upper and lower case:

| Variable | Value |
|---|---|
| `HTTP_PROXY`, `HTTPS_PROXY` | The proxy, with the sign-in in it. In System and PAC Script modes, the proxy found for Docker Hub |
| `NO_PROXY` | `localhost`, `127.0.0.1` and `::1`, then **Skip the proxy for** in Manual mode |
| `SSL_CERT_FILE` | `ca-bundle.pem` in Quayside's data folder: the system's certificates plus the added ones. Set only while certificates are added |

In System mode with proxy variables already set, the tools keep them. **Off** removes them.

These tools are written in Go, which reads `SSL_CERT_FILE` only on Linux. On Windows and macOS they trust the system's certificate store, where a company usually installs its root certificate already. Engines and the containers they run have proxy settings of their own: [Engines](#engines) and [New containers](#new-containers) cover them.

## Engines

An engine pulls images with its own proxy settings and its own trusted certificates, so Quayside's settings don't reach a pull until the engine has them too. Under **Engines**, each engine on this computer has a row with a lamp and a sentence saying what it pulls through:

| Lamp | Means |
|---|---|
| **Applied** | The engine has Quayside's proxy and added certificates |
| **Not applied** | Quayside can give the engine its settings, and **Apply…** does |
| **Needs restart** | Quayside wrote the settings, and the engine reads them when it restarts |
| **Set elsewhere** or **Differs** | Quayside doesn't run this engine's settings. The row says what the engine uses, whether that differs from Quayside's, and where to change it |
| **Not supported** | The engine has no setting Quayside can change, and the row says why |
| **Not running** | The engine is stopped. Start it, and its row reads its settings |
| **Couldn't check** | Quayside couldn't read the engine's settings, and the row says why |

::shot settings-network-engines | Engines with WSL Containers not supported, Docker Engine applied and Podman not running, then both container switches on and what new containers get

**Apply…** lists every file Quayside writes or removes and every command it runs, before anything changes. An engine that reads them only when it starts also shows what restarting it stops. **Apply and Restart** does both; **Apply Only** writes them, and the row offers **Restart Docker Engine…** when you're ready. Applying again with nothing changed does nothing, and the refresh button beside a row reads the engine again.

::shot settings-network-engines-apply | What Apply changes in Docker Engine's distro, with Cancel, Apply Only and Apply and Restart

| Engine | What Apply does |
|---|---|
| Docker Engine in a WSL distro | Writes a systemd drop-in, `/etc/systemd/system/docker.service.d/quayside-proxy.conf`, that gives dockerd the proxy from `/etc/quayside/proxy.env`. Only root can read that file, since it holds your proxy sign-in. The added certificates go into the distro's trusted certificates with `update-ca-certificates` (or `update-ca-trust` on Fedora). dockerd reads both when it restarts, which stops running containers; ones with a restart policy start again. The distro needs systemd |
| A Podman machine | Writes `/etc/containers/containers.conf.d/quayside-proxy.conf` and adds the certificates to the machine's trusted certificates through `podman machine ssh`, then restarts Podman's API service in the machine. Containers keep running |
| Podman on Linux | Writes `~/.config/containers/containers.conf.d/quayside-proxy.conf`, with Quayside's certificate bundle as `SSL_CERT_FILE`. The next pull reads it |
| Docker Desktop, OrbStack, Colima, Rancher Desktop, a Docker context, Docker Engine on Linux | Nothing. The row shows what the engine pulls through and where to change it, such as Docker Desktop's **Settings** > **Resources** > **Proxies** |
| WSL Containers | Nothing yet. WSL starts its engine without a proxy and has no setting for one ([microsoft/WSL#40981](https://github.com/microsoft/WSL/issues/40981)), so pulls connect directly |
| Apple's containers | Nothing. They pull with your Mac's proxy settings and trust the certificates in your keychain |

When `/etc/docker/daemon.json` in the distro sets `proxies`, dockerd uses those instead, so the row shows them and says to remove them there. A proxy at an address on this computer, such as a relay on `127.0.0.1`, isn't at that address inside the engine's VM: the row says so, since the VM reaches it only when it shares this computer's loopback, as WSL's mirrored networking does.

Quayside reads an engine's settings when Settings opens and keeps the answer for a minute. Nothing checks in the background.

## New containers

Two switches pass Quayside's settings to containers made after you turn them on, wherever they're made: the Run dialog, apps Quayside starts, agents through the MCP server, and Docker API clients that reach the engine through Quayside. Both start off, and your organization can turn either on or off and lock it.

**Pass the proxy to new containers** gives them `HTTP_PROXY`, `HTTPS_PROXY` and `NO_PROXY`, in upper and lower case. `NO_PROXY` adds `host.docker.internal`, `host.containers.internal` and `host.wslc.internal` to Quayside's list, and an app's own services, so containers reach this computer and each other directly. Your proxy sign-in stays out, because anyone who can inspect a container can read its variables. A proxy at an address on this computer reaches containers as `host.docker.internal`, or `host.containers.internal` on Podman; containers of Docker Engine in a WSL distro can't reach it there.

**Trust added certificates in new containers** puts this computer's trusted certificates and the added ones in one bundle, mounts it read-only at `/etc/ssl/quayside/ca-bundle.crt`, and points these variables at it:

| Variable | Read by |
|---|---|
| `SSL_CERT_FILE` | OpenSSL, Go and Ruby |
| `REQUESTS_CA_BUNDLE` | Python's requests |
| `CURL_CA_BUNDLE` | curl |
| `GIT_SSL_CAINFO` | git |
| `NODE_EXTRA_CA_CERTS` | Node.js, which adds them to its own |

Java keeps its own trust store, which the bundle doesn't change. Quayside keeps the bundle current, so containers made earlier see certificates you add or remove later. An engine on another computer, such as a Docker context over SSH, can't mount a folder from this one, so its containers get the proxy without the bundle.

A container that sets one of these variables keeps its own value, and a volume already at `/etc/ssl/quayside` keeps the bundle out. **What new containers get** lists every variable and the mount, with a button that copies them. The Run dialog says "Proxy and certificates passed in" under its environment variables while either switch gives a container something.

## Pulls that fail on the network

When a pull fails at the proxy, on a certificate the engine doesn't trust, or going around the proxy Quayside uses, an [insight](/docs/ai#insights) says which, what Settings > Network found for that engine, and the fix: apply the settings to the engine, restart it, or change them where the engine keeps them. **Open Network Settings** opens the section with the engine's row.

## Files and the credential store

| Setting | Kept in |
|---|---|
| The mode, proxies, skip list, script address, proxy user name and the two container switches | `network.json` in Quayside's data folder |
| The proxy password | Your system's credential store |
| Added certificates | `certificates` in Quayside's data folder, one file each, named by fingerprint |
| The tools' bundle | `ca-bundle.pem` in Quayside's data folder |
| The containers' bundle | `container-certificates/ca-bundle.crt` in Quayside's data folder, once the certificate switch has been on |
| What Apply writes into an engine | The files its preview lists, inside the engine's distro or machine, and `/etc/quayside/proxy.stamp` there, which records what Quayside wrote |

Certificates are public, so they sit beside the settings rather than in the credential store. [Files Quayside keeps](/docs/install#files-quayside-keeps) says where the data folder is.
