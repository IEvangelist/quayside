/**
 * One stack per git worktree (docs/specs/w3-parallel-stacks.md): the shop's main checkout, and the
 * stacks Parallel stacks runs from its worktrees, as `apps_list` gives them. Each stack's ports are
 * what the Rust allocator gives a worktree whose block starts at that number: web asks for 8080 and
 * keeps its last two digits, api asks for 3000.
 *
 * - `?scenario=w3-parallel-stacks-side-by-side`: feature/cart running on 43080 and 43000, fix/login
 *   not started yet on 41280 and 41200.
 * - `…-missing`: beside them, spike/search, whose worktree was deleted.
 * - `…-error`: the same, and removing spike/search fails because a volume is in use.
 * - `…-off`: Parallel stacks off, with the shop opened from its feature/cart worktree.
 */
import type { AppModel, ComposeProject, EngineErrorPayload } from "../../../src/lib/api";
import type { Stack, StackPort } from "../../../src/lib/stacks";
import { flagOn } from "../params";
import { job, sender, timeline, type Handler } from "../plumbing";
import { DAY, HOUR } from "../util";
import { scenario, SHOP_DIR, shopApp, shopProject } from "../world";
import type { DemoFlag } from "./w0-flags-policy";

const id = "w3-parallel-stacks";

export const flags: DemoFlag[] = [
  {
    id: "parallel-stacks",
    title: "Parallel stacks",
    summary: "Gives Compose files in git worktrees their own project names and host ports, so branches run side by side.",
    effects: [{ kind: "changes", text: "Renames worktree projects and moves their host ports" }],
    docs: "apps#parallel-stacks",
  },
];

export const scenarios = {
  [`${id}-side-by-side`]: "The shop's main checkout with two worktree stacks: feature/cart running on its own ports, fix/login not started",
  [`${id}-missing`]: "The same, beside spike/search, whose worktree was deleted: Worktree missing, with Remove Stack and Its Volumes",
  [`${id}-error`]: "The same as missing, and removing spike/search fails because one of its volumes is in use",
  [`${id}-off`]: "Parallel stacks off, with the shop opened from its feature/cart worktree, so its page offers Labs",
};

const ours = scenario.startsWith(`${id}-`);
const is = (name: string) => scenario === `${id}-${name}`;

/** Where the shop's worktrees are. */
export const TREES = "C:\\Users\\dev\\src\\shop-wt";
const key = (path: string) => path.replace(/\\/g, "/").toLowerCase();

interface DemoStack {
  name: string;
  branch: string;
  folder: string;
  /** The first port of its block. */
  block: number;
  state: "running" | "notStarted" | "missing";
  /** How long ago it was opened, in ms. */
  opened: number;
}

const CART: DemoStack = { name: "shop-feature-cart", branch: "feature/cart", folder: "feature-cart", block: 43_000, state: "running", opened: 2 * HOUR * 1000 };
const LOGIN: DemoStack = { name: "shop-fix-login", branch: "fix/login", folder: "fix-login", block: 41_200, state: "notStarted", opened: 40 * 60 * 1000 };
const SPIKE: DemoStack = { name: "shop-spike-search", branch: "spike/search", folder: "spike-search", block: 45_700, state: "missing", opened: 3 * DAY * 1000 };
const ALL = [CART, LOGIN, SPIKE];

/** Stacks removed in this visit. */
const removed = new Set<string>();

const worktreeOf = (s: DemoStack) => `${TREES}\\${s.folder}`;
const fileOf = (s: DemoStack) => `${worktreeOf(s)}\\compose.yaml`;

function checkout(worktree: string | null, branch: string): NonNullable<AppModel["git"]> {
  return { repo: SHOP_DIR, repoKey: key(SHOP_DIR), repoName: "shop", worktree, branch };
}

/** web's 8080 and api's 3000, in the stack's block. */
function portsOf(s: DemoStack): StackPort[] {
  return [
    { service: "web", container: 80, protocol: "tcp", requested: 8080, host: s.block + 80 },
    { service: "api", container: 3000, protocol: "tcp", requested: 3000, host: s.block },
  ];
}

function stackOf(s: DemoStack): Stack {
  const ports = portsOf(s);
  return {
    base: "shop",
    repo: SHOP_DIR,
    repoName: "shop",
    worktree: worktreeOf(s),
    branch: s.branch,
    ports,
    domains: flagOn("local-domains") ? ports.map((p) => ({ service: p.service, name: `${p.service}.${s.folder}.shop.localhost` })) : [],
    missing: s.state === "missing",
  };
}

/** Paths under the main checkout, moved to the worktree's folder. */
function moved<T>(value: T, s: DemoStack): T {
  const from = JSON.stringify(SHOP_DIR).slice(1, -1);
  const to = JSON.stringify(worktreeOf(s)).slice(1, -1);
  return JSON.parse(JSON.stringify(value).split(from).join(to)) as T;
}

