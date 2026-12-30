/**
 * Sandboxes for coding agents (docs/specs/w3-sandboxes-v2.md): agent presets, sandboxes from a
 * devcontainer.json, keys from the credential store, ports on 127.0.0.1, limits, snapshots, the
 * flight recorder and the hosts a sandbox asks for while it runs. The list itself, and starting and
 * stopping, are ../sandboxes.ts; this file adds the sandboxes these scenarios show.
 */
import type { EngineKind, SandboxLimits, TerminalEvent } from "../../../src/lib/api";
import { applyBatch, CHOOSE_DEVCONTAINER, CHOOSE_PROJECT, type DevcontainerPlan, type EgressRequest, type FlightEvent, type FlightRecord, type SandboxStep } from "../../../src/lib/sandboxes";
import { internals, job, saveAnswers, sender, timeline, type Handler } from "../plumbing";
import { allSandboxes, fail, findSandbox, hooks, installSteps, PRESETS, refusals, savedKeys, setSandboxes, updateSandbox, type Saved } from "../sandboxes";
import { terminals } from "../terminal";
import { msAgo, NOW, rng } from "../util";
import { scenario, SHOP_DIR } from "../world";

const ID = "w3-sandboxes-v2";
export const scenarios = {
  [ID]: "Docker Engine with gVisor: claude-shop, a Claude Code sandbox, running with its flight record, a port on 127.0.0.1 and two snapshots and asking for pypi.org; orders-api, from a devcontainer.json, waiting for review.",
  [`${ID}-ask`]: "As w3-sandboxes-v2 with no request at first: claude-shop asks for pypi.org a moment after the demo loads.",
  [`${ID}-empty`]: "Docker Engine with gVisor checked and no sandboxes yet.",
  [`${ID}-install-fails`]: "claude-review, a Claude Code sandbox waiting for review whose hosts leave out registry.npmjs.org, so its install fails and it asks for that host.",
  [`${ID}-apple`]: "On a Mac with Apple's containers: claude-mac, a Claude Code sandbox, which can't open ports, take snapshots or get keys there.",
  [`${ID}-error`]: "claude-shop's flight record can't be read, and a snapshot fails for lack of disk space.",
};

const on = scenario === ID || scenario.startsWith(`${ID}-`);
const GB = 1024 ** 3;
const MB = 1024 ** 2;
const NODE = "docker.io/library/node:22-bookworm";
const CLAUDE = PRESETS.find((p) => p.id === "claude-code")!;
const ORDERS_DIR = "C:\\Users\\dev\\src\\orders-api";
const DOCS = "C:\\Users\\dev\\Documents";

function emit(event: string, payload: unknown) {
  void internals().invoke("plugin:event|emit", { event, payload });
}

// ───────────── The sandboxes these scenarios show ─────────────

const claudeShop: Saved = {
  id: "c1a0de5b",
  name: "claude-shop",
  engine: "docker",
  image: NODE,
  runtime: "runsc",
  isolation: "gvisor",
  network: { mode: "allow", hosts: [...CLAUDE.hosts] },
  shares: [{ host: SHOP_DIR, target: "/workspace", writable: true }],
  createdMs: msAgo(3 * 3600),
  status: "running",
  needsReview: false,
  agent: null,
  preset: "claude-code",
  keys: ["ANTHROPIC_API_KEY"],
  install: CLAUDE.install,
  installed: true,
  workdir: "/workspace",
  ports: [{ port: 5173, hostPort: 5173 }],
  limits: { ...CLAUDE.limits },
  snapshots: [
    { id: "1", image: "quayside-sbx-c1a0de5b:snap-1", note: "Before the cart refactor", createdMs: msAgo(2 * 3600), sizeBytes: 412 * MB },
    { id: "2", image: "quayside-sbx-c1a0de5b:snap-2", note: "Tests pass again", createdMs: msAgo(25 * 60), sizeBytes: 431 * MB },
  ],
};

