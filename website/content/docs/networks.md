---
title: Networks
description: See which containers share each network on a map, create and remove networks, connect containers, and trace a request from one container to another.
share: See which containers can reach each other, and why not
---

The Networks page shows the networks on the active engine and the containers on each one. Open it from **Networks** in the sidebar, with <kbd>Ctrl</kbd> <kbd>4</kbd>, or with **Go to Networks** in the [command palette](/docs/command-palette). The ports containers publish on your computer, and what answers at each, are on the [Ports](/docs/ports) page.

::shot networks | The network map: shop_backend, bridge and shop_frontend linked to their containers

## The map

In a window 1,100 pixels wide or more, the page opens as a map, with networks on the left and the containers on them on the right, joined by lines; a narrower window opens on [the list](#the-list), and **Map** next to the filter box shows the map there too. The map shrinks to fit the window, but never below 85%, so its names stay readable: when it doesn't fit at that size, it opens at its top left, and you pan to the rest. A container on more than one network is marked with the count, such as *Bridges 2*. Hovering over a network or a container highlights what it's linked to, and selecting it opens its page. The filter box narrows the map as well as the list.

Right-click a network for **Open Network**, **Highlight Connections**, **Copy Name** and **Remove…**, which is unavailable for built-in networks and networks that containers still use. A container offers the same menu as a node in an [app's graph](/docs/app-details), and the map zooms, pans and exports the same way.

## The list

Select **List** next to the filter box to see the networks as a table.

| Column | Shows |
|---|---|
| Name | The network's name, and under it where it came from: *Built-in*, the app that made it, or *Part of Quayside's Kubernetes cluster* |
| Driver | The network driver, such as `bridge` |
| Access | *Internet access*, *Internal only*, *Host network* or *No network*, and *IPv6* when it's on |
| ID | The first 12 characters of the network ID |
| Created | How long ago it was created |

Each row's **More actions** menu has **Copy Name** and **Remove…**. The engine refuses to remove a network while containers are connected to it, and built-in networks can't be removed at all. **Remove Unused** lists the custom networks no container is on, running or stopped, and removes them once you confirm. It keeps any network a container is on, even a stopped one, so that container can start again. The parts of Quayside's Kubernetes cluster stay too, even while the cluster is stopped. The list shows each network that stays, with why. With none to remove, it stays dimmed in its place, and its tooltip says *No unused networks* when you point at it or tab to it.

::shot leftovers-remove-unused | Remove 1 unused network? lists todo_default to go, then k3d-quayside, part of Quayside's Kubernetes cluster, and the shop app's two networks with the containers on them

### The app each network came from

Under each network's name, the list says where it came from. A network's page says the same under its name.

| It says | When |
|---|---|
| *Built-in* | The engine made it: `bridge`, `host` and `none`, or Podman's `podman` |
| *Network of the app shop* | Compose made it for the app shop. **Open App** in the row's menu, or the app's name on the network's page, opens the app |
| *Its app has no containers* | After the app's name, when none of its containers is left. The network was probably left behind, and **Remove Unused** takes it |
| *Part of Quayside's Kubernetes cluster* | It belongs to the [cluster Quayside runs in containers](/docs/kubernetes). **Open Kubernetes** in the row's menu opens the Kubernetes page |

The app comes from the label Compose puts on everything it makes, `com.docker.compose.project`. Where an engine keeps no labels, Quayside matches the name instead: Compose names an app's networks `<app>_default` and `<app>_<network>`, so `shop_default` belongs to an app called shop that Quayside knows.

::shot leftovers-networks | todo_default's app has no containers, and k3d-quayside is part of Quayside's Kubernetes cluster

Removing one of the cluster's networks by hand asks first, and says that Quayside's Kubernetes cluster uses it and can't start without it. **Repair** on the [Kubernetes page](/docs/kubernetes) makes it again.

Tick the checkboxes in the list to remove several networks at once. The confirmation lists each selected network with its driver. Built-in networks and networks with containers connected stay in that list with the reason, and aren't removed.

## Creating a network

**Create Network** in the page header, or **Create a Network…** in the command palette, asks for a name and the network's options. Only the name is needed: leave the rest and you get a bridge network on a subnet the engine picks, where containers reach each other by name.

::shot network-create | Suggest a Free Subnet picked 172.22.0.0/24, clear of the networks, the routes and GlobalProtect's VPN

| Option | What it does |
|---|---|
| Driver | **Bridge** makes a private network on the engine. **Macvlan** and **IPvlan** put containers on your own network, next to your other devices, and **Overlay** spans the computers in a Docker Swarm. A driver the engine can't make is unavailable, with the reason under the choices |
| Parent interface | For Macvlan and IPvlan: the network interface containers share, filled in with the one your computer's default route uses |
| Subnet | The addresses the network hands out, like `172.22.0.0/24` |
| Gateway | The network's own address in the subnet, usually its first, like `172.22.0.1` |
| IP range | The part of the subnet containers get addresses from, when something else uses the rest |
| IPv6 | Gives containers an IPv6 address as well. Leave **IPv6 subnet** empty for the engine to pick one, or select **Suggest** for a random one from the unique local range, `fd00::/8` |
| DNS servers | Podman only: up to three servers that containers on the network ask, instead of the engine's own |
| Internal only | Keeps containers on the network from reaching the internet or your computer |
| Attachable | For Docker Swarm's overlay networks: lets containers started on their own, outside a Swarm service, join |
| Labels | Names and values to find the network by later, like `com.example.team=payments` |

The message that says the network was created has **Open Network**.

### Picking a subnet

A network's subnet has to stay clear of every other network on the engine, and of the networks your computer already reaches: your home or office network, the switches Hyper-V and WSL make, and any VPN. A container on a subnet that overlaps a VPN route can't reach what's at the other end of the VPN, and nothing says why.

**Suggest a Free Subnet** reads the engine's networks and your computer's routes, and fills in the first `/24` that none of them uses. It looks in 172.20.0.0 to 172.31.255.255 first, then 192.168.100.0 to 192.168.255.255, then 10.100.0.0 to 10.255.255.255, and the rest of the private ranges after those. Under the subnet, it says what it checked, like *Nothing here uses 172.22.0.0/24: checked 3 networks and 5 routes, including GlobalProtect's, in under a millisecond.* The dialog reads what's in use as it opens, so Suggest answers at once. Quayside reads the routes from Windows' routing table, `ip route` on Linux and `netstat -rn` on macOS. It recognizes Cisco AnyConnect and Secure Client, GlobalProtect, FortiClient, Zscaler, Tailscale, WireGuard, OpenVPN, NordVPN and other VPNs by their network interfaces, and calls any other tunnel a VPN.

**In use here** opens what Suggest checked: a strip of the private range your subnet is in, cut into sixteen blocks marked as a network, a route, a VPN route or free, with your subnet outlined. A table under it lists each subnet in use with the network or the interface that uses it, and the VPN behind it.

Each field is checked as you type. An error stops **Create Network**, which moves to the first field that's wrong; a warning lets you go ahead.

::shot network-create-checks | A subnet a VPN route covers is a warning; a gateway outside the subnet is an error, with a fix

| You enter | The dialog says |
|---|---|
| A name a network already has | There's already a network with that name |
| A subnet with bits after its prefix, like `10.231.9.5/24` | A subnet starts at its first address, with **Use 10.231.9.0/24** to fix it |
| A subnet another network on the engine uses | Which network uses it. Pick another, or use Suggest |
| A subnet a route or a VPN route covers | A warning naming the route's interface and its VPN |
| A gateway outside the subnet, or the subnet's own address | The address to use instead, with a button that uses it |
| An IP range outside the subnet | The subnet the range has to be in |

When the engine refuses the network anyway, the dialog keeps what you entered and says why, like a subnet another network took a moment before.

### Putting containers on your own network

On Linux, Docker Engine and Podman running as root make **Macvlan** and **IPvlan** networks. Each container on a macvlan network gets an address and a MAC address of its own on your network, like another device plugged into it. On an IPvlan network, containers share the parent interface's MAC address, which is what Wi-Fi needs: access points drop traffic from MAC addresses that didn't connect to them. Choose Macvlan with a Wi-Fi interface (Linux names them `wl…`, like `wlp2s0`) and the dialog says so, with **Use IPvlan** to switch.

::shot network-create-macvlan | Macvlan on Wi-Fi points to IPvlan, and the fields come from wlp2s0's network

Choose the driver, and **Parent interface** fills in with the interface your default route uses. The button named for it, like **Use wlp2s0's Network**, fills in that interface's subnet, its router as the gateway, and the subnet's last 32 addresses (the last quarter of a smaller subnet) as the IP range. Keep the IP range out of the addresses your router hands out, so no two devices get the same one. The computer itself can't reach its containers on a macvlan or IPvlan network through that interface: the Linux kernel keeps a parent interface and its macvlan and IPvlan children apart.

On Windows and macOS, Docker Engine and Podman run in a VM, so containers on these networks would get addresses on the VM's network rather than yours, and Quayside offers bridge networks there.

::engines Network create options

::engines Network list, create

### From a terminal

[`quayside networks`](/docs/command-line) lists the engine's networks with their driver and subnets, and `quayside networks create <name>` takes the dialog's options: `--driver`, `--subnet`, `--gateway`, `--ip-range`, `--ipv6` and `--ipv6-subnet`, `--dns` (up to three times), `--internal`, `--attachable`, `--label key=value` (once for each) and `--parent`. `--subnet free` asks Suggest a Free Subnet and says what it checked:

```text
> quayside networks create payments --subnet free --internal
Made the bridge network payments on 172.22.0.0/24.
172.22.0.0/24 is free: it's clear of 3 networks and 5 routes, GlobalProtect's among them.
```

The engine checks the rest as the dialog does, and a setting it can't take exits with code 6 and says why.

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

### Through the host

**Through the Host**, beside **Between Containers** at the top of the trace, runs [Network Doctor](/docs/diagnostics#network-doctor) from the same source: on a container's Network tab, it checks the way out of that container to a host on the internet, through where the engine runs, this computer and the proxy. A trace to a host outside your containers that fails offers **Run Network Doctor**, which switches to Through the Host with that host filled in.

From a terminal, [`quayside trace <from> <to>`](/docs/command-line#find-where-a-request-stops) runs the same trace and prints each step as it settles, then the verdict and its fix. It asks before pulling the helper the first time, and exits with code 1 when the request doesn't get through, so a script can check that one container still reaches another.

::engines Trace a request

> [!NOTE]
> Containers on the engine's default `bridge` network can't reach each other by name, and Podman's default network has name lookups turned off. Put containers that talk to each other on a network you create, or the one their Compose app makes.

::engines Container DNS

## Connections

A container's Network tab lists what connects to it and what it connects to, and draws both around it. Quayside reads the container's TCP sockets every 5 seconds while the tab is open, so it sees every connection, whatever the image is.

**Connect to it** lists the containers, the engine's host and the addresses that opened a connection to a port it listens on. **It connects to** lists where it opened connections itself, with the port and what usually runs there, like `postgres` or `https`. Each row says how many connections are open now, or **Closed** with when it last saw one. Rows stay for the day, and a container's name opens its own Network tab. Connections inside the container, over `localhost`, aren't listed.

The first look offers **Pull Helper and Watch**, which pulls the same small `busybox` image a trace uses. The helper runs beside the container while the tab is open, and Quayside removes it when you leave. Windows containers can't run it.

::engines Connections

## Network findings

Quayside also checks container and network settings for common mistakes: a service that uses `localhost` to reach another one, names that can't resolve, ports that don't match or clash, internal networks, duplicate aliases, and reverse proxies. For nginx and Caddy, Quayside reads the config files in the container and checks every upstream; nginx upstreams that are only looked up when nginx starts are flagged too. For Traefik, it reads the routing labels on each container and checks the port they name, the service each router uses, and whether Traefik shares a network with the container. Findings appear on a container's Network tab and an app's Network tab, each marked as a problem, warning or note, with what it means and how to fix it. An app's [Checks tab](/docs/app-details#checks) runs the same checks against its compose file, so they show up before the first Start.

::engines Network findings
