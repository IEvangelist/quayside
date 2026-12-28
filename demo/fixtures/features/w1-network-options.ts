/**
 * Creating a network with options (docs/specs/w1-network-options.md): what's in use (the world's
 * networks and this computer's routes, VPNs included), Suggest a Free Subnet over the same pools
 * as the backend, and the new network joining the list. Each engine's create capabilities are
 * added to the world's engines here, as `capabilities()` in src-tauri/src/engine/networks.rs
 * reports them on each OS.
 */
import type { EngineErrorPayload, EngineInfo, EngineKind } from "../../../src/lib/api";
import { formatAddress, formatBlock, overlaps, parseCidr, type Block, type Family } from "../../../src/lib/cidr";
import type { HostInterface, NetworkSpace, NetworkSpec, SubnetSuggestion, UsedRange } from "../../../src/lib/networkCreate";
import type { Handler } from "../plumbing";
import { DAY, ago, hex } from "../util";
import { engines, netDefs, networks, onLinux, onMac, scenario } from "../world";

const ID = "w1-network-options";

export const scenarios = {
  [`${ID}-vpn`]: "GlobalProtect routes 10.0.0.0/8 and 172.24.0.0/13 through a VPN, so Suggest a Free Subnet stays clear of them",
  [`${ID}-swarm`]: "Docker Engine is part of a Swarm, so it offers overlay networks and Attachable",
  [`${ID}-error`]: "The engine refuses the new network: another network took its subnet a moment before",
  [`${ID}-unread`]: "Quayside can't read the engine's networks, so Suggest only avoids this computer's routes",
};

const is = (name: string) => scenario === `${ID}-${name}`;

// ───────────── What each engine can do ─────────────

const OS = onMac ? "macOS" : "Windows";
const no = (reason: string) => ({ support: "unsupported" as const, reason });
const yes = { support: "available" as const };

function capabilities(kind: EngineKind): EngineInfo["capabilities"] {
  const lan =
    kind === "wslc"
      ? no("WSL Containers makes bridge networks only.")
      : kind === "apple"
        ? no("Apple's containers have one kind of network, which works like a bridge.")
        : onLinux
          ? kind === "podman"
            ? no("Rootless Podman can't reach this computer's network interfaces, so containers can't get addresses on your network. Run Podman as root for macvlan and ipvlan networks.")
            : yes
          : kind === "docker"
            ? no(`Docker Engine runs in a VM on ${OS}, so containers on a macvlan or ipvlan network would get addresses on the VM's network rather than yours. Docker Engine on Linux makes them.`)
            : no(`Podman runs in a machine (a VM) on ${OS}, so containers on a macvlan or ipvlan network would get addresses on the VM's network rather than yours. Podman on Linux makes them when it runs as root.`);
  const name = engines.find((e) => e.kind === kind)?.displayName ?? kind;
  return [
    { feature: "networks.create.macvlan", ...lan },
    { feature: "networks.create.ipvlan", ...lan },
    {
      feature: "networks.create.overlay",
      ...(kind === "docker"
        ? yes
        : kind === "podman"
          ? no("Overlay networks belong to Docker Swarm, which Podman doesn't have.")
          : kind === "wslc"
            ? no("WSL Containers makes bridge networks only.")
            : no("Apple's containers have one kind of network, which works like a bridge.")),
    },
    { feature: "networks.create.gateway", ...(kind === "apple" ? no("Apple's containers choose the gateway and each container's address themselves.") : yes) },
    { feature: "networks.create.dualStack", ...(kind === "wslc" ? no("WSL Containers takes one subnet per network, so with IPv6 on, it picks the IPv4 subnet itself.") : yes) },
    { feature: "networks.create.ipv4Only", ...(kind === "apple" ? no("Apple's containers give every network an IPv6 subnet as well.") : yes) },
    {
      feature: "networks.create.dns",
      ...(kind === "podman" ? yes : kind === "apple" ? no("Apple's containers set DNS servers for each container rather than each network.") : no(`${name} sets DNS servers for each container rather than each network.`)),
    },
    { feature: "networks.create.attachable", ...(kind === "docker" ? yes : no(`Attachable is for Docker Swarm's overlay networks, which ${name} doesn't have.`)) },
  ];
}

