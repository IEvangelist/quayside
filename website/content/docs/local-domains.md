---
title: Local domains
description: Open each container at a name such as web.shop.localhost, over HTTPS without a certificate warning, through Quayside on your computer.
share: Containers at names such as web.shop.localhost, over HTTPS
---

With local domains on, every running container that publishes a web port opens at a name as well as a port: `web.shop.localhost` for the web service of the shop app, and `shop-web-1.localhost` for the container itself. Quayside listens on your computer's loopback addresses, sends each name to the port the container publishes, and signs a certificate for each name with a certificate authority it makes on your computer. Once your computer trusts that authority, names open over HTTPS without a certificate warning, on every engine.

::shot local-domains | Settings > Local domains: Quayside listens for HTTP and HTTPS, its certificate authority is trusted, and api.shop.localhost answered, with every name listed under it

## Turn on local domains

Local domains are in [Labs](/docs/labs), off until you turn on **Local domains and HTTPS** in **Settings** > **Labs**, and **Settings** > **Local domains** shows once they're on. Labs lists what changes first:

| Change | Details |
|---|---|
| Listens on 127.0.0.1 and ::1, ports 80 and 443 | Your computer's loopback addresses only, so nothing on your network can reach them. When another program holds a port, Quayside takes the next one instead, as [Ports Quayside listens on](#ports-quayside-listens-on) describes |
| Keeps a certificate authority's key in the credential store | Windows Credential Manager, your Keychain on macOS, or the Secret Service on Linux, such as GNOME Keyring or KWallet. The key is never written to a file |
| Adds it to your trusted roots once you choose Trust | Nothing is trusted until you select **Trust…** and agree, as [Trust the certificate authority](#trust-the-certificate-authority) describes |

Turning local domains off closes both ports at once. The certificate authority stays, trusted or not, so names work again with no new prompt when you turn them back on. While they're off, **Settings** > **Local domains** shows only that certificate authority, and **Remove…** under **Certificate authority** takes it away for good.

## Setup

**Settings** > **Local domains** shows a checklist, as [Trace a Request](/docs/networks#tracing-a-request) does, with a lamp and a line for each step. Select a step to read the details, such as which program holds a port.

| Step | Passes when |
|---|---|
| Listen on this computer | Quayside listens for HTTP and HTTPS. The line says which ports, and whether on 127.0.0.1 and ::1 or 127.0.0.1 alone |
| Make a certificate authority | Quayside has a certificate authority, named `Quayside local domains` and an id such as `1a2b3c4d`. The line shows its SHA-256 fingerprint |
| Trust it on this computer | Your computer's own certificate check accepts a name's certificate |
| Open a name | **Check** opens the first name through Quayside and shows what answered, such as `api.shop.localhost answered HTTP 200` |

The banner above the steps says where things stand and offers the next action: **Make One** when there's no certificate authority, **Trust…** when your computer doesn't trust it yet, and **Open** with the first name once it opens. **Check Again** reads everything again, which you need after running the Linux commands.

::shot local-domains-setup | Trust Quayside's certificate authority?, listing what will change: Windows adds it to Trusted Root Certification Authorities for your account only, and shows a security warning first

### Trust the certificate authority

**Trust…** lists what changes before anything does, with **Cancel** focused. Quayside makes the change only after you select **Trust**, and your system asks you first:

| System | Trust adds the certificate authority to | And your system |
|---|---|---|
| Windows | Trusted Root Certification Authorities, for your account only (`Cert:\CurrentUser\Root`) | Shows a security warning and asks whether to install it |
| macOS | Your login keychain, trusted for SSL, with `security add-trusted-cert` | Asks for your password |
| Linux | Nothing: Quayside can't change Linux's certificate stores itself | The checklist shows a command for the system's store (`update-ca-certificates`, `update-ca-trust` or `trust anchor`), one for Chrome and Chromium's NSS database, and one for every Firefox profile. Run them, then select **Check Again** |

The Linux commands use `certutil` for the NSS databases, which comes with `libnss3-tools` on Debian and Ubuntu and `nss-tools` on Fedora.

A browser that was open when you trusted the certificate authority reads the change after it restarts. Firefox on Linux keeps a store of its own in each profile, which is why the checklist has a command for each one.

### The certificate authority

Quayside makes one certificate authority the first time local domains go on. It signs a certificate for a name the first time a browser asks for one. Each lasts 90 days and stays in memory, so later visits cost nothing, and Quayside signs a new one before it runs out. A certificate it signs is for one name under `.localhost` and nothing else.

The authority itself can sign only names under `.localhost`: its certificate carries name constraints that say so, and browsers refuse a certificate it signed for any other name, such as `example.com`, or for an IP address.

**Copy Certificate** copies its certificate, which is public, for a tool that asks for one. The certificate is also in Quayside's data folder as `local-domains-ca.pem`. **Remove…** takes it out of your computer's trusted roots (Windows and macOS ask again), deletes its key from the credential store, and deletes its certificate. On Linux, it first lists the commands that take it out of the stores you added it to.

If the credential store won't keep the key, there's no certificate authority and names open over HTTP only. The checklist shows the store's error, and **Make One** tries again.

### Ports Quayside listens on

Quayside listens on ports 80 and 443 on both `127.0.0.1` and `::1`, so a browser that tries either address reaches it. When another program holds one of them on either address, it listens on 8080 instead of 80, or 8443 instead of 443, on both addresses, and the first step names the program. Names then carry the port, such as `https://web.shop.localhost:8443/`. On a computer without IPv6, it listens on `127.0.0.1` alone.

Linux lets a program use ports below 1024 only with the `CAP_NET_BIND_SERVICE` capability. The first step shows the `setcap` command that gives it to Quayside; run it, then turn local domains off and on again. Quayside in a Flatpak can't have it, so it listens on 8080 and 8443.

Quayside's ports show on the [Ports](/docs/ports) page as rows of their own, going to *Local domains*.

## Names

| Name | Opens |
|---|---|
| `<service>.<app>.localhost` | A service of a Compose app, such as `web.shop.localhost` |
| `<container>.localhost` | Any container, by its name, such as `shop-web-1.localhost` |
| The names in a `dev.quayside.domain` label | The container, at the names you give it |

Quayside makes names from lowercase letters, digits and hyphens, so `My_App` becomes `my-app`. A name opens the container's web port: of the ports it publishes, the one that most looks like a web server, such as 80, 8080, 3000 or 5173. Ports that serve something else, such as 5432 for PostgreSQL or 6379 for Redis, never get a name on their own.

With replicas, the service's name opens the first, such as `shop-web-1`, and each replica keeps its own container name. When two containers want the same name, an app's name wins over a container's, and both win over a label's. **Names** in **Settings** > **Local domains** says which container didn't get a name, and why.

With a [remote engine](/docs/engines#remote-engines) in use, its containers get names as this computer's do, and a name opens its container's port once that port is [forwarded to this computer](/docs/engines#forward-ports-to-this-computer). Until then, **Names** lists it with *Forward its port to use this name* and the **Forward to This Computer** button.

### Name a container yourself

A `dev.quayside.domain` label gives a container names of its own, separated by commas or spaces. Here the docs app's web service, which opens at `web.docs.localhost`, also gets `docs.localhost` and every name under it:

```yaml
name: docs
services:
  web:
    image: ghcr.io/contoso/docs:2.1
    ports:
      - "127.0.0.1:1313:1313"
    labels:
      dev.quayside.domain: docs.localhost, *.docs.localhost
```

| In the label | Means |
|---|---|
| `docs.localhost` | The name, on the container's web port. `.localhost` is added when it's missing, so `docs` works too |
| `*.docs.localhost` | Every name under `docs.localhost`, such as `en.docs.localhost`, for an app that tells requests apart by name |
| `admin.docs.localhost:9000` | The name, on the container's port 9000, which the container has to publish |

A label gives at most 8 names. A name the label gets wrong, such as `my_docs`, since names can't have underscores, or one on a port the container doesn't publish, shows under **Names** with the reason.

### Which names a label can give

A label names hosts only under its container's own names: its app's name, such as `docs.localhost` and every name under it for the docs app, and its container's name, such as `docs-web-1.localhost` and every name under it. A container outside an app has only its container's name. Quayside leaves out any other name, and a name it makes for another container, so a container you pull can't take `web.shop.localhost` from your shop app, along with the cookies and sign-ins your browser keeps for that name. **Names** says what it left out:

- *web.shop.localhost opens shop-web-1, so promo doesn't get it.*
- *promo: dev.quayside.domain: A label can only name hosts under promo.localhost, so \*.shop.localhost was left out.*

Set the label where you run the container: in Compose's `labels:`, as above, or with `docker run --label`. A label set in an image's Dockerfile counts for nothing, so an image can't name itself, and **Names** says so. Neither do the Compose labels an image sets, so an image can't pass as a service of your app.

::shot sec-review-4-labels | Names, with what Quayside left out: the promo container's label asked for the shop app's names, and the analytics container's image set a label of its own

## Open a container at its name

While local domains are on, names show wherever Quayside opens containers:

| Where | Shows |
|---|---|
| [Ports](/docs/ports) | A **Name** column. Select a name to open it. **Open in Browser** opens the name, and the **More actions** menu adds **Open localhost:8080** for the address |
| A container's **Open in Browser** | Opens its name, and the port picker shows each port's name |
| An app's [graph](/docs/app-details#graph) | Each service's name under its image. A service's menu has **Open in Browser** with its name |
| **Settings** > **Local domains** | Every name, each one a link, and what it opens |

::shot local-domains-ports | The Ports page with a Name column: localhost:8080 opens at web.shop.localhost and 1 more name, and Quayside's own ports 80 and 443 go to Local domains, with every name

::shot local-domains-graph | The shop app's graph, with each service's name under its image

Browsers and `curl` send every name under `.localhost` to your computer on their own, as [RFC 6761](https://www.rfc-editor.org/rfc/rfc6761#section-6.3) asks, so nothing else needs to change.

## Programs that don't find a name

Programs that ask the system for a name, such as most SDKs and command-line tools, may not find names under `.localhost`. Your system's hosts file can list them. **Show Hosts Lines…** under **Other programs** shows the names your hosts file already has, the lines it needs for the rest, and the command that adds them. Changing the hosts file needs an administrator, so Quayside never changes it: run the command yourself, in PowerShell opened as an administrator on Windows or in a terminal with `sudo` on macOS and Linux. The lines end with `# Quayside local domains`, and **Take the lines out again** has the command that removes them.

A hosts file holds whole names, so a wildcard such as `*.docs.localhost` can't go in it. Add each name under it that a program uses.

::shot local-domains-hosts | Names for other programs: web.shop.localhost is already in the hosts file, and the command that adds the other names, for PowerShell opened as an administrator

## Requests on their way to a container

Quayside answers each request itself, then sends it to the port the container publishes, at your computer's loopback address, with the same path, query and headers. It keeps the `Host` header, so an app sees the name it was opened at, and adds `X-Forwarded-For`, `X-Forwarded-Proto` and `X-Forwarded-Host`. WebSockets, server-sent events and HTTP/2 pass through, and so does gRPC, which reaches the container over HTTP/2 without TLS.

Once your computer trusts the certificate authority, a plain HTTP request redirects to the same name over HTTPS (status 307). Until then, names open over HTTP, so following a link never lands on a certificate warning.

| Quayside answers | When |
|---|---|
| A page listing every name | You open `localhost`, `127.0.0.1` or `::1` itself |
| *No container answers to* the name (404), with the names that do | Nothing has the name, such as a container that stopped |
| *shop-web-1 isn't answering* (502) | The container has the name but nothing answered at its port, such as an app still starting |
| 421 | The request was for a name outside `.localhost` |

Quayside reads the containers again when a request asks for a name it doesn't know, so a container that just started opens straight away.

## Command line and agents

`quayside domains` lists each name, what it opens and its address, and `--json` gives everything **Settings** > **Local domains** shows. See [Command line](/docs/command-line#commands). While local domains are off, it says how to turn them on and exits with code 6.

Agents connected to the [MCP server](/docs/mcp-server) can list the names with `list_local_domains`, in the `domains` toolset, while local domains are on. Trusting or removing the certificate authority stays with you, since your system asks you first.

## Performance

Quayside adds under 2 milliseconds to a request at the median, measured through its listener to a container's port on the same computer, and uses no CPU while idle: it waits on its ports without timers. It takes the containers from the list Quayside already keeps and from engine events, and reads a container's labels once, when it first sees it, with its image's labels once for each image. Each name's certificate is signed once and kept in memory.
