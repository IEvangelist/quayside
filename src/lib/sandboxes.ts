import { Channel } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect } from "react";
import { api, call, type EngineKind, type NewSandbox, type Sandbox, type SandboxAgent, type SandboxLimits, type SandboxNetwork, type SandboxStarted, type TerminalEvent } from "./api";
export { isolationLabels, isolationOfRuntime, isolatingRuntime, kernelText, runtimeLabel } from "./isolation";
import { useWithContainersPoll } from "./containersPoll";
import { useActiveKind } from "./engine";
import { formatBytes } from "./format";
import { onLanguageChange, t, t as windowT, type Translate } from "./i18n";
import { formatList } from "./lists";
import { bindListener } from "./listen";
import { MAIN_LIST } from "./queryDefaults";

export const sandboxesKey = (engine: EngineKind) => [engine, "sandboxes"];
export const isolationKey = (engine: EngineKind) => [engine, "sandbox-isolation"];
export const PRESETS_KEY = ["sandbox-presets"];
export const KEYS_KEY = ["sandbox-keys"];
export const EGRESS_KEY = ["sandbox-egress"];
export const flightKey = (id: string, limit?: number) => (limit === undefined ? ["sandbox-flight", id] : ["sandbox-flight", id, limit]);

/** Batches of new flight record events, and changes to the hosts sandboxes asked for. */
export const FLIGHT_EVENT = "sandbox://flight";
export const EGRESS_EVENT = "sandbox://egress";

/** Where a preset's project folder appears, and where its commands start. */
export const WORKSPACE = "/workspace";

/** The folder pickers' titles, in the window's language. The demo answers the pickers by their English. */
const chooseProject = () => t("sandboxes.picker.project", "Choose the sandbox's project folder");
const chooseDevcontainer = () => t("sandboxes.picker.devcontainer", "Choose a folder with a devcontainer.json");
export let CHOOSE_PROJECT = chooseProject();
export let CHOOSE_DEVCONTAINER = chooseDevcontainer();
onLanguageChange(() => {
  CHOOSE_PROJECT = chooseProject();
  CHOOSE_DEVCONTAINER = chooseDevcontainer();
});

/** How often the sandboxes' states are read: with every containers poll (`useWithContainersPoll`). */
const SANDBOXES_EVERY = 15_000;

/** Every sandbox. The Sandboxes page, whose own list this is, passes MAIN_LIST. */
export function useSandboxes(main?: typeof MAIN_LIST) {
  const engine = useActiveKind();
  useWithContainersPoll(sandboxesKey(engine), SANDBOXES_EVERY);
  return useQuery({ queryKey: sandboxesKey(engine), queryFn: () => api.sandboxes(engine), staleTime: 5_000, refetchInterval: SANDBOXES_EVERY * 2, ...main });
}

/** The runtimes that give containers their own kernel here, with the boot checks run so far. */
export function useSandboxIsolation(engine: EngineKind | null) {
  return useQuery({ queryKey: isolationKey(engine ?? "wslc"), queryFn: () => api.sandboxIsolation(engine!), enabled: !!engine, staleTime: 60_000 });
}

// ───────────── Shapes from src-tauri/src/sandbox ─────────────

export type SandboxStepKind = "build" | "pull" | "disk" | "gateway" | "container" | "ports" | "install";
export interface SandboxStep {
  step: SandboxStepKind;
  state: "running" | "done" | "failed";
  /** A line of output while it runs, or why it failed. */
  text?: string;
}

export interface SandboxPreset {
  id: string;
  name: string;
  vendor: string;
  image: string;
  hosts: string[];
  keys: string[];
  install: string;
  command: string;
  limits: SandboxLimits;
  saved: { name: string; saved: boolean }[];
  /** How it installs in a microVM, with Node.js first; null when it can't (Aider needs Python). */
  microvmInstall: string | null;
  /** Hosts that install downloads from, besides the preset's own. */
  microvmHosts: string[];
}

