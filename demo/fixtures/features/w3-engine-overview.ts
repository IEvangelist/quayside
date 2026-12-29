/**
 * Every engine at once (docs/specs/w3-engine-overview.md): the Engines page's glance at each running
 * engine and its images for a search, answered from the demo's worlds.
 *
 * The engine in use answers with the world every other page shows (`../world.ts`), Windows
 * containers with their own (`./w3-windows-containers.ts`), and every other engine with a world of
 * its own here: Docker Engine runs storefront and the Aspire dashboard, build-box runs CI, gpu-lab
 * runs models. Readings move with the clock, so the page's trends have something to draw. Like the
 * backend, the first glance at an engine reads its last change from the containers' status text, and
 * later ones from what changed since.
 *
 * The remote engine in use counts its ports forwarded here from what `./remote-ports.ts` answers.
 * The forwards scenario lays a reconnecting forward and a refused one over it, so the tile shows
 * every state it counts.
 */
import type { Container, ContainerState, ContainerStats, EngineErrorPayload, EngineInfo, EngineKind, Health } from "../../../src/lib/api";
import type { Change, Glance, GlanceItem, Tagged } from "../../../src/lib/engineOverview";
import type { RemoteOverview } from "../../../src/lib/remoteEngines";
import type { Forward, ForwardProblem, RemotePorts } from "../../../src/lib/remotePorts";
import { imageList } from "../images";
import { internals, type Handler } from "../plumbing";
import { DAY, HOUR, MIN, hex, upFor } from "../util";
import { containerList, containerStats, scenario } from "../world";
import { worlds as windowsWorlds } from "./w3-windows-containers";

const id = "w3-engine-overview";
export const scenarios = {
  [`${id}-failing`]: "Docker Engine stops answering, so its tile says why and a search leaves it out",
  [`${id}-stopped`]: "Docker Engine's WSL distro stopped after Quayside found it, so its tile says so and nothing starts it",
  [`${id}-quiet`]: "Docker Engine has no containers, so its tile says so and its CPU and memory read zero",
  [`${id}-forwards`]: "Once build-box is in use, three of its ports are forwarded here, one of them reconnecting after its connection dropped, and build-box refused a fourth",
};
const is = (name: string) => scenario === `${id}-${name}`;

/** A container in one of this file's worlds. */
interface Box {
  name: string;
  image: string;
  app?: string;
  state: ContainerState;
  health?: Health;
  /** Seconds since it started, or since it exited. */
  since: number;
  code?: number;
  /** Its CPU, 100 for one CPU, and memory, when it runs. */
  cpu?: number;
  memory?: number;
}

const GB = 1e9;

const DOCKER: Box[] = [
  { name: "storefront-web-1", image: "nginx:1.29-alpine", app: "storefront", state: "running", since: 5 * HOUR, cpu: 0.6, memory: 14e6 },
  { name: "storefront-api-1", image: "storefront-api:dev", app: "storefront", state: "running", since: 5 * HOUR, cpu: 4.2, memory: 186e6 },
  { name: "storefront-db-1", image: "postgres:17-alpine", app: "storefront", state: "running", health: "healthy", since: 5 * HOUR, cpu: 1.4, memory: 98e6 },
  { name: "storefront-cache-1", image: "redis:8-alpine", app: "storefront", state: "running", since: 5 * HOUR, cpu: 0.7, memory: 11e6 },
  { name: "storefront-worker-1", image: "storefront-worker:dev", app: "storefront", state: "exited", since: 4 * MIN, code: 137 },
  { name: "aspire-dashboard", image: "mcr.microsoft.com/aspire/nightly/dashboard:latest", state: "running", since: 2 * DAY, cpu: 0.9, memory: 142e6 },
  { name: "pgadmin", image: "dpage/pgadmin4:9.10", state: "exited", since: 3 * DAY, code: 0 },
];

