import { Channel } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Ban, CalendarClock, CircleCheck, CircleX, TriangleExclamationPoint } from "lucide-react";
import { useEffect } from "react";
import type { LampSpec } from "../components/status";
import { call, type EngineKind } from "./api";
import { useActivity } from "./activity";
import { formatBytes } from "./format";
import { t } from "./i18n";
import { bindListener } from "./listen";

/**
 * Save points and backups of volumes (`src-tauri/src/savepoints`, docs/specs/w2-volume-backups.md).
 * A save point is a copy of a volume in a hidden volume on the same engine; Quayside takes one on
 * its own before Apply Changes, an image update or an agent recreates something that mounts a
 * volume. A backup leaves the engine: to a folder, or to a registry as an OCI artifact.
 */

export type Hold = "running" | "paused" | "stopped";

export type Trigger =
  | { kind: "manual" }
  | { kind: "applyChanges"; app: string }
  | { kind: "imageUpdate"; image: string }
  | { kind: "agent"; app: string; client: string }
  | { kind: "restore"; from: string }
  | { kind: "import"; from: string }
  | { kind: "found" };

export interface SavePoint {
  /** The hidden volume holding the copy, `quayside-sp-<volume>-<time>`. */
  id: string;
  engine: EngineKind;
  volume: string;
  createdMs: number;
  sizeBytes: number | null;
  trigger: Trigger;
  /** Save points taken together: an app's volumes, or one Apply Changes. */
  group?: string;
  app?: string;
  hold: Hold;
  /** Containers stopped or paused while it was copied. */
  held: string[];
  labels: Record<string, string>;
  /** Files whose extended attributes the copy didn't keep. */
  xattrFiles: number;
  tookMs: number;
  restoredMs?: number;
  note?: string;
}

export interface SavePointSettings {
  automatic: boolean;
  /** Automatic save points kept per volume. */
  keep: number;
  maxTotalBytes: number;
  /** Automatic save points skip volumes larger than this. */
  maxVolumeBytes: number;
}

export interface SavePointsView {
  savePoints: SavePoint[];
  /** Every save point on the engine together. */
  usedBytes: number;
  count: number;
  settings: SavePointSettings;
}

export type RestoreTarget = { kind: "one"; id: string } | { kind: "group"; group: string };

export interface RestorePlan {
  savePoints: SavePoint[];
  /** Volumes that are gone, which the restore makes again. */
  missing: string[];
  /** Running containers that stop while their data is replaced. */
  stops: string[];
}

export interface Restored {
  volumes: string[];
  kept: SavePoint[];
  restarted: string[];
}

export interface Skip {
  volume: string;
  reason: string;
}

export interface Taken {
  taken: SavePoint[];
  skipped: Skip[];
}

/** What `savepoint://taken` says: save points Quayside took (or couldn't) on its own. */
export interface TakenEvent extends Taken {
  engine: EngineKind;
  trigger: Trigger;
  group: string | null;
}

export type Every = "hour" | "day" | "week";
export type RunStatus = "done" | "failed" | "skipped";

export interface ScheduleRun {
  atMs: number;
  status: RunStatus;
  message: string;
  file?: string;
  bytes?: number;
}

export interface Schedule {
  id: string;
  engine: EngineKind;
  volume: string;
  folder: string;
  every: Every;
  keep: number;
  /** The passphrase's id in the credential store, when backups are encrypted. */
  key?: string;
  stop: boolean;
  enabled: boolean;
  createdMs: number;
  nextMs: number;
  last?: ScheduleRun;
}

export interface ScheduleDraft {
  id?: string;
  engine: EngineKind;
  volume: string;
  folder: string;
  every: Every;
  keep: number;
  encrypt: boolean;
  passphrase?: string;
  key?: string;
  stop: boolean;
  enabled: boolean;
}

export type Destination = { kind: "folder"; file: string } | { kind: "registry"; reference: string; digest: string };

export interface Backup {
  id: string;
  engine: EngineKind;
  volume: string;
  createdMs: number;
  destination: Destination;
  bytes: number;
  tarBytes: number;
  encrypted: boolean;
  schedule?: string;
  tookMs: number;
}

export interface BackupKey {
  id: string;
  volume: string;
  createdMs: number;
}