for (const e of engines) e.capabilities.push(...capabilities(e.kind));

// A Swarm's ingress network is how the window knows Docker Engine is in one.
if (is("swarm")) {
  networks.push({ id: hex("net:ingress"), name: "ingress", driver: "overlay", internal: false, ipv6: false, builtin: true, createdAt: ago(DAY) });
  netDefs().push({ name: "ingress", driver: "overlay", builtin: true, internal: false, subnet: "10.0.0.0/24", gateway: "10.0.0.1", createdAgo: DAY });
}

// ───────────── What's in use ─────────────

const route = (prefix: string, name: string, vpn: string | null = null, gateway: string | null = null): UsedRange => ({ prefix, family: prefix.includes(":") ? "ipv6" : "ipv4", source: "route", name, gateway, vpn });

function routes(): UsedRange[] {
  if (onMac) return [route("192.168.1.0/24", "en0"), route("192.168.64.0/24", "bridge100")];
  if (onLinux) return [route("192.168.1.0/24", "wlp2s0"), route("10.10.0.0/24", "enp3s0")];
  const here = [route("172.19.0.0/20", "vEthernet (WSL (Hyper-V firewall))"), route("172.29.48.0/20", "vEthernet (Default Switch)"), route("192.168.1.0/24", "Wi-Fi")];
  return is("vpn") ? [route("10.0.0.0/8", "Ethernet 3", "GlobalProtect"), route("172.24.0.0/13", "Ethernet 3", "GlobalProtect"), ...here] : here;
}

const interfaces = (): HostInterface[] =>
  onLinux
    ? [
        { name: "wlp2s0", subnet: "192.168.1.0/24", address: "192.168.1.20", gateway: "192.168.1.1", default: true },
        { name: "enp3s0", subnet: "10.10.0.0/24", address: "10.10.0.5", gateway: null, default: false },
      ]
    : onMac
      ? [{ name: "en0", subnet: "192.168.1.0/24", address: "192.168.1.20", gateway: "192.168.1.1", default: true }]
      : [{ name: "Wi-Fi", subnet: "192.168.1.0/24", address: "192.168.1.46", gateway: "192.168.1.1", default: true }];

const blockOf = (prefix: string) => {
  const p = parseCidr(prefix);
  return p.ok ? p.block : null;
};

function space(engine: EngineKind): NetworkSpace {
  const unread = is("unread");
  const nets: UsedRange[] = unread
    ? []
    : netDefs().flatMap((n) => (n.subnet ? [{ prefix: n.subnet, family: "ipv4" as Family, source: "network" as const, name: n.name, gateway: null, vpn: null }] : []));
  const fromRoutes = routes().filter((r) => !nets.some((n) => n.prefix === r.prefix));
  const used = [...nets, ...fromRoutes].sort((a, b) => {
    const x = blockOf(a.prefix)!;
    const y = blockOf(b.prefix)!;
    return x.family !== y.family ? (x.family === "ipv4" ? -1 : 1) : x.start < y.start ? -1 : x.start > y.start ? 1 : 0;
  });
  return {
    engine,
    used,
    interfaces: interfaces(),
    networks: new Set(nets.map((n) => n.name)).size,
    routes: routes().length,
    networksProblem: unread ? "WSL Containers didn't answer within 30 seconds." : null,
    routesProblem: null,
    ms: 864,
    readMs: Date.now(),
  };
}

// ───────────── Suggest a Free Subnet ─────────────

