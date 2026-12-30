import { Channel } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Circle, CircleX, LoaderCircle, TriangleExclamationPoint } from "lucide-react";
import { useEffect, useSyncExternalStore } from "react";
import type { LampSpec } from "../components/status";
import { call, type ActiveEngine, type EngineInfo } from "./api";
import { t } from "./i18n";
import { bindListener } from "./listen";

/**
 * Remote engines: Docker Engine or Podman on another computer, reached over SSH
 * (`src-tauri/src/engine/remote`, docs/specs/w2-remote-engines.md).
 */

export type RemoteKind = "docker" | "podman";

/** How ssh signs in: the agent (and ~/.ssh/config), or one key file. */
export type Identity = { kind: "agent" } | { kind: "key"; path: string };

/** A remote engine where the rest of the app meets it: on the active engine. */
export interface RemoteRef {
  id: string;
  name: string;
  /** The host as a browser reaches it, for port links. */
  host: string;
}

export type Reach = "measuring" | "near" | "slow" | "lost";

/** The latest round trip to a remote engine's host, pushed as `remote://latency`. */
export interface Latency {
  id: string;
  ms: number | null;
  reach: Reach;
  atMs: number;
  reason: string | null;
}

export interface RemoteEngine {
  id: string;
  name: string;
  kind: RemoteKind;
  host: string;
  user: string | null;
  port: number | null;
  identity: Identity;
  socket: string | null;
  /** The Docker context or Podman connection Quayside made for your terminal. */
  terminal: string | null;
  addedMs: number;
  /** Apps whose ports Quayside keeps forwarded to this computer (Forward This App's Ports). */
  forwardApps?: string[];
  /** What its host's info said when a test last read it, for the portability check; absent until one does. */
  facts?: HostFacts | null;
}

/** What a remote engine's host is, from one `docker info` or `podman info` (`engine::remote::info`). */
export interface HostFacts {
  os: string;
  /** In OCI terms: amd64, arm64. */
  arch: string;
  rootless: boolean;
  cgroup: number | null;
  limits: boolean | null;
  runtimes: string[];
  cdiDevices: string[];
  /** Whether the engine's info lists GPUs at all (Docker's does; Podman's doesn't). */
  listsGpus: boolean;
  system: string | null;
  readMs: number;
}

export interface RemoteView extends RemoteEngine {
  /** `dev@build-box:2222`. */
  label: string;
  info: EngineInfo;
  latency: Latency | null;
  checkedMs: number | null;
  /** Its state is being read now; the new one follows as `remote://state` (src/lib/remoteCheck.ts). */
  checking?: boolean;
}

export interface RemoteOverview {
  engines: RemoteView[];
  active: string | null;
  ssh: { path: string | null; version: string | null };
  /** The docker CLI Quayside drives remote Docker engines with; null when this computer has none. */
  dockerCli: string | null;
}

export interface SshHost {
  alias: string;
  hostName: string | null;
  user: string | null;
  port: number | null;
  identityFile: string | null;
  proxyJump: string | null;
}

export interface HostKey {
  keyType: string;
  fingerprint: string;
}

export interface KeyFile {
  path: string;
  key: HostKey | null;
  comment: string | null;
  encrypted: boolean;
  problem: string | null;
}

export type StepStatus = "pending" | "running" | "pass" | "warn" | "fail" | "skipped";

export interface RemoteStep {
  id: "client" | "connect" | "engine" | "version" | "api" | "latency";
  title: string;
  status: StepStatus;
  summary: string;
  explanation: string | null;
  evidence: { command: string; output: string }[];
  elapsedMs: number | null;
}

export interface RemoteVerdict {
  status: StepStatus;
  summary: string;
  fix: string | null;
  snippet: string | null;
  /** What the verdict's button does: trust the offered host key, or add the engine. */
  next: "trust" | "add" | null;
}

export interface RemoteReport {
  target: string;
  kind: RemoteKind;
  startedMs: number;
  steps: RemoteStep[];
  verdict: RemoteVerdict | null;
  hostKey: (HostKey & { host: string }) | null;
  version: string | null;
  latencyMs: number | null;
  socket: string | null;
  hostName: string | null;
  /** What the host's info said, read in the Version step. */
  facts?: HostFacts | null;
}

/** What Add Remote Engine sends, before the backend checks it. */
export interface Draft {
  name: string;
  kind: RemoteKind;
  host: string;
  user: string | null;
  port: number | null;
  identity: Identity;
}

