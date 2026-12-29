import { Channel } from "@tauri-apps/api/core";
import { useQuery } from "@tanstack/react-query";
import { useSyncExternalStore } from "react";
import type { DiffLine } from "./ai";
import { call, type EngineKind } from "./api";
import { formatBytes, formatRelative } from "./format";
import { t } from "./i18n";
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

/** What `.wslconfig` asks for, as Settings' rows show it. */
export interface ConfigDraft {
  /** Whole GB, as WSL counts them, or 0 for WSL's default. */
  memoryGb: number;
  /** null leaves it to WSL. */
  reclaim: Reclaim | null;
}

export function draftOf(c: Pick<WslConfig, "memoryBytes" | "reclaim" | "reclaimSet">): ConfigDraft {
  return { memoryGb: c.memoryBytes ? Math.round(c.memoryBytes / 2 ** 30) : 0, reclaim: c.reclaimSet ? c.reclaim : null };
}

/** The change between what's saved and what the rows show; empty when they agree. */
export function changeOf(was: ConfigDraft, now: ConfigDraft): ConfigChange {
  const change: ConfigChange = {};
  if (was.memoryGb !== now.memoryGb) change.memoryBytes = now.memoryGb * 2 ** 30;
  if (was.reclaim !== now.reclaim) change.reclaim = now.reclaim ?? "default";
  return change;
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
 * first and fills in from the second. Each is kept a minute, and taken again only when Storage
 * opens after that or on Refresh: never on a timer, nor each time the window comes back.
 */
export function useWslBreakdown() {
  const options = { enabled: onWindows, staleTime: 60_000, retry: false, refetchOnWindowFocus: false } as const;
  const quick = useQuery({ queryKey: [...BREAKDOWN_KEY, "outside"], queryFn: () => wsl.breakdown(false), ...options });
  const full = useQuery({ queryKey: [...BREAKDOWN_KEY, "inside"], queryFn: () => wsl.breakdown(true), ...options });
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
const GIB = 2 ** 30;

/**
 * Memory as Windows and `.wslconfig` write it: binary units labelled GB and MB, so a 16GB limit
 * reads 16 GB here too. Disk sizes stay in the Storage page's units.
 */
export function memoryText(bytes: number): string {
  if (bytes >= GIB) {
    const g = bytes / GIB;
    return t("wsldoctor.memoryText.gb", "{{size}} GB", { size: g >= 100 ? Math.round(g) : Math.round(g * 10) / 10 });
  }
  return t("wsldoctor.memoryText.mb", "{{size}} MB", { size: Math.max(0, Math.round(bytes / 2 ** 20)) });
}

/** What kind of disk it is, as its row says. */
export function roleText(d: Pick<WslDisk, "role" | "owner">): string {
  if (d.role === "data") return t("wsldoctor.roleText.data", "Data disk");
  if (d.role === "session") return t("wsldoctor.roleText.session", "Session disk");
  return d.owner === "distro" ? t("wsldoctor.roleText.distro", "Distro disk") : t("wsldoctor.roleText.system", "System disk");
}

/** "Docker Engine's data disk", "WSL Containers' session disk", for sentences. */
export function diskName(d: Pick<WslDisk, "role" | "owner" | "label">): string {
  // English writes "WSL Containers'" for a name that ends in s.
  const whose = { select: d.label.endsWith("s") ? "endsInS" : "other", name: d.label };
  if (d.role === "data") return t("wsldoctor.diskName.data", { endsInS: "{{name}}' data disk", other: "{{name}}'s data disk" }, whose);
  if (d.role === "system" && d.owner !== "distro") return t("wsldoctor.diskName.system", { endsInS: "{{name}}' system disk", other: "{{name}}'s system disk" }, whose);
  if (d.role === "session" && !d.label.includes("session")) return t("wsldoctor.diskName.session", { endsInS: "{{name}}' session disk", other: "{{name}}'s session disk" }, whose);
  return t("wsldoctor.diskName.disk", { endsInS: "{{name}}' disk", other: "{{name}}'s disk" }, whose);
}

/** Worth compacting: at least 1 GB to free, and over a quarter of the file. */
export function worthCompacting(d: Pick<WslDisk, "reclaimableBytes" | "onDiskBytes">): boolean {
  const r = d.reclaimableBytes ?? 0;
  return r >= GB && r * 4 >= d.onDiskBytes;
}

/** What's used inside and what compacting would free; the row's size column says what it takes on the drive. */
export function diskFacts(d: WslDisk, now = Date.now()): string[] {
  if (d.usedBytes == null) {
    if (d.owner === "dockerDesktop") return [t("wsldoctor.diskFacts.dockerDesktop", "Quayside doesn't look inside Docker Desktop's disks")];
    if (d.running) return [t("wsldoctor.diskFacts.unread", "Couldn't read what's used inside")];
    return [d.owner === "distro" ? t("wsldoctor.diskFacts.startDistro", "Start it to see what's used inside") : t("wsldoctor.diskFacts.startEngine", "Start {{name}} to see what's used inside", { name: d.label })];
  }
  const used = formatBytes(d.usedBytes);
  const r = d.reclaimableBytes ?? 0;
  return [
    d.usedAtMs == null
      ? t("wsldoctor.diskFacts.used", "{{used}} used inside", { used })
      : t("wsldoctor.diskFacts.usedBefore", "{{used}} used inside when last read, {{when}}", { used, when: formatRelative(Math.round(d.usedAtMs / 1000), now) }),
    r >= GB ? t("wsldoctor.diskFacts.toFree", "about {{size}} to free", { size: formatBytes(r) }) : t("wsldoctor.diskFacts.littleToFree", "little to free"),
  ];
}

/** The preview's first line: "Frees about 18 GB. Docker Engine stops while it runs." */
export function planSentence(p: DiskPlan): string {
  const frees =
    p.action === "compact"
      ? p.freesBytes != null && p.freesBytes >= GB
        ? t("wsldoctor.planSentence.freesAbout", "Frees about {{size}}.", { size: formatBytes(p.freesBytes) })
        : t("wsldoctor.planSentence.freesWhatItCan", "Frees what WSL can give back.")
      : t("wsldoctor.planSentence.sparse", "Gives space back on its own from now on.");
  const stopping = { count: p.shutdown.length, distros: listText(p.shutdown.map((s) => s.name)), name: p.stops ?? "" };
  const stops = p.shutsDown
    ? p.stops
      ? p.shutdown.length > 0
        ? t(
            "wsldoctor.planSentence.stopsAndShutdownStops",
            { "=1": "{{name}} stops, and WSL shuts down while it runs, so {{distros}} stops too.", other: "{{name}} stops, and WSL shuts down while it runs, so {{distros}} stop too." },
            stopping,
          )
        : t("wsldoctor.planSentence.stopsAndShutdown", "{{name}} stops, and WSL shuts down while it runs.", stopping)
      : p.shutdown.length > 0
        ? t("wsldoctor.planSentence.shutdownStops", { "=1": "WSL shuts down while it runs, so {{distros}} stops too.", other: "WSL shuts down while it runs, so {{distros}} stop too." }, stopping)
        : t("wsldoctor.planSentence.shutdown", "WSL shuts down while it runs.")
    : p.stops
      ? t("wsldoctor.planSentence.stops", "{{name}} stops while it runs.", stopping)
      : t("wsldoctor.planSentence.nothingStops", "Nothing stops.");
  return `${frees} ${stops}`;
}

/** "a", "a and b", "a, b and c". */
export function listText(names: string[]): string {
  if (names.length <= 1) return names[0] ?? "";
  return t("wsldoctor.listText.and", "{{items}} and {{last}}", { items: names.slice(0, -1).join(", "), last: names[names.length - 1] });
}

/** What Reclaim Now gave back, as its toast says it. */
export function reclaimedText(r: Reclaimed): string {
  if (r.beforeBytes == null || r.afterBytes == null) return t("wsldoctor.reclaimedText.soon", "WSL gives the memory back over the next few seconds.");
  const given = r.beforeBytes - r.afterBytes;
  if (given < 100 * 2 ** 20) return t("wsldoctor.reclaimedText.already", "It held {{held}}, as little as it could already.", { held: memoryText(r.afterBytes) });
  return t("wsldoctor.reclaimedText.gave", "It held {{held}} and holds {{holds}} now.", { held: memoryText(r.beforeBytes), holds: memoryText(r.afterBytes) });
}

/** What `.wslconfig`'s autoMemoryReclaim does, as Settings rows say it. */
export const RECLAIM_WORDS: Record<Reclaim, string> = {
  get disabled() { return t("wsldoctor.reclaimWords.disabled", "Off: WSL keeps its cache until it shuts down"); },
  get gradual() { return t("wsldoctor.reclaimWords.gradual", "Gradually, as the cache goes unused"); },
  get dropCache() { return t("wsldoctor.reclaimWords.dropCache", "All at once, when WSL has been idle a while"); },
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
