import { describe, expect, it } from "vitest";
import type { ActiveEngine, EngineInfo, MovePlan } from "../lib/api";
import {
  addSample,
  addSamples,
  cargoOf,
  countForwards,
  engineRows,
  findContainers,
  findImages,
  moveHref,
  moveRefusal,
  notSearched,
  searchedRows,
  spelled,
  type Glance,
  type GlanceItem,
  type GlanceState,
  type Tagged,
} from "../lib/engineOverview";
import { askedPicks, moveAsk } from "../lib/move";
import type { RemoteView } from "../lib/remoteEngines";
import type { Forward } from "../lib/remotePorts";

const info = (kind: EngineInfo["kind"], state: EngineInfo["state"], displayName: string = kind): EngineInfo => ({ kind, displayName, state, executable: null, capabilities: [] });
const ready = (version: string) => ({ kind: "ready" as const, version });
const engines = [info("wslc", ready("3.1.0"), "WSL Containers"), info("docker", ready("28.5.1"), "Docker Engine"), info("podman", { kind: "stopped", version: "5.6.2", machine: "podman-machine-default" }, "Podman")];

function remote(id: string, name: string, state: EngineInfo["state"], checkedMs: number | null): RemoteView {
  return {
    id,
    name,
    kind: "docker",
    host: name,
    user: "dev",
    port: null,
    identity: { kind: "agent" },
    socket: null,
    terminal: null,
    addedMs: 0,
    label: `dev@${name}`,
    info: info("docker", state, name),
    latency: null,
    checkedMs,
  };
}

const item = (name: string, state: GlanceItem["state"], image = "postgres:17-alpine", app: string | null = null): GlanceItem => ({ id: `id-${name}`, name, image, state, health: null, app, status: "" });

const glance = (containers: GlanceItem[], over: Partial<Glance> = {}): Glance => ({
  reach: "answered",
  why: null,
  atMs: 1000,
  tookMs: 5,
  containers,
  running: containers.filter((c) => c.state === "running").length,
  total: containers.length,
  cpuPercent: 1,
  memoryBytes: 1,
  disk: null,
  measuring: false,
  last: null,
  problem: null,
  ...over,
});

const state = (data: Glance | undefined, error: GlanceState["error"] = null): GlanceState => ({ data, error, pending: !data && !error, fetching: false });

describe("the engines a page shows", () => {
  const active: ActiveEngine = { kind: "wslc", generation: 1 };
  const remotes = [remote("3f9a0c1e", "build-box", ready("27.3.1"), 10), remote("b71d24a0", "gpu-lab", { kind: "unreachable", version: null, reason: "Not checked yet." }, null)];

  it("lists this computer's engines in detection order, then remote ones, each with a key Move reads", () => {
    const rows = engineRows(engines, remotes, active, null);
    expect(rows.map((r) => [r.key, r.name, r.inUse, r.running])).toEqual([
      ["wslc", "WSL Containers", true, true],
      ["docker", "Docker Engine", false, true],
      ["podman", "Podman", false, false],
      ["remote:3f9a0c1e", "build-box", false, true],
      ["remote:b71d24a0", "gpu-lab", false, false],
    ]);
    expect(rows[3].target).toEqual({ kind: "remote", engine: "docker", id: "3f9a0c1e" });
  });

  it("doesn't glance at an engine Resource saver rests, and counts a remote engine in use as running", () => {
    const rows = engineRows(engines, remotes, active, "wslc");
    expect(rows[0]).toMatchObject({ inUse: true, resting: true, running: false });
    // Docker Engine here isn't build-box: the remote engine in use is the one marked.
    const onRemote = engineRows(engines, remotes, { kind: "docker", generation: 2, remote: { id: "b71d24a0", name: "gpu-lab", host: "10.0.0.42" } }, "docker");
    expect(onRemote.map((r) => [r.key, r.inUse, r.resting, r.running])).toEqual([
      ["wslc", false, false, true],
      ["docker", false, false, true],
      ["podman", false, false, false],
      ["remote:3f9a0c1e", false, false, true],
      ["remote:b71d24a0", true, false, true],
    ]);
  });
});

