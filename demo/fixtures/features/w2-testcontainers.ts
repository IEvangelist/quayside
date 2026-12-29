/**
 * Test sessions (docs/specs/w2-testcontainers.md): five runs of Testcontainers through Quayside's
 * Docker API, in the shape src-tauri/src/testsessions records them.
 *
 * orders (Java) is running now with PostgreSQL and Kafka; inventory (Go) finished 25 minutes ago
 * after removing every container it made; payments (.NET) crashed an hour ago and Ryuk cleaned up
 * after it; a Python run from Ubuntu in WSL, without Ryuk, left MongoDB behind yesterday, and
 * goes by its ID since Quayside can't see its process; web (Node.js) finished two days ago. With
 * `w2-testcontainers-kept`, Keep Containers holds orders' first removal and its Ryuk, and its
 * containers are on the Containers page.
 */
import { listen } from "@tauri-apps/api/event";
import type { EngineErrorPayload } from "../../../src/lib/api";
import type { Binding, HoldView, Outcome, SessionDetail, SessionView, StablePortView, TestContainer, TestsView } from "../../../src/lib/tests";
import type { FeaturesView } from "../../../src/lib/features";
import { flagOn } from "../params";
import type { Handler } from "../plumbing";
import { msAgo } from "../util";
import { addContainer, containerId, onLinux, onMac, scenario } from "../world";
import type { DemoFlag } from "./w0-flags-policy";

export const flags: DemoFlag[] = [
  {
    id: "testcontainers-control",
    title: "Keep test containers and stable ports",
    summary: "Holds back removals from test runs so you can look inside, and gives containers fixed loopback ports you pick.",
    effects: [
      { kind: "changes", text: "Holds back removals from test runs until you release them" },
      { kind: "listens", text: "Listens on loopback ports you pick" },
    ],
    docs: "testcontainers",
  },
];

export const scenarios = {
  "w2-testcontainers-empty": "No test session recorded yet",
  "w2-testcontainers-kept": "Keep Containers on, holding the running orders session's first removal and its Ryuk",
  "w2-testcontainers-error": "Reading the test sessions fails",
  "w2-testcontainers-off": "Recording turned off in Settings, with the sessions recorded before",
};

const kept = scenario === "w2-testcontainers-kept";
const home = onMac ? "/Users/dev/src" : onLinux ? "/home/dev/src" : "C:\\Users\\dev\\src";
const sep = onMac || onLinux ? "/" : "\\";
/** Where a test process runs, which names its session on Windows and Linux; Go sends its folder everywhere. */
const ran = (name: string) => (onMac ? null : `${home}${sep}${name}`);

interface Spec {
  name: string;
  image: string;
  ryuk?: boolean;
  /** Seconds ago, as created, started, ready, exited and removed. */
  at: [number, number?, number?, number?, number?];
  readyBy?: TestContainer["readyBy"];
  removedBy?: TestContainer["removedBy"];
  ports?: [number, number][];
  exitCode?: number;
}

function container(s: Spec): TestContainer {
  const [created, started, ready, exited, removed] = s.at;
  return {
    id: containerId(s.name),
    name: s.name,
    image: s.image,
    ...(s.ryuk ? { ryuk: true } : {}),
    created: msAgo(created),
    ...(started != null ? { started: msAgo(started) } : {}),
    ...(ready != null ? { ready: msAgo(ready), readyBy: s.readyBy ?? "wait" } : {}),
    ...(exited != null ? { exited: msAgo(exited), exitCode: s.exitCode ?? 0 } : {}),
    ...(removed != null ? { removed: msAgo(removed), removedBy: s.removedBy ?? "test" } : {}),
    ...(s.ports ? { ports: s.ports.map(([port, hostPort]) => ({ port, protocol: "tcp", hostPort })) } : {}),
  };
}

interface Run {
  id: string;
  lang: string;
  version: string;
  folder: string | null;
  distro?: string;
  started: number;
  ended: number | null;
  outcome: Outcome;
  requests: number;
  containers: Spec[];
}

const RYUK = "testcontainers/ryuk:0.14.0";