const WSLC: Box[] = [
  { name: "notes-web-1", image: "nginx:1.29-alpine", app: "notes", state: "running", since: 26 * HOUR, cpu: 0.3, memory: 9e6 },
  { name: "notes-api-1", image: "node:24-alpine", app: "notes", state: "running", since: 26 * HOUR, cpu: 2.1, memory: 121e6 },
  { name: "notes-db-1", image: "postgres:17-alpine", app: "notes", state: "running", health: "healthy", since: 26 * HOUR, cpu: 0.8, memory: 64e6 },
];

const PODMAN: Box[] = [
  { name: "inventory-api-1", image: "quay.io/acme/inventory:3.2", app: "inventory", state: "running", since: 40 * MIN, cpu: 2.6, memory: 156e6 },
  { name: "inventory-db-1", image: "docker.io/library/postgres:17-alpine", app: "inventory", state: "running", since: 40 * MIN, cpu: 1.1, memory: 71e6 },
];

const APPLE: Box[] = [{ name: "lab", image: "docker.io/library/python:3.13-slim", state: "running", since: 2 * HOUR, cpu: 0.4, memory: 38e6 }];

/** build-box, Docker Engine on another computer, and gpu-lab, Podman on another (`./w2-remote-engines.ts`). */
const BUILD_BOX = "3f9a0c1e";
const REMOTE: Record<string, Box[]> = {
  [BUILD_BOX]: [
    { name: "ci-runner-1", image: "ghcr.io/actions/actions-runner:2.330.0", app: "ci", state: "running", since: 9 * DAY, cpu: 11.5, memory: 812e6 },
    { name: "ci-runner-2", image: "ghcr.io/actions/actions-runner:2.330.0", app: "ci", state: "running", since: 9 * DAY, cpu: 7.8, memory: 640e6 },
    { name: "ci-db-1", image: "postgres:17-alpine", app: "ci", state: "running", health: "healthy", since: 9 * DAY, cpu: 1.9, memory: 210e6 },
    { name: "registry", image: "registry:2", state: "running", since: 21 * DAY, cpu: 0.2, memory: 24e6 },
    { name: "nightly-build", image: "storefront-api:dev", state: "exited", since: 7 * HOUR, code: 0 },
  ],
  b71d24a0: [
    { name: "ollama", image: "docker.io/ollama/ollama:0.13.1", state: "running", since: 3 * DAY, cpu: 38.0, memory: 9.6e9 },
    { name: "jupyter", image: "quay.io/jupyter/pytorch-notebook:cuda12-latest", state: "running", since: 6 * HOUR, cpu: 3.4, memory: 2.1e9 },
  ],
};

/** What each world takes on the drive, as the backend measures it. */
const DISK: Record<string, { bytes: number; source: "drive" | "engine"; detail: string | null }> = {
  wslc: { bytes: 14.2 * GB, source: "drive", detail: "Session disks with its images, containers and volumes" },
  docker: { bytes: 23.8 * GB, source: "drive", detail: "WSL distro Ubuntu-24.04" },
  podman: { bytes: 9.1 * GB, source: "drive", detail: "Machine podman-machine-default" },
  apple: { bytes: 6.4 * GB, source: "engine", detail: null },
  windows: { bytes: 31.5 * GB, source: "engine", detail: null },
  "remote:3f9a0c1e": { bytes: 118 * GB, source: "engine", detail: null },
  "remote:b71d24a0": { bytes: 74 * GB, source: "engine", detail: null },
};

const LOCAL: Partial<Record<EngineKind, Box[]>> = { docker: DOCKER, wslc: WSLC, podman: PODMAN, apple: APPLE };

const started = Date.now();
const seconds = () => (Date.now() - started) / 1000;

function status(box: Box): string {
  if (box.state === "running") return `Up ${upFor(box.since + seconds())}${box.health ? ` (${box.health})` : ""}`;
  if (box.state === "exited") return `Exited (${box.code ?? 0}) ${upFor(box.since + seconds())} ago`;
  return "Created";
}

function itemOf(key: string, box: Box): GlanceItem {
  return { id: hex(`overview:${key}:${box.name}`), name: box.name, image: box.image, state: box.state, health: box.health ?? null, app: box.app ?? null, status: status(box) };
}