export const remoteApi = {
  overview: () => call<RemoteOverview>("remote_engines"),
  check: (force: boolean) => call<RemoteOverview>("remote_engines_check", { force }),
  hosts: () => call<SshHost[]>("remote_ssh_hosts"),
  keys: (path?: string) => call<KeyFile[]>("remote_ssh_keys", { path: path ?? null }),
  test: (draft: Draft, jobId: string, onReport: (report: RemoteReport) => void) => {
    const channel = new Channel<RemoteReport>();
    channel.onmessage = onReport;
    return call<RemoteReport>("remote_engine_test", { draft, jobId, onReport: channel });
  },
  trust: (draft: Draft, fingerprint: string) => call<HostKey>("remote_engine_trust", { draft, fingerprint }),
  add: (draft: Draft, options: { id?: string | null; socket?: string | null; useNow: boolean }) =>
    call<RemoteOverview>("remote_engine_add", { draft, id: options.id ?? null, socket: options.socket ?? null, useNow: options.useNow }),
  remove: (id: string) => call<RemoteOverview>("remote_engine_remove", { id }),
  select: (id: string) => call<ActiveEngine>("remote_engine_select", { id }),
};

export const REMOTE_KEY = ["remote-engines"];
export const LATENCY_EVENT = "remote://latency";

/** Each remote engine goes by its own name, rather than its kind's, wherever an engine's name shows. */
function named(overview: RemoteOverview): RemoteOverview {
  return { ...overview, engines: overview.engines.map((e) => ({ ...e, info: { ...e.info, displayName: e.name } })) };
}

/** The remote engines as last read; `useRemoteEngines` keeps it current. */
export function useRemoteOverview() {
  return useQuery({ queryKey: REMOTE_KEY, queryFn: remoteApi.overview, staleTime: Infinity, refetchOnWindowFocus: false, select: named });
}

/**
 * The remote engines and which one is in use. Read when something shows them and after a switch;
 * readings of the engine in use arrive as events, so nothing polls.
 */
export function useRemoteEngines() {
  const client = useQueryClient();
  useEffect(() => {
    const refresh = () => void client.invalidateQueries({ queryKey: REMOTE_KEY });
    const unlisten = [
      bindListener(listen("engine://active", refresh), "engine://active"),
      bindListener(
        listen<Latency>(LATENCY_EVENT, ({ payload }) => recordLatency(payload)),
        LATENCY_EVENT,
      ),
    ];
    return () => unlisten.forEach((u) => u());
  }, [client]);
  return useRemoteOverview();
}

// ───────────── Latency ─────────────

const latencies = new Map<string, Latency>();
const latencyListeners = new Set<() => void>();
const onLatency = (listener: () => void) => (latencyListeners.add(listener), () => void latencyListeners.delete(listener));

/**
 * Keeps a reading from `remote://latency`. Readings live here rather than in the remote engines'
 * list, so one every 30 seconds renders the lamps that show it and nothing that reads the engine.
 */
export function recordLatency(latency: Latency) {
  const known = latencies.get(latency.id);
  if (known && known.atMs > latency.atMs) return;
  latencies.set(latency.id, latency);
  latencyListeners.forEach((l) => l());
}

/** A remote engine's latest round trip: the newer of the last reading pushed and the one its list carried. */
export function useLatency(id: string | null | undefined, listed: Latency | null | undefined): Latency | null {
  const read = () => (id ? (latencies.get(id) ?? null) : null);
  const pushed = useSyncExternalStore(onLatency, read, read);
  if (!pushed || !listed) return pushed ?? listed ?? null;
  return listed.atMs > pushed.atMs ? listed : pushed;
}

/** The round trip as a lamp: shape and words, per the Lamp Rule. */
export function latencyLamp(latency: Latency | null | undefined): LampSpec {
  if (!latency || latency.reach === "measuring" || latency.ms == null) {
    if (latency?.reach === "lost") return { tone: "danger", label: t("remoteEngines.latency.noAnswer", "No answer"), icon: CircleX };
    return { tone: "idle", label: t("remoteEngines.latency.measuring", "Measuring"), icon: LoaderCircle, spin: true };
  }
  switch (latency.reach) {
    case "near":
      return { tone: "ok", label: t("remoteEngines.latency.near", "{{ms}} ms", { ms: String(latency.ms) }), icon: Circle, filled: true };
    case "slow":
      return { tone: "warn", label: t("remoteEngines.latency.slow", "Slow, {{ms}} ms", { ms: String(latency.ms) }), icon: TriangleExclamationPoint };
    default:
      return { tone: "danger", label: t("remoteEngines.latency.noAnswer", "No answer"), icon: CircleX };
  }
}

/** What a latency reading says in a sentence, for tooltips and screen readers. */
export function latencySentence(name: string, latency: Latency | null | undefined): string {
  if (!latency || latency.reach === "measuring") return t("remoteEngines.sentence.measuring", "Measuring the round trip to {{name}}.", { name });
  if (latency.reach === "lost") return `${t("remoteEngines.sentence.lost", "{{name}} didn't answer the last check.", { name })}${latency.reason ? ` ${latency.reason}` : ""}`;
  const slow = latency.reach === "slow" ? ` ${t("remoteEngines.sentence.slow", "Lists refresh more slowly at that distance.")}` : "";
  return `${t("remoteEngines.sentence.roundTrip", "A round trip to {{name}} takes {{ms}} ms.", { name, ms: String(latency.ms) })}${slow}`;
}

