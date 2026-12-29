/**
 * A remote engine's ports on this computer (docs/specs/remote-ports.md): Forward to This Computer,
 * Forward This App's Ports, and local domains' names through the forwards, answered from memory.
 * Every scenario here adds build-box and gpu-lab (w2-remote-engines.ts); a flow switches to
 * build-box first, as a person does. On this computer, 8080 is taken, so a forward of build-box's
 * 8080 listens on 8081. Switching engines stops every forward, as the backend does; an app whose
 * ports are kept forwarded gets them back when its engine is in use again.
 */
import type { ActiveEngine, Container } from "../../../src/lib/api";
import type { Endpoint, Owner, Probe } from "../../../src/lib/endpoints";
import type { DomainsStatus, DomainWaiting } from "../../../src/lib/localDomains";
import type { RemoteRef } from "../../../src/lib/remoteEngines";
import type { Forward, ForwardProblem, Moved, RemotePorts } from "../../../src/lib/remotePorts";
import { internals, type Handler } from "../plumbing";
import { containerList, onLinux, onMac, scenario } from "../world";

const id = "remote-ports";
export const scenarios = {
  [`${id}-ready`]: "build-box and gpu-lab are added, and nothing is forwarded yet. Port 8080 is taken on this computer.",
  [`${id}-forwarded`]: "Once build-box is in use, two of its ports are forwarded here: shop-web-1's 8080 at localhost:8081, since 8080 is taken here, and aspire-dashboard's 18888 at localhost:18888.",
  [`${id}-app`]: "Forward This App's Ports is on for shop on build-box, so its web and api ports are forwarded once build-box is in use, and a shop container that starts joins them.",
  [`${id}-refused`]: "build-box's sshd has AllowTcpForwarding off, so each forward is refused, with how to turn it on.",
};
const is = (name: string) => scenario === `${id}-${name}`;

/** build-box, as w2-remote-engines.ts adds it. */
const BUILD_BOX = "3f9a0c1e";
/** Ports other programs hold on this computer. */
const TAKEN_HERE = new Set([8080]);
const SSH = onMac || onLinux ? "ssh" : "ssh.exe";
const STARTS_IN = 520;

let engine: RemoteRef | null = null;
let forwards: Forward[] = [];
/** Forward This App's Ports, per remote engine, as remote-engines.json keeps it. */
const apps = new Map<string, string[]>(is("app") ? [[BUILD_BOX, ["shop"]]] : []);
const seeded = new Set<string>();

const emit = (event: string, payload: unknown) => void internals().invoke("plugin:event|emit", { event, payload });
const invalid = (message: string): Promise<never> => Promise.reject({ code: "invalidInput", message, detail: null });

function overview(): RemotePorts {
  return { engine, forwards: forwards.map((f) => structuredClone(f)), apps: engine ? [...(apps.get(engine.id) ?? [])] : [] };
}

/** Tells the window, and local domains, that the forwards changed. */
function changed() {
  emit("remote-ports://changed", overview());
  void Promise.resolve(internals().invoke("local_domains_status", { check: false })).then((status) => emit("local-domains-changed", status));
}

const forwardId = (containerId: string, port: number) => `${containerId.slice(0, 12)}:${port}`;
const openHere = (f: Forward) => f.localPort !== 0 && f.state.kind !== "failed";
const sameContainer = (a: string, b: string) => !!a && !!b && (a.startsWith(b) || b.startsWith(a));

/** The port here: the host's, or the next free one above it, and why it moved. */
function pick(hostPort: number, except: string): { local: number; moved: Moved | null } {
  let local = hostPort;
  let moved: Moved | null = null;
  for (;;) {
    const forwarded = forwards.some((f) => f.id !== except && f.localPort === local && openHere(f));
    if (!TAKEN_HERE.has(local) && !forwarded) return { local, moved };
    moved ??= forwarded ? "forwarded" : "taken";
    local++;
  }
}

function refused(): ForwardProblem {
  return {
    code: "refused",
    message: `${engine?.name ?? "build-box"} refused the forward: AllowTcpForwarding is off there.`,
    fix: `Set AllowTcpForwarding yes in /etc/ssh/sshd_config on ${engine?.host ?? "build-box"}, then restart sshd (sudo systemctl restart sshd). If it's on already, look for no-port-forwarding or restrict on your key's line in ~/.ssh/authorized_keys, or a PermitOpen that leaves this port out.`,
  };
}

/** The published TCP ports of `c` a forward carries: `port`, or each of them. */
function specs(c: Container, port: number | null) {
  const out: { containerPort: number; hostIp: string | null; hostPort: number }[] = [];
  for (const p of c.ports) {
    if (p.hostPort == null || p.protocol !== "tcp" || (port != null && p.containerPort !== port) || out.some((s) => s.containerPort === p.containerPort)) continue;
    out.push({ containerPort: p.containerPort, hostIp: p.hostIp, hostPort: p.hostPort });
  }
  return out;
}