describe("finding things on every engine", () => {
  const rows = engineRows(engines, [remote("3f9a0c1e", "build-box", ready("27.3.1"), 10)], { kind: "wslc", generation: 1 }, null);
  const glances = new Map<string, GlanceState>([
    ["wslc", state(glance([item("shop-db-1", "running", "postgres:17-alpine", "shop"), item("shop-web-1", "running", "nginx:1.29-alpine", "shop")]))],
    ["docker", state(glance([item("old-db", "exited", "docker.io/library/postgres:16"), item("storefront-db-1", "running", "postgres:17-alpine", "storefront")]))],
    ["remote:3f9a0c1e", state(undefined, { code: "command", message: "build-box didn't answer.", detail: null })],
  ]);

  it("finds containers by name, image or app, running ones first, grouped by engine", () => {
    const found = findContainers(rows, glances, "POSTGRES");
    expect(found.map((g) => [g.row.key, g.items.map((i) => i.name)])).toEqual([
      ["wslc", ["shop-db-1"]],
      ["docker", ["storefront-db-1", "old-db"]],
    ]);
    expect(findContainers(rows, glances, "shop").map((g) => g.items.map((i) => i.name))).toEqual([["shop-db-1", "shop-web-1"]]);
    expect(findContainers(rows, glances, "  ")).toEqual([]);
  });

  it("names every engine that has an image, the most widely held first", () => {
    const tagged = (reference: string): Tagged => ({ reference, id: reference.slice(0, 12), sizeBytes: 1 });
    const lists = new Map([
      ["wslc", { data: [tagged("postgres:17-alpine"), tagged("nginx:1.29-alpine")] }],
      ["docker", { data: [tagged("postgres:16"), tagged("postgres:17-alpine")] }],
      ["remote:3f9a0c1e", { data: undefined }],
    ]);
    const hits = findImages(rows, lists, "postgres");
    expect(hits.map((h) => [h.reference, h.on.map((o) => o.row.name)])).toEqual([
      ["postgres:17-alpine", ["WSL Containers", "Docker Engine"]],
      ["postgres:16", ["Docker Engine"]],
    ]);
    expect(spelled("docker.io/library/postgres:17-alpine")).toBe("postgres:17-alpine");
    expect(spelled("docker.io/grafana/grafana:12")).toBe("grafana/grafana:12");
  });

  it("says which engines it didn't search and why", () => {
    const lists = new Map([
      ["wslc", { data: [], error: null, pending: false }],
      ["docker", { data: undefined, error: null, pending: true }],
      ["remote:3f9a0c1e", { data: undefined, error: null, pending: false }],
    ]);
    expect(notSearched(rows, glances, lists).map(({ row, skip }) => [row.key, skip])).toEqual([
      ["docker", { kind: "reading" }],
      ["podman", { kind: "stopped", why: null }],
      ["remote:3f9a0c1e", { kind: "failed", why: "build-box didn't answer." }],
    ]);
    const stopped = new Map(glances).set("docker", state(glance([], { reach: "stopped", why: "Its WSL distro, Ubuntu-24.04, is stopped." })));
    expect(notSearched(rows, stopped, lists)[0]).toMatchObject({ row: { key: "docker" }, skip: { kind: "stopped", why: "Its WSL distro, Ubuntu-24.04, is stopped." } });
  });

  it("shows nothing from an engine it lists under Not searched, even what it answered before", () => {
    // build-box answered once, then stopped answering; React Query keeps its last answer beside the error.
    const answered = glance([item("ci-db-1", "running", "postgres:17-alpine", "ci")]);
    const failed = new Map(glances).set("remote:3f9a0c1e", { ...state(answered), error: { code: "command", message: "build-box didn't answer.", detail: null } });
    const tagged: Tagged = { reference: "postgres:17-alpine", id: "0a1b2c3d4e5f", sizeBytes: 1 };
    const lists = new Map([
      ["wslc", { data: [], error: null, pending: false }],
      ["docker", { data: [], error: null, pending: false }],
      ["remote:3f9a0c1e", { data: [tagged], error: null, pending: false }],
    ]);
    const read = searchedRows(rows, notSearched(rows, failed, lists));
    expect(read.map((r) => r.key)).toEqual(["wslc", "docker"]);
    expect(findContainers(read, failed, "ci-db")).toEqual([]);
    expect(findImages(read, lists, "postgres")).toEqual([]);
  });
});

