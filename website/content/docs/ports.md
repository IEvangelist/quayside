---
title: Ports
description: See every port your containers, apps, sandboxes and Kubernetes port-forwards publish on your computer, what answers at each, the program holding it, and the ports Windows reserved.
share: Every published port, and what answers at it
---

The Ports page lists every port published on your computer by containers, Compose apps, sandboxes and Kubernetes port-forwards, with what answers at each one. Open it from **Ports** in the sidebar, under Networks, or with **Go to Ports** in the [command palette](/docs/command-palette).

::shot ports | Published ports, each with what answers at it, where it goes and the program holding it

## The list

| Column | Shows |
|---|---|
| Address | The address to open, such as `localhost:8080`, and where the port listens: *Every network interface*, *This computer only* or *This address only*. Select the address to open it in your browser |
| Status | What answers at the port, described under [Status](#status) |
| Goes to | The container, app service, sandbox or Kubernetes resource behind the port, and the port inside it. On Podman, a [pod's](/docs/podman#pods) port goes to the pod |
| Held by | The program on your computer that listens on the port, and its process ID |
| Engine | The engine that publishes the port, or *Kubernetes* and the context for a port-forward |

Selecting a row opens what's behind the port: the container, the app, Sandboxes or Kubernetes. Each row has **Open in Browser** and **Copy Address**, and its **More actions** menu adds **Copy URL**, **Trace a Request…** for a container, **Open This Port First** for a container with more than one port, and **Stop Forwarding** for a port-forward.

With [local domains](/docs/local-domains) on, a **Name** column shows the name each port opens at, such as `web.shop.localhost`, and **Open in Browser** opens the name. Quayside's own ports for local domains, 80 and 443 or the ports it took instead, are rows of their own, going to *Local domains*.

**All**, **Web** and **Problems** narrow the list. **Web** keeps the ports that answer over HTTP or HTTPS. **Problems** keeps the ports that need a look: those nothing answers behind, and those another program listens on too. The filter box matches addresses, ports, containers, apps, page titles and programs.

::engines Ports page

## Status

While the page is open, Quayside asks each port what it is once a minute, at most 8 at a time, and waits a second for each answer. **Refresh** in the header (<kbd>F5</kbd>) reads the list again and asks each port now. The checks go only to your computer's loopback address (`127.0.0.1`), never through a proxy, and they stop when you leave the page.

| Status | Means |
|---|---|
| *HTTP 200*, or another status code | A web server answered `GET /`. The line under it is the page's title, where the page redirects, or the kind of content, such as `application/json` |
| *HTTPS* | A server answered over TLS. *Its certificate isn't trusted here* when your computer doesn't trust its certificate |
| *TCP open* | Something accepted the connection but didn't answer as a web server within a second, such as a database. A server that speaks first, such as Redis or an SMTP server, shows its greeting |
| *No reply* | The engine accepted the connection and closed it, because nothing listens on that port inside the container |
| *Closed* | Nothing accepts connections on the port |
| *Not checked* | The port listens on one address other than loopback, which Quayside doesn't check |

UDP ports are listed but not checked.

Rootless Podman's port forwarder, `pasta` or `rootlessport`, accepts every connection to a published port and holds it open, even when nothing in the container listens, so such a port would read as *TCP open*. On Podman, Quayside reads the container's own TCP tables (`/proc/net/tcp` with `podman exec`) for the ports that answered that way, and shows *No reply* with *Nothing listens inside the container* when nothing listens there. A container without `cat`, such as one built `FROM scratch`, keeps *TCP open*.

## Programs holding a port

**Held by** names the program that listens on the port on your computer. Usually that's the engine forwarding the port to the container, marked *Engine relay*: `com.docker.backend.exe` for Docker Desktop, `wslrelay.exe` for Docker Engine in a WSL distro, `docker-proxy` for Docker Engine on Linux, `gvproxy` or `rootlessport` for Podman, and `dllhost.exe` for WSL Containers. A Kubernetes port-forward is held by `kubectl`, marked *Port-forward*.

When another program listens on the same port as well, the row says so, such as *node.exe listens too*, and the port counts as a problem: programs on your computer may reach that program instead of the container.

Quayside reads the programs from Windows' TCP and UDP tables, from `lsof` on macOS and from `ss` on Linux. A program another user runs can show without its name.

## Check a port

**Check a Port…**, in the page header or the command palette, says whether a container can publish a port here before you try. Enter the port and select **Check**.

| Answer | Means |
|---|---|
| *Port 9000 is free* | Nothing listens on it and Windows hasn't reserved it |
| *Port 8080 is published by shop-web-1* | A container, sandbox or port-forward already has it |
| *Port 5432 is in use* | A program listens on it, named with its process ID. A container that publishes it won't start until that program closes |
| *Windows reserved port 5000* | It's in a range Windows set aside, as the next section describes |

Every answer except *free* comes with the next free port, which skips Windows' reserved ranges, and a button that copies it.

::shot ports-check | Check a Port on port 5000, inside a range Windows reserved, with the next free port and how to free the range

The [Run a Container](/docs/containers#run-a-container) dialog checks host ports the same way as you type: it refuses a port Windows reserved, naming the range, and warns about one another program holds. An app's [checks](/docs/app-details#checks) report both as problems before the app starts.

## A remote engine's ports

With a [remote engine](/docs/engines#remote-engines) in use, its containers publish their ports on its host. Each row's address is on the host, such as `build-box:3000`, with *Not forwarded* for its status, the host for **Held by** and the engine's name in the **Engine** column. Its first button, **Forward to This Computer**, carries the port to `localhost` here, and the page header counts the ports forwarded here.

A forwarded row reads `localhost:3000`, with `-> build-box:3000` under it, and Quayside checks what answers there as it does for any port on this computer. **Held by** names `ssh`, marked *SSH forward*. When the port here isn't the host's number, the row says why, as in "since 8080 is taken here". **Stop Forwarding** in the row's **More actions** menu ends the forward.

| Status | Means |
|---|---|
| *Forwarding…* | ssh is signing in to the host and opening the port here |
| *Reconnecting* | The connection dropped, and ssh starts again after the pause the line under it gives |
| *Can't forward* | The forward stopped for good, with the reason, such as the host refusing to forward ports. **Try Again** starts it again |
| *No reply* | ssh forwards the port, but nothing on the host answers at it |

[Remote engines](/docs/engines#forward-ports-to-this-computer) describes forwarding in full. Check a Port answers only for ports on this computer, so a remote port that isn't forwarded doesn't count as published.

## Ports Windows reserves

Windows NAT, the network Hyper-V, WSL and Docker share, sets blocks of ports aside. No program can listen on a port in one of those blocks, so publishing it fails with an error such as `An attempt was made to access a socket in a way forbidden by its access permissions`, even though nothing shows as using the port. The blocks change each time Windows starts.

::shot ports-reserved | Reserved by Windows, with the ranges Windows NAT keeps and how to free them

On Windows, the **Reserved by Windows** section under the list shows the ranges, read with `netsh int ipv4 show excludedportrange protocol=tcp` and its IPv6 equivalent and kept for five minutes. **Read Again** reads them now. The section stays folded until it matters: it opens when Windows lends ports from below 49152, which lets its blocks land on ports like 3000, 5000 and 8080, or when Quayside couldn't read the ranges. A range marked *An administrator* was reserved on purpose, and a program can still listen on it.

Quayside shows how to free a range and never runs the commands. Each needs a terminal opened as an administrator:

```powershell
# Free the ranges now. Containers and WSL lose their network while Windows NAT is stopped.
net stop winnat
net start winnat

# Keep one port, here 5000, for good: reserve it yourself while Windows NAT is stopped.
net stop winnat
netsh int ipv4 add excludedportrange protocol=tcp startport=5000 numberofports=1
netsh int ipv6 add excludedportrange protocol=tcp startport=5000 numberofports=1
net start winnat

# Move Windows' dynamic range back to where it starts by default, then restart Windows.
netsh int ipv4 set dynamic tcp start=49152 num=16384
netsh int ipv6 set dynamic tcp start=49152 num=16384
```

## Open in Browser

A running container with one published port opens it from **Open in Browser** on its page. With more than one, **Open in Browser…** lists the ports with what answers at each, and remembers the one you pick for that container. Quayside remembers it by the container's name, so the choice survives recreating the container. After that, the button opens that port, and the arrow beside it picks another or goes back to asking with **Ask Each Time**. **Open This Port First** in a row's menu on the Ports page sets the same choice, and an app's page and its graph open the remembered port too.

::shot ports-open-in-browser | Open in Browser on aspire-dashboard, asking which of its ports to open

## Agents and scripts

`list_endpoints`, in the `network` toolset of the [MCP server](/docs/mcp-server), gives an agent the same list, with what answers at each port and the programs holding it. Given a port, it says whether the port is free, what publishes it, which programs listen on it and the Windows range that reserves it.

[`quayside ports`](/docs/command-line) prints the same list in a terminal, and `quayside ports 8080` the same about one port. Both take `--json` and give what `list_endpoints` gives. On a remote engine, `quayside ports forward` and `quayside ports unforward` forward a port to this computer and stop it.