/** The line under a remote engine's name: where it is, then its version or why it isn't ready. */
export function remoteSentence(view: RemoteView): string {
  const s = view.info.state;
  const kind = view.kind === "docker" ? "Docker Engine" : "Podman"; // i18n-ignore: product names
  if (s.kind === "ready") return `${view.label} · ${kind}${s.version ? ` ${s.version}` : ""}`;
  if (s.kind === "unreachable" && view.checkedMs == null) return `${view.label} · ${kind}`;
  if (s.kind === "unreachable") return `${view.label} · ${s.reason}`;
  return `${view.label} · ${kind}`;
}

// ───────────── Port links ─────────────

let portHostValue: string | null = null;

/** Called when the engine in use changes: port links go to its host while it's on another computer. */
export function setPortHost(host: string | null) {
  portHostValue = host;
}

/** Which address a port is published on, for matching it to its forward: every address, the loopback, or one. */
function addressClass(hostIp: string | null): string {
  const ip = (hostIp ?? "").trim().replace(/^\[|\]$/g, "");
  if (!ip || ip === "0.0.0.0" || ip === "::" || ip === "*") return "*";
  return /^127\./.test(ip) || ip === "::1" ? "lo" : ip;
}

let forwarded = new Map<string, number>();
let forwardedVersion = 0;
const forwardedListeners = new Set<() => void>();

/** The remote engine's ports forwarded to this computer now (src/lib/remotePorts.ts keeps this current). */
export function setForwardedPorts(ports: { hostIp: string | null; hostPort: number; localPort: number }[]) {
  forwarded = new Map(ports.map((p) => [`${addressClass(p.hostIp)}:${p.hostPort}`, p.localPort]));
  forwardedVersion++;
  forwardedListeners.forEach((l) => l());
}

/** The port on this computer that a remote engine's published port is forwarded to, while it is. */
export function forwardedPort(hostIp: string | null, hostPort: number | null): number | null {
  if (!portHostValue || hostPort == null) return null;
  return forwarded.get(`${addressClass(hostIp)}:${hostPort}`) ?? null;
}

/** Renders a list of port links again when a forward starts or stops. */
export function useForwardedPorts(): number {
  return useSyncExternalStore(
    (l) => (forwardedListeners.add(l), () => void forwardedListeners.delete(l)),
    () => forwardedVersion,
    () => forwardedVersion,
  );
}

/** The host a published port is reached at from this computer: the remote engine's host, else localhost. */
export function enginePortHost(): string {
  if (!portHostValue) return "localhost";
  return portHostValue.includes(":") ? `[${portHostValue}]` : portHostValue;
}

/** Whether port links point at another computer now. */
export function portsAreRemote(): boolean {
  return portHostValue != null;
}

/**
 * The host a port published on `hostIp` is reached at from this computer: localhost for this
 * computer's engines, the remote engine's host for one elsewhere, or null for a port bound to that
 * host's loopback, which only it reaches.
 */
export function portHost(hostIp: string | null): string | null {
  const ip = (hostIp ?? "").trim().replace(/^\[|\]$/g, "");
  const any = !ip || ip === "0.0.0.0" || ip === "::" || ip === "*";
  if (portHostValue) {
    if (/^127\./.test(ip) || ip === "::1") return null;
    if (any) return enginePortHost();
  } else if (any || ip === "127.0.0.1") {
    return "localhost";
  }
  return ip.includes(":") ? `[${ip}]` : ip;
}

// ───────────── The Add Remote Engine dialog ─────────────

export interface DialogState {
  open: boolean;
  /** The engine being changed, or null for a new one. */
  edit: RemoteView | null;
  /** Test the engine being changed as soon as the dialog opens. */
  test?: boolean;
}

let dialog: DialogState = { open: false, edit: null };
const dialogListeners = new Set<() => void>();
const emitDialog = () => dialogListeners.forEach((l) => l());

/** Add Remote Engine from anywhere: the switcher, Settings, the Welcome page, the palette, or a Portability tab's Test Connection, which starts the test as it opens. */
export function openAddRemote(edit: RemoteView | null = null, options: { test?: boolean } = {}) {
  dialog = { open: true, edit, test: !!options.test && !!edit };
  emitDialog();
}

export function closeAddRemote() {
  dialog = { ...dialog, open: false };
  emitDialog();
}

export function useAddRemoteDialog(): DialogState {
  return useSyncExternalStore(
    (l) => (dialogListeners.add(l), () => void dialogListeners.delete(l)),
    () => dialog,
    () => dialog,
  );
}
