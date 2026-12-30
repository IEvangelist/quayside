/**
 * Networks and volumes that say where they came from (docs/specs/leftovers.md). `?scenario=leftovers-left-behind`
 * adds what an app called todo left when its containers went (its network and a named volume),
 * Quayside's Kubernetes cluster's network and volumes, and anonymous volumes: one a registry made
 * and uses, and two nothing uses. Remove Unused takes what it lists, so the rows go.
 * `leftovers-prune-fails` is the same with Remove Unused refused partway.
 */
import type { CleanupResult, Network, Volume, VolumeUser } from "../../../src/lib/api";
import { scenario } from "../params";
import type { Args, Handler } from "../plumbing";
import { DAY, ago, hex } from "../util";
import { addContainer, volumeUsers, volumes as worldVolumes } from "../world";

const ID = "leftovers";

export const scenarios = {
  [`${ID}-left-behind`]:
    "The todo app's network and volume, left after its containers went, beside the shop app's, Quayside's Kubernetes cluster's and anonymous volumes; Remove Unused lists and takes the unused ones",
  [`${ID}-prune-fails`]: "The same, and Remove Unused on networks is refused: a container joined todo_default after the list was read",
};

const on = scenario.startsWith(`${ID}-`);

/** An anonymous volume the registry made for /var/lib/registry, and two nothing uses. */
export const ANON_REGISTRY = "7a3e9c41d2b05f86e1c4a7b39d2e8f60a5c1b7d94e3f2a8c6b0d1e5f7a9c3b2d";
export const ANON_LEFT = ["5e1d0c3b8a7f69e2d4c1b0a9f8e7d6c5b4a3928170f6e5d4c3b2a1908f7e6d5c", "c07a58e2b94d1f36a0e7c5b2d8f14a69e3c0b7d25f8a1e4c6b9d0f3a7e2c5b81"];

const net = (name: string, createdAgo: number, extra: Partial<Network>): Network => ({
  id: hex(`net:${name}`),
  name,
  driver: "bridge",
  internal: false,
  ipv6: false,
  builtin: false,
  createdAt: ago(createdAgo),
  ...extra,
});

const vol = (name: string, createdAgo: number, extra: Partial<Volume> = {}): Volume => ({
  name,
  driver: "local",
  mountpoint: `/var/lib/docker/volumes/${name}/_data`,
  createdAt: ago(createdAgo),
  ...extra,
});

const NETWORKS: Network[] = [net("todo_default", 9 * DAY, { app: "todo" }), net("k3d-quayside", 12 * DAY, { cluster: true })];

const VOLUMES: Volume[] = [
  vol("todo_db-data", 9 * DAY, { app: "todo" }),
  vol("k3d-quayside-server-0-data", 12 * DAY, { cluster: true }),
  vol("k3d-quayside-server-0-node", 12 * DAY, { cluster: true }),
  vol(ANON_REGISTRY, 3 * DAY),
  vol(ANON_LEFT[0], 18 * DAY),
  vol(ANON_LEFT[1], 26 * DAY),
];

if (on) {
  addContainer({
    name: "registry",
    image: "registry:2.8",
    command: "/entrypoint.sh /etc/distribution/config.yml",
    state: "running",
    health: null,
    upFor: 3 * DAY,
    createdAgo: 3 * DAY,
    ports: [{ hostIp: "127.0.0.1", hostPort: 5000, containerPort: 5000, protocol: "tcp" }],
    project: null,
    service: null,
    networks: ["bridge"],
    ips: { bridge: "172.17.0.4" },
    env: [],
    mounts: [{ type: "volume", name: ANON_REGISTRY, source: `/var/lib/docker/volumes/${ANON_REGISTRY}/_data`, target: "/var/lib/registry", rw: true }],
    restart: "unless-stopped",
    cpu: 0.1,
    mem: 12_600_000,
    limit: 8_250_000_000,
    pids: 6,
  });
}

/** What Remove Unused took in this visit. */
const removed = new Set<string>();

function allVolumes(base: Volume[]): Volume[] {
  return [...base, ...VOLUMES].filter((v) => !removed.has(v.name));
}

/** Users of every volume, as `volumes_used_by` answers: only volumes something mounts. */
function usedBy(): Record<string, VolumeUser[]> {
  const names = on ? allVolumes(worldVolumes).map((v) => v.name) : worldVolumes.map((v) => v.name);
  return Object.fromEntries(names.map((name) => [name, volumeUsers(name)] as const).filter(([, users]) => users.length > 0));
}

const refused = "Error response from daemon: error while removing network: network todo_default has active endpoints";

export const handlers: Record<string, Handler> = {
  volumes_used_by: () => usedBy(),
};

/** `base`'s answer, changed by `change` once it's there. */
function after<T>(base: Handler, change: (value: T) => unknown): Handler {
  return (a: Args) => {
    const value = base(a);
    return value instanceof Promise ? value.then((v: T) => change(v)) : change(value as T);
  };
}

export const wraps: Record<string, (base: Handler) => Handler> = {
  networks_list: (base) => (on ? after<Network[]>(base, (list) => [...list, ...NETWORKS].filter((n) => !removed.has(n.name))) : base),
  volumes_list: (base) => (on ? after<Volume[]>(base, allVolumes) : base),
  // The shared cleanup (retro-cleanups.ts) lists and takes these too; this takes them out of the lists.
  prune: (base) => async (a: Args) => {
    if (!on || (a.target !== "networks" && a.target !== "volumes")) return base(a);
    const ids: string[] = Array.isArray(a.ids) ? a.ids : [];
    const fails: string[] = scenario === `${ID}-prune-fails` && a.target === "networks" ? ids.filter((id) => id === "todo_default") : [];
    const result = (await base({ ...a, ids: ids.filter((id) => !fails.includes(id)) })) as CleanupResult;
    const ours = new Set<string>([...NETWORKS.map((n) => n.name), ...VOLUMES.map((v) => v.name)]);
    for (const name of result.removed) if (ours.has(name)) removed.add(name);
    return { ...result, failed: [...result.failed, ...fails.map((name) => ({ name, message: refused }))] };
  },
  object_inspect: (base) => (a: Args) => {
    if (!on) return base(a);
    const network = a.object === "network" ? NETWORKS.find((n) => n.name === a.id) : undefined;
    if (network) {
      return {
        Name: network.name,
        Id: network.id,
        Created: new Date((network.createdAt ?? 0) * 1000).toISOString(),
        Scope: "local",
        Driver: "bridge",
        EnableIPv4: true,
        EnableIPv6: false,
        IPAM: { Driver: "default", Options: null, Config: [{ Subnet: network.cluster ? "172.24.0.0/16" : "172.23.0.0/16", Gateway: network.cluster ? "172.24.0.1" : "172.23.0.1" }] },
        Internal: false,
        Attachable: false,
        Containers: {},
        Labels: network.cluster ? { app: "k3d" } : { "com.docker.compose.network": "default", "com.docker.compose.project": "todo" },
      };
    }
    const volume = a.object === "volume" ? VOLUMES.find((v) => v.name === a.id) : undefined;
    if (volume) {
      const labels: Record<string, string> = volume.cluster
        ? { "dev.quayside.cluster": "quayside" }
        : volume.app
          ? { "com.docker.compose.project": volume.app, "com.docker.compose.volume": "db-data" }
          : { "com.docker.volume.anonymous": "" };
      return { CreatedAt: new Date((volume.createdAt ?? 0) * 1000).toISOString(), Driver: "local", Labels: labels, Mountpoint: volume.mountpoint, Name: volume.name, Options: null, Scope: "local" };
    }
    return base(a);
  },
};