export interface DevcontainerPlan {
  file: string;
  folder: string;
  name: string | null;
  image: string | null;
  dockerfile: string | null;
  context: string | null;
  dockerfileSha256: string | null;
  buildArgs: { key: string; value: string }[];
  ports: number[];
  env: { key: string; value: string }[];
  workspace: string;
  install: string | null;
  features: string[];
  skipped: string[];
}

export type FlightEvent =
  | { kind: "command"; atMs: number; by: string; command: string; exitCode: number | null; durationMs: number; output?: string }
  | { kind: "tool"; atMs: number; by: string; tool: string; ok: boolean; consent?: string }
  | { kind: "egress"; atMs: number; host: string; port: number | null; method: string; allowed: boolean; status: number; bytes: number; durationMs: number }
  | { kind: "files"; atMs: number; folder: string; created: number; changed: number; removed: number; paths: string[] }
  | { kind: "sample"; atMs: number; cpuPct: number; memoryBytes: number; memoryLimitBytes?: number; pids?: number; netInBytes: number; netOutBytes: number }
  | { kind: "note"; atMs: number; by: string; text: string };

export interface FlightSummary {
  commands: number;
  failedCommands: number;
  toolCalls: number;
  requests: number;
  denied: number;
  bytes: number;
  hosts: { host: string; requests: number; denied: number; bytes: number }[];
  filesChanged: number;
  peakCpuPct: number | null;
  peakMemoryBytes: number | null;
  firstMs: number | null;
  lastMs: number | null;
}

export interface FlightRecord {
  events: FlightEvent[];
  summary: FlightSummary;
  recording: boolean;
  truncated: boolean;
}

export interface EgressRequest {
  sandbox: string;
  sandboxName: string;
  engine: EngineKind;
  host: string;
  port: number | null;
  method: string;
  firstMs: number;
  lastMs: number;
  count: number;
  state: "waiting" | "allowedOnce";
  untilMs: number | null;
}

export type EgressAnswer = "once" | "always" | "deny";

export interface SandboxKeyStatus {
  name: string;
  saved: boolean;
  usedBy: string[];
}

// ───────────── Calls ─────────────

export const sandboxApi = {
  /** Starts a sandbox, each stage of it to `onStep`; `jobId` cancels a build or an install. */
  start: (engine: EngineKind, id: string, approve: string | null, jobId: string, onStep: (step: SandboxStep) => void) => {
    const channel = new Channel<SandboxStep>();
    channel.onmessage = onStep;
    return call<SandboxStarted>("sandbox_start", { engine, id, approve, jobId, onProgress: channel });
  },
  install: (engine: EngineKind, id: string, jobId: string, onStep: (step: SandboxStep) => void) => {
    const channel = new Channel<SandboxStep>();
    channel.onmessage = onStep;
    return call<Sandbox>("sandbox_install", { engine, id, jobId, onProgress: channel });
  },
  presets: () => call<SandboxPreset[]>("sandbox_presets"),
  devcontainer: (path: string) => call<DevcontainerPlan>("sandbox_devcontainer_read", { path }),
  keys: () => call<SandboxKeyStatus[]>("sandbox_keys"),
  keySet: (name: string, value: string) => call<void>("sandbox_key_set", { name, value }),
  keyDelete: (name: string) => call<void>("sandbox_key_delete", { name }),
  expose: (engine: EngineKind, id: string, port: number, hostPort: number | null) => call<Sandbox>("sandbox_expose", { engine, id, port, hostPort }),
  unexpose: (engine: EngineKind, id: string, port: number) => call<Sandbox>("sandbox_unexpose", { engine, id, port }),
  limits: (engine: EngineKind, id: string, limits: SandboxLimits) => call<Sandbox>("sandbox_limits_set", { engine, id, limits }),
  snapshotTake: (engine: EngineKind, id: string, note: string, jobId: string, onBytes: (bytes: number) => void) => {
    const channel = new Channel<number>();
    channel.onmessage = onBytes;
    return call<Sandbox>("sandbox_snapshot_take", { engine, id, note, jobId, onProgress: channel });
  },
  snapshotRestore: (engine: EngineKind, id: string, snapshot: string, jobId: string, onStep: (step: SandboxStep) => void) => {
    const channel = new Channel<SandboxStep>();
    channel.onmessage = onStep;
    return call<Sandbox>("sandbox_snapshot_restore", { engine, id, snapshot, jobId, onProgress: channel });
  },
  snapshotDelete: (engine: EngineKind, id: string, snapshot: string) => call<Sandbox>("sandbox_snapshot_delete", { engine, id, snapshot }),
  flight: (id: string, limit: number) => call<FlightRecord>("sandbox_flight", { id, limit }),
  flightExport: (id: string, format: "json" | "markdown", destination: string) => call<void>("sandbox_flight_export", { id, format, destination }),
  egressRequests: () => call<EgressRequest[]>("sandbox_egress_requests"),
  egressAnswer: (engine: EngineKind, id: string, host: string, answer: EgressAnswer) => call<EgressRequest[]>("sandbox_egress_answer", { engine, id, host, answer }),
  terminalOpen: (engine: EngineKind, id: string, sessionId: string, cols: number, rows: number, agent: boolean, onEvent: (event: TerminalEvent) => void) => {
    const channel = new Channel<TerminalEvent>();
    channel.onmessage = onEvent;
    return call<void>("sandbox_terminal_open", { engine, id, sessionId, cols, rows, agent, onEvent: channel });
  },
};

