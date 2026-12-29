/**
 * Linux machines and snapshots (`src-tauri/src/machines`, docs/specs/w3-linux-machines.md): WSL
 * distros, Podman machines, Lima instances and Apple's container machines, and snapshots of them.
 * The page reads the list when it opens, every 15 seconds while it shows and after each change
 * (the backend sends `machines://changed`); nothing reads it while the page is closed or hidden.
 */
import { Channel } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Circle, CircleCheck, CircleDashed, CircleSlash, CircleX, LoaderCircle, Moon } from "lucide-react";
import { useEffect, useSyncExternalStore } from "react";
import type { LampSpec } from "../components/status";
import type { Transfer } from "./activity";
import { call, type EngineErrorPayload, type EngineKind, type TerminalEvent } from "./api";
import { formatBytes } from "./format";
import { t } from "./i18n";
import { bindListener } from "./listen";

export type Provider = "wsl" | "podman" | "lima" | "apple";
export type MachineState = "running" | "stopped" | "starting" | "stopping" | "resting" | "waking" | "broken" | "unknown";
export type MachineOwner = "you" | "kubernetes" | "dockerDesktop" | "podman" | "other";
export type MachineAction = "start" | "stop" | "setDefault";

export interface Ability {
  available: boolean;
  reason: string | null;
}

export interface Abilities {
  start: Ability;
  stop: Ability;
  terminal: Ability;
  files: Ability;
  setDefault: Ability;
  duplicate: Ability;
  delete: Ability;
  snapshot: Ability;
  restore: Ability;
}

export interface SnapshotSummary {
  count: number;
  bytes: number;
  lastMs: number | null;
}

export interface Machine {
  /** `wsl/Ubuntu-24.04`. */
  id: string;
  provider: Provider;
  name: string;
  state: MachineState;
  default: boolean;
  /** WSL's version, 1 or 2. */
  version: number | null;
  os: string | null;
  arch: string | null;
  cpus: number | null;
  memoryBytes: number | null;
  /** What its disk takes on the drive now. */
  diskBytes: number | null;
  diskLimitBytes: number | null;
  path: string | null;
  owner: MachineOwner;
  /** The engine Quayside uses that runs in it. */
  engine: EngineKind | null;
  /** Docker inside it reaches Quayside (Settings > WSL distros). */
  docker: boolean;
  user: string | null;
  createdMs: number | null;
  /** The catalog image Quayside made it from. */
  image: string | null;
  snapshots: SnapshotSummary;
  note: string | null;
  can: Abilities;
}

export interface ProviderView {
  provider: Provider;
  label: string;
  available: boolean;
  reason: string | null;
  version: string | null;
  create: Ability;
  snapshots: Ability;
}

export interface MachinesOverview {
  providers: ProviderView[];
  machines: Machine[];
  snapshotsDir: string;
  snapshotsBytes: number;
  /** The user a new WSL distro gets unless you say otherwise. */
  suggestedUser: string;
  tookMs: number;
}

export interface MachineImage {
  id: string;
  family: string;
  title: string;
  summary: string;
  name: string;
  source: string;
  downloadBytes: number | null;
  sha256: string | null;
  cached: boolean;
  available: boolean;
  reason: string | null;
}

export interface CreateRequest {
  provider: Provider;
  image: string;
  name: string;
  user?: string | null;
  location?: string | null;
}

export interface PlanStep {
  id: string;
  title: string;
  detail: string;
}

export interface CreatePlan {
  provider: Provider;
  name: string;
  image: string;
  title: string;
  location: string | null;
  user: string | null;
  downloadBytes: number | null;
  source: string;
  sha256: string | null;
  steps: PlanStep[];
}

export type StepStatus = "pending" | "running" | "pass" | "fail" | "skip";

export interface MachineStep {
  id: string;
  title: string;
  status: StepStatus;
  summary: string;
  elapsedMs: number | null;
}

export interface MachineReport {
  action: "create" | "duplicate" | "snapshot" | "restore";
  provider: Provider;
  machine: string;
  startedMs: number;
  steps: MachineStep[];
  transfer: { bytes: number; total: number | null } | null;
  verdict: { status: StepStatus; summary: string } | null;
}