/** A reading that moves with the clock, around `base`. */
function wave(base: number, i: number, swing = 0.6) {
  const t = seconds();
  return Math.max(0, base * (1 + swing * Math.sin(t / 9 + i * 1.3) + swing * 0.4 * Math.sin(t / 3.7 + i)));
}

function boxesUsage(boxes: Box[]): { cpu: number; memory: number } {
  return boxes.reduce(
    (sum, b, i) => (b.state === "running" ? { cpu: sum.cpu + wave(b.cpu ?? 0, i), memory: sum.memory + Math.round(wave(b.memory ?? 0, i, 0.05)) } : sum),
    { cpu: 0, memory: 0 },
  );
}

function statsUsage(stats: ContainerStats[]): { cpu: number; memory: number } {
  return stats.reduce((sum, s) => ({ cpu: sum.cpu + (s.cpuPercent ?? 0), memory: sum.memory + s.memoryUsedBytes }), { cpu: 0, memory: 0 });
}

const fromContainer = (c: Container): GlanceItem => ({ id: c.id, name: c.name, image: c.image, state: c.state, health: c.health, app: c.composeProject, status: c.status });

// ───────────── What changed, as the backend reads it ─────────────

const UNITS: Record<string, number> = { second: 1, minute: 60, hour: 3600, day: 86_400, week: 604_800, month: 2_592_000, year: 31_536_000 };

function durationSecs(text: string): number | null {
  const t = text.trim().toLowerCase();
  if (t === "less than a second") return 0;
  if (t === "about a minute") return 60;
  if (t === "about an hour") return 3600;
  const m = /^(\d+) (\w+?)s?$/.exec(t);
  return m && UNITS[m[2]] ? Number(m[1]) * UNITS[m[2]] : null;
}

function fromStatus(item: GlanceItem, now: number): Change | null {
  const up = /^up (.+?)(?: \((?!paused).*\))?$/i.exec(item.status);
  if (up && !/\(paused\)/i.test(item.status)) {
    const secs = durationSecs(up[1]);
    return secs == null ? null : { name: item.name, what: "started", atMs: now - secs * 1000, about: true, exitCode: null, more: 0 };
  }
  const exited = /^(exited|restarting) \((-?\d+)\) (.+) ago$/i.exec(item.status);
  if (!exited) return null;
  const secs = durationSecs(exited[3]);
  return secs == null ? null : { name: item.name, what: exited[1].toLowerCase() === "exited" ? "stopped" : "restarting", atMs: now - secs * 1000, about: true, exitCode: Number(exited[2]), more: 0 };
}

const memory = new Map<string, { atMs: number; seen: Map<string, { name: string; state: ContainerState }>; last: Change | null }>();

function lastChange(key: string, items: GlanceItem[], now: number): Change | null {
  const before = memory.get(key);
  let last: Change | null;
  if (before && now - before.atMs <= 45_000) {
    const changes: Change[] = [];
    for (const item of items) {
      const was = before.seen.get(item.id);
      if (was?.state === item.state) continue;
      const what = !was ? (item.state === "running" ? "started" : "created") : item.state === "running" ? "started" : item.state === "exited" || item.state === "dead" ? "stopped" : item.state === "paused" ? "paused" : null;
      if (what) changes.push({ name: item.name, what, atMs: now, about: false, exitCode: what === "stopped" ? (fromStatus(item, now)?.exitCode ?? null) : null, more: 0 });
    }
    for (const [id, was] of before.seen) if (!items.some((i) => i.id === id)) changes.push({ name: was.name, what: "removed", atMs: now, about: false, exitCode: null, more: 0 });
    last = changes.length ? { ...changes[0], more: changes.length - 1 } : before.last;
  } else {
    last = items.map((i) => fromStatus(i, now)).reduce<Change | null>((a, b) => (b && (!a || b.atMs > a.atMs) ? b : a), null);
  }
  memory.set(key, { atMs: now, seen: new Map(items.map((i) => [i.id, { name: i.name, state: i.state }])), last });
  return last;
}

// ───────────── The commands ─────────────

/** Whether each engine has been glanced at: its disk is measured in the background after the first. */
const measured = new Set<string>();