const v4 = (a: number, b: number, c: number, d: number) => (BigInt(a) << 24n) | (BigInt(b) << 16n) | (BigInt(c) << 8n) | BigInt(d);
/** The backend's `POOLS_V4`, in its order. */
const POOLS: [bigint, bigint][] = [
  [v4(172, 20, 0, 0), v4(172, 31, 255, 255)],
  [v4(192, 168, 100, 0), v4(192, 168, 255, 255)],
  [v4(10, 100, 0, 0), v4(10, 255, 255, 255)],
  [v4(172, 16, 0, 0), v4(172, 19, 255, 255)],
  [v4(192, 168, 0, 0), v4(192, 168, 99, 255)],
  [v4(10, 0, 0, 0), v4(10, 99, 255, 255)],
  [v4(172, 16, 0, 0), v4(172, 31, 255, 255)],
  [v4(192, 168, 0, 0), v4(192, 168, 255, 255)],
  [v4(10, 0, 0, 0), v4(10, 255, 255, 255)],
];

function firstFree(len: number, used: Block[]): Block | null {
  const step = 1n << BigInt(32 - len);
  for (const [first, last] of POOLS) {
    for (let at = ((first + step - 1n) / step) * step; at + step - 1n <= last; at += step) {
      const candidate: Block = { family: "ipv4", start: at, len };
      if (!used.some((u) => overlaps(u, candidate))) return candidate;
    }
  }
  return null;
}

function suggest(engine: EngineKind, family: Family, prefix: number | null): SubnetSuggestion {
  const s = space(engine);
  const used = s.used.flatMap((u) => {
    const b = blockOf(u.prefix);
    return b && b.family === family ? [b] : [];
  });
  const vpns = [...new Set(s.used.filter((u) => u.vpn && blockOf(u.prefix)?.family === family).map((u) => u.vpn!))];
  if (family === "ipv6") {
    // A fixed unique local block, so screenshots stay the same; the backend picks 40 random bits.
    const subnet = `fd3c:9a1e:7f04::/${prefix ?? 64}`;
    return { subnet, family, gateway: "fd3c:9a1e:7f04::1", networks: s.networks, routes: s.routes, vpns, ms: 0.04, fresh: false };
  }
  const block = firstFree(prefix ?? 24, used);
  if (!block) throw { code: "invalidInput", message: `No private /${prefix ?? 24} is free here: networks and routes cover them all. Enter a subnet yourself.`, detail: null } satisfies EngineErrorPayload;
  const gateway = formatAddress("ipv4", block.start + 1n);
  return { subnet: formatBlock(block), family, gateway, networks: s.networks, routes: s.routes, vpns, ms: 0.05, fresh: false };
}

// ───────────── Creating ─────────────

function create(spec: NetworkSpec): string {
  if (is("error")) {
    throw {
      code: "command",
      message: `Another network already uses addresses in ${spec.subnet ?? "the subnet the engine picked"}. Suggest a Free Subnet finds one nothing uses.`,
      detail: "Error response from daemon: invalid pool request: Pool overlaps with other one on this address space",
    } satisfies EngineErrorPayload;
  }
  const id = hex(`net:${spec.name}`);
  networks.push({ id, name: spec.name, driver: spec.driver, internal: spec.internal, ipv6: spec.ipv6, builtin: false, createdAt: ago(0) });
  // Left empty, the engine picks a /16, as Docker Engine's default pools do.
  const picked = spec.subnet ? null : firstFree(16, space("wslc").used.flatMap((u) => (blockOf(u.prefix) ? [blockOf(u.prefix)!] : [])));
  const subnet = spec.subnet ?? (picked ? formatBlock(picked) : null);
  const gateway = spec.gateway ?? (picked ? formatAddress("ipv4", picked.start + 1n) : null);
  netDefs().push({ name: spec.name, driver: spec.driver, builtin: false, internal: spec.internal, subnet, gateway, createdAgo: 0 });
  return id;
}

export const handlers: Record<string, Handler> = {
  network_space: (a) => space(a.engine as EngineKind),
  network_suggest_subnet: (a) => suggest(a.engine as EngineKind, a.family as Family, (a.prefix as number | null | undefined) ?? null),
  network_create: (a) => create(a.spec as NetworkSpec),
};