export type SnapshotReason = "you" | "beforeRestore" | "agent";

export interface MachineSnapshot {
  id: string;
  machine: string;
  provider: Provider;
  name: string;
  takenMs: number;
  file: string | null;
  bytes: number;
  tarBytes: number | null;
  tookMs: number | null;
  note: string | null;
  version: number | null;
  defaultUid: number | null;
  os: string | null;
  docker: boolean;
  reason: SnapshotReason;
  /** The file's SHA-256, taken as it was written, which restoring checks it against; none for a snapshot taken before Quayside kept one. */
  sha256?: string | null;
}

export interface SnapshotList {
  machine: string;
  provider: Provider;
  name: string;
  snapshots: MachineSnapshot[];
  keep: number;
  keepDefault: boolean;
  bytes: number;
  folder: string | null;
  running: boolean;
  canTake: Ability;
  canRestore: Ability;
  canRestoreNew: Ability;
}

export type RestoreMode = { mode: "new"; name: string } | { mode: "inPlace"; keepCurrent: boolean };

export interface MachinesSettings {
  keep: number;
  snapshotsDir: string;
  snapshotsBytes: number;
  snapshots: number;
}

export const MACHINES_EVENT = "machines://changed";
export const MACHINES_KEY = ["machines"];
export const MACHINES_SETTINGS_KEY = ["machines-settings"];
/** How often the page reads the list while it shows. */
export const MACHINES_INTERVAL = 15_000;
/** Snapshots each machine keeps, as Settings and the snapshots list offer them; 0 keeps all. */
export const KEEP_CHOICES = [1, 3, 5, 10, 0] as const;

const reporter = (onReport: (report: MachineReport) => void) => {
  const channel = new Channel<MachineReport>();
  channel.onmessage = onReport;
  return channel;
};

export const machinesApi = {
  list: () => call<MachinesOverview>("machines_list"),
  images: (provider: Provider) => call<MachineImage[]>("machine_images", { provider }),
  plan: (request: CreateRequest) => call<CreatePlan>("machine_create_plan", { request }),
  create: (request: CreateRequest, jobId: string, onReport: (report: MachineReport) => void) =>
    call<MachineReport>("machine_create", { request, jobId, onReport: reporter(onReport) }),
  action: (provider: Provider, name: string, action: MachineAction) => call<Machine>("machine_action", { provider, name, action }),
  terminal: (provider: Provider, name: string, sessionId: string, cols: number, rows: number, onEvent: (event: TerminalEvent) => void) => {
    const channel = new Channel<TerminalEvent>();
    channel.onmessage = onEvent;
    return call<void>("machine_terminal_open", { provider, name, sessionId, cols, rows, onEvent: channel });
  },
  files: (provider: Provider, name: string) => call<string>("machine_files", { provider, name }),
  duplicate: (provider: Provider, name: string, to: string, stop: boolean, jobId: string, onReport: (report: MachineReport) => void) =>
    call<MachineReport>("machine_duplicate", { provider, name, to, stop, jobId, onReport: reporter(onReport) }),
  remove: (provider: Provider, name: string, snapshots: boolean) => call<MachinesOverview>("machine_delete", { provider, name, snapshots }),
  snapshots: (provider: Provider, name: string) => call<SnapshotList>("machine_snapshots", { provider, name }),
  snapshot: (provider: Provider, name: string, note: string | null, stop: boolean, jobId: string, onReport: (report: MachineReport) => void) =>
    call<MachineReport>("machine_snapshot_take", { provider, name, note, stop, jobId, onReport: reporter(onReport) }),
  restore: (provider: Provider, name: string, snapshot: string, mode: RestoreMode, jobId: string, onReport: (report: MachineReport) => void) =>
    call<MachineReport>("machine_snapshot_restore", { provider, name, snapshot, mode, jobId, onReport: reporter(onReport) }),
  removeSnapshot: (provider: Provider, name: string, snapshot: string) => call<SnapshotList>("machine_snapshot_remove", { provider, name, snapshot }),
  keep: (provider: Provider, name: string, keep: number) => call<SnapshotList>("machine_snapshot_keep", { provider, name, keep }),
  settings: () => call<MachinesSettings>("machines_settings"),
  setSettings: (keep: number) => call<MachinesSettings>("machines_settings_set", { keep }),
};

