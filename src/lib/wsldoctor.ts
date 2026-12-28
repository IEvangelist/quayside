import { Channel } from "@tauri-apps/api/core";
import { useQuery } from "@tanstack/react-query";
import { useSyncExternalStore } from "react";
import type { DiffLine } from "./ai";
import { call, type EngineKind } from "./api";
import { formatBytes, formatRelative } from "./format";
import { platform } from "./platform";
import { isRecord, readJson, writeJson } from "./storage";

/**
 * WSL disk and memory (`src-tauri/src/wsldoctor`, docs/specs/w2-wsl-doctor.md): every disk WSL
 * keeps on this PC with what it takes on the drive against what it holds inside, and the memory
 * WSL's VMs hold. Only the Storage page measures; Settings reads `.wslconfig` alone.
 */

export type DiskOwner = "wslc" | "docker" | "kubernetes" | "podman" | "dockerDesktop" | "distro";
export type DiskRole = "session" | "system" | "data";

export interface Ability {
  available: boolean;
  reason: string | null;
}

/** A step that shrinks a disk Quayside leaves alone, for you to run. */
export interface ManualStep {
  title: string;
  detail: string;
  command: string | null;
}

export interface WslDisk {
  /** `docker:data`, `wslc:<session>`, `distro:<name>`… */
  id: string;
  owner: DiskOwner;
  role: DiskRole;
  /** Whose it is: "Docker Engine", "Ubuntu". */
  label: string;
  distro: string | null;
  path: string;
  /** What the file takes on the drive: less than its length when it's sparse. */
  onDiskBytes: number;
  lengthBytes: number;
  sparse: boolean;
  running: boolean;
  usedBytes: number | null;
  limitBytes: number | null;
  /** When `usedBytes` was read, when it's from an earlier look. */
  usedAtMs: number | null;
  reclaimableBytes: number | null;
  managed: boolean;
  compact: Ability;
  makeSparse: Ability;
  manual: ManualStep[];
}

export interface MemInside {
  totalBytes: number;
  usedBytes: number;
  cacheBytes: number;
  freeBytes: number;
}

export interface DistroMemory {
  name: string;
  owner: DiskOwner;
  usedBytes: number | null;
}

export interface WslVm {
  /** `wsl`, or `wslc:<session>`. */
  id: string;
  kind: "wsl" | "wslc";
  label: string;
  process: string | null;
  running: boolean;
  heldBytes: number | null;
  inside: MemInside | null;
  distros: DistroMemory[];
  limitBytes: number | null;
  limitSet: boolean;
  reclaim: Ability;
}

export type Reclaim = "disabled" | "gradual" | "dropCache";

/** What `.wslconfig` sets. */
export interface WslConfig {
  path: string;
  exists: boolean;
  memoryBytes: number | null;
  memoryText: string | null;
  /** What WSL does: the file's choice, or its default when the file doesn't set one. */
  reclaim: Reclaim;
  reclaimSet: boolean;
  sparseVhd: boolean | null;
  hostMemoryBytes: number | null;
  problem: string | null;
}

export interface WslBreakdown {
  disks: WslDisk[];
  vms: WslVm[];
  config: WslConfig;
  running: string[];
  /** This look went inside the running distros, so what's used inside is current. */
  inside: boolean;
  measuredMs: number;
  tookMs: number;
}

export type DiskAction = "compact" | "sparse";
export type PlanItemKind = "approve" | "stop" | "trim" | "detach" | "shutdown" | "compact" | "sparse" | "start";

export interface PlanItem {
  kind: PlanItemKind;
  title: string;
  command: string | null;
  detail: string;
}

/** A distro WSL's shutdown stops, and whether Quayside starts it again. */
export interface Stopping {
  name: string;
  restarts: boolean;
}

/** What Compact Now or Make Sparse will do, before it does anything. */
export interface DiskPlan {
  disk: WslDisk;
  action: DiskAction;
  items: PlanItem[];
  freesBytes: number | null;
  /** What stops while it runs: "Docker Engine". */
  stops: string | null;
  shutdown: Stopping[];
  shutsDown: boolean;
  admin: boolean;
  tool: string | null;
  engine: EngineKind | null;
  note: string | null;
}

export interface DiskDone {
  beforeBytes: number;
  afterBytes: number;
  notes: string[];
}

export interface Reclaimed {
  beforeBytes: number | null;
  afterBytes: number | null;
}

export interface RestartPlan {
  stops: Stopping[];
  items: PlanItem[];
}

export type ReclaimChoice = "default" | Reclaim;

/** A change to `.wslconfig`. `memoryBytes: 0` leaves the limit to WSL. */
export interface ConfigChange {
  memoryBytes?: number;
  reclaim?: ReclaimChoice;
}

