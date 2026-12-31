/**
 * A container's live connections, on its Network tab (docs/specs/container-connections.md). The shop
 * app's containers call each other as they would: web calls api on 3000, api and worker call db on
 * 5432 and cache on 6379, and api once called GitHub on 443. The engine host reached web through
 * its published port. Each look moves the latest look's time on, as the backend does.
 * `container-connections-needs-helper` starts without the helper image, until Pull Helper and Watch.
 * `container-connections-fails` refuses every look.
 */
import type { ConnectionsReport, Peer } from "../../../src/lib/connections";
import type { Args, Handler } from "../plumbing";
import { scenario } from "../params";
import { MIN } from "../util";
import { containerList } from "../world";

const ID = "container-connections";
export const scenarios = {
  [`${ID}-needs-helper`]: "busybox isn't on the engine yet, so a container's Connections section offers Pull Helper and Watch, then shows its connections",
  [`${ID}-fails`]: "Every look at a container's connections is refused by the engine",
};

const HELPER = "busybox:1.37";
const GATEWAY = { frontend: "172.20.0.1" };

interface Link {
  from: string;
  to: string;
  port: number;
  protocol: string | null;
  /** Sockets open now; 0 for one seen earlier. */
  now: number;
  /** Seconds since it was last seen, when it's closed. */
  closedAgo?: number;
}

/** Who calls whom in the shop app. `host` is the engine host; an address is anything outside. */
const LINKS: Link[] = [
  { from: "host", to: "shop-web-1", port: 80, protocol: "http", now: 1 },
  { from: "shop-web-1", to: "shop-api-1", port: 3000, protocol: null, now: 2 },
  { from: "host", to: "shop-api-1", port: 3000, protocol: null, now: 0, closedAgo: 2 * MIN },
  { from: "shop-api-1", to: "shop-db-1", port: 5432, protocol: "postgres", now: 3 },
  { from: "shop-api-1", to: "shop-cache-1", port: 6379, protocol: "redis", now: 1 },
  { from: "shop-api-1", to: "140.82.112.22", port: 443, protocol: "https", now: 0, closedAgo: 6 * MIN },
  { from: "shop-worker-1", to: "shop-db-1", port: 5432, protocol: "postgres", now: 1 },
  { from: "shop-worker-1", to: "shop-cache-1", port: 6379, protocol: "redis", now: 2 },
];

const ADDRESS: Record<string, string> = {
  "shop-web-1": "172.20.0.4",
  "shop-api-1": "172.21.0.5",
  "shop-worker-1": "172.21.0.4",
  "shop-db-1": "172.21.0.2",
  "shop-cache-1": "172.21.0.3",
};

const LISTENING: Record<string, number[]> = {
  "shop-web-1": [80],
  "shop-api-1": [3000],
  "shop-db-1": [5432],
  "shop-cache-1": [6379],
  "aspire-dashboard": [18888, 18889],
};

let pulled = scenario !== `${ID}-needs-helper`;
const since = new Map<string, number>();
const looks = new Map<string, number>();

function find(id: string) {
  return containerList().find((c) => c.id === id || c.name === id || c.id.startsWith(id));
}

function peer(link: Link, direction: Peer["direction"], other: string, now: number, first: number, count: number): Peer {
  const container = find(other);
  const last = link.now > 0 ? now : now - (link.closedAgo ?? 0) * 1000;
  const address = other === "host" ? GATEWAY.frontend : (ADDRESS[other] ?? other);
  return {
    direction,
    kind: other === "host" ? "host" : container ? "container" : "address",
    name: container?.name ?? null,
    containerId: container?.id ?? null,
    address,
    port: link.port,
    protocol: link.protocol,
    now: link.now,
    phase: link.now > 0 ? "open" : null,
    firstSeenMs: Math.min(first, last),
    lastSeenMs: last,
    looks: link.now > 0 ? count : 1,
  };
}

function look(args: Args): ConnectionsReport | Promise<never> {
  if (scenario === `${ID}-fails`) return Promise.reject({ code: "command", message: "Error response from daemon: cannot join network namespace of a non running container", detail: null });
  const container = find(String(args.id));
  if (!container) return Promise.reject({ code: "invalidInput", message: "That container no longer exists.", detail: null });
  if (args.allowPull) pulled = true;
  const base: ConnectionsReport = { status: "watching", note: null, helperImage: HELPER, intervalSecs: 5, sinceMs: null, sampledMs: null, listening: [], peers: [] };
  if (container.state !== "running") return { ...base, status: "stopped" };
  if (!pulled) return { ...base, status: "needsHelper" };
  const now = Date.now();
  const first = since.get(container.id) ?? now;
  since.set(container.id, first);
  const count = (looks.get(container.id) ?? 0) + 1;
  looks.set(container.id, count);
  const peers = [
    ...LINKS.filter((l) => l.to === container.name).map((l) => peer(l, "in", l.from, now, first, count)),
    ...LINKS.filter((l) => l.from === container.name).map((l) => peer(l, "out", l.to, now, first, count)),
  ].sort((a, b) => Math.min(b.now, 1) - Math.min(a.now, 1) || b.lastSeenMs - a.lastSeenMs);
  return { ...base, sinceMs: first, sampledMs: now, listening: LISTENING[container.name] ?? [], peers };
}

export const handlers: Record<string, Handler> = {
  container_connections: look,
  container_connections_stop: () => undefined,
};