/** Reads again whenever the backend says something changed. */
function useMachinesEvent(keys: readonly (readonly unknown[])[]) {
  const client = useQueryClient();
  useEffect(
    () =>
      bindListener(
        listen(MACHINES_EVENT, () => {
          for (const key of keys) void client.invalidateQueries({ queryKey: key });
        }),
        MACHINES_EVENT,
      ),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [client],
  );
}

/** Every machine, read while the page shows: on open, every 15 s while visible, and on changes. */
export function useMachines(enabled: boolean) {
  useMachinesEvent([MACHINES_KEY]);
  return useQuery({
    queryKey: MACHINES_KEY,
    queryFn: machinesApi.list,
    enabled,
    refetchInterval: MACHINES_INTERVAL,
    refetchIntervalInBackground: false,
    refetchOnWindowFocus: true,
  });
}

export const snapshotsKey = (provider: Provider, name: string) => ["machine-snapshots", provider, name] as const;

export function useMachineSnapshots(machine: Machine | undefined, enabled: boolean) {
  useMachinesEvent(machine ? [snapshotsKey(machine.provider, machine.name)] : []);
  return useQuery({
    queryKey: machine ? snapshotsKey(machine.provider, machine.name) : ["machine-snapshots", "none"],
    queryFn: () => machinesApi.snapshots(machine!.provider, machine!.name),
    enabled: enabled && !!machine && (machine.can.snapshot.available || machine.snapshots.count > 0 || machine.provider === "lima"),
    refetchOnWindowFocus: false,
  });
}

export function useMachinesSettings(enabled: boolean) {
  useMachinesEvent([MACHINES_SETTINGS_KEY]);
  return useQuery({ queryKey: MACHINES_SETTINGS_KEY, queryFn: machinesApi.settings, enabled, refetchOnWindowFocus: false });
}

// ───────────── Words ─────────────

export const providerNoun: Record<Provider, string> = {
  get wsl() { return t("machines.providerNoun.wsl", "WSL distro"); },
  get podman() { return t("machines.providerNoun.podman", "Podman machine"); },
  get lima() { return t("machines.providerNoun.lima", "Lima instance"); },
  get apple() { return t("machines.providerNoun.apple", "Apple container machine"); },
};

/** The route of a machine's page. */
export function machineHref(m: Pick<Machine, "provider" | "name">, tab?: string): string {
  return `/machines/${m.provider}/${encodeURIComponent(m.name)}${tab ? `?tab=${tab}` : ""}`;
}

/** A machine's lamp, by the Lamp Rule: a shape and a word. */
export function machineLamp(state: MachineState): LampSpec {
  switch (state) {
    case "running":
      return { tone: "ok", label: t("machines.machineLamp.running", "Running"), icon: Circle, filled: true };
    case "stopped":
      return { tone: "idle", label: t("machines.machineLamp.stopped", "Stopped"), icon: Circle };
    case "starting":
      return { tone: "warn", label: t("machines.machineLamp.starting", "Starting"), icon: LoaderCircle, spin: true };
    case "stopping":
      return { tone: "warn", label: t("machines.machineLamp.stopping", "Stopping"), icon: LoaderCircle, spin: true };
    case "waking":
      return { tone: "warn", label: t("machines.machineLamp.waking", "Waking"), icon: LoaderCircle, spin: true };
    case "resting":
      return { tone: "info", label: t("machines.machineLamp.resting", "Resting"), icon: Moon };
    case "broken":
      return { tone: "danger", label: t("machines.machineLamp.broken", "Broken"), icon: CircleX };
    default:
      return { tone: "idle", label: t("machines.machineLamp.unknown", "Unknown"), icon: CircleDashed };
  }
}