/** Starts forwarding one port, unless it's forwarded already; resolves once it listens or has failed. */
function start(c: Container, spec: ReturnType<typeof specs>[number], byApp: boolean, instantly = false): Promise<Forward> {
  const fid = forwardId(c.id, spec.containerPort);
  const kept = forwards.find((f) => f.id === fid);
  if (kept && kept.state.kind !== "failed") {
    kept.byApp ||= byApp;
    return Promise.resolve(kept);
  }
  const { local, moved } = pick(spec.hostPort, fid);
  const f: Forward = {
    id: fid,
    engine: engine!.id,
    containerId: c.id.slice(0, 12),
    container: c.name,
    app: c.composeProject,
    service: c.composeService,
    containerPort: spec.containerPort,
    hostIp: spec.hostIp,
    hostPort: spec.hostPort,
    host: engine!.host,
    localPort: local,
    moved,
    ipv6: true,
    state: instantly ? { kind: "listening" } : { kind: "starting" },
    problem: null,
    byApp,
    startedMs: Date.now(),
    restarts: 0,
    readyMs: instantly ? 410 : null,
  };
  forwards = [...forwards.filter((x) => x.id !== fid), f];
  if (instantly) return Promise.resolve(f);
  changed();
  return new Promise((resolve) =>
    window.setTimeout(() => {
      const now = forwards.find((x) => x === f);
      if (now) {
        if (is("refused")) Object.assign(now, { state: { kind: "failed" }, problem: refused(), localPort: 0 });
        else Object.assign(now, { state: { kind: "listening" }, readyMs: STARTS_IN - 40 });
        changed();
      }
      resolve(f);
    }, STARTS_IN),
  );
}

const running = () => containerList().filter((c) => c.state === "running");

/** The app's running containers' ports, for Forward This App's Ports. */
function startApp(app: string, instantly = false): Promise<Forward[]> {
  return Promise.all(running().filter((c) => c.composeProject === app).flatMap((c) => specs(c, null).map((s) => start(c, s, true, instantly))));
}

/** The remote engine in use changed: every forward stops, and the new one's apps forward again. */
function switched(next: RemoteRef | null) {
  const had = forwards.length > 0;
  forwards = [];
  engine = next;
  if (next && !seeded.has(next.id)) {
    seeded.add(next.id);
    if (next.id === BUILD_BOX && is("forwarded")) {
      for (const [name, port] of [["shop-web-1", 80], ["aspire-dashboard", 18888]] as const) {
        const c = running().find((x) => x.name === name);
        if (c) void start(c, specs(c, port)[0], false, true);
      }
    }
  }
  for (const app of next ? (apps.get(next.id) ?? []) : []) void startApp(app, true);
  if (had || forwards.length) changed();
}

function findContainer(word: string): Container | undefined {
  const list = containerList();
  return list.find((c) => c.name === word) ?? list.find((c) => c.id.startsWith(word) || word.startsWith(c.id.slice(0, 12)));
}

// ───────────── What other fixtures answer, through the forwards ─────────────

/** The backend's `ports::localize`: a forwarded port at its address here, the rest at the host's, never asked. */
function localize(list: Endpoint[]): Endpoint[] {
  if (!engine) return list;
  const remote = engine;
  return list.map((e) => {
    const t = e.target;
    const containerId = t.kind === "container" ? t.id : t.kind === "service" || t.kind === "sandbox" ? t.containerId : null;
    if (!e.engine || !containerId) return e;
    const f = forwards.find((x) => e.protocol === "tcp" && x.containerPort === t.port && sameContainer(x.containerId, containerId)) ?? null;
    const side = { engine: remote.name, address: `${remote.host}:${e.hostPort}`, hostIp: e.hostIp, port: e.hostPort, forward: f ? structuredClone(f) : null };
    if (f && f.localPort !== 0) {
      return { ...e, address: `localhost:${f.localPort}`, reach: "thisComputer", hostIp: "127.0.0.1", hostPort: f.localPort, check: f.state.kind === "listening" && e.phase === "live" ? `127.0.0.1:${f.localPort}` : null, remote: side };
    }
    return { ...e, address: side.address, check: null, remote: side };
  });
}