export function useSandboxPresets() {
  return useQuery({ queryKey: PRESETS_KEY, queryFn: sandboxApi.presets, staleTime: 60_000 });
}

export function useSandboxKeys() {
  return useQuery({ queryKey: KEYS_KEY, queryFn: sandboxApi.keys, staleTime: 30_000 });
}

/** Hosts sandboxes asked for and are waiting on, kept current from the backend's events. */
export function useEgressRequests() {
  const client = useQueryClient();
  useEffect(
    () => bindListener(listen<{ requests: EgressRequest[] }>(EGRESS_EVENT, ({ payload }) => client.setQueryData(EGRESS_KEY, payload.requests)), EGRESS_EVENT),
    [client],
  );
  return useQuery({ queryKey: EGRESS_KEY, queryFn: sandboxApi.egressRequests, staleTime: 30_000 });
}

/** A sandbox's flight record, its newest `limit` events, with new events added as the recorder writes them. */
export function useSandboxFlight(id: string, limit: number) {
  const client = useQueryClient();
  useEffect(
    () =>
      bindListener(
        listen<{ sandbox: string; events: FlightEvent[] }>(FLIGHT_EVENT, ({ payload }) => {
          if (payload.sandbox !== id) return;
          client.setQueryData<FlightRecord>(flightKey(id, limit), (record) => (record ? applyBatch(record, payload.events, limit) : record));
        }),
        FLIGHT_EVENT,
      ),
    [client, id, limit],
  );
  return useQuery({ queryKey: flightKey(id, limit), queryFn: () => sandboxApi.flight(id, limit), staleTime: 60_000 });
}

// ───────────── What the page works out ─────────────

/** The network policy in a few words. */
export function networkSummary(network: SandboxNetwork): string {
  if (network.mode === "off") return t("sandboxes.networkSummary.off", "No network");
  return network.hosts.length ? formatList(network.hosts, "and", 1) : t("sandboxes.networkSummary.noHosts", "No hosts");
}

/** Hosts typed one per line, or separated by commas or spaces. */
export function parseHosts(text: string): string[] {
  return [...new Set(text.split(/[\s,]+/).map((h) => h.trim().toLowerCase().replace(/\.$/, "")).filter(Boolean))];
}