/** How a backup or import is going. */
export interface Transfer {
  step: string;
  doneBytes: number;
  totalBytes: number | null;
}

export type BackupTo = { kind: "folder"; folder: string } | { kind: "registry"; reference: string };

export interface Encrypt {
  /** A passphrase the credential store keeps. */
  key?: string;
  passphrase?: string;
  remember: boolean;
}

export type BackupFrom = { kind: "file"; path: string } | { kind: "registry"; reference: string };
export type ImportInto = { kind: "new"; name: string } | { kind: "replace"; volume: string; keep: boolean };

export interface BackupManifest {
  format: string;
  version: number;
  volume: string;
  engine: EngineKind;
  createdMs: number;
  created: string;
  labels: Record<string, string>;
  archive: string;
  mediaType: string;
  bytes: number;
  sha256: string;
  tarBytes: number;
  encrypted: boolean;
  key?: string;
  schedule?: string;
  quayside: string;
}

export type Inspected =
  | {
      kind: "file";
      archive: string;
      manifest: BackupManifest | null;
      volume: string | null;
      bytes: number;
      encrypted: boolean;
      keyKnown: boolean;
      /** `tar` (from Export), `zstd` or `age`. */
      format: "tar" | "zstd" | "age";
    }
  | {
      kind: "registry";
      reference: string;
      digest: string;
      volume: string | null;
      created: string | null;
      bytes: number;
      tarBytes: number | null;
      encrypted: boolean;
      keyKnown: boolean;
    };

export interface Imported {
  volume: string;
  tarBytes: number;
  verified: boolean;
  kept: SavePoint | null;
}

function channel<T>(on: (message: T) => void) {
  const c = new Channel<T>();
  c.onmessage = on;
  return c;
}

export const savePoints = {
  list: (engine: EngineKind, volume?: string) => call<SavePointsView>("savepoints_list", { engine, volume: volume ?? null }),
  take: (engine: EngineKind, volume: string, hold: Hold, note: string | null, jobId: string, onOutput: (line: string) => void) =>
    call<SavePoint>("savepoint_take", { engine, volume, hold, note, jobId, onOutput: channel(onOutput) }),
  takeApp: (engine: EngineKind, app: string, hold: Hold, jobId: string, onOutput: (line: string) => void) =>
    call<Taken>("savepoint_take_app", { engine, app, hold, jobId, onOutput: channel(onOutput) }),
  restorePlan: (engine: EngineKind, target: RestoreTarget) => call<RestorePlan>("savepoint_restore_plan", { engine, target }),
  restore: (engine: EngineKind, target: RestoreTarget, keep: boolean, jobId: string, onOutput: (line: string) => void) =>
    call<Restored>("savepoint_restore", { engine, target, keep, jobId, onOutput: channel(onOutput) }),
  remove: (engine: EngineKind, ids: string[]) => call<void>("savepoint_delete", { engine, ids }),
  settings: () => call<SavePointSettings>("savepoint_settings"),
  saveSettings: (settings: SavePointSettings) => call<SavePointSettings>("savepoint_settings_save", { settings }),
  backup: (engine: EngineKind, volume: string, to: BackupTo, encrypt: Encrypt | null, stop: boolean, jobId: string, onProgress: (p: Transfer) => void) =>
    call<Backup>("backup_run", { engine, volume, to, encrypt, stop, jobId, onProgress: channel(onProgress) }),
  probe: (reference: string, volume: string) => call<string>("backup_probe", { reference, volume }),
  inspect: (from: BackupFrom) => call<Inspected>("backup_inspect", { from }),
  importBackup: (engine: EngineKind, from: BackupFrom, into: ImportInto, passphrase: string | null, jobId: string, onProgress: (p: Transfer) => void) =>
    call<Imported>("backup_import", { engine, from, into, passphrase, jobId, onProgress: channel(onProgress) }),
  history: (engine: EngineKind, volume?: string) => call<Backup[]>("backups_list", { engine, volume: volume ?? null }),
  schedules: () => call<Schedule[]>("backup_schedules"),
  saveSchedule: (draft: ScheduleDraft) => call<Schedule>("backup_schedule_save", { draft }),
  removeSchedule: (id: string) => call<void>("backup_schedule_remove", { id }),
  runSchedule: (id: string) => call<ScheduleRun>("backup_schedule_run", { id }),
  keys: () => call<BackupKey[]>("backup_keys"),
  forgetKey: (id: string) => call<void>("backup_key_forget", { id }),
};