export const stepLamp = (status: StepStatus): LampSpec => {
  switch (status) {
    case "pass":
      return { tone: "ok", label: t("machines.stepLamp.done", "Done"), icon: CircleCheck };
    case "fail":
      return { tone: "danger", label: t("machines.stepLamp.failed", "Failed"), icon: CircleX };
    case "running":
      return { tone: "info", label: t("machines.stepLamp.running", "Running"), icon: LoaderCircle, spin: true };
    case "skip":
      return { tone: "idle", label: t("machines.stepLamp.skipped", "Skipped"), icon: CircleSlash };
    default:
      return { tone: "idle", label: t("machines.stepLamp.waiting", "Waiting"), icon: CircleDashed };
  }
};

/** Who a machine belongs to, when it isn't yours. */
export function ownerText(m: Machine): string | null {
  switch (m.owner) {
    case "kubernetes":
      return t("machines.ownerText.kubernetes", "Quayside's Kubernetes cluster");
    // i18n-ignore-start: product names, alone
    case "dockerDesktop":
      return "Docker Desktop";
    case "podman":
      return "Podman";
    // i18n-ignore-end
    case "other":
      return t("machines.ownerText.anotherProgram", "Another program");
    default:
      return null;
  }
}

/** One line of facts under a machine's name: "Ubuntu 24.04 LTS · 4.2 GB on the drive". WSL 2 goes without saying. */
export function factsLine(m: Machine): string {
  const parts: string[] = [];
  if (m.os) parts.push(m.os);
  if (m.provider === "wsl" && m.version === 1) parts.push("WSL 1");
  if (m.cpus) parts.push(t("machines.factsLine.cpus", { one: "{{count}} CPU", other: "{{count}} CPUs" }, { count: m.cpus }));
  if (m.memoryBytes) parts.push(t("machines.factsLine.memory", "{{size}} memory", { size: formatBytes(m.memoryBytes) }));
  if (m.diskBytes != null) parts.push(t("machines.factsLine.disk", "{{size}} on the drive", { size: formatBytes(m.diskBytes) }));
  return parts.join(" · ");
}

/** "3 snapshots, 2.4 GB". */
export function snapshotsText(s: SnapshotSummary): string {
  if (s.count === 0) return t("machines.snapshotsText.none", "No snapshots");
  return s.bytes > 0
    ? t("machines.snapshotsText.countSize", { one: "{{count}} snapshot, {{size}}", other: "{{count}} snapshots, {{size}}" }, { count: s.count, size: formatBytes(s.bytes) })
    : t("machines.snapshotsText.count", { one: "{{count}} snapshot", other: "{{count}} snapshots" }, { count: s.count });
}

export function keepLabel(keep: number): string {
  return keep === 0 ? t("machines.keepLabel.all", "All") : String(keep);
}

/** A suggested name that no machine of `provider` has: `ubuntu`, then `ubuntu-2`, and on. */
export function freeName(base: string, taken: string[]): string {
  const lower = new Set(taken.map((t) => t.toLowerCase()));
  if (!lower.has(base.toLowerCase())) return base;
  for (let n = 2; ; n += 1) if (!lower.has(`${base}-${n}`.toLowerCase())) return `${base}-${n}`;
}

/** A machine name every provider takes, as the backend checks it; null when it's fine. */
export function nameProblem(name: string, taken: string[]): string | null {
  const n = name.trim();
  if (!n) return t("machines.nameProblem.empty", "Give the machine a name.");
  if (n.length > 63 || !/^[A-Za-z0-9][A-Za-z0-9._-]*$/.test(n) || n.endsWith(".")) return t("machines.nameProblem.invalid", "Use letters, digits, dots, dashes and underscores, starting with a letter or digit, up to 63 characters.");
  if (taken.some((other) => other.toLowerCase() === n.toLowerCase())) return t("machines.nameProblem.taken", "There's already a machine called {{name}}.", { name: n });
  return null;
}