export interface ConfigPreview {
  path: string;
  creates: boolean;
  diff: DiffLine[];
  fingerprint: string;
  unchanged: boolean;
}

function channel(onOutput: (line: string) => void) {
  const c = new Channel<string>();
  c.onmessage = onOutput;
  return c;
}

export const wsl = {
  breakdown: (inside: boolean) => call<WslBreakdown>("wsl_breakdown", { inside }),
  plan: (disk: string, action: DiskAction) => call<DiskPlan>("wsl_plan", { disk, action }),
  compact: (disk: string, jobId: string, onOutput: (line: string) => void) => call<DiskDone>("wsl_compact", { disk, jobId, onOutput: channel(onOutput) }),
  sparse: (disk: string, jobId: string, onOutput: (line: string) => void) => call<DiskDone>("wsl_sparse", { disk, jobId, onOutput: channel(onOutput) }),
  reclaim: (vm: string) => call<Reclaimed>("wsl_reclaim", { vm }),
  config: () => call<WslConfig>("wsl_config"),
  configPreview: (change: ConfigChange) => call<ConfigPreview>("wsl_config_preview", { change }),
  configSave: (change: ConfigChange, fingerprint: string) => call<WslConfig>("wsl_config_save", { change, fingerprint }),
  restartPlan: () => call<RestartPlan>("wsl_restart_plan"),
  restart: (jobId: string, onOutput: (line: string) => void) => call<void>("wsl_restart", { jobId, onOutput: channel(onOutput) }),
};

export const BREAKDOWN_KEY = ["wsl-breakdown"];
export const CONFIG_KEY = ["wsl-config"];
/** WSL is on Windows only, so nothing here is asked for elsewhere. */
export const onWindows = platform === "windows";

/**
 * The breakdown, in two looks asked at once: from outside, which answers in a fraction of a second,
 * then with a look inside each running distro, which takes as long as WSL does. The page shows the
 * first and fills in from the second. Each is kept a minute.
 */
export function useWslBreakdown() {
  const quick = useQuery({ queryKey: [...BREAKDOWN_KEY, "outside"], queryFn: () => wsl.breakdown(false), enabled: onWindows, staleTime: 60_000, retry: false });
  const full = useQuery({ queryKey: [...BREAKDOWN_KEY, "inside"], queryFn: () => wsl.breakdown(true), enabled: onWindows, staleTime: 60_000, retry: false });
  const data = full.data ?? quick.data;
  return {
    data,
    /** Looking inside the running distros now. */
    reading: full.isFetching,
    pending: !data && (quick.isPending || full.isPending),
    error: data ? null : (quick.error ?? full.error),
    refetch: () => Promise.all([quick.refetch(), full.refetch()]),
  };
}

export function useWslConfig() {
  return useQuery({ queryKey: CONFIG_KEY, queryFn: wsl.config, enabled: onWindows, staleTime: 60_000, retry: false });
}

// ───────────── Words ─────────────

const GB = 1_000_000_000;

/** What kind of disk it is, as its row says. */
export function roleText(d: Pick<WslDisk, "role" | "owner">): string {
  if (d.role === "data") return "Data disk";
  if (d.role === "session") return "Session disk";
  return d.owner === "distro" ? "Distro disk" : "System disk";
}

/** "Docker Engine's data disk", for sentences. */
export function diskName(d: Pick<WslDisk, "role" | "owner" | "label">): string {
  if (d.role === "data") return `${d.label}'s data disk`;
  if (d.role === "system" && d.owner !== "distro") return `${d.label}'s system disk`;
  return `${d.label}'s disk`;
}

/** Worth compacting: at least 1 GB to free, and over a quarter of the file. */
export function worthCompacting(d: Pick<WslDisk, "reclaimableBytes" | "onDiskBytes">): boolean {
  const r = d.reclaimableBytes ?? 0;
  return r >= GB && r * 4 >= d.onDiskBytes;
}

/** The facts after the disk's name: what it takes, what it holds, what it would free. */
export function diskFacts(d: WslDisk, now = Date.now()): string[] {
  const facts = [`${formatBytes(d.onDiskBytes)} on the drive`];
  if (d.usedBytes == null) {
    facts.push(d.running ? "couldn't read what's used inside" : `start ${d.owner === "distro" || d.owner === "dockerDesktop" ? "it" : d.label} to see what's used inside`);
    return facts;
  }
  facts.push(d.usedAtMs == null ? `${formatBytes(d.usedBytes)} used inside` : `${formatBytes(d.usedBytes)} used inside when last read, ${formatRelative(Math.round(d.usedAtMs / 1000), now)}`);
  const r = d.reclaimableBytes ?? 0;
  facts.push(r >= GB ? `about ${formatBytes(r)} to free` : "little to free");
  return facts;
}