function stackApp(s: DemoStack): AppModel {
  const base = shopApp();
  const running = s.state === "running";
  const ports = portsOf(s);
  const hostFor = (service: string, container: number) => ports.find((p) => p.service === service && p.container === container)?.host ?? null;
  const rename = (name: string) => name.replace(/^shop_/, `${s.name}_`);
  const workloads = base.workloads.map((w) => ({
    ...w,
    containers: w.containers.map((c) => ({
      ...c,
      containerId: running ? `${s.name}-${c.name}-1` : null,
      containerName: running ? `${s.name}-${c.name}-1` : null,
      state: running ? ("running" as const) : null,
      health: running ? c.health : null,
      exitCode: null,
      ports: c.ports.map((p) => (p.hostPort ? { ...p, hostIp: "127.0.0.1", hostPort: hostFor(c.name, p.containerPort) ?? p.hostPort } : p)),
      mounts: c.mounts.map((m) => (m.volume ? { ...m, volume: rename(m.volume) } : moved(m, s))),
    })),
  }));
  const count = running ? workloads.length : 0;
  return {
    ...base,
    name: s.name,
    file: fileOf(s),
    dir: worktreeOf(s),
    workloads,
    networks: base.networks.map((n) => ({ ...n, name: rename(n.name) })),
    volumes: base.volumes.map((v) => ({ ...v, name: rename(v.name) })),
    endpoints: base.endpoints.map((e) => ({ ...e, hostIp: "127.0.0.1", hostPort: hostFor(e.workload, e.containerPort) ?? e.hostPort })),
    status: running
      ? { ...base.status, phase: "up", longRunningUp: workloads.length }
      : { ...base.status, phase: s.state === "missing" ? "missing" : "notStarted", longRunningUp: 0 },
    running: count,
    openedMs: Date.now() - s.opened,
    missing: s.state === "missing",
    watch: moved(base.watch, s),
    git: checkout(worktreeOf(s), s.branch),
    stack: stackOf(s),
  };
}

/** The stacks each scenario has, less the ones removed. */
function stacks(): DemoStack[] {
  if (!ours || is("off")) return [];
  return [CART, LOGIN, ...(is("missing") || is("error") ? [SPIKE] : [])].filter((s) => !removed.has(s.name));
}

/** The app list: the main checkout says where it is, and each worktree's stack joins it. */
export function appList(list: AppModel[]): AppModel[] {
  if (!ours) return list;
  if (is("off")) {
    // Opened from a worktree with the flag off, the shop is the app its file names.
    return list.map((a) => (a.name === "shop" ? { ...moved(a, CART), git: checkout(worktreeOf(CART), CART.branch) } : a));
  }
  return [...list.map((a) => (a.name === "shop" ? { ...a, git: checkout(null, "main") } : a)), ...stacks().map(stackApp)];
}

/** A worktree's compose file: the stack's project, or with the flag off, the shop as written. */
export function projects(path: string): ComposeProject | undefined {
  if (!ours) return undefined;
  const s = ALL.find((d) => key(fileOf(d)) === key(path));
  if (!s) return undefined;
  if (is("off")) return { ...moved(shopProject(), s) };
  const base = moved(shopProject(), s);
  const ports = portsOf(s);
  const hostFor = (service: string, container: number) => ports.find((p) => p.service === service && p.container === container)?.host;
  const rename = (name: string) => name.replace(/^shop_/, `${s.name}_`);
  return {
    ...base,
    name: s.name,
    networks: base.networks.map((n) => ({ ...n, name: rename(n.name) })),
    volumes: base.volumes.map((v) => ({ ...v, name: rename(v.name) })),
    services: base.services.map((svc) => ({
      ...svc,
      ports: svc.ports.map((p) => (p.host ? { ...p, hostIp: "127.0.0.1", host: hostFor(svc.name, p.container) ?? p.host } : p)),
    })),
    stack: stackOf(s),
  };
}

const lineAfter = (send: (line: string) => void, lines: string[]) => lines.map((line) => () => send(line));

export const handlers: Record<string, Handler> = {
  stack_override: (a) => {
    const file = String(a.file);
    const s = ALL.find((d) => key(fileOf(d)) === key(file)) ?? CART;
    const path = `C:\\Users\\dev\\.quayside\\stacks\\${s.name}.yaml`;
    return { path, command: `docker compose -p ${s.name} -f ${fileOf(s)} -f ${path} up -d` };
  },
  stack_remove: (a) => {
    const send = sender<string>(a.onOutput);
    const name = String(a.name);
    const s = ALL.find((d) => d.name === name);
    if (!s) return Promise.reject({ code: "invalidInput", message: `Quayside has no stack named ${name} on WSL Containers.`, detail: null } satisfies EngineErrorPayload);
    const running = s.state === "running";
    const steps = [
      ...(running ? ["cache", "db", "api", "worker", "web"].map((svc) => `${svc} | removed`) : []),
      `Network ${s.name}_frontend | removed`,
      `Network ${s.name}_backend | removed`,
    ];
    if (is("error") && s === SPIKE) {
      return job<null>(a.jobId, (_resolve, reject) => {
        const timers = steps.map((line, i) => window.setTimeout(() => send(line), 200 * (i + 1)));
        timers.push(
          window.setTimeout(
            () => reject({ code: "command", message: `Error response from daemon: remove ${s.name}_pgdata: volume is in use - [7d3e09c1f2ab]`, detail: null }),
            200 * (steps.length + 1),
          ),
        );
        return () => timers.forEach((t) => window.clearTimeout(t));
      });
    }
    return timeline(a.jobId, 220, lineAfter(send, [...steps, `Volume ${s.name}_pgdata | removed`, `Volume ${s.name}_redis-data | removed`]), () => {
      removed.add(name);
      return null;
    });
  },
};