const ORDERS_FILE = `${ORDERS_DIR}\\.devcontainer\\devcontainer.json`;
const ordersPlan: DevcontainerPlan = {
  file: ORDERS_FILE,
  folder: ORDERS_DIR,
  name: "orders-api",
  image: null,
  dockerfile: `${ORDERS_DIR}\\.devcontainer\\Dockerfile`,
  context: ORDERS_DIR,
  dockerfileSha256: "9f2c4e1ab0d7c3e58a6b4f1d2e9c0a7b3f5d8e1c4a2b6f9d0e3c7a5b8f1d4e2c",
  buildArgs: [{ key: "DOTNET_VERSION", value: "10.0" }],
  ports: [8080],
  env: [{ key: "ASPNETCORE_ENVIRONMENT", value: "Development" }],
  workspace: "/workspaces/orders-api",
  install: "dotnet restore",
  features: ["ghcr.io/devcontainers/features/github-cli:1", "ghcr.io/devcontainers/features/azure-cli:1"],
  skipped: ["mounts", "postStartCommand"],
};

const ordersApi: Saved = {
  id: "0d3eaf17",
  name: "orders-api",
  engine: "docker",
  image: "quayside-sbx-0d3eaf17:devcontainer",
  runtime: "runsc",
  isolation: "gvisor",
  network: { mode: "allow", hosts: ["api.nuget.org"] },
  shares: [{ host: ORDERS_DIR, target: ordersPlan.workspace, writable: true }],
  createdMs: msAgo(20 * 60),
  status: "notCreated",
  needsReview: true,
  agent: null,
  env: ordersPlan.env,
  install: ordersPlan.install,
  workdir: ordersPlan.workspace,
  ports: [{ port: 8080, hostPort: 8080 }],
  devcontainer: { file: ORDERS_FILE, dockerfile: ordersPlan.dockerfile!, context: ORDERS_DIR, sha256: ordersPlan.dockerfileSha256!, features: ordersPlan.features },
};

const claudeReview: Saved = {
  ...claudeShop,
  id: "7e5a11c0",
  name: "claude-review",
  network: { mode: "allow", hosts: ["api.anthropic.com", "github.com"] },
  shares: [{ host: "C:\\Users\\dev\\src\\pr-517", target: "/workspace", writable: true }],
  createdMs: msAgo(5 * 60),
  status: "notCreated",
  needsReview: true,
  installed: false,
  ports: [],
  snapshots: [],
};

const claudeMac: Saved = {
  id: "a99c0f3e",
  name: "claude-mac",
  engine: "apple",
  image: NODE,
  runtime: null,
  isolation: "appleVm",
  network: { mode: "allow", hosts: [...CLAUDE.hosts] },
  shares: [{ host: "/Users/you/src/shop", target: "/workspace", writable: true }],
  createdMs: msAgo(4 * 3600),
  status: "running",
  needsReview: false,
  agent: null,
  preset: "claude-code",
  keys: [],
  install: CLAUDE.install,
  installed: true,
  workdir: "/workspace",
  limits: { cpus: 4, memoryMb: 4096 },
};

if (on) {
  const base = allSandboxes();
  if (scenario === `${ID}-empty`) setSandboxes([]);
  else if (scenario === `${ID}-apple`) setSandboxes([...base, claudeMac]);
  else if (scenario === `${ID}-install-fails`) setSandboxes([...base, claudeReview]);
  else setSandboxes([...base, claudeShop, ordersApi]);
  savedKeys.add("ANTHROPIC_API_KEY");
}

// ───────────── The flight recorder ─────────────

const records = new Map<string, FlightEvent[]>();

function samples(from: number, to: number, seed: string, limit: number | undefined): FlightEvent[] {
  const next = rng(seed);
  const out: FlightEvent[] = [];
  let netIn = 0;
  let netOut = 0;
  for (let at = from; at <= to; at += 30_000) {
    const busy = next() < 0.18;
    netIn += Math.round(next() * (busy ? 4 : 0.4) * MB);
    netOut += Math.round(next() * (busy ? 0.6 : 0.05) * MB);
    out.push({
      kind: "sample",
      atMs: at,
      cpuPct: Math.round((busy ? 25 + next() * 70 : 1 + next() * 6) * 10) / 10,
      memoryBytes: Math.round((busy ? 1.2 + next() * 0.9 : 0.6 + next() * 0.3) * GB),
      memoryLimitBytes: limit,
      pids: Math.round(busy ? 60 + next() * 90 : 24 + next() * 12),
      netInBytes: netIn,
      netOutBytes: netOut,
    });
  }
  return out;
}