/** The preview's first line: "Frees about 18 GB. Docker Engine stops while it runs." */
export function planSentence(p: DiskPlan): string {
  const frees = p.action === "compact" ? (p.freesBytes != null && p.freesBytes >= GB ? `Frees about ${formatBytes(p.freesBytes)}.` : "Frees what WSL can give back.") : "Gives space back on its own from now on.";
  const stops = p.shutsDown
    ? p.shutdown.length > 0
      ? `WSL shuts down while it runs, so ${listText(p.shutdown.map((s) => s.name))} ${p.shutdown.length === 1 ? "stops" : "stop"} too.`
      : "WSL shuts down while it runs."
    : p.stops
      ? `${p.stops} stops while it runs.`
      : "Nothing stops.";
  return p.stops && p.shutsDown ? `${frees} ${p.stops} stops, and ${stops}` : `${frees} ${stops}`;
}

/** "a", "a and b", "a, b and c". */
export function listText(names: string[]): string {
  if (names.length <= 1) return names[0] ?? "";
  return `${names.slice(0, -1).join(", ")} and ${names[names.length - 1]}`;
}

/** What Reclaim Now gave back, as its toast says it. */
export function reclaimedText(r: Reclaimed): string {
  if (r.beforeBytes == null || r.afterBytes == null) return "WSL gives the memory back over the next few seconds.";
  const given = r.beforeBytes - r.afterBytes;
  if (given < 100_000_000) return `It held ${formatBytes(r.afterBytes)}, as little as it could already.`;
  return `It held ${formatBytes(r.beforeBytes)} and holds ${formatBytes(r.afterBytes)} now.`;
}

/** What `.wslconfig`'s autoMemoryReclaim does, as Settings rows say it. */
export const RECLAIM_WORDS: Record<Reclaim, string> = {
  disabled: "Off: WSL keeps its cache until it shuts down",
  gradual: "Gradually, as the cache goes unused",
  dropCache: "All at once, when WSL has been idle a while",
};

// ───────────── Compact when idle ─────────────

/** Disks waiting for their engine to be idle, by disk id. Kept in this PC's settings. */
export const SCHEDULE_KEY = "quayside.wsl.compactWhenIdle.v1";

export interface Scheduled {
  engine: EngineKind;
  /** "Docker Engine's data disk". */
  name: string;
  scheduledAt: number;
}

const ENGINES = new Set(["wslc", "docker", "podman", "apple"]);

function isScheduled(v: unknown): v is Scheduled {
  return isRecord(v) && typeof v.engine === "string" && ENGINES.has(v.engine) && typeof v.name === "string" && typeof v.scheduledAt === "number";
}

/** The schedule as stored, with anything malformed left out. */
export function readSchedule(raw: unknown = readJson<unknown>(SCHEDULE_KEY, {})): Record<string, Scheduled> {
  if (!isRecord(raw)) return {};
  return Object.fromEntries(Object.entries(raw).filter((e): e is [string, Scheduled] => isScheduled(e[1])));
}

type Listener = () => void;
const listeners = new Set<Listener>();
let cached: Record<string, Scheduled> | null = null;

function load() {
  cached ??= readSchedule();
  return cached;
}

function commit(next: Record<string, Scheduled>) {
  cached = next;
  writeJson(SCHEDULE_KEY, next);
  listeners.forEach((l) => l());
}

export function scheduleCompact(disk: Pick<WslDisk, "id" | "role" | "owner" | "label">, engine: EngineKind, now = Date.now()) {
  commit({ ...load(), [disk.id]: { engine, name: diskName(disk), scheduledAt: now } });
}

export function unschedule(id: string) {
  const { [id]: _gone, ...rest } = load();
  commit(rest);
}

/** Tests start from what's stored. */
export function reloadSchedule() {
  cached = null;
}

const subscribe = (l: Listener) => (listeners.add(l), () => void listeners.delete(l));

export function useSchedule(): Record<string, Scheduled> {
  return useSyncExternalStore(subscribe, load, load);
}

/** Disks to compact now: their engine is the active one and runs no container of yours. */
export function dueNow(schedule: Record<string, Scheduled>, active: EngineKind | null | undefined, containers: { name: string; state: string }[] | undefined): string[] {
  if (!active || !containers) return [];
  const busy = containers.some((c) => c.state === "running" && !c.name.startsWith("quayside-helper-"));
  if (busy) return [];
  return Object.entries(schedule)
    .filter(([, s]) => s.engine === active)
    .map(([id]) => id);
}