const RUNS: Run[] = [
  {
    id: "93eeda7e-d9e6-4e4e-b870-110ba1f97e0c",
    lang: "java",
    version: "1.21.3",
    folder: ran("orders"),
    started: 140,
    ended: null,
    outcome: "running",
    requests: 184,
    containers: [
      { name: "testcontainers-ryuk-93eeda7e", image: RYUK, ryuk: true, at: [140, 139.4, 139.1], ports: [[8080, 32801]] },
      { name: "silly_hopper", image: "postgres:17-alpine", at: [138.6, 138, 134.9], readyBy: "log", ports: [[5432, 32818]] },
      { name: "bold_meitner", image: "confluentinc/cp-kafka:7.9.0", at: [134.5, 133.7, 125.3], ports: [[9093, 32822]] },
    ],
  },
  {
    id: "c525bce85f6cb8f29e8f3b4810177f085345e6f6be64605746841eb665183721",
    lang: "go",
    version: "0.45.0",
    folder: `${home}${sep}inventory`,
    started: 1500,
    ended: 1459,
    outcome: "finished",
    requests: 212,
    containers: [
      { name: "reaper_c525bce8", image: RYUK, ryuk: true, at: [1500, 1499.5, 1499.3, 1448.7, 1448.6], removedBy: "ryuk", ports: [[8080, 32790]] },
      { name: "practical_hodgkin", image: "redis:8-alpine", at: [1499, 1498.6, 1497.9, 1470.2, 1470], ports: [[6379, 32791]] },
      { name: "zealous_payne", image: "postgres:17-alpine", at: [1498, 1497.5, 1494.2, 1461.4, 1461.2], readyBy: "healthCheck", ports: [[5432, 32792]] },
      { name: "eager_lamport", image: "nginx:1.29-alpine", at: [1490, 1489.6, 1489.1, 1480.5, 1480.3], ports: [[80, 32793]] },
    ],
  },
  {
    id: "4b1f0e2d-7c3a-4d5e-9f60-8a7b6c5d4e3f",
    lang: "dotnet",
    version: "4.17.0",
    folder: ran("payments"),
    started: 3600,
    ended: 3528,
    outcome: "cleanedUp",
    requests: 96,
    containers: [
      { name: "testcontainers-ryuk-4b1f0e2d", image: RYUK, ryuk: true, at: [3600, 3599.6, 3599.4, 3517.6, 3517.5], removedBy: "ryuk", ports: [[8080, 32780]] },
      { name: "keen_wozniak", image: "mcr.microsoft.com/mssql/server:2022-latest", at: [3598, 3597.2, 3584.6, 3518.1, 3518], removedBy: "ryuk", ports: [[1433, 32781]] },
      { name: "brave_noether", image: "mcr.microsoft.com/azure-storage/azurite:3.35.0", at: [3584, 3583.5, 3582.9, 3517.9, 3517.8], readyBy: "log", removedBy: "ryuk", ports: [[10000, 32782]] },
    ],
  },
  {
    id: "5d2c4a1e-3b6f-4e8a-9c7d-0e1f2a3b4c5d",
    lang: "python",
    version: "4.15.0",
    // From Ubuntu in WSL, through the relay: Quayside can't see the test process, so it has no folder.
    folder: onLinux ? ran("catalog-api") : null,
    distro: onMac || onLinux ? undefined : "Ubuntu-24.04",
    started: 26 * 3600,
    ended: 26 * 3600 - 65,
    outcome: "leftBehind",
    requests: 48,
    containers: [{ name: "nifty_shannon", image: "mongo:8", at: [26 * 3600 - 1, 26 * 3600 - 2, 26 * 3600 - 9], readyBy: "log", ports: [[27017, 32770]] }],
  },
  {
    id: "24aedf50a2ad",
    lang: "node",
    version: "12.2.3",
    folder: ran("web"),
    started: 2 * 86_400,
    ended: 2 * 86_400 - 33,
    outcome: "finished",
    requests: 568,
    containers: [
      { name: "testcontainers-ryuk-24aedf50", image: RYUK, ryuk: true, at: [2 * 86_400, 2 * 86_400 - 0.6, 2 * 86_400 - 0.8, 2 * 86_400 - 44, 2 * 86_400 - 44], removedBy: "ryuk", ports: [[8080, 32760]] },
      { name: "hungry_ptolemy", image: "nginx:1.29-alpine", at: [2 * 86_400 - 1, 2 * 86_400 - 1.4, 2 * 86_400 - 2.1, 2 * 86_400 - 20, 2 * 86_400 - 19.8], ports: [[80, 32761]] },
      { name: "musing_clarke", image: "redis:8-alpine", at: [2 * 86_400 - 21, 2 * 86_400 - 21.3, 2 * 86_400 - 22, 2 * 86_400 - 34, 2 * 86_400 - 33.9], ports: [[6379, 32762]] },
    ],
  },
];