const egress = (atMs: number, host: string, bytes: number, allowed = true, durationMs = 1200): FlightEvent => ({ kind: "egress", atMs, host, port: 443, method: "CONNECT", allowed, status: allowed ? 200 : 403, bytes, durationMs });
const note = (atMs: number, by: string, text: string): FlightEvent => ({ kind: "note", atMs, by, text });

/** What claude-shop has done in its three hours: an install, an agent at work, tests, two snapshots and a few refused hosts. */
function shopRecord(): FlightEvent[] {
  const next = rng("claude-shop");
  const t = (secondsAgo: number) => msAgo(secondsAgo);
  const events: FlightEvent[] = [
    note(t(10_800), "You", "Made it"),
    note(t(10_790), "You", "Started it"),
    egress(t(10_786), "registry.npmjs.org", 18.4 * MB, true, 5_900),
    { kind: "command", atMs: t(10_787), by: "Quayside's install step", command: CLAUDE.install, exitCode: 0, durationMs: 7_200, output: "added 3 packages in 7s\n1 package is looking for funding\n  run `npm fund` for details" },
    note(t(10_700), "You", "Opened a terminal running claude"),
    egress(t(10_640), "github.com", 2.1 * MB, true, 3_400),
    note(t(7_200), "You", "Took snapshot 1"),
    egress(t(5_401), "o4507.ingest.us.sentry.io", 0, false, 0),
    note(t(5_380), "You", "Kept o4507.ingest.us.sentry.io out"),
    { kind: "command", atMs: t(3_000), by: "You, from the command line", command: "npm test", exitCode: 1, durationMs: 14_100, output: " FAIL  src/cart.test.ts > applies the bundle discount\n Tests  2 failed | 40 passed (42)" },
    { kind: "command", atMs: t(2_000), by: "You, from the command line", command: "npm test", exitCode: 0, durationMs: 12_800, output: " Tests  42 passed (42)" },
    note(t(1_800), "You", "Opened port 5173 at 127.0.0.1:5173"),
    note(t(1_500), "You", "Took snapshot 2"),
    egress(t(1_200), "github.com", 0.4 * MB, true, 1_900),
  ];
  for (let s = 10_600; s > 240; s -= 150 + Math.round(next() * 240)) events.push(egress(t(s), "api.anthropic.com", Math.round((40 + next() * 380) * 1024), true, 800 + Math.round(next() * 9_000)));
  const files = ["src/cart.ts", "src/cart.test.ts", "src/checkout/total.ts", "src/checkout/total.test.ts", "src/api/orders.ts", "package.json", "README.md"];
  for (let s = 10_200; s > 400; s -= 500 + Math.round(next() * 700)) {
    const paths = files.filter(() => next() < 0.35);
    events.push({ kind: "files", atMs: t(s), folder: "/workspace", created: next() < 0.2 ? 1 : 0, changed: Math.max(1, paths.length), removed: 0, paths: paths.length ? paths : [files[0]] });
  }
  if (!scenario.endsWith("-ask")) for (const s of [140, 95, 61]) events.push(egress(t(s), "pypi.org", 0, false, 0));
  events.push(...samples(t(10_790), NOW, "claude-shop-use", 4 * GB));
  return events.sort((a, b) => a.atMs - b.atMs);
}