const LABEL = /^[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?$/;
const domain = (name: string) => {
  const labels = name.split(".");
  return name.length <= 253 && labels.length >= 2 && labels.every((l) => LABEL.test(l)) && /[a-z]/.test(labels[labels.length - 1]);
};
const ipv4 = /^(25[0-5]|2[0-4]\d|1?\d?\d)(\.(25[0-5]|2[0-4]\d|1?\d?\d)){3}$/;

/** What's wrong with one allowed host, matching what Quayside checks before saving. */
export function hostProblem(entry: string): string | null {
  const [address, prefix] = entry.split("/");
  if (prefix !== undefined) {
    const max = address.includes(":") ? 128 : 32;
    const bits = Number(prefix);
    if (!(ipv4.test(address) || address.includes(":")) || !Number.isInteger(bits) || bits > max) return t("sandboxes.hostProblem.range", "{{entry}} isn't an address range.", { entry });
    if (bits === 0) return t("sandboxes.hostProblem.everyAddress", "{{entry}} would allow every address.", { entry });
    return null;
  }
  if (ipv4.test(entry) || (entry.includes(":") && /^[0-9a-f:.]+$/.test(entry))) return null;
  const name = entry.startsWith("*.") ? entry.slice(2) : entry;
  return domain(name) ? null : t("sandboxes.hostProblem.invalid", "{{entry}} isn't a host name, *.domain or address.", { entry });
}

const slug = (name: string) => name.toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "") || "sandbox";

/** The agent's configuration for one handed-off sandbox: Quayside's relay with `--sandbox`, and the key in its environment. */
export function sandboxSnippet(agent: SandboxAgent, command: string, sandbox: { id: string; name: string }, key: string): string {
  const name = `quayside-sandbox-${slug(sandbox.name)}`;
  const server = { command, args: ["mcp", "--sandbox", sandbox.id], env: { QUAYSIDE_SANDBOX_KEY: key } };
  const config =
    agent === "vscode"
      ? { servers: { [name]: { type: "stdio", ...server } } }
      : agent === "cli"
        ? { mcpServers: { [name]: { type: "local", ...server, tools: ["*"] } } }
        : { mcpServers: { [name]: server } };
  return JSON.stringify(config, null, 2);
}

/** A name for a new sandbox that isn't taken, such as claude-code-2. */
export function freeName(base: string, taken: string[]): string {
  const lower = new Set(taken.map((t) => t.toLowerCase()));
  const root = slug(base).slice(0, 36);
  if (!lower.has(root)) return root;
  for (let n = 2; n < 1000; n++) if (!lower.has(`${root}-${n}`)) return `${root}-${n}`;
  return root;
}

/** A new sandbox from an agent preset, with a project folder shared read-write at /workspace. In a microVM it installs Node.js before the agent, and takes only memory of the preset's limits. */
export function presetSandbox(preset: SandboxPreset, name: string, runtime: string | null, folder: string, microvm?: { diskGb: number | null }): NewSandbox {
  const base: NewSandbox = {
    name,
    image: preset.image,
    runtime,
    network: { mode: "allow", hosts: [...preset.hosts] },
    shares: folder.trim() ? [{ host: folder.trim(), target: WORKSPACE, writable: true }] : [],
    preset: preset.id,
    keys: [...preset.keys],
    install: preset.install,
    workdir: WORKSPACE,
    limits: { ...preset.limits },
  };
  if (!microvm) return base;
  return {
    ...base,
    image: "",
    runtime: null,
    network: { mode: "allow", hosts: [...new Set([...preset.hosts, ...preset.microvmHosts])] },
    install: preset.microvmInstall,
    limits: preset.limits.memoryMb != null ? { memoryMb: preset.limits.memoryMb } : {},
    microvm: { diskGb: microvm.diskGb },
  };
}

/** A new sandbox from a devcontainer.json as Quayside read it. Without hosts it has no network, so a build or install that downloads needs some. */
export function devcontainerSandbox(plan: DevcontainerPlan, name: string, runtime: string | null, hosts: string[]): NewSandbox {
  return {
    name,
    image: plan.image ?? "",
    runtime,
    network: hosts.length ? { mode: "allow", hosts } : { mode: "off" },
    shares: [{ host: plan.folder, target: plan.workspace, writable: true }],
    env: plan.env,
    install: plan.install,
    workdir: plan.workspace,
    ports: plan.ports.map((port) => ({ port })),
    devcontainer: { file: plan.file },
  };
}