// ───────────── Words ─────────────

/** Why a save point exists, as its row says it; `mid` gives the form for the middle of a sentence, such as "before updating nginx". */
export function triggerText(trigger: Trigger, mid = false): string {
  if (mid) {
    return t(
      "savepoints.trigger.mid",
      {
        applyChanges: "before Apply Changes to {{app}}",
        imageUpdate: "before updating {{image}}",
        agent: "before {{client}} changed {{app}}",
        restore: "what was there before a restore",
        import: "what was there before an import",
        found: "found on the engine",
        other: "taken by you",
      },
      { ...trigger, select: trigger.kind },
    );
  }
  switch (trigger.kind) {
    case "manual":
      return t("savepoints.trigger.manual", "Taken by you");
    case "applyChanges":
      return t("savepoints.trigger.applyChanges", "Before Apply Changes to {{app}}", { app: trigger.app });
    case "imageUpdate":
      return t("savepoints.trigger.imageUpdate", "Before updating {{image}}", { image: trigger.image });
    case "agent":
      return t("savepoints.trigger.agent", "Before {{client}} changed {{app}}", { client: trigger.client, app: trigger.app });
    case "restore":
      return t("savepoints.trigger.restore", "What was there before a restore");
    case "import":
      return t("savepoints.trigger.import", "What was there before an import");
    case "found":
      return t("savepoints.trigger.found", "Found on the engine");
  }
}

/** Taken by Quayside on its own, so Settings' limits apply to it. */
export const isAutomatic = (t: Trigger) => t.kind !== "manual" && t.kind !== "found";

export const holdText: Record<Hold, string> = {
  get running() { return t("savepoints.hold.running", "Copied while running"); },
  get paused() { return t("savepoints.hold.paused", "Paused while copied"); },
  get stopped() { return t("savepoints.hold.stopped", "Stopped while copied"); },
};

export const everyText: Record<Every, string> = {
  get hour() { return t("savepoints.every.hour", "Every hour"); },
  get day() { return t("savepoints.every.day", "Every day"); },
  get week() { return t("savepoints.every.week", "Every week"); },
};

/** A schedule's lamp: off, waiting for its first run, or how its last run went. */
export function runLamp(s: Schedule): LampSpec {
  if (!s.enabled) return { tone: "idle", label: t("savepoints.run.off", "Off"), icon: Ban };
  if (!s.last) return { tone: "info", label: t("savepoints.run.waiting", "Waiting for its first run"), icon: CalendarClock };
  if (s.last.status === "done") return { tone: "ok", label: t("savepoints.run.backedUp", "Backed up"), icon: CircleCheck };
  if (s.last.status === "skipped") return { tone: "warn", label: t("savepoints.run.skipped", "Skipped"), icon: TriangleExclamationPoint };
  return { tone: "danger", label: t("savepoints.run.failed", "Failed"), icon: CircleX };
}

/** One line for a transfer: "Reading shop_pgdata · 34.2 of 61.3 MB". */
export function transferText(p: Transfer): string {
  if (!p.doneBytes) return p.step;
  return p.totalBytes
    ? t("savepoints.transfer.ofTotal", "{{step}} · {{done}} of {{total}}", { step: p.step, done: formatBytes(Math.min(p.doneBytes, p.totalBytes)), total: formatBytes(p.totalBytes) })
    : `${p.step} · ${formatBytes(p.doneBytes)}`;
}

/** Where a backup went, short: the file's name or the reference. */
export function destinationText(d: Destination): string {
  return d.kind === "folder" ? (d.file.split(/[\\/]/).pop() ?? d.file) : d.reference;
}