/** A Linux user name as the backend checks it; null when it's fine. */
export function userProblem(user: string): string | null {
  const u = user.trim();
  if (!u) return null;
  if (u === "root") return t("machines.userProblem.root", "Every distro has {{user}} already. Pick another name, or leave it empty to start as {{user}}.", { user: "root" });
  if (u.length > 32 || !/^[a-z_][a-z0-9_-]*$/.test(u)) return t("machines.userProblem.invalid", "Use lowercase letters, digits, dashes and underscores, starting with a letter.");
  return null;
}

/** What a finished report says in a toast. */
export function reportTitle(report: MachineReport): string {
  return report.verdict?.summary ?? t("machines.reportTitle.done", "{{machine}} is done", { machine: report.machine });
}

/** The snapshot id's time, for lists: ids are `YYYYMMDD-HHMMSS` in UTC. */
export function snapshotTime(s: Pick<MachineSnapshot, "takenMs" | "id">): Date | null {
  if (s.takenMs > 0) return new Date(s.takenMs);
  const m = /^(\d{4})(\d{2})(\d{2})-(\d{2})(\d{2})(\d{2})/.exec(s.id);
  return m ? new Date(Date.UTC(+m[1], +m[2] - 1, +m[3], +m[4], +m[5], +m[6])) : null;
}

/** "Before a restore", "By an agent": why a snapshot exists, when you didn't take it yourself. */
export function reasonText(reason: SnapshotReason): string | null {
  return reason === "beforeRestore" ? t("machines.reasonText.beforeRestore", "Before a restore") : reason === "agent" ? t("machines.reasonText.agent", "By an agent") : null;
}

/** How many more snapshots fit before the oldest goes, or null when it keeps them all. */
export function slotsLeft(list: Pick<SnapshotList, "keep" | "snapshots">): number | null {
  if (list.keep === 0) return null;
  return Math.max(0, list.keep - list.snapshots.length);
}

// ───────────── Runs ─────────────

/**
 * A create, copy, snapshot or restore in progress, or just finished. Each runs as a job in Activity
 * (with its bytes and Cancel there) and reports a step timeline here, so the dialog that started it
 * can close and the machine's row and page keep showing how far it got.
 */
export interface MachineRun {
  /** `snapshot:wsl/Ubuntu-24.04`: one run of each kind per machine at a time. */
  key: string;
  kind: MachineReport["action"];
  /** The machine it works on, or makes. */
  provider: Provider;
  name: string;
  /** Activity's job, once it starts, which Cancel stops. */
  jobId: string | null;
  report: MachineReport | null;
  running: boolean;
  /** Why it stopped, when it failed or was cancelled before reporting. */
  error: EngineErrorPayload | null;
  /** Bytes a second while it moves a file, smoothed. */
  rate: number | null;
  /** Someone is looking at it, so finishing needs no toast. */
  watched: boolean;
}

export const runKey = (kind: MachineReport["action"], provider: Provider, name: string) => `${kind}:${provider}/${name}`;

const runs = new Map<string, MachineRun>();
let runList: MachineRun[] = [];
const runListeners = new Set<() => void>();

function publish() {
  runList = [...runs.values()];
  for (const l of runListeners) l();
}

function patchRun(key: string, change: Partial<MachineRun> | ((run: MachineRun) => Partial<MachineRun>)) {
  const run = runs.get(key);
  if (!run) return;
  runs.set(key, { ...run, ...(typeof change === "function" ? change(run) : change) });
  publish();
}

const subscribeRuns = (l: () => void) => {
  runListeners.add(l);
  return () => void runListeners.delete(l);
};

/** Every run this window started and hasn't dismissed. */
export const currentRuns = (): MachineRun[] => runList;

export function useMachineRuns(): MachineRun[] {
  return useSyncExternalStore(subscribeRuns, currentRuns);
}

export function useMachineRun(key: string | null): MachineRun | null {
  const all = useMachineRuns();
  return key ? (all.find((r) => r.key === key) ?? null) : null;
}

/** The run working on a machine now, for its row and page. */
export function runOn(all: MachineRun[], m: Pick<Machine, "provider" | "name">): MachineRun | undefined {
  return all.find((r) => r.running && r.provider === m.provider && r.name.toLowerCase() === m.name.toLowerCase());
}

