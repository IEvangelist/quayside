/**
 * Cleanups that list what they remove and say what they freed (docs/specs/retro-0.12.md, retro-cleanups).
 * `prune_plan` reads the lists the rest of the demo answers, through `dispatch`, so what another
 * feature adds to a list (leftovers' networks and volumes) shows in it, and picks what goes and what
 * stays as the engine side does (src-tauri/src/engine/cleanup.rs). `prune` takes exactly the IDs it's
 * given out of the demo's world, so the rows go and Storage's numbers drop, and says what that freed
 * from the plan's sizes. A feature's own items go in its wrap of `prune`, as leftovers' do.
 * `?scenario=retro-cleanups-left-over` leaves stopped containers behind: a test run that installed
 * its packages, a migration that ran once, and the server of Quayside's Kubernetes cluster, which
 * Remove Stopped keeps.
 */
import type { CleanupItem, CleanupKeep, CleanupPlan, CleanupResult, Container, EngineKind, Image, Network, PruneTarget, Volume, VolumeUser } from "../../../src/lib/api";
import { dispatch } from "../handlers";
import { removeImage } from "../images";
import { clearBuildCache } from "../more";
import { scenario } from "../params";
import type { Args, Handler } from "../plumbing";
import { DAY, HOUR, hex } from "../util";
import { addContainer, defOf, removeContainer, removeNetwork, removeVolume, volumeSize, writableOf } from "../world";

const ID = "retro-cleanups";

export const scenarios = {
  [`${ID}-left-over`]:
    "Stopped containers left behind: a test run's with its packages, a migration's, and the server of Quayside's Kubernetes cluster, which Remove Stopped keeps",
};

type Listed = Exclude<PruneTarget, "buildCache">;

if (scenario === `${ID}-left-over`) {
  const stopped = (name: string, image: string, command: string, exitCode: number, createdAgo: number, writable: number) =>
    addContainer({
      name,
      image,
      command,
      state: "exited",
      health: null,
      upFor: 0,
      createdAgo,
      exitCode,
      ports: [],
      project: null,
      service: null,
      networks: ["bridge"],
      ips: {},
      env: [],
      mounts: [],
      restart: "no",
      cpu: 0,
      mem: 0,
      limit: 0,
      pids: 0,
      writable,
    });
  stopped("node-test-run", "node:22-alpine", "npm test", 1, 3 * HOUR, 186_400_000);
  stopped("db-migrate", "postgres:17-alpine", "psql -f /migrations/0042_orders.sql", 0, 2 * DAY, 2_380_000);
  stopped("k3d-quayside-server-0", "rancher/k3s:v1.33.4-k3s1", "/bin/k3d-entrypoint.sh server", 0, 12 * DAY, 512_000_000);
}

/** One of the demo's lists, as the pages read it: from whichever fixture answers the command. */
async function ask<T>(cmd: string, engine: EngineKind): Promise<T> {
  return (await dispatch(cmd, { engine })) as T;
}

const item = (id: string, name: string, sizeBytes: number | undefined, keep?: CleanupKeep): CleanupItem => ({
  id,
  name,
  ...(sizeBytes != null ? { sizeBytes } : {}),
  ...(keep ? { keep } : {}),
});

/** What goes first, largest first, then what stays; each by name after that. */
function ordered(items: CleanupItem[]): CleanupItem[] {
  return items.sort((a, b) => Number(!!a.keep) - Number(!!b.keep) || (a.keep ? 0 : (b.sizeBytes ?? 0) - (a.sizeBytes ?? 0)) || a.name.localeCompare(b.name));
}

const inUse = (by: string[], counted = 0): CleanupKeep | undefined => (Math.max(by.length, counted) > 0 ? { reason: "inUse", by, count: Math.max(by.length, counted) } : undefined);

/** A size for a volume the world doesn't measure, such as one another feature adds: the same on every visit. */
const someSize = (name: string) => ((parseInt(hex(`size:${name}`, 6), 16) % 90) + 4) * 1_000_000;

/** Whether a container's image field names this image: by a tag, by `name` for `name:latest`, or by ID. */
function runs(c: Container, image: Image, refs: string[]) {
  const id = image.id.replace(/^sha256:/, "");
  return refs.some((r) => c.image === r || (r.endsWith(":latest") && c.image === r.slice(0, -":latest".length))) || (c.image.replace(/^sha256:/, "").length >= 12 && id.startsWith(c.image.replace(/^sha256:/, "")));
}

