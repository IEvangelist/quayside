---
title: Cloud networks
description: Connect a container network to a private network in Azure, AWS, Google Cloud or your own data center over IPsec or WireGuard, with private DNS.
share: Reach private cloud resources from your containers
---

Cloud networks connect one container network on your PC to a private network somewhere else: an Azure virtual network, an AWS VPC, a Google Cloud VPC, or any network with a WireGuard server. Containers on that network can then reach private databases, private endpoints and internal APIs by their private addresses and names, as if they ran in the cloud. You'll find it under **Cloud networks** on the [Deploy](/docs/deploy) page.

Quayside runs a small gateway container on the network you pick. The gateway holds the tunnel, over IPsec (IKEv2 with a shared key) or WireGuard, and Quayside adds a route through it to every running container on that network. Nothing changes on the PC itself, and other networks aren't touched.

::diagram cloud-network | The gateway holds the tunnel and answers DNS for the containers on its network

## Engines

| Engine | Cloud networks |
|---|---|
| WSL Containers | Yes |
| Docker Engine | Yes |
| Podman | Yes |
| Apple containers | No. Each Apple container is its own small VM and can't share another container's network, so Quayside can't route containers through a gateway. Use Docker Engine or Podman on the Mac instead. |

The gateway needs the engine's Linux kernel to have WireGuard (for WireGuard links) or IPsec (for IPsec links). WSL Containers, Docker Engine in WSL, Podman's machine and Linux distributions from the last few years all have both. If a kernel doesn't, the link fails with a message that says so.

## Before you start

- Pick the container network with care, and look up its subnet on the [Networks](/docs/networks) page. The cloud side needs that subnet for IPsec, and it can't overlap the cloud's own ranges. A network you create yourself with a fixed subnet, such as `docker network create --subnet 172.29.0.0/24 cloud`, keeps the same range every time.
- For IPsec you need this PC's public IP address, the one the internet sees. Run `curl ifconfig.me` to find it. Your router has to allow outgoing UDP on ports 500 and 4500, which almost every router does.
- The first time a gateway starts, it downloads WireGuard or strongSwan from Alpine Linux's package mirror, so containers on the engine need internet access. That takes about a minute; later starts reuse the image but download the tools again.

## Add a cloud network

Set up the VPN on the cloud's side first. Each guide below lists what to create there and what to copy into Quayside. Then, on the Deploy page, select **Add Cloud Network…** and fill in:

| Field | What to enter |
|---|---|
| Name | Anything that tells your links apart, like "Azure dev". |
| Cloud | Azure, AWS, Google Cloud or Self-hosted. It sets the protocol and links to the matching guide. |
| Protocol | IPsec (IKEv2) for Azure VPN Gateway, AWS Site-to-Site VPN and Google Cloud VPN. WireGuard for a WireGuard server. |
| Container network | The network whose containers should reach the cloud. |
| Cloud VPN gateway address or Peer endpoint | The cloud gateway's public IP, or the WireGuard server's `host:port`. The port defaults to 51820. |
| Cloud address ranges | The cloud's private ranges to send through the tunnel, separated by commas, like `10.40.0.0/16`. |
| This site's public IP (IPsec) | Your public IP address, as entered on the cloud's side. |
| Cloud gateway's ID (IPsec) | Only when the cloud identifies itself by something other than its address. |
| Shared key (IPsec) | The preshared key on the cloud's VPN connection. |
| Tunnel address (WireGuard) | This side's address inside the tunnel, like `10.99.0.2/32`. |
| Peer public key (WireGuard) | The server's public key. |
| Preshared key (WireGuard) | Optional, when the server's peer entry has one. |
| Private DNS server and domains | Optional. See [Private DNS](#private-dns). |

Select **Add**. For WireGuard, Quayside makes this side's key pair when you save and shows the public key with a copy button. Add it to the server as a peer.

Select **Connect** to start the gateway. The link shows **Starting**, then **Waiting for the far side** until the tunnel answers, then **Connected**, with the gateway's address, the last WireGuard handshake and the bytes received and sent. **Containers** lists every running container on the network and whether it was routed.

Containers that start on the network later get their route as they start. **Route Again** routes every running container once more, for example after you change a container's settings. **Disconnect** takes the routes and DNS settings back out of the containers and removes the gateway. **Edit** changes the link; connect again for the change to take effect. **Delete** disconnects the link and removes its keys.

## Keys and secrets

The WireGuard private key, a WireGuard preshared key and the IPsec shared key are kept in your system's credential store (Windows Credential Manager, the macOS Keychain or the Linux Secret Service), never in Quayside's settings. When you connect, Quayside passes them to the gateway on standard input, so they never appear in a command line, a container setting or the [Diagnostics](/docs/diagnostics) call log. The gateway keeps them in memory-backed storage that's gone when the container stops.

Because of that, a gateway doesn't restart by itself after the engine or the PC restarts. Select **Connect** again.

## Private DNS

Cloud private endpoints and private zones only resolve from inside the cloud network. To resolve them from your containers, enter a DNS server in the cloud and the domains it answers:

| Cloud | DNS server | Domains |
|---|---|---|
| Azure | An Azure DNS Private Resolver inbound endpoint | Private DNS zones such as `privatelink.database.windows.net` or `privatelink.blob.core.windows.net` |
| AWS | A Route 53 Resolver inbound endpoint | Your private hosted zones |
| Google Cloud | The inbound forwarder address of a Cloud DNS inbound server policy | Your private zones |

The DNS server has to be inside one of the cloud address ranges. The gateway then answers DNS for the network's containers: names in those domains go through the tunnel, and every other name, including container names, resolves as before. Quayside points each routed container's `/etc/resolv.conf` at the gateway and puts the original back when you disconnect.

A container without a shell, such as a distroless image, keeps its own DNS, and **Containers** says so. Give it the gateway's address as its DNS server instead: `dns:` in Compose or `--dns` on `run`. The gateway's address can change each time you connect.

## Azure

Azure VPN Gateway speaks IPsec. In the Azure portal:

1. In your virtual network, add a subnet named `GatewaySubnet`, then create a **Virtual network gateway** of type VPN, route-based, on any SKU except Basic. It takes up to 45 minutes. Note its public IP address.
2. Create a **Local network gateway**. Set **IP address** to your public IP and **Address space** to the container network's subnet.
3. On the virtual network gateway, add a **Connection** of type Site-to-site (IPsec) to that local network gateway. Choose IKEv2 and enter a shared key.

In Quayside, choose **Azure**, enter the gateway's public IP, the virtual network's address space as the cloud ranges, your public IP and the shared key.

If you don't want a VPN gateway, run a small Linux VM in the virtual network as a WireGuard server instead, as in [Self-hosted](#self-hosted), and add a route table that sends the container network's subnet to the VM. Turn on IP forwarding on the VM's network interface.

## AWS

AWS Site-to-Site VPN speaks IPsec, and waits for your side to start the tunnel, which the gateway does. In the VPC console:

1. Create a **Customer gateway** with your public IP as its IP address.
2. Create a **Virtual private gateway** and attach it to your VPC, or use a transit gateway.
3. Create a **Site-to-Site VPN connection** between them with **Static** routing, and add the container network's subnet as a static IP prefix. Set a pre-shared key for tunnel 1, or let AWS make one.
4. Turn on route propagation from the virtual private gateway in the VPC's route tables, and allow traffic from the container network's subnet in your security groups.

In Quayside, choose **AWS** and enter tunnel 1's outside IP address, the VPC's CIDR as the cloud range, your public IP and tunnel 1's pre-shared key. Quayside uses one tunnel; AWS reports the second as down, which doesn't affect traffic.

## Google Cloud

Google Cloud VPN speaks IPsec. In the Google Cloud console, under **Hybrid Connectivity > VPN**:

1. Create a Classic VPN gateway in the VPC's region, with a new static external IP address.
2. Add a tunnel with IKE version 2, your public IP as the remote peer address and a shared secret. Choose policy-based routing, with the container network's subnet as the remote network IP range and your VPC subnets as the local IP ranges.
3. Add a firewall rule that allows traffic from the container network's subnet.

In Quayside, choose **Google Cloud** and enter the gateway's IP address, the VPC subnets as the cloud ranges, your public IP and the shared secret.

## Self-hosted

Any Linux machine with a public address can be the far end over WireGuard: a VM in a cloud network, or a server in your own network. On it, install WireGuard, turn on IP forwarding (`sysctl -w net.ipv4.ip_forward=1`), and create `/etc/wireguard/wg0.conf`:

```ini
[Interface]
Address = 10.99.0.1/24
ListenPort = 51820
PrivateKey = <the server's private key, from wg genkey>
PostUp = iptables -t nat -A POSTROUTING -s 10.99.0.0/24 -o eth0 -j MASQUERADE
PostDown = iptables -t nat -D POSTROUTING -s 10.99.0.0/24 -o eth0 -j MASQUERADE

[Peer]
PublicKey = <the public key Quayside shows for the link>
AllowedIPs = 10.99.0.2/32
```

Replace `eth0` with the server's network interface. Allow UDP port 51820 in through its firewall, then run `wg-quick up wg0`.

In Quayside, choose **Self-hosted**, enter the server's `host:51820` as the endpoint, the server's network ranges as the cloud ranges, `10.99.0.2/32` as the tunnel address and the server's public key (`wg pubkey < private.key`). After you save, copy the link's public key into the server's `[Peer]` section and restart WireGuard there.

The gateway sends a keepalive every 25 seconds, so routers and NAT on the way keep the tunnel open, and the server never needs to reach your PC first.

## Troubleshooting

| The link says | Check |
|---|---|
| Waiting for the far side, and it doesn't change | For IPsec, the shared key, that the cloud has your current public IP, and that both sides list the same ranges. For WireGuard, that the server has this link's public key and that its port is open. The gateway's log is in the `quayside-gw-…` container's logs on the [Containers](/docs/containers) page. |
| The gateway couldn't download its tools | Containers on the engine can't reach the internet. Check a proxy or firewall. |
| A range overlaps the network's subnet | The cloud and the container network use the same addresses. Create a container network with another subnet and edit the link to use it. |
| Connected, but containers can't reach anything | The cloud side doesn't route the container network's subnet back (IPsec), or a security group or firewall drops it. |