export function watchRun(key: string, watched: boolean) {
  patchRun(key, { watched });
}

/** Forgets a finished run, once its verdict was seen. */
export function dismissRun(key: string) {
  const run = runs.get(key);
  if (run && !run.running) {
    runs.delete(key);
    publish();
  }
}

type RunTask = (
  engine: EngineKind,
  title: string,
  start: (jobId: string, onOutput: (line: string) => void, onTransfer: (transfer: Transfer) => void) => Promise<unknown>,
  done: { title: string; quiet?: () => boolean; quietFailure?: () => boolean; invalidate?: string[]; after?: () => void },
) => void;

/** One step's line for Activity's output, once it's done. */
export const stepLine = (s: MachineStep) => `${s.title}: ${s.summary || stepLamp(s.status).label}`;

/** Bytes a second from two samples, eased toward the newest so the figure doesn't jump. */
export function nextRate(previous: number | null, bytes: number, lastBytes: number, ms: number): number | null {
  if (ms <= 0 || bytes < lastBytes) return previous;
  const now = ((bytes - lastBytes) * 1000) / ms;
  return previous == null ? now : previous * 0.7 + now * 0.3;
}

/** "9.6 MB/s · about 4 s left". */
export function rateText(transfer: { bytes: number; total: number | null } | null, rate: number | null): string | null {
  if (!transfer || rate == null || rate <= 0) return null;
  const speed = t("machines.rateText.speed", "{{size}}/s", { size: formatBytes(rate) });
  if (!transfer.total || transfer.total <= transfer.bytes) return speed;
  const seconds = Math.ceil((transfer.total - transfer.bytes) / rate);
  return seconds < 60
    ? t("machines.rateText.secondsLeft", "{{speed}} · about {{seconds}} s left", { speed, seconds })
    : t("machines.rateText.minutesLeft", "{{speed}} · about {{minutes}} min left", { speed, minutes: Math.ceil(seconds / 60) });
}

/**
 * Starts a run as an Activity job. `work` gets Activity's job id, so Cancel there stops it, and a
 * callback for each report. The run stays listed after it ends until `dismissRun`.
 */
export function startRun(
  runTask: RunTask,
  options: {
    kind: MachineReport["action"];
    provider: Provider;
    name: string;
    engine: EngineKind;
    title: string;
    done: string;
    work: (jobId: string, onReport: (report: MachineReport) => void) => Promise<MachineReport>;
    after?: () => void;
  },
): string {
  const key = runKey(options.kind, options.provider, options.name);
  runs.set(key, { key, kind: options.kind, provider: options.provider, name: options.name, jobId: null, report: null, running: true, error: null, rate: null, watched: true });
  publish();
  const watched = () => runs.get(key)?.watched ?? false;
  runTask(
    options.engine,
    options.title,
    async (jobId, onOutput, onTransfer) => {
      patchRun(key, { jobId });
      const said = new Set<string>();
      let last = { bytes: 0, at: performance.now() };
      const onReport = (report: MachineReport) => {
        for (const s of report.steps) {
          if ((s.status === "pass" || s.status === "fail") && !said.has(s.id)) {
            said.add(s.id);
            onOutput(stepLine(s));
          }
        }
        if (report.transfer) onTransfer(report.transfer);
        const at = performance.now();
        patchRun(key, (run) => {
          const rate = report.transfer ? nextRate(run.rate, report.transfer.bytes, last.bytes, at - last.at) : null;
          return { report, rate };
        });
        last = { bytes: report.transfer?.bytes ?? 0, at };
      };
      try {
        const report = await options.work(jobId, onReport);
        patchRun(key, { report, running: false, rate: null });
        return report;
      } catch (e) {
        patchRun(key, { running: false, rate: null, error: e as EngineErrorPayload });
        throw e;
      }
    },
    { title: options.done, quiet: watched, quietFailure: watched, invalidate: [], after: options.after },
  );
  return key;
}