function imageItems(images: Image[], containers: Container[], untaggedOnly: boolean): CleanupItem[] {
  const ids = [...new Set(images.map((i) => i.id))];
  return ids.flatMap((id) => {
    const rows = images.filter((i) => i.id === id);
    const refs = [...new Set(rows.filter((i) => i.repository && i.tag).map((i) => `${i.repository}:${i.tag}`))].sort();
    if (untaggedOnly && refs.length > 0) return [];
    const users = containers.filter((c) => runs(c, rows[0], refs)).map((c) => c.name);
    const held = rows.find((i) => i.held)?.held;
    const keep: CleanupKeep | undefined = held
      ? { reason: "rollBack", reference: held.reference }
      : rows.some((i) => i.pin === "user" || i.pin === "app")
        ? { reason: "pinned" }
        : inUse(users, Math.max(...rows.map((i) => i.containers ?? 0)));
    const repository = refs.length === 0 ? rows.find((i) => i.repository)?.repository : undefined;
    return [{ ...item(id, refs.length ? refs.join(", ") : id, rows[0].sizeBytes ?? undefined, keep), ...(repository ? { repository } : {}) }];
  });
}

async function plan(engine: EngineKind, target: Listed): Promise<CleanupPlan> {
  switch (target) {
    case "containers": {
      const list = await ask<Container[]>("containers_list", engine);
      const measured = engine !== "apple";
      const items = list
        .filter((c) => ["created", "exited", "dead"].includes(c.state) && !c.name.startsWith("quayside-helper-"))
        .map((c) => {
          const def = defOf(c.id);
          return item(c.id, c.name, measured && def ? writableOf(def) : undefined, c.name.startsWith("k3d-quayside-") ? { reason: "cluster" } : undefined);
        });
      return { items: ordered(items) };
    }
    case "danglingImages":
    case "unusedImages": {
      const [images, containers] = await Promise.all([ask<Image[]>("images_list", engine), ask<Container[]>("containers_list", engine)]);
      return { items: ordered(imageItems(images, containers, target === "danglingImages")) };
    }
    case "volumes": {
      const [list, users] = await Promise.all([ask<Volume[]>("volumes_list", engine), ask<Record<string, VolumeUser[]>>("volumes_used_by", engine)]);
      // Docker's CLI measures volumes; Podman's and WSL Containers' don't.
      const measured = engine === "docker" || engine === "windows" || engine === "apple";
      const items = list.map((v) => {
        const by = (users[v.name] ?? []).map((u) => u.name);
        const goes = /^[0-9a-f]{64}$/.test(v.name) && !v.cluster && by.length === 0;
        const keep: CleanupKeep | undefined = goes ? undefined : (inUse(by) ?? (v.cluster ? { reason: "cluster" } : { reason: "named" }));
        return item(v.name, v.name, measured ? volumeSize(v.name) || someSize(v.name) : undefined, keep);
      });
      return { items: ordered(items) };
    }
    case "networks": {
      const [list, containers] = await Promise.all([ask<Network[]>("networks_list", engine), ask<Container[]>("containers_list", engine)]);
      const items = list
        .filter((n) => !n.builtin)
        .map((n) => {
          const by = containers.filter((c) => c.networks?.includes(n.name)).map((c) => c.name);
          return item(n.name, n.name, undefined, inUse(by) ?? (n.cluster ? { reason: "cluster" } : undefined));
        });
      return { items: ordered(items) };
    }
  }
}

/** How each cleanup takes one item out of the shared world; another feature's items go in its own wrap. */
const take: Record<Listed, (id: string) => boolean> = {
  containers: removeContainer,
  danglingImages: removeImage,
  unusedImages: removeImage,
  volumes: removeVolume,
  networks: removeNetwork,
};

async function prune(a: Args): Promise<CleanupResult> {
  const target = a.target as PruneTarget;
  if (target === "buildCache") return { removed: [], failed: [], kept: [], freedBytes: clearBuildCache() };
  const wanted = new Set<string>(Array.isArray(a.ids) ? a.ids : []);
  const fresh = await plan(a.engine as EngineKind, target);
  const result: CleanupResult = { removed: [], failed: [], kept: [] };
  let freed: number | null = 0;
  for (const i of fresh.items.filter((i) => wanted.has(i.id))) {
    if (i.keep) {
      result.kept.push(i);
      continue;
    }
    take[target](i.id);
    result.removed.push(i.name);
    freed = freed != null && i.sizeBytes != null ? freed + i.sizeBytes : null;
  }
  if (result.removed.length > 0 && freed != null) result.freedBytes = freed;
  return result;
}

export const handlers: Record<string, Handler> = {
  prune_plan: (a) => {
    if (a.target === "buildCache") throw { code: "invalidInput", message: "Clear Build Cache clears all of it, so there's no list to read.", detail: null };
    return plan(a.engine as EngineKind, a.target as Listed);
  },
  prune,
};