interface Live {
  run: Run;
  lanes: TestContainer[];
  holds: HoldView[];
  ryukHeld: boolean;
  released: boolean;
  outcome: Outcome;
  ended: number | null;
}

const state = {
  record: scenario !== "w2-testcontainers-off",
  keep: kept,
  stable: [{ image: "postgres", containerPort: 5432, hostPort: 15432 }] as { image: string; containerPort: number; hostPort: number }[],
  sessions: (scenario === "w2-testcontainers-empty" ? [] : RUNS).map(
    (run): Live => ({
      run,
      lanes: run.containers.map(container),
      holds: [],
      ryukHeld: false,
      released: false,
      outcome: run.outcome,
      ended: run.ended != null ? msAgo(run.ended) : null,
    }),
  ),
};

if (kept) {
  const orders = state.sessions[0];
  const pg = orders.lanes[1];
  orders.holds = [{ container: pg.id, name: pg.name ?? null, op: "stop", at: msAgo(6), waiting: true }];
  orders.ryukHeld = true;
  // A kept run's containers are still on the engine, so the Containers page and the Logs tab find them.
  for (const c of orders.lanes) {
    addContainer({
      name: c.name!,
      image: c.image!,
      command: c.ryuk ? "/bin/ryuk" : "docker-entrypoint.sh",
      state: "running",
      health: null,
      upFor: 130,
      createdAgo: 140,
      ports: (c.ports ?? []).map((p) => ({ hostIp: "127.0.0.1", hostPort: p.hostPort ?? null, containerPort: p.port, protocol: "tcp" })),
      project: null,
      service: null,
      networks: ["bridge"],
      ips: { bridge: "172.17.0.9" },
      env: [],
      mounts: [],
      restart: "no",
      cpu: 1.2,
      mem: 180_000_000,
      limit: 8_250_000_000,
      pids: 24,
    });
  }
}

/** The flag as it stands: as `?flags=` started it, or as Settings > Labs turned it on or off since, as the backend hears from features-changed. */
let labsOn = flagOn("testcontainers-control");
let following = false;
const labs = () => labsOn;
const here = true;

function follow() {
  if (following) return;
  following = true;
  void listen<FeaturesView>("features-changed", ({ payload }) => {
    labsOn = payload.features.find((f) => f.id === "testcontainers-control")?.active ?? labsOn;
  });
}

function summary(s: Live): SessionView {
  const work = s.lanes.filter((c) => !c.ryuk);
  const images = [...new Set(work.map((c) => c.image!))];
  return {
    id: s.run.id,
    engine: onMac ? "docker" : onLinux ? "podman" : "wslc",
    lang: s.run.lang,
    version: s.run.version,
    folder: s.run.folder,
    distro: s.run.distro ?? null,
    started: msAgo(s.run.started),
    lastSeen: s.ended ?? msAgo(1),
    ended: s.ended,
    outcome: s.outcome,
    requests: s.run.requests,
    containers: work.length,
    left: work.filter((c) => c.removed == null).length,
    ryuk: s.lanes.some((c) => c.ryuk),
    held: labs() && state.keep ? s.holds.length : 0,
    ryukHeld: labs() && state.keep && s.ryukHeld,
    released: s.released,
    images,
  };
}