/** The toast for save points Quayside took on its own. */
export function takenToast(e: TakenEvent): { tone: "ok" | "warn"; title: string; description?: string; href?: string } | null {
  const skipped = e.skipped.map((s) => s.reason).join(" ");
  if (e.taken.length === 0 && e.skipped.length === 0) return null;
  if (e.taken.length === 0) {
    return {
      tone: "warn",
      title: t("savepoints.taken.skipped", { one: "Save point skipped", other: "Save points skipped" }, { count: e.skipped.length }),
      description: skipped,
      href: "/settings?section=save-points",
    };
  }
  const names = e.taken.map((p) => p.volume);
  const volumes =
    names.length === 1
      ? names[0]
      : names.length === 2
        ? t("savepoints.taken.pair", "{{first}} and {{second}}", { first: names[0], second: names[1] })
        : t("savepoints.taken.volumes", "{{count}} volumes", { count: names.length });
  const restore = e.taken.length > 1 && e.group ? `restore=${encodeURIComponent(e.group)}&group=1` : `restore=${encodeURIComponent(e.taken[0].id)}`;
  // Quayside takes save points on its own before these three; any other trigger reads as its row does.
  const description = t(
    "savepoints.taken.description",
    {
      applyChanges: "Of {{volumes}}, before Apply Changes to {{app}}.",
      imageUpdate: "Of {{volumes}}, before updating {{image}}.",
      agent: "Of {{volumes}}, before {{client}} changed {{app}}.",
      other: "Of {{volumes}}, {{why}}.",
    },
    { ...e.trigger, select: e.trigger.kind, volumes, why: triggerText(e.trigger, true) },
  );
  return {
    tone: "ok",
    title: t("savepoints.taken.title", { one: "Save point taken", other: "Save points taken" }, { count: e.taken.length }),
    description: `${description}${skipped ? ` ${skipped}` : ""}`,
    href: `/volumes/${encodeURIComponent(e.taken[0].volume)}?tab=savepoints&${restore}`,
  };
}

// ───────────── Queries ─────────────

export function useSavePoints(engine: EngineKind | undefined, volume?: string) {
  return useQuery({
    queryKey: [engine, "savepoints", volume ?? "*"],
    queryFn: () => savePoints.list(engine!, volume),
    enabled: !!engine,
    staleTime: 10_000,
  });
}

export function useBackups(engine: EngineKind | undefined, volume?: string) {
  return useQuery({ queryKey: [engine, "backups", volume ?? "*"], queryFn: () => savePoints.history(engine!, volume), enabled: !!engine, staleTime: 10_000 });
}

export function useSchedules() {
  return useQuery({ queryKey: ["backup-schedules"], queryFn: savePoints.schedules, staleTime: 10_000 });
}

export function useBackupKeys() {
  return useQuery({ queryKey: ["backup-keys"], queryFn: savePoints.keys, staleTime: 60_000 });
}

export function useSavePointSettings() {
  return useQuery({ queryKey: ["savepoint-settings"], queryFn: savePoints.settings, staleTime: 60_000 });
}

/**
 * Keeps lists fresh when the backend changes save points or backups, and says so when Quayside
 * took save points on its own, with Restore. Mounted once, in the workspace.
 */
export function useSavePointBridge() {
  const queryClient = useQueryClient();
  const { notify } = useActivity();
  useEffect(() => {
    const offs = [
      bindListener(
        listen<{ engine: EngineKind }>("savepoint://changed", ({ payload }) => {
          void queryClient.invalidateQueries({ queryKey: [payload.engine, "savepoints"] });
          void queryClient.invalidateQueries({ queryKey: [payload.engine, "backups"] });
          void queryClient.invalidateQueries({ queryKey: ["backup-schedules"] });
        }),
        "savepoint://changed",
      ),
      bindListener(
        listen<TakenEvent>("savepoint://taken", ({ payload }) => {
          void queryClient.invalidateQueries({ queryKey: [payload.engine, "savepoints"] });
          const toast = takenToast(payload);
          if (!toast) return;
          notify(
            {
              tone: toast.tone,
              title: toast.title,
              description: toast.description,
              action: toast.href ? { label: toast.tone === "ok" ? t("savepoints.taken.restore", "Restore…") : t("savepoints.taken.settings", "Settings"), href: toast.href } : undefined,
            },
            "info",
          );
        }),
        "savepoint://taken",
      ),
    ];
    return () => offs.forEach((off) => off());
  }, [notify, queryClient]);
}