describe("what's on an engine, and moving it", () => {
  const rows = engineRows(engines, [remote("3f9a0c1e", "build-box", ready("27.3.1"), 10)], { kind: "wslc", generation: 1 }, null);
  const [wslc, docker, podman, buildBox] = rows;

  it("takes each app whole and each container outside apps, running first", () => {
    const cargo = cargoOf([item("pgadmin", "exited"), item("store-db-1", "running", "postgres", "store"), item("store-web-1", "exited", "nginx", "store"), item("aspire", "running")]);
    expect(cargo.map((c) => [c.kind, c.name, c.items.length, c.running])).toEqual([
      ["container", "aspire", 1, 1],
      ["app", "store", 2, 1],
      ["container", "pgadmin", 1, 0],
    ]);
  });

  it("moves from a running engine to the one in use, over SSH for a remote one, and says why not otherwise", () => {
    expect(moveRefusal(docker, wslc)).toBeNull();
    expect(moveRefusal(wslc, wslc)).toBe("same");
    expect(moveRefusal(podman, wslc)).toBe("notRunning");
    // A remote engine moves both ways, like one on this computer.
    expect(moveRefusal(buildBox, wslc)).toBeNull();
    expect(moveRefusal(docker, { ...buildBox, inUse: true })).toBeNull();
    expect(moveRefusal({ ...buildBox, running: false }, wslc)).toBe("notRunning");
    expect(moveRefusal(docker, undefined)).toBe("noEngine");
    // Windows images run only on Windows Containers, and Linux images everywhere else.
    const [windows] = engineRows([info("windows", ready("29.10.2"), "Windows Containers")], [], { kind: "wslc", generation: 1 }, null);
    expect(moveRefusal(windows, wslc)).toBe("windows");
    expect(moveRefusal(docker, { ...windows, inUse: true })).toBe("windows");
    expect(moveHref(docker, wslc, { kind: "app", name: "storefront" })).toBe("/move?from=docker&to=wslc&app=storefront");
    expect(moveHref(docker, wslc, { kind: "image", name: "ghcr.io/acme/api:1.2" })).toBe("/move?from=docker&to=wslc&image=ghcr.io%2Facme%2Fapi%3A1.2");
    expect(moveHref(buildBox, wslc, { kind: "container", name: "registry" })).toBe("/move?from=remote%3A3f9a0c1e&to=wslc&container=registry");
  });

  it("opens Move with the engines and the item Move Here asked for", () => {
    const params = new URLSearchParams("from=docker&to=wslc&app=storefront");
    const ask = moveAsk(params);
    expect(ask).toEqual({ from: "docker", to: "wslc", app: "storefront", container: null, image: null });
    // A remote engine by Move's key; Move uses an engine once it can, and makes its own choice until then.
    expect(moveAsk(new URLSearchParams("from=remote:3f9a0c1e&to=podman&container=x"))).toMatchObject({ from: "remote:3f9a0c1e", to: "podman", container: "x" });
    expect(moveAsk(new URLSearchParams("from=docker&to=docker"))).toMatchObject({ from: "docker", to: null });

    const plan: MovePlan = {
      source: "docker",
      apps: [
        { name: "storefront", file: "C:\\src\\storefront\\compose.yaml", services: ["api"], running: true, volumes: [], images: [], skip: null },
        { name: "gone", file: null, services: [], running: false, volumes: [], images: [], skip: "Its compose file is gone." },
      ],
      containers: [{ name: "aspire", image: "x", running: true, volumes: [], skip: null }],
      volumes: [],
      images: [{ reference: "postgres:17-alpine", sizeBytes: 1, usedBy: [] }],
    };
    expect(askedPicks(plan, ask)).toEqual({ apps: ["storefront"], containers: [], images: [] });
    expect(askedPicks(plan, { ...ask, app: "gone" }).apps, "an app Move can't take stays unticked").toEqual([]);
    expect(askedPicks(plan, { ...ask, app: null, image: "postgres:17-alpine" }).images).toEqual(["postgres:17-alpine"]);
  });
});