/** web-dev, handed to GitHub Copilot CLI 40 minutes ago: its calls, its commands and its last two hours. */
function webDevRecord(s: Saved): FlightEvent[] {
  const by = "GitHub Copilot CLI";
  const t = (secondsAgo: number) => msAgo(secondsAgo);
  const handed = s.agent ? s.agent.sinceMs : t(2_400);
  const events: FlightEvent[] = [
    note(handed, "You", "Handed it to an agent"),
    { kind: "tool", atMs: handed + 60_000, by, tool: "get_sandbox", ok: true },
    { kind: "tool", atMs: handed + 90_000, by, tool: "run_command", ok: true, consent: "Allowed by its policy" },
    { kind: "command", atMs: handed + 90_500, by, command: "npm ci", exitCode: 0, durationMs: 21_000, output: "added 412 packages in 21s" },
    egress(handed + 91_000, "registry.npmjs.org", 61 * MB, true, 19_000),
    { kind: "tool", atMs: handed + 600_000, by, tool: "run_command", ok: true, consent: "Allowed by its policy" },
    { kind: "command", atMs: handed + 600_500, by, command: "npm test -- --run", exitCode: 0, durationMs: 9_400, output: " Tests  118 passed (118)" },
    { kind: "tool", atMs: handed + 1_200_000, by, tool: "get_flight_record", ok: true },
    egress(handed + 1_500_000, "github.com", 1.3 * MB, true, 2_600),
  ];
  events.push(...samples(t(7_200), NOW, "web-dev-use", undefined));
  return events.sort((a, b) => a.atMs - b.atMs);
}

function seed(s: Saved): FlightEvent[] {
  if (s.id === claudeShop.id) return shopRecord();
  if (s.id === "1a2b3c4d") return webDevRecord(s);
  const events: FlightEvent[] = [note(s.createdMs, "You", "Made it")];
  if (s.status === "running") events.push(note(s.createdMs + 30_000, "You", "Started it"), ...samples(s.createdMs + 30_000, NOW, `${s.id}-use`, s.limits?.memoryMb ? s.limits.memoryMb * MB : undefined));
  return events;
}

function recordOf(id: string): FlightEvent[] {
  let events = records.get(id);
  if (!events) {
    events = seed(findSandbox(id));
    records.set(id, events);
    keepSampling();
  }
  return events;
}

/** Adds events to a sandbox's record and sends them to the window, as the recorder's batches do. */
function append(id: string, events: FlightEvent[]) {
  if (!events.length) return;
  recordOf(id).push(...events);
  emit("sandbox://flight", { sandbox: id, events });
}

const empty: FlightRecord = {
  events: [],
  summary: { commands: 0, failedCommands: 0, toolCalls: 0, requests: 0, denied: 0, bytes: 0, hosts: [], filesChanged: 0, peakCpuPct: null, peakMemoryBytes: null, firstMs: null, lastMs: null },
  recording: false,
  truncated: false,
};

let sampling = 0;
/** Running sandboxes keep recording once their record has been read: a sample every 30 seconds. */
function keepSampling() {
  if (sampling) return;
  sampling = window.setInterval(() => {
    for (const [id, events] of records) {
      const s = allSandboxes().find((x) => x.id === id);
      if (s?.status !== "running") continue;
      const last = [...events].reverse().find((e) => e.kind === "sample");
      const next = samples(Date.now(), Date.now(), `${id}-${events.length}`, s.limits?.memoryMb ? s.limits.memoryMb * MB : undefined)[0];
      if (last?.kind === "sample" && next.kind === "sample") Object.assign(next, { netInBytes: last.netInBytes + next.netInBytes, netOutBytes: last.netOutBytes + next.netOutBytes });
      append(id, [next]);
    }
  }, 30_000);
}

// ───────────── Hosts a sandbox asks for ─────────────

let requests: EgressRequest[] =
  on && scenario !== `${ID}-ask` && scenario !== `${ID}-empty` && scenario !== `${ID}-install-fails` && scenario !== `${ID}-apple`
    ? [{ sandbox: claudeShop.id, sandboxName: claudeShop.name, engine: "docker", host: "pypi.org", port: 443, method: "CONNECT", firstMs: msAgo(140), lastMs: msAgo(61), count: 3, state: "waiting", untilMs: null }]
    : [];

function changed(raised: EgressRequest | null) {
  emit("sandbox://egress", { requests, raised });
}

/** A request the gateway refused: recorded, and asked about once per host. */
function refused(s: Saved, host: string, method: string) {
  const at = Date.now();
  append(s.id, [{ kind: "egress", atMs: at, host, port: 443, method, allowed: false, status: 403, bytes: 0, durationMs: 0 }]);
  const known = requests.find((r) => r.sandbox === s.id && r.host === host);
  if (known) {
    requests = requests.map((r) => (r === known ? { ...r, count: r.count + 1, lastMs: at } : r));
    changed(null);
    return;
  }
  const raised: EgressRequest = { sandbox: s.id, sandboxName: s.name, engine: s.engine, host, port: 443, method, firstMs: at, lastMs: at, count: 1, state: "waiting", untilMs: null };
  requests = [...requests, raised];
  changed(raised);
}