/** Package tools an install command may run, and the hosts each downloads from. */
const REGISTRIES: [RegExp, string[]][] = [
  [/\b(npm|npx|pnpm|yarn|corepack)\b/, ["registry.npmjs.org"]],
  [/\b(pip3?|pipx|uv|poetry)\b/, ["pypi.org", "files.pythonhosted.org"]],
  [/\bdotnet\b/, ["api.nuget.org"]],
  [/\bcargo\b/, ["index.crates.io", "static.crates.io"]],
  [/\bgo (mod|get|install)\b/, ["proxy.golang.org", "sum.golang.org"]],
  [/\b(bundle|gem)\b/, ["rubygems.org"]],
  [/\b(mvn|gradle)\b/, ["repo.maven.apache.org"]],
  [/\bcomposer\b/, ["repo.packagist.org"]],
];

/** The hosts an install command's package tools download from, as far as its words say. */
export function installHosts(install: string | null): string[] {
  if (!install) return [];
  return [...new Set(REGISTRIES.flatMap(([tool, hosts]) => (tool.test(install) ? hosts : [])))];
}

/** Why an engine doesn't get keys, as `keys::refusal` says it, or null when it does. */
export function keysRefusal(engine: EngineKind, remote: boolean): string | null {
  if (remote) return t("sandboxes.keysRefusal.remote", "Keys stay on this computer, so Quayside doesn't pass them to an engine on another one. Sign the agent in inside the sandbox instead.");
  if (engine === "apple") {
    return t(
      "sandboxes.keysRefusal.apple",
      "Apple's containers take environment values only as arguments, where other programs can read them, so Quayside doesn't pass keys to them. Sign the agent in inside the sandbox instead.",
    );
  }
  return null;
}

/** Apple's containers take CPU and memory limits only (`Limits::validate`). */
export function limitsFor(engine: EngineKind, limits: SandboxLimits): SandboxLimits {
  return engine === "apple" ? { cpus: limits.cpus, memoryMb: limits.memoryMb } : limits;
}

/** Why an engine doesn't open a sandbox's ports, as `ports::refusal` says it, or null when it does. */
export function portsRefusal(engine: EngineKind): string | null {
  return engine === "apple"
    ? t("sandboxes.portsRefusal.apple", "Apple's containers each run in a VM with an address of its own, so Quayside doesn't open ports to them. Reach the sandbox at its address instead.")
    : null;
}

const megabytes = (mb: number) => (mb >= 1024 && mb % 1024 === 0 ? t("sandboxes.megabytes.gb", "{{size}} GB", { size: mb / 1024 }) : t("sandboxes.megabytes.mb", "{{size}} MB", { size: mb }));

/** Limits in a few words, or null when none are set. Sizes read as the review says them. */
export function limitsSummary(limits: SandboxLimits): string | null {
  const parts: string[] = [];
  if (limits.cpus != null) parts.push(t("sandboxes.limitsSummary.cpus", { one: "{{count}} CPU", other: "{{count}} CPUs" }, { count: limits.cpus }));
  if (limits.memoryMb != null) parts.push(t("sandboxes.limitsSummary.memory", "{{size}} memory", { size: megabytes(limits.memoryMb) }));
  if (limits.swapMb != null) parts.push(limits.swapMb === 0 ? t("sandboxes.limitsSummary.noSwap", "no swap") : t("sandboxes.limitsSummary.swap", "{{size}} swap", { size: megabytes(limits.swapMb) }));
  if (limits.pids != null) parts.push(t("sandboxes.limitsSummary.pids", "{{count}} processes", { count: limits.pids }));
  return parts.length ? parts.join(", ") : null;
}