function glanceOf(key: string, items: GlanceItem[], usage: { cpu: number; memory: number }): Glance {
  const now = Date.now();
  const running = items.filter((i) => i.state === "running").length;
  const disk = DISK[key];
  const first = !measured.has(key);
  measured.add(key);
  return {
    reach: "answered",
    why: null,
    atMs: now,
    tookMs: key.startsWith("remote:") ? 640 : key === "wslc" ? 310 : 180,
    containers: items,
    running,
    total: items.length,
    cpuPercent: running ? Number(usage.cpu.toFixed(2)) : 0,
    memoryBytes: running ? usage.memory : 0,
    disk: disk && !first ? { ...disk, atMs: now } : null,
    measuring: !!disk && first,
    last: lastChange(key, items, now),
    problem: null,
  };
}

const fail = (code: EngineErrorPayload["code"], message: string, detail: string | null = null): EngineErrorPayload => ({ code, message, detail });

/** The engine in use, from the shared fixtures: its kind, and the remote engine's id when it's one. */
async function inUse(): Promise<{ kind: EngineKind | null; remote: string | null }> {
  const boot = (await internals().invoke("engines_bootstrap")) as { engines: EngineInfo[]; active: { kind: EngineKind } | null };
  const remotes = (await internals().invoke("remote_engines")) as RemoteOverview | null;
  return { kind: boot.active?.kind ?? null, remote: remotes?.active ?? null };
}

const docker = (kind: EngineKind) => kind === "docker";

async function glance(args: Record<string, unknown>): Promise<Glance> {
  const active = await inUse();
  if (typeof args.remote === "string") {
    const key = `remote:${args.remote}`;
    if (active.remote === args.remote) return glanceOf(key, containerList().map(fromContainer), statsUsage(containerStats()));
    const boxes = REMOTE[args.remote] ?? [];
    return glanceOf(key, boxes.map((b) => itemOf(key, b)), boxesUsage(boxes));
  }
  const kind = args.engine as EngineKind;
  if (docker(kind) && is("failing")) throw fail("command", "Cannot connect to the Docker daemon at unix:///var/run/docker.sock. Is the docker daemon running?");
  if (docker(kind) && is("stopped")) return { ...glanceOf(kind, [], { cpu: 0, memory: 0 }), reach: "stopped", why: "Its WSL distro, Ubuntu-24.04, is stopped.", cpuPercent: null, memoryBytes: null, disk: null, measuring: false, last: null };
  if (kind === "windows") {
    const items = (windowsWorlds.windows.containers_list({}) as Container[]).map(fromContainer);
    const running = items.filter((i) => i.state === "running");
    return glanceOf(kind, items, { cpu: running.reduce((n, _, i) => n + wave(1.6, i), 0), memory: running.length * 310e6 });
  }
  if (active.kind === kind && !active.remote) return glanceOf(kind, containerList().map(fromContainer), statsUsage(containerStats()));
  const boxes = docker(kind) && is("quiet") ? [] : (LOCAL[kind] ?? []);
  return glanceOf(kind, boxes.map((b) => itemOf(kind, b)), boxesUsage(boxes));
}

function tagged(references: [string, number][]): Tagged[] {
  return references.map(([reference, sizeBytes]) => ({ reference, id: hex(`image:${reference}`, 12), sizeBytes }));
}