describe("ports forwarded from the remote engine in use", () => {
  const forward = (id: string, state: Forward["state"], localPort: number, engine = "3f9a0c1e"): Forward => ({
    id,
    engine,
    containerId: id,
    container: id,
    app: null,
    service: null,
    containerPort: 80,
    hostIp: null,
    hostPort: 8080,
    host: "build-box.lan",
    localPort,
    moved: null,
    ipv6: true,
    state,
    problem: null,
    byApp: false,
    startedMs: 0,
    restarts: 0,
    readyMs: null,
  });

  it("counts what's open here as the Ports page does, flags what's reconnecting or refused, and leaves other engines' out", () => {
    const forwards = [
      forward("web", { kind: "listening" }, 8081),
      forward("api", { kind: "starting" }, 3000),
      forward("cache", { kind: "reconnecting", attempt: 2, retryMs: 4000 }, 6379),
      forward("db", { kind: "failed" }, 0),
      // gpu-lab's, from before a switch the window hasn't heard of yet.
      forward("jupyter", { kind: "listening" }, 8888, "b71d24a0"),
    ];
    expect(countForwards(forwards, "3f9a0c1e")).toEqual({ open: 3, reconnecting: 1, failed: 1 });
    expect(countForwards([], "3f9a0c1e")).toEqual({ open: 0, reconnecting: 0, failed: 0 });
  });
});

describe("a trend from the glances", () => {
  it("adds each glance once, from the time the page opened, keeping the newest", () => {
    const at = (atMs: number, cpu: number) => glance([], { atMs, cpuPercent: cpu, memoryBytes: cpu * 10 });
    let trend = addSample([], at(900, 1), 1000);
    expect(trend, "a glance from before the page opened").toEqual([]);
    trend = addSample(trend, at(1000, 2), 1000);
    trend = addSample(trend, at(1000, 2), 1000);
    trend = addSample(trend, at(11_000, 3), 1000);
    trend = addSample(trend, glance([], { atMs: 21_000, reach: "stopped" }), 1000);
    expect(trend).toEqual([
      { at: 1000, cpu: 2, memory: 20 },
      { at: 11_000, cpu: 3, memory: 30 },
    ]);
    expect(addSample(trend, at(31_000, 4), 1000, 2).map((s) => s.at)).toEqual([11_000, 31_000]);
  });

  it("keeps each engine's line through a failed glance, and the same map when no glance is new", () => {
    const at = (atMs: number) => glance([], { atMs });
    let trends = addSamples(new Map(), new Map([["docker", state(at(1000))], ["wslc", state(at(1000))]]), 1000);
    trends = addSamples(trends, new Map([["docker", state(at(11_000))], ["wslc", state(at(1000))]]), 1000);
    expect([...trends].map(([key, line]) => [key, line.length])).toEqual([
      ["docker", 2],
      ["wslc", 1],
    ]);
    // A failed glance keeps its last answer: no new reading, nothing lost, no new map to render.
    const failed = new Map([["docker", { ...state(at(11_000)), error: { code: "command" as const, message: "no answer", detail: null } }]]);
    expect(addSamples(trends, failed, 1000)).toBe(trends);
  });
});