if (scenario === `${ID}-ask`) window.setTimeout(() => refused(findSandbox(claudeShop.id), "pypi.org", "CONNECT"), 1_800);

hooks.refused = refused;
hooks.noted = (s, by, text) => append(s.id, [note(Date.now(), by, text)]);
hooks.installed = (s, by, ok, output, durationMs) =>
  append(s.id, [{ kind: "command", atMs: Date.now() - durationMs, by, command: s.install ?? "", exitCode: ok ? 0 : 1, durationMs, output: output.split("\n").slice(-6).join("\n") }]);
hooks.devSource = (file) => (file === ordersPlan.file || file.startsWith(ORDERS_DIR) ? { file: ordersPlan.file, dockerfile: ordersPlan.dockerfile!, context: ORDERS_DIR, sha256: ordersPlan.dockerfileSha256!, features: ordersPlan.features } : null);

// ───────────── A shell inside a sandbox ─────────────

const ESC = "\x1b[";

function sandboxShell(s: Saved, agent: boolean, send: (event: TerminalEvent) => void) {
  const out = (data: string) => send({ kind: "data", data });
  const cwd = s.workdir ?? "/";
  const preset = PRESETS.find((p) => p.id === s.preset);
  // A microVM's commands run as its guest's own account, with /tmp as home.
  const [user, home, mark] = s.isolation === "microVm" ? ["nvx", "/tmp", "$"] : ["root", "/root", "#"];
  const prompt = () => out(`${ESC}1;32m${user}@${s.name}${ESC}0m:${ESC}1;34m${cwd}${ESC}0m${mark} `);
  let line = "";
  const proxy = s.isolation === "microVm" ? "http://10.0.0.1:52417" : `http://quayside-sbx-${s.id}-gw:3128`;

  const run = (command: string): string => {
    const [cmd, ...args] = command.trim().split(/\s+/);
    if (!cmd) return "";
    if (cmd === "ls") return "README.md  node_modules  package.json  src  tests  vite.config.ts\r\n";
    if (cmd === "pwd") return `${cwd}\r\n`;
    if (cmd === "env" || cmd === "printenv") return s.network.mode === "allow" ? `HTTP_PROXY=${proxy}\r\nHTTPS_PROXY=${proxy}\r\nNO_PROXY=localhost,127.0.0.1\r\nHOME=${home}\r\n` : `HOME=${home}\r\n`;
    if (cmd === "node") return "v22.21.1\r\n";
    if (cmd === "npm" && args[0] === "test") return " Tests  42 passed (42)\r\n";
    if (cmd === "curl" || cmd === "wget") {
      const url = args.find((a) => /^https?:\/\//.test(a)) ?? "";
      const host = url.replace(/^https?:\/\//, "").split(/[/:]/)[0];
      if (!host) return `${cmd}: no URL given\r\n`;
      if (s.network.mode === "off") return `${cmd}: (6) Could not resolve host: ${host}\r\n`;
      const listed = s.network.hosts.some((h) => h === host || (h.startsWith("*.") && host.endsWith(h.slice(1))));
      const once = requests.some((r) => r.sandbox === s.id && r.host === host && r.state === "allowedOnce");
      if (listed || once) {
        append(s.id, [{ kind: "egress", atMs: Date.now(), host, port: 443, method: "CONNECT", allowed: true, status: 200, bytes: 48_213, durationMs: 340 }]);
        if (once) {
          requests = requests.filter((r) => !(r.sandbox === s.id && r.host === host));
          changed(null);
        }
        return "HTTP/2 200\r\n";
      }
      refused(s, host, "CONNECT");
      return `${cmd}: (56) CONNECT tunnel failed, response 403\r\n`;
    }
    if (cmd === "exit") {
      window.setTimeout(() => send({ kind: "exit", code: 0 }), 50);
      return "";
    }
    return `bash: ${cmd}: command not found\r\n`;
  };

  if (agent && preset) out(`${ESC}2m$ ${preset.command}${ESC}0m\r\n${preset.name} runs here in Quayside. The demo has no agent, so this is the sandbox's shell.\r\n`);
  prompt();
  return {
    write(data: string) {
      for (const ch of data) {
        if (ch === "\r") {
          const result = run(line);
          line = "";
          out(`\r\n${result}`);
          prompt();
        } else if (ch === "\x7f" || ch === "\b") {
          if (line) {
            line = line.slice(0, -1);
            out("\b \b");
          }
        } else if (ch >= " ") {
          line += ch;
          out(ch);
        }
      }
    },
    close() {
      append(s.id, [note(Date.now(), "You", "Closed the terminal")]);
    },
  };
}

// ───────────── Handlers ─────────────

const keyName = /^[A-Z_][A-Z0-9_]{0,127}$/;

function limitsProblem(limits: SandboxLimits, engine: EngineKind): string | null {
  if (limits.cpus != null && !(limits.cpus >= 0.1 && limits.cpus <= 256)) return "CPUs run from 0.1 to 256.";
  if (limits.memoryMb != null && !(limits.memoryMb >= 64 && limits.memoryMb <= 1 << 20)) return "Memory runs from 64 MB to 1 TB.";
  if (limits.swapMb != null && limits.memoryMb == null) return "Set memory before swap: swap is counted on top of it.";
  if (limits.pids != null && !(limits.pids >= 16 && limits.pids <= 4_194_304)) return "Allow from 16 to 4,194,304 processes.";
  if (engine === "apple" && (limits.swapMb != null || limits.pids != null)) return "Apple's containers take CPU and memory limits only.";
  return null;
}

/** Ports something on this computer already listens on, besides sandboxes. */
const TAKEN = new Set([3000, 5432, 6379, 8081]);

export const handlers: Record<string, Handler> = {
  sandbox_presets: () => PRESETS.map((p) => ({ ...p, saved: p.keys.map((name) => ({ name, saved: savedKeys.has(name) })) })),
  sandbox_devcontainer_read: (a) => {
    const path = String(a.path ?? "").trim();
    if (!/^([A-Za-z]:\\|\/)/.test(path)) return fail("Choose the project folder, as a full path.");
    if (path === ordersPlan.file || path.replace(/[\\/]+$/, "").toLowerCase() === ORDERS_DIR.toLowerCase()) return new Promise((r) => setTimeout(() => r(ordersPlan), 250));
    return fail(`${path} has no .devcontainer/devcontainer.json.`);
  },
  sandbox_keys: () => {
    const names = new Set<string>([...PRESETS.flatMap((p) => p.keys), ...allSandboxes().flatMap((s) => s.keys ?? [])]);
    return [...names].sort().map((name) => ({ name, saved: savedKeys.has(name), usedBy: allSandboxes().filter((s) => s.keys?.includes(name)).map((s) => s.name) }));
  },
  sandbox_key_set: (a) => {
    if (!keyName.test(String(a.name))) return fail(`“${a.name}” isn't a key name like ANTHROPIC_API_KEY.`);
    if (!String(a.value ?? "").trim()) return fail("Paste the key first.");
    savedKeys.add(a.name);
    return null;
  },
  sandbox_key_delete: (a) => {
    savedKeys.delete(a.name);
    return null;
  },
  sandbox_expose: (a) => {
    const s = findSandbox(a.id);
    const refusal = refusals(s.engine).ports;
    if (refusal) return fail(refusal, "unsupported");
    const port = Number(a.port);
    const hostPort = a.hostPort == null ? port : Number(a.hostPort);
    if (s.network.mode === "off" && s.status !== "notCreated" && !s.ports?.length)
      return fail(`${s.name} was made with no network at all, so nothing can reach it. Ports for a sandbox without a network are set when it's made.`);
    const others = allSandboxes().flatMap((x) => (x.id === s.id ? [] : (x.ports ?? []).map((p) => p.hostPort)));
    if (TAKEN.has(hostPort) || others.includes(hostPort) || (s.ports ?? []).some((p) => p.hostPort === hostPort && p.port !== port))
      return fail(`Something on this computer already listens on 127.0.0.1:${hostPort}. Choose another port there.`);
    const ports = [...(s.ports ?? []).filter((p) => p.port !== port), { port, hostPort }].sort((x, y) => x.port - y.port);
    const next = updateSandbox(s.id, { ports });
    hooks.noted?.(s, "You", `Opened port ${port} at 127.0.0.1:${hostPort}`);
    return next;
  },
  sandbox_unexpose: (a) => {
    const s = findSandbox(a.id);
    const next = updateSandbox(s.id, { ports: (s.ports ?? []).filter((p) => p.port !== Number(a.port)) });
    hooks.noted?.(s, "You", `Closed port ${a.port}`);
    return next;
  },
  sandbox_limits_set: (a) => {
    const s = findSandbox(a.id);
    const limits = a.limits as SandboxLimits;
    const problem = limitsProblem(limits, s.engine);
    if (problem) return fail(problem, s.engine === "apple" && problem.startsWith("Apple") ? "unsupported" : "invalidInput");
    const next = updateSandbox(s.id, { limits });
    hooks.noted?.(s, "You", next.reach.find((l) => l.startsWith("It can ")) ?? "Cleared its limits");
    return next;
  },
  sandbox_snapshot_take: (a) => {
    const s = findSandbox(a.id);
    const refusal = refusals(s.engine).snapshots;
    if (refusal) return fail(refusal, "unsupported");
    if (s.status !== "running") return fail(`Start ${s.name} first: a snapshot is taken from inside it.`);
    const send = sender<number>(a.onProgress);
    const total = 436 * MB;
    const broken = scenario === `${ID}-error`;
    return job(a.jobId, (resolve, reject) => {
      let bytes = 0;
      const timer = window.setInterval(() => {
        bytes = Math.min(total, bytes + 54 * MB);
        send(bytes);
        if (broken && bytes > total / 2) reject({ code: "command", message: "write /var/lib/docker/tmp/docker-import-1932754212/import: no space left on device", detail: null });
        else if (bytes >= total) {
          const n = Math.max(0, ...(s.snapshots ?? []).map((x) => Number(x.id))) + 1;
          const snapshots = [...(s.snapshots ?? []), { id: String(n), image: `quayside-sbx-${s.id}:snap-${n}`, note: String(a.note ?? "").trim(), createdMs: Date.now(), sizeBytes: total }];
          const next = updateSandbox(s.id, { snapshots });
          hooks.noted?.(s, "You", `Took snapshot ${n}`);
          resolve(next);
        }
      }, 110);
      return () => window.clearInterval(timer);
    });
  },
  sandbox_snapshot_restore: (a) => {
    const s = findSandbox(a.id);
    const snap = (s.snapshots ?? []).find((x) => x.id === a.snapshot) ?? fail("That snapshot was deleted.");
    const send = sender<SandboxStep>(a.onProgress);
    const steps = [() => send({ step: "container", state: "running" }), () => send({ step: "container", state: "running", text: `Replaced its disk with snapshot ${snap.id}` }), () => send({ step: "container", state: "done" })];
    if (s.network.mode === "allow") steps.unshift(() => send({ step: "gateway", state: "running" }), () => send({ step: "gateway", state: "done" }));
    return timeline(a.jobId, 200, steps, () => {
      const next = updateSandbox(s.id, { restored: snap.id, status: "running" });
      hooks.noted?.(s, "You", `Restored snapshot ${snap.id}`);
      return next;
    });
  },
  sandbox_snapshot_delete: (a) => {
    const s = findSandbox(a.id);
    const snap = (s.snapshots ?? []).find((x) => x.id === a.snapshot) ?? fail("That snapshot was deleted.");
    if (s.restored === snap.id && s.status !== "notCreated") return fail(`${s.name} runs from this snapshot. Restore another one first, or delete the sandbox.`);
    const next = updateSandbox(s.id, { snapshots: (s.snapshots ?? []).filter((x) => x.id !== snap.id), restored: s.restored === snap.id ? null : (s.restored ?? null) });
    hooks.noted?.(s, "You", `Deleted snapshot ${snap.id}`);
    return next;
  },
  sandbox_install: (a) => {
    const s = findSandbox(a.id);
    if (!s.install) return fail(`${s.name} has no install command.`);
    if (s.status !== "running") return fail(`Start ${s.name} first: its install command runs inside it.`);
    const send = sender<SandboxStep>(a.onProgress);
    const install = installSteps(s, send, "You");
    return job(a.jobId, (resolve, reject) => {
      let i = 0;
      const timer = window.setInterval(() => {
        if (i < install.steps.length) install.steps[i++]();
        else {
          window.clearInterval(timer);
          const error = install.result();
          if (error) reject({ code: "command", message: error, detail: null });
          else resolve(updateSandbox(s.id, { installed: true }));
        }
      }, 220);
      return () => window.clearInterval(timer);
    });
  },
  sandbox_flight: (a) => {
    const s = findSandbox(a.id);
    if (scenario === `${ID}-error` && s.id === claudeShop.id)
      return fail(`Couldn't read C:\\Users\\dev\\.quayside\\sandboxes\\${s.id}\\flight.jsonl: The process cannot access the file because it is being used by another process. (os error 32)`, "io");
    return { ...applyBatch(empty, recordOf(s.id), Number(a.limit ?? 2_000)), recording: s.status === "running" };
  },
  sandbox_flight_export: () => null,
  sandbox_egress_requests: () => requests,
  sandbox_egress_answer: (a) => {
    const s = findSandbox(a.id);
    const host = String(a.host);
    if (s.network.mode === "off" && a.answer !== "deny") return fail(`${s.name} has no network, so it can't reach ${host}.`);
    if (a.answer === "once") {
      requests = requests.map((r) => (r.sandbox === s.id && r.host === host ? { ...r, state: "allowedOnce", untilMs: Date.now() + 120_000 } : r));
      hooks.noted?.(s, "You", `Allowed ${host} once`);
      // The sandbox tries again and gets through, which uses the allowance up.
      window.setTimeout(() => {
        if (!requests.some((r) => r.sandbox === s.id && r.host === host && r.state === "allowedOnce")) return;
        append(s.id, [{ kind: "egress", atMs: Date.now(), host, port: 443, method: "CONNECT", allowed: true, status: 200, bytes: 2_843_220, durationMs: 1_840 }]);
        requests = requests.filter((r) => !(r.sandbox === s.id && r.host === host));
        changed(null);
      }, 2_500);
    } else if (a.answer === "always") {
      const hosts = s.network.mode === "allow" ? [...s.network.hosts.filter((h) => h !== host), host] : [host];
      updateSandbox(s.id, { network: { mode: "allow", hosts } });
      requests = requests.filter((r) => !(r.sandbox === s.id && r.host === host));
      hooks.noted?.(s, "You", `Added ${host} to its hosts`);
    } else {
      requests = requests.filter((r) => !(r.sandbox === s.id && r.host === host));
      hooks.noted?.(s, "You", `Kept ${host} out`);
    }
    changed(null);
    return requests;
  },
  sandbox_terminal_open: (a) => {
    const s = findSandbox(a.id);
    if (s.status !== "running") return fail(`${s.name} isn't running.`);
    const send = sender<TerminalEvent>(a.onEvent);
    terminals.get(a.sessionId)?.close();
    terminals.set(a.sessionId, sandboxShell(s, !!a.agent, send));
    const preset = PRESETS.find((p) => p.id === s.preset);
    hooks.noted?.(s, "You", a.agent && preset ? `Opened a terminal running ${preset.command}` : "Opened a terminal");
    return null;
  },
};

/** The pickers New Sandbox opens: the project folder, or one with a devcontainer.json. */
export const dialogs: Record<string, () => unknown> = {
  [CHOOSE_PROJECT]: () => SHOP_DIR,
  [CHOOSE_DEVCONTAINER]: () => ORDERS_DIR,
};

// Exporting a flight record saves to Documents.
saveAnswers.push((options) => (typeof options.defaultPath === "string" && /-flight-record\.(json|md)$/.test(options.defaultPath) ? `${DOCS}\\${options.defaultPath}` : undefined));