/** What's wrong with limits as typed, matching what Quayside checks. */
export function limitsProblem(limits: SandboxLimits): string | null {
  if (limits.cpus != null && !(limits.cpus >= 0.1 && limits.cpus <= 256)) return t("sandboxes.limitsProblem.cpus", "CPUs run from 0.1 to 256.");
  if (limits.memoryMb != null && !(limits.memoryMb >= 64 && limits.memoryMb <= 1 << 20)) return t("sandboxes.limitsProblem.memory", "Memory runs from 64 MB to 1 TB.");
  if (limits.swapMb != null && limits.memoryMb == null) return t("sandboxes.limitsProblem.swap", "Set memory before swap: swap is counted on top of it.");
  if (limits.pids != null && !(limits.pids >= 16 && limits.pids <= 4_194_304)) return t("sandboxes.limitsProblem.pids", "Allow from 16 to 4,194,304 processes.");
  return null;
}

/** A microVM's CPU counts, as OpenVMM's microVM machine takes them. */
export const MICROVM_CPUS = [1, 2, 4, 8] as const;

/** What's wrong with a microVM's CPUs, memory and disk as typed, matching `microvm::check_limits` and `microvm::settings`. */
export function microvmProblem(limits: SandboxLimits, diskGb: number | null): string | null {
  if (limits.cpus != null && !(MICROVM_CPUS as readonly number[]).includes(limits.cpus)) return t("sandboxes.microvm.cpusRange", "A microVM takes 1, 2, 4 or 8 CPUs.");
  if (limits.memoryMb != null && !(Number.isInteger(limits.memoryMb) && limits.memoryMb >= 256 && limits.memoryMb <= 65_536)) {
    return t("sandboxes.microvm.memoryRange", "A microVM's memory runs from 256 MB to 64 GB.");
  }
  if (diskGb != null && !(Number.isInteger(diskGb) && diskGb >= 1 && diskGb <= 256)) return t("sandboxes.microvm.diskRange", "A microVM's disk runs from 1 to 256 GB.");
  return null;
}

/** What's wrong with a port to open, or null. */
export function portProblem(port: number, hostPort: number, taken: { port: number; hostPort: number }[]): string | null {
  const ok = (n: number) => Number.isInteger(n) && n >= 1 && n <= 65535;
  if (!ok(port) || !ok(hostPort)) return t("sandboxes.portProblem.range", "Port numbers run from 1 to 65535.");
  if (taken.some((p) => p.hostPort === hostPort && p.port !== port)) return t("sandboxes.portProblem.taken", "Another port already answers at 127.0.0.1:{{port}}.", { port: String(hostPort) });
  return null;
}

/** "claude-shop tried to reach pypi.org" */
export function egressSentence(r: EgressRequest): string {
  return t("sandboxes.egressSentence.tried", "{{sandbox}} tried to reach {{host}}", { sandbox: r.sandboxName, host: r.host });
}

/** Who did something and what, for a row of the flight record. */
export function eventText(e: FlightEvent): { who: string; what: string; tone: "ok" | "warn" | "danger" | "idle" } {
  switch (e.kind) {
    case "command":
      return { who: e.by, what: e.command, tone: e.exitCode === 0 ? "ok" : "danger" };
    case "tool":
      return { who: e.by, what: e.ok ? t("sandboxes.eventText.called", "Called {{tool}}", { tool: e.tool }) : t("sandboxes.eventText.calledFailed", "Called {{tool}}, which failed", { tool: e.tool }), tone: e.ok ? "idle" : "danger" };
    case "egress": {
      const target = e.port ? `${e.host}:${e.port}` : e.host;
      return { who: t("sandboxes.eventText.gateway", "Gateway"), what: e.allowed ? `${target}, ${formatBytes(e.bytes)}` : t("sandboxes.eventText.refused", "Refused {{target}}", { target }), tone: e.allowed ? "ok" : "warn" };
    }
    case "files": {
      const total = e.created + e.changed + e.removed;
      return {
        who: t("sandboxes.eventText.files", "Files"),
        what: t("sandboxes.eventText.filesChanged", { one: "{{count}} file changed in {{folder}}", other: "{{count}} files changed in {{folder}}" }, { count: total, folder: e.folder }),
        tone: "idle",
      };
    }
    case "sample":
      return { who: t("sandboxes.eventText.use", "Use"), what: t("sandboxes.eventText.sample", "CPU {{percent}}%, {{memory}} memory", { percent: Math.round(e.cpuPct), memory: formatBytes(e.memoryBytes) }), tone: "idle" };
    case "note":
      return { who: e.by, what: e.text, tone: "idle" };
  }
}