const spell = (r: string) => r.replace(/^docker\.io\//, "").replace(/^library\//, "");

const IMAGES: Record<string, [string, number][]> = {
  docker: [
    ["nginx:1.29-alpine", 52e6],
    ["storefront-api:dev", 318e6],
    ["postgres:17-alpine", 278e6],
    ["redis:8-alpine", 61e6],
    ["storefront-worker:dev", 296e6],
    ["mcr.microsoft.com/aspire/nightly/dashboard:latest", 215e6],
    ["dpage/pgadmin4:9.10", 528e6],
  ],
  wslc: [
    ["nginx:1.29-alpine", 52e6],
    ["node:24-alpine", 162e6],
    ["postgres:17-alpine", 278e6],
  ],
  podman: [
    ["quay.io/acme/inventory:3.2", 244e6],
    ["postgres:17-alpine", 278e6],
  ],
  apple: [["python:3.13-slim", 131e6]],
  "remote:3f9a0c1e": [
    ["ghcr.io/actions/actions-runner:2.330.0", 1.3e9],
    ["postgres:17-alpine", 278e6],
    ["registry:2", 25e6],
    ["storefront-api:dev", 318e6],
  ],
  "remote:b71d24a0": [
    ["ollama/ollama:0.13.1", 3.4e9],
    ["quay.io/jupyter/pytorch-notebook:cuda12-latest", 9.8e9],
  ],
};

async function images(args: Record<string, unknown>): Promise<Tagged[]> {
  const active = await inUse();
  const key = typeof args.remote === "string" ? `remote:${args.remote}` : (args.engine as EngineKind);
  const shared = typeof args.remote === "string" ? active.remote === args.remote : active.kind === key && !active.remote;
  if (key === "docker" && is("failing")) throw fail("command", "Cannot connect to the Docker daemon at unix:///var/run/docker.sock. Is the docker daemon running?");
  if (key === "windows") {
    const list = windowsWorlds.windows.images_list({}) as { repository: string | null; tag: string | null; sizeBytes: number | null }[];
    return tagged(list.map((i) => [`${i.repository}:${i.tag}`, i.sizeBytes ?? 0]));
  }
  if (shared) {
    return tagged(
      imageList()
        .filter((i) => i.repository && i.repository !== "<none>")
        .map((i) => [spell(i.tag && i.tag !== "<none>" ? `${i.repository}:${i.tag}` : i.repository!), i.sizeBytes ?? 0]),
    );
  }
  return tagged(IMAGES[key] ?? []);
}

export const handlers: Record<string, Handler> = {
  overview_glance: (args) => glance(args),
  overview_images: (args) => images(args),
};

// ───────────── build-box's forwards, for its tile ─────────────

/** What a forward the host refuses says, as remote-ports.ts words it. */
const REFUSED: ForwardProblem = {
  code: "refused",
  message: "build-box refused the forward: AllowTcpForwarding is off there.",
  fix: "Set AllowTcpForwarding yes in /etc/ssh/sshd_config on build-box.lan, then restart sshd (sudo systemctl restart sshd).",
};

/** In the forwards scenario, build-box's forwards in every state its tile counts, over what remote-ports.ts answers. */
function troubled(o: RemotePorts): RemotePorts {
  const box = o.engine;
  if (box?.id !== BUILD_BOX) return o;
  const byName = new Map(containerList().map((c) => [c.name, c]));
  const forward = (name: string, containerPort: number, hostPort: number, localPort: number, state: Forward["state"], more: Partial<Forward> = {}): Forward[] => {
    const c = byName.get(name);
    if (!c) return [];
    const containerId = c.id.slice(0, 12);
    return [
      {
        id: `${containerId}:${containerPort}`,
        engine: box.id,
        containerId,
        container: c.name,
        app: c.composeProject,
        service: c.composeService,
        containerPort,
        hostIp: null,
        hostPort,
        host: box.host,
        localPort,
        moved: null,
        ipv6: true,
        state,
        problem: null,
        byApp: false,
        startedMs: started - 40 * MIN * 1000,
        restarts: 0,
        readyMs: 410,
        ...more,
      },
    ];
  };
  return {
    ...o,
    forwards: [
      ...forward("shop-web-1", 80, 8080, 8081, { kind: "listening" }, { moved: "taken" }),
      ...forward("aspire-dashboard", 18888, 18888, 18888, { kind: "listening" }),
      ...forward("shop-api-1", 3000, 3000, 3000, { kind: "reconnecting", attempt: 2, retryMs: 4000 }, { restarts: 2 }),
      ...forward("aspire-dashboard", 18889, 4317, 0, { kind: "failed" }, { problem: REFUSED, readyMs: null }),
    ],
  };
}

export const wraps: Record<string, (base: Handler) => Handler> = {
  remote_ports: (base) => (args) => {
    const answer = base(args);
    return is("forwards") ? Promise.resolve(answer).then((o) => troubled(o as RemotePorts)) : answer;
  },
};