function bindings(s: Live): Binding[] {
  if (!labs() || !state.record) return [];
  return s.lanes.flatMap((c) =>
    c.removed != null || c.ryuk
      ? []
      : state.stable.flatMap((r) => {
          const port = c.ports?.find((p) => p.port === r.containerPort);
          const repo = c.image!.split(":")[0];
          return port && repo === r.image ? [{ container: c.id, port: port.port, stable: r.hostPort, target: port.hostPort!, state: "listening" as const, reason: null }] : [];
        }),
  );
}

function view(): TestsView {
  const sessions = state.sessions.map(summary);
  return {
    record: state.record,
    keep: state.keep,
    keeping: state.keep && labs() && state.record,
    labs: labs(),
    here,
    held: sessions.reduce((n, s) => n + s.held, 0),
    sessions,
    stablePorts: state.stable.map((r): StablePortView => ({ ...r, listening: state.sessions.reduce((n, s) => n + bindings(s).filter((b) => b.stable === r.hostPort).length, 0) })),
    now: Date.now(),
  };
}

const invalid = (message: string): EngineErrorPayload => ({ code: "invalidInput", message, detail: null });
const unreadable = () => Promise.reject(invalid("Quayside couldn't read testcontainers.json: the file is locked by another program."));

function find(id: unknown): Live {
  const s = state.sessions.find((x) => x.run.id === id);
  if (!s) throw invalid("Quayside has no test session with that ID. It keeps the last 50.");
  return s;
}

/** Lets a session's held removals go: the tests remove their containers, and Ryuk the rest. */
function release(s: Live) {
  s.released = true;
  s.holds = [];
  s.ryukHeld = false;
}

const refuseOff = () => {
  if (!labs()) throw invalid("Keep test containers and stable ports is off. The user can turn it on in Quayside under Settings > Labs.");
};

export const handlers: Record<string, Handler> = {
  tests_list: async () => {
    follow();
    return scenario === "w2-testcontainers-error" ? unreadable() : view();
  },
  tests_session: async (a) => {
    follow();
    const s = find(a.id);
    const detail: SessionDetail = { ...summary(s), lanes: s.lanes, holds: labs() && state.keep ? s.holds : [], bindings: bindings(s), now: Date.now() };
    return detail;
  },
  tests_check: async () => {
    follow();
    return scenario === "w2-testcontainers-error" ? unreadable() : view();
  },
  tests_release: async (a) => {
    follow();
    if (a.id == null) state.sessions.forEach(release);
    else release(find(a.id));
    return view();
  },
  tests_settings_set: async (a) => {
    follow();
    if (a.keep === true) refuseOff();
    if (typeof a.record === "boolean") state.record = a.record;
    if (typeof a.keep === "boolean") state.keep = a.keep;
    if (a.keep === false || a.record === false) state.sessions.forEach((s) => ((s.holds = []), (s.ryukHeld = false)));
    return view();
  },
  tests_stable_port: async (a) => {
    follow();
    const image = String(a.image ?? "").trim();
    const containerPort = Number(a.containerPort);
    const rest = state.stable.filter((r) => !(r.image === image && r.containerPort === containerPort));
    if (a.hostPort != null) {
      refuseOff();
      const hostPort = Number(a.hostPort);
      if (!image || /\s/.test(image)) throw invalid("Give an image as you'd pull it, such as postgres or postgres:17-alpine.");
      if (hostPort < 1024) throw invalid("Pick a port from 1024 to 65535; lower ones need administrator rights.");
      const other = rest.find((r) => r.hostPort === hostPort);
      if (other) throw invalid(`${hostPort} is already the stable port for ${other.image}'s ${other.containerPort}.`);
      rest.push({ image, containerPort, hostPort });
    }
    state.stable = rest;
    return view();
  },
  tests_clear: async () => {
    follow();
    state.sessions = state.sessions.filter((s) => s.ended == null);
    return view();
  },
  tests_remove_leftovers: async (a) => {
    follow();
    const s = find(a.id);
    const at = Date.now();
    s.lanes = s.lanes.map((c) => (c.removed == null ? { ...c, removed: at, removedBy: "quayside", exited: c.exited ?? at } : c));
    s.outcome = "cleanedUp";
    return view();
  },
};