/** Local domains' names through the forwards: a forwarded port's name opens it here; the rest wait. */
function throughForwards(status: DomainsStatus): DomainsStatus {
  if (!engine || !status.on) return status;
  const waiting: DomainWaiting[] = [];
  const routes = status.routes.flatMap((r) => {
    const f = forwards.find((x) => x.containerPort === r.containerPort && sameContainer(x.containerId, r.containerId) && openHere(x));
    if (f) return [{ ...r, hostPort: f.localPort, upstream: `127.0.0.1:${f.localPort}` }];
    waiting.push({ name: r.name, containerId: r.containerId, container: r.container, app: r.app, service: r.service, containerPort: r.containerPort });
    return [];
  });
  return { ...status, routes, waiting };
}

const ACTION_STOPS = new Set(["stop", "kill"]);
const ACTION_STARTS = new Set(["start", "restart", "unpause"]);

// Each wrapper answers as the handler it wraps does, synchronously too, unless a remote engine is in use.
export const wraps: Record<string, (base: Handler) => Handler> = {
  remote_engine_select: (base) => async (args) => {
    const active = (await base(args)) as ActiveEngine;
    switched(active.remote ?? null);
    return active;
  },
  engine_select: (base) => (args) => {
    switched(null);
    return base(args);
  },
  endpoints_list: (base) => (args) => (engine ? Promise.resolve(base(args)).then((list) => localize(list as Endpoint[])) : base(args)),
  endpoints_probe: (base) => (args) => {
    if (!engine) return base(args);
    const checks = args.checks as string[];
    // A forwarded port answers as the host's does.
    const asked = checks.map((check) => {
      const port = Number(check.slice(check.lastIndexOf(":") + 1));
      const f = forwards.find((x) => x.localPort === port && x.state.kind === "listening");
      return f ? `127.0.0.1:${f.hostPort}` : check;
    });
    return Promise.resolve(base({ ...args, checks: asked })).then((probes) => (probes as Probe[]).map((p, i) => ({ ...p, check: checks[i] })));
  },
  host_port_owners: (base) => (args) => {
    if (!engine) return base(args);
    const ports = args.ports as number[];
    const ssh = ports.filter((port) => forwards.some((f) => f.localPort === port && openHere(f)));
    const rest = ports.filter((port) => !ssh.includes(port));
    const held = ssh.map((port): Owner => ({ port, protocol: "tcp", address: "127.0.0.1", pid: 6120 + (port % 97), process: SSH, role: null }));
    return rest.length ? Promise.resolve(base({ ...args, ports: rest })).then((others) => [...held, ...(others as Owner[])]) : held;
  },
  local_domains_status: (base) => (args) => (engine ? Promise.resolve(base(args)).then((status) => throughForwards(status as DomainsStatus)) : base(args)),
  container_action: (base) => async (args) => {
    const result = await base(args);
    const c = findContainer(String(args.id));
    const action = String(args.action);
    if (!engine || !c) return result;
    if (ACTION_STOPS.has(action)) {
      const before = forwards.length;
      forwards = forwards.filter((f) => !sameContainer(f.containerId, c.id));
      if (forwards.length !== before) changed();
    } else if (ACTION_STARTS.has(action) && c.composeProject && (apps.get(engine.id) ?? []).includes(c.composeProject)) {
      for (const s of specs(c, null)) void start(c, s, true);
    }
    return result;
  },
};

export const handlers: Record<string, Handler> = {
  remote_ports: () => overview(),
  remote_port_forward: async (args) => {
    if (!engine) return invalid("Docker Engine runs on this computer, so its ports are here already. Forwarding is for an engine on another computer.");
    const word = String(args.container ?? "").trim();
    const c = findContainer(word);
    if (!c) return invalid(`There's no container called ${word} on this engine.`);
    if (c.state !== "running") return invalid(`${c.name} isn't running, so its ports aren't published. Start it, then forward them.`);
    const port = typeof args.port === "number" ? args.port : null;
    const wanted = specs(c, port);
    if (!wanted.length) return invalid(port != null ? `${c.name} doesn't publish port ${port}.` : `${c.name} publishes no TCP port to forward.`);
    const started = await Promise.all(wanted.map((s) => start(c, s, false)));
    return started.map((f) => structuredClone(forwards.find((x) => x.id === f.id) ?? f));
  },
  remote_port_unforward: (args) => {
    forwards = forwards.filter((f) => f.id !== args.id);
    changed();
    return overview();
  },
  remote_app_forward: async (args) => {
    if (!engine) return invalid("Docker Engine runs on this computer, so its ports are here already. Forwarding is for an engine on another computer.");
    const app = String(args.name);
    const list = (apps.get(engine.id) ?? []).filter((a) => a !== app);
    if (args.on) list.push(app);
    apps.set(engine.id, list.sort());
    if (args.on) await startApp(app);
    else {
      forwards = forwards.filter((f) => !(f.byApp && f.app === app));
      changed();
    }
    return overview();
  },
};