export type Lane = "commands" | "network" | "files" | "use";
export const LANES: { id: Lane; label: string }[] = [
  { id: "commands", get label() { return t("sandboxes.flightLanes.commands", "Commands"); } },
  { id: "network", get label() { return t("sandboxes.flightLanes.network", "Network"); } },
  { id: "files", get label() { return t("sandboxes.flightLanes.files", "Files"); } },
  { id: "use", get label() { return t("sandboxes.flightLanes.use", "CPU and memory"); } },
];

export function laneOf(e: FlightEvent): Lane {
  if (e.kind === "command" || e.kind === "tool" || e.kind === "note") return "commands";
  if (e.kind === "egress") return "network";
  if (e.kind === "files") return "files";
  return "use";
}

/** Marks on each lane, placed by time across `[from, to]` as a fraction, with refused requests flagged. */
export function laneMarks(events: FlightEvent[], from: number, to: number) {
  const span = Math.max(1, to - from);
  return events.map((e, i) => ({ i, lane: laneOf(e), at: Math.min(1, Math.max(0, (e.atMs - from) / span)), flag: (e.kind === "egress" && !e.allowed) || (e.kind === "command" && e.exitCode !== 0) }));
}

/** Adds a live batch to a record, as the backend's summary would count it. Only the newest `limit` events stay on screen. */
export function applyBatch(record: FlightRecord, batch: FlightEvent[], limit = 2_000): FlightRecord {
  const s = { ...record.summary, hosts: record.summary.hosts.map((h) => ({ ...h })) };
  for (const e of batch) {
    s.firstMs = s.firstMs ?? e.atMs;
    s.lastMs = Math.max(s.lastMs ?? e.atMs, e.atMs);
    if (e.kind === "command") {
      s.commands += 1;
      if (e.exitCode !== 0) s.failedCommands += 1;
    } else if (e.kind === "tool") s.toolCalls += 1;
    else if (e.kind === "egress") {
      s.requests += 1;
      s.bytes += e.bytes;
      if (!e.allowed) s.denied += 1;
      const host = s.hosts.find((h) => h.host === e.host);
      if (host) {
        host.requests += 1;
        host.bytes += e.bytes;
        if (!e.allowed) host.denied += 1;
      } else s.hosts.push({ host: e.host, requests: 1, denied: e.allowed ? 0 : 1, bytes: e.bytes });
    } else if (e.kind === "files") s.filesChanged += e.created + e.changed + e.removed;
    else if (e.kind === "sample") {
      s.peakCpuPct = Math.max(s.peakCpuPct ?? 0, e.cpuPct);
      s.peakMemoryBytes = Math.max(s.peakMemoryBytes ?? 0, e.memoryBytes);
    }
  }
  s.hosts.sort((a, b) => b.requests - a.requests || a.host.localeCompare(b.host));
  const events = [...record.events, ...batch];
  return { ...record, summary: { ...s, hosts: s.hosts.slice(0, 12) }, events: events.slice(-limit), truncated: record.truncated || events.length > limit };
}

/** A moment picked on the flight recorder's lanes, or a stretch of time dragged across them. */
export type FlightPick = { at: number } | { from: number; to: number };

/** The event nearest a time, by index into `events` (oldest first), or -1 when there are none. */
export function nearestEvent(events: FlightEvent[], at: number): number {
  let lo = 0;
  let hi = events.length - 1;
  if (hi < 0) return -1;
  while (lo < hi) {
    const mid = (lo + hi) >> 1;
    if (events[mid].atMs < at) lo = mid + 1;
    else hi = mid;
  }
  return lo > 0 && at - events[lo - 1].atMs <= events[lo].atMs - at ? lo - 1 : lo;
}

