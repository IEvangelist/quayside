---
title: Networks
description: See which containers share each network on a map, create and remove networks, connect containers, and trace a request from one container to another.
share: See which containers can reach each other, and why not
---

The Networks page shows the networks on the active engine and the containers on each one. Open it from **Networks** in the sidebar, with <kbd>Ctrl</kbd> <kbd>4</kbd>, or with **Go to Networks** in the [command palette](/docs/command-palette). The ports containers publish on your computer, and what answers at each, are on the [Ports](/docs/ports) page.

::shot networks | The network map: shop_backend, bridge and shop_frontend linked to their containers

## The map

The page opens as a map, with networks on the left and the containers on them on the right, joined by lines. A container on more than one network is marked with the count, such as *Bridges 2*. Hovering over a network or a container highlights what it's linked to, and selecting it opens its page. The filter box narrows the map as well as the list.

Right-click a network for **Open Network**, **Highlight Connections**, **Copy Name** and **Remove…**, which is unavailable for built-in networks and networks that containers still use. A container offers the same menu as a node in an [app's graph](/docs/app-details), and the map zooms, pans and exports the same way.

## The list

Select **List** next to the filter box to see the networks as a table.

| Column | Shows |
|---|---|
| Name | The network's name, marked *Built-in* for the engine's own networks |
| Driver | The network driver, such as `bridge` |
| Access | *Internet access*, *Internal only*, *Host network* or *No network*, and *IPv6* when it's on |
| ID | The first 12 characters of the network ID |
| Created | How long ago it was created |

Each row's **More actions** menu has **Copy Name** and **Remove…**. The engine refuses to remove a network while containers are connected to it, and built-in networks can't be removed at all. **Remove Unused** removes every custom network with no containers connected, after you confirm, and keeps the built-in ones.

**Create Network** makes a bridge network, where containers reach each other by name. Tick **Internal only** to keep containers on it from reaching the internet or your PC.

::engines Network list, create

## Network details

A network's page shows its subnet and gateway, access, IPv6, ID and when it was created. **Connect a Container…** adds a container to the network. Pick the container, and optionally give it an **Alias** that other containers on the network can use to reach it as well as its container name. The `host` and `none` networks don't take connections.

### Containers

::shot network-containers | The shop_backend network's containers, with their addresses and aliases

The Containers tab lists each container on the network with its address and any aliases. Select a container to open it, or select **Disconnect** to take it off the network.

::engines Network details, connect

### Inspect

::shot network-inspect | The shop_backend network's inspect output, with its subnet and gateway

The Inspect tab shows the engine's JSON description of the network.

## Tracing a request

**Trace a Request…** in the page header, or in the command palette, tests whether one container can reach another and shows where a request stops. It needs at least one running container. Choose where the request comes **From**, then enter where it goes **To**: a container or service name, `host:port`, or an `http://` or `https://` URL. Add `/udp` for UDP, like `dns:53/udp`. Suggestions list running containers first, and those on a network shared with the source before the rest. Add a **Port** when the target doesn't make it clear, and select **Trace**.

::shot network-trace | web can reach api on port 3000, step by step

The trace runs from inside the source container's network, so it sees what that container sees:

| Step | Checks |
|---|---|
| Start a probe | Starts a small helper container in the source's network |
| Look up | Resolves the target's name the way the source would |
| Check for a shared network | Whether the two containers have a network in common |
| Check what the target listens on | Which ports the target is listening on, and on which addresses |
| Connect | Opens a TCP connection, and tells a refused connection from one that timed out. Over UDP, sends a DNS query instead |
| Send an HTTP request | Requests the target and reads the status line and headers |

::diagram network-trace | Each step a trace runs, from inside the source's network

Each step shows how long it took, and opening a step shows the commands it ran and their output. The trace ends with *Reachable*, *Reachable, with a warning* or *Not reachable*, a sentence about what's wrong, and a fix you can copy. **Copy Report** copies the whole trace as Markdown, and with [AI](/docs/ai) on, **Why?** explains a failed trace.

### UDP and DNS

Port 53, or a container running a DNS server such as CoreDNS, dnsmasq or Pi-hole, is traced over UDP; so is a port the target only offers over UDP, or any target that ends in `/udp`. Write `/tcp` to trace port 53 over TCP. Over UDP, the listen step lists UDP sockets, and on port 53 the probe asks the server for `example.com`. Any reply, even "no such name", shows the server is reachable; no reply at all means it's down or something drops the traffic. UDP has no handshake, so on other ports Quayside can only check that something listens there, and says so.

The first trace offers **Pull Helper and Trace**, which pulls a small `busybox` image. Because the helper does the probing, traces work with any image, distroless ones included. Quayside removes the helper when its trace finishes or is cancelled. A trace runs as a job in [Activity](/docs/activity), so it keeps going when you switch tabs or pages: come back to see it still running or finished, or select **View Trace** in Activity. You can also trace from a container's Network tab, where the source is that container, and between services on an app's Network tab.

::engines Trace a request

> [!NOTE]
> Containers on the engine's default `bridge` network can't reach each other by name, and Podman's default network has name lookups turned off. Put containers that talk to each other on a network you create, or the one their Compose app makes.

::engines Container DNS

## Network findings

Quayside also checks container and network settings for common mistakes: a service that uses `localhost` to reach another one, names that can't resolve, ports that don't match or clash, internal networks, duplicate aliases, and reverse proxies. For nginx and Caddy, Quayside reads the config files in the container and checks every upstream; nginx upstreams that are only looked up when nginx starts are flagged too. For Traefik, it reads the routing labels on each container and checks the port they name, the service each router uses, and whether Traefik shares a network with the container. Findings appear on a container's Network tab and an app's Network tab, each marked as a problem, warning or note, with what it means and how to fix it. An app's [Checks tab](/docs/app-details#checks) runs the same checks against its compose file, so they show up before the first Start.

::engines Network findings