/**
 * Where a key moves the playhead from `at` across `events` (oldest first): Left and Right to the
 * event before or after, Shift with them by `stepMs`, Home and End to the first and last event.
 * Null for any other key.
 */
export function stepPlayhead(events: FlightEvent[], at: number, key: string, shift: boolean, stepMs: number): number | null {
  if (!events.length) return null;
  const first = events[0].atMs;
  const last = events.at(-1)!.atMs;
  const clamp = (ms: number) => Math.min(last, Math.max(first, ms));
  if (key === "Home") return first;
  if (key === "End") return last;
  if (key !== "ArrowLeft" && key !== "ArrowRight") return null;
  const forward = key === "ArrowRight";
  if (shift) return clamp(at + (forward ? stepMs : -stepMs));
  if (forward) return events.find((e) => e.atMs > at)?.atMs ?? last;
  return events.findLast((e) => e.atMs < at)?.atMs ?? first;
}

/** The events within a picked stretch of time, ends included; all of them for a single moment. */
export function withinPick(events: FlightEvent[], pick: FlightPick | null): FlightEvent[] {
  if (!pick || !("from" in pick)) return events;
  return events.filter((e) => e.atMs >= pick.from && e.atMs <= pick.to);
}

/** The CPU and memory sample nearest a time, for the reading under the pointer. */
export function sampleAt(events: FlightEvent[], at: number): Extract<FlightEvent, { kind: "sample" }> | null {
  const samples = events.filter((e): e is Extract<FlightEvent, { kind: "sample" }> => e.kind === "sample");
  const i = nearestEvent(samples, at);
  return i < 0 ? null : samples[i];
}

/** One stage of a start as the step timeline shows it. */
export interface RunStep {
  step: SandboxStepKind;
  status: "running" | "pass" | "fail";
  /** Its newest output lines, for a build, a pull or an install. */
  lines: string[];
  error: string | null;
  startedMs: number;
  endedMs: number | null;
}

/** Folds one message from a start into the steps shown so far. */
export function applyStep(steps: RunStep[], s: SandboxStep, now: number): RunStep[] {
  const at = steps.findIndex((r) => r.step === s.step);
  const current: RunStep = at >= 0 ? steps[at] : { step: s.step, status: "running", lines: [], error: null, startedMs: now, endedMs: null };
  let next: RunStep;
  if (s.state === "running" && s.text) next = { ...current, lines: [...current.lines, s.text].slice(-40) };
  else if (s.state === "running") next = { ...current, status: "running" };
  else next = { ...current, status: s.state === "done" ? "pass" : "fail", error: s.state === "failed" ? (s.text ?? null) : null, endedMs: now };
  return at >= 0 ? steps.map((r, i) => (i === at ? next : r)) : [...steps, next];
}

/** What each start stage says in the step timeline. A microVM boots and has a proxy instead of a gateway. A component passes its `useT()`. */
export function stepTitle(
  step: SandboxStepKind,
  sandbox: Pick<Sandbox, "image" | "preset" | "install"> & { isolation?: Sandbox["isolation"] },
  agentName: string | null,
  t: Translate = windowT,
): string {
  const vm = sandbox.isolation === "microVm";
  switch (step) {
    case "build":
      return t("sandboxes.steps.build", "Build the devcontainer's Dockerfile");
    case "pull":
      return t("sandboxes.steps.pull", "Pull {{image}}", { image: sandbox.image });
    case "disk":
      return t("sandboxes.steps.disk", "Make its disk");
    case "gateway":
      return vm ? t("sandboxes.steps.proxy", "Start its egress proxy") : t("sandboxes.steps.gateway", "Start the egress gateway");
    case "container":
      return vm ? t("sandboxes.steps.boot", "Boot its microVM") : t("sandboxes.steps.container", "Start the sandbox on its own kernel");
    case "ports":
      return t("sandboxes.steps.ports", "Open its ports on 127.0.0.1");
    case "install":
      return agentName ? t("sandboxes.steps.installAgent", "Install {{agent}}", { agent: agentName }) : t("sandboxes.steps.installCommand", "Run its install command");
  }
}
