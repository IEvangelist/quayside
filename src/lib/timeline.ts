/**
 * The change timeline (Labs flag `change-timeline`, src-tauri/src/timeline): what happened to each
 * app and container, when, and who did it. A timeline is read when its tab shows, a page at a time;
 * the backend's `timeline://changed` event says which timelines to read again, so nothing polls.
 */
import { listen } from "@tauri-apps/api/event";
import { useInfiniteQuery, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  Activity,
  Ban,
  Circle,
  CircleCheck,
  CircleDashed,
  CircleX,
  FileDiff,
  FilePen,
  Hammer,
  Layers,
  LoaderCircle,
  Pause,
  PenLine,
  RefreshCw,
  Repeat,
  SlidersHorizontal,
  Trash,
  TriangleExclamationPoint,
} from "lucide-react";
import { useEffect } from "react";
import type { LampSpec } from "../components/status";
import type { DiffLine } from "./ai";
import { call, type EngineKind } from "./api";
import { t } from "./i18n";
import { bindListener } from "./listen";
import { formatLocale } from "./locale";

export type TimelineKind =
  | "create"
  | "start"
  | "die"
  | "oom"
  | "health"
  | "pause"
  | "unpause"
  | "update"
  | "rename"
  | "destroy"
  | "apply"
  | "recreate"
  | "image"
  | "rebuild"
  | "compose"
  | "edit"
  | "action"
  | "other";

export type TimelineActor =
  | { kind: "you" }
  | { kind: "watch" }
  | { kind: "agent"; name: string }
  | { kind: "assistant" }
  | { kind: "engine" }
  | { kind: "outside" }
  | { kind: "unknown" };

/** A container that moved to another image. `from` and `to` are image IDs or digests Compare opens. */
export interface ImageChange {
  app?: string;
  service?: string;
  container?: string;
  reference: string;
  from: string;
  to: string;
}

export interface ServiceChange {
  service: string;
  container: string;
  change: "created" | "recreated" | "started" | "removed" | "other";
  why?: string;
}

export interface SettingChange {
  setting: string;
  from?: string;
  to?: string;
}

export interface TimelineDetail {
  exitCode?: number;
  health?: string;
  oldName?: string;
  image?: string;
  images?: ImageChange[];
  services?: ServiceChange[];
  scaled?: { service: string; from: number; to: number }[];
  kept?: number;
  settings?: SettingChange[];
  file?: string;
  hash?: { from?: string; to: string };
  diff?: DiffLine[];
  diffCut?: number;
  masked?: boolean;
  files?: string[];
  error?: string;
  tool?: string;
}

export interface TimelineEntry {
  /** Milliseconds since 1970. */
  at: number;
  kind: TimelineKind;
  by: TimelineActor;
  title: string;
  /** An action's id; the engine events it set off carry it as `cause`. */
  id?: string;
  cause?: string;
  app?: string;
  service?: string;
  container?: string;
  containerId?: string;
  outcome?: "ok" | "warn" | "failed" | "other";
  tookMs?: number;
  detail?: TimelineDetail;
}

/** When recording was on: from the flag going on until it went off. */
export interface Period {
  from: number;
  to?: number | null;
}

export interface TimelinePage {
  entries: TimelineEntry[];
  more: boolean;
  bytes: number;
  periods: Period[];
}

export interface TimelineStatus {
  on: boolean;
  bytes: number;
  files: number;
  periods: Period[];
}

export type TimelineSubject = { kind: "app"; name: string } | { kind: "container"; name: string };

export interface LogWindow {
  from: number;
  to: number;
  lines: { at: number | null; text: string; stderr: boolean }[];
  cut: number;
}

export const TIMELINE_EVENT = "timeline://changed";
/** Entries one read brings. Past 200 shown, the list virtualizes. */
export const PAGE = 200;
export const STATUS_KEY = ["timeline", "status"];

export const timelineApi = {
  list: (engine: EngineKind, subject: TimelineSubject, before: number | null, file: string | null) =>
    call<TimelinePage>("timeline_list", { engine, subject, before, limit: PAGE, file }),
  status: () => call<TimelineStatus>("timeline_status"),
  /** Everything, or one app's or container's timeline. */
  clear: (target?: { engine: EngineKind; subject: TimelineSubject }) => call<TimelineStatus>("timeline_clear", { engine: target?.engine ?? null, subject: target?.subject ?? null }),
  logs: (engine: EngineKind, container: string, at: number) => call<LogWindow>("timeline_logs", { engine, container, at }),
};

export const timelineKey = (engine: EngineKind, subject: TimelineSubject) => [engine, "timeline", subject.kind, subject.name];

/** A timeline, newest first, a page at a time. Read again when the backend says it changed. */
export function useTimeline(engine: EngineKind, subject: TimelineSubject, file: string | null, enabled: boolean) {
  const client = useQueryClient();
  const key = timelineKey(engine, subject);
  useEffect(() => {
    if (!enabled) return;
    return bindListener(
      listen<{ engine: EngineKind; subjects: TimelineSubject[] }>(TIMELINE_EVENT, (e) => {
        if (e.payload.engine !== engine || !e.payload.subjects.some((s) => s.kind === subject.kind && s.name === subject.name)) return;
        void client.invalidateQueries({ queryKey: timelineKey(engine, subject) });
      }),
      TIMELINE_EVENT,
    );
  }, [client, engine, subject.kind, subject.name, enabled]); // eslint-disable-line react-hooks/exhaustive-deps
  return useInfiniteQuery({
    queryKey: key,
    queryFn: ({ pageParam }) => timelineApi.list(engine, subject, pageParam, file),
    initialPageParam: null as number | null,
    getNextPageParam: (last) => (last.more && last.entries.length > 0 ? last.entries[last.entries.length - 1].at : undefined),
    enabled,
    staleTime: Infinity,
    refetchOnWindowFocus: false,
    retry: false,
  });
}

/** How much the change timeline keeps, read when something asks (Labs, an empty or off Timeline tab). */
export function useTimelineStatus(enabled = true) {
  return useQuery({ queryKey: STATUS_KEY, queryFn: timelineApi.status, enabled, staleTime: 0, refetchOnWindowFocus: false });
}

// ───────────── Reading entries ─────────────

/** What the row's lamp says: a shape and a word, per the Lamp Rule. */
export function entryLamp(e: TimelineEntry): LampSpec {
  const failed = e.outcome === "failed";
  switch (e.kind) {
    case "create":
      return { tone: "idle", label: t("timeline.entryLamp.created", "Created"), icon: CircleDashed };
    case "start":
    case "unpause":
      return { tone: "ok", label: e.kind === "start" ? t("timeline.entryLamp.started", "Started") : t("timeline.entryLamp.resumed", "Resumed"), icon: Circle, filled: true };
    case "die":
      if (e.outcome === "failed") return { tone: "danger", label: t("timeline.entryLamp.failed", "Failed"), icon: CircleX };
      if (e.outcome === "warn") return { tone: "warn", label: t("timeline.entryLamp.killed", "Killed"), icon: TriangleExclamationPoint };
      return { tone: "idle", label: t("timeline.entryLamp.exited", "Exited"), icon: Circle };
    case "oom":
      return { tone: "danger", label: t("timeline.entryLamp.outOfMemory", "Out of memory"), icon: CircleX };
    case "health":
      if (e.detail?.health === "healthy") return { tone: "ok", label: t("timeline.entryLamp.healthy", "Healthy"), icon: CircleCheck };
      if (e.detail?.health === "unhealthy") return { tone: "danger", label: t("timeline.entryLamp.unhealthy", "Unhealthy"), icon: TriangleExclamationPoint };
      return { tone: "warn", label: t("timeline.entryLamp.checking", "Checking"), icon: LoaderCircle };
    case "pause":
      return { tone: "warn", label: t("timeline.entryLamp.paused", "Paused"), icon: Pause };
    case "update":
      return { tone: "info", label: t("timeline.entryLamp.updated", "Updated"), icon: SlidersHorizontal };
    case "rename":
      return { tone: "idle", label: t("timeline.entryLamp.renamed", "Renamed"), icon: PenLine };
    case "destroy":
      return { tone: "idle", label: t("timeline.entryLamp.removed", "Removed"), icon: Trash };
    case "apply":
      return failed ? { tone: "danger", label: t("timeline.entryLamp.failed", "Failed"), icon: CircleX } : { tone: "info", label: t("timeline.entryLamp.applied", "Applied"), icon: RefreshCw };
    case "recreate":
      return failed ? { tone: "danger", label: t("timeline.entryLamp.failed", "Failed"), icon: CircleX } : { tone: "info", label: t("timeline.entryLamp.recreated", "Recreated"), icon: Repeat };
    case "image":
      return { tone: "info", label: t("timeline.entryLamp.newImage", "New image"), icon: Layers };
    case "rebuild":
      return failed ? { tone: "danger", label: t("timeline.entryLamp.failed", "Failed"), icon: CircleX } : { tone: "info", label: t("timeline.entryLamp.rebuilt", "Rebuilt"), icon: Hammer };
    case "compose":
      return { tone: "info", label: t("timeline.entryLamp.fileChanged", "File changed"), icon: FileDiff };
    case "edit":
      return { tone: "info", label: t("timeline.entryLamp.edited", "Edited"), icon: FilePen };
    case "action":
      return failed ? { tone: "danger", label: t("timeline.entryLamp.failed", "Failed"), icon: Ban } : { tone: "info", label: t("timeline.entryLamp.done", "Done"), icon: Activity };
    default:
      return { tone: "idle", label: t("timeline.entryLamp.recorded", "Recorded"), icon: CircleDashed };
  }
}

/** What kind of change, in words, under the title: "Apply Changes", "Engine event". */
export function kindLabel(e: TimelineEntry): string {
  switch (e.kind) {
    case "apply":
      return t("timeline.kindLabel.apply", "Apply Changes");
    case "recreate":
      return t("timeline.kindLabel.recreate", "Recreate");
    case "image":
      return t("timeline.kindLabel.image", "Image change");
    case "rebuild":
      return t("timeline.kindLabel.rebuild", "Rebuild");
    case "compose":
      return t("timeline.kindLabel.compose", "Compose file");
    case "edit":
      return t("timeline.kindLabel.edit", "File edit");
    case "action":
      return t("timeline.kindLabel.action", "Action");
    case "other":
      return t("timeline.kindLabel.fromNewer", "From a newer Quayside");
    default:
      return t("timeline.kindLabel.engineEvent", "Engine event");
  }
}

/** Who did it, in a word or a name. */
export function actorLabel(by: TimelineActor): string {
  switch (by.kind) {
    case "you":
      return t("timeline.actorLabel.you", "You");
    case "watch":
      return t("timeline.actorLabel.watch", "Watch");
    case "agent":
      return by.name;
    case "assistant":
      return t("timeline.actorLabel.assistant", "Assistant");
    case "engine":
      return t("timeline.actorLabel.engine", "Engine");
    case "outside":
      return t("timeline.actorLabel.outside", "Outside Quayside");
    default:
      return t("timeline.actorLabel.unknown", "Unknown");
  }
}

/** Why it's credited the way it is, for the actor's tooltip. */
export function actorHint(by: TimelineActor, engineName: string): string {
  switch (by.kind) {
    case "you":
      return t("timeline.actorHint.you", "You did this in Quayside.");
    case "watch":
      return t("timeline.actorHint.watch", "Watch did this after you saved a file.");
    case "agent":
      return t("timeline.actorHint.agent", "{{agent}} did this through Quayside's MCP server, after you allowed it.", { agent: by.name });
    case "assistant":
      return t("timeline.actorHint.assistant", "Quayside's AI assistant did this, after you approved it.");
    case "engine":
      return t("timeline.actorHint.engine", "{{engine}} reported this, and nothing in Quayside asked for it: a restart policy, a crash, or a command run elsewhere.", { engine: engineName });
    case "outside":
      return t("timeline.actorHint.outside", "The file changed on disk, and Quayside didn't change it: an editor, git or another tool did.");
    default:
      return t("timeline.actorHint.unknown", "A newer Quayside recorded this.");
  }
}

/** A change someone made: what "Changes" shows. An engine event counts when a person or an agent caused it. */
export function isChange(e: TimelineEntry): boolean {
  if (e.outcome === "failed") return false;
  return ["apply", "recreate", "image", "rebuild", "compose", "edit", "update", "rename", "action"].includes(e.kind) || !["engine", "unknown"].includes(e.by.kind);
}

/** Something that went wrong: what "Problems" shows, and what "What changed before this" explains. */
export function isProblem(e: TimelineEntry): boolean {
  return e.outcome === "failed" || e.outcome === "warn" || e.kind === "oom" || (e.kind === "health" && e.detail?.health === "unhealthy");
}

export type TimelineFilter = "all" | "changes" | "problems";

/** Whether an entry passes the filter and the search text (title, service, container, who, files, error). */
export function matches(e: TimelineEntry, filter: TimelineFilter, query: string): boolean {
  if (filter === "changes" && !isChange(e)) return false;
  if (filter === "problems" && !isProblem(e)) return false;
  const q = query.trim().toLowerCase();
  if (!q) return true;
  const d = e.detail;
  return [e.title, e.service, e.container, actorLabel(e.by), kindLabel(e), d?.file, d?.error, ...(d?.files ?? []), ...(d?.images?.map((i) => i.reference) ?? [])].some((s) =>
    s?.toLowerCase().includes(q),
  );
}

// ───────────── Shaping the list ─────────────

/** An entry, with the engine events it set off folded under it. */
export interface Row {
  kind: "entry";
  key: string;
  entry: TimelineEntry;
  children: TimelineEntry[];
}

/** A crash loop folded into one row: the container died and started again, over and over. */
export interface LoopRow {
  kind: "loop";
  key: string;
  container: string;
  service?: string;
  /** Newest first. */
  entries: TimelineEntry[];
  crashes: number;
  at: number;
  from: number;
}

/** Recording was off between two moments. */
export interface GapRow {
  kind: "gap";
  key: string;
  at: number;
  from: number;
  to: number;
}

export type TimelineRow = Row | LoopRow | GapRow;

/** Consecutive crashes of one container that fold into a loop: this many or more. */
const LOOP_MIN = 3;
/** ...within this long. */
const LOOP_SPAN = 30 * 60_000;

/** A row's key from what its entry says, so it's the same whether or not a filter is on. */
function keyer() {
  const seen = new Map<string, number>();
  return (e: TimelineEntry) => {
    const base = `${e.at}-${e.kind}-${e.container ?? e.app ?? ""}-${e.id ?? ""}-${e.title}`;
    const n = seen.get(base) ?? 0;
    seen.set(base, n + 1);
    return n === 0 ? base : `${base}-${n}`;
  };
}

/**
 * Shapes entries (newest first) into rows: engine events an action set off fold under that action
 * when both are loaded, a container that keeps crashing and restarting folds into one loop row, and
 * stretches when recording was off show as gaps.
 */
export function shape(entries: TimelineEntry[], periods: Period[] = []): TimelineRow[] {
  const parents = new Set(entries.filter((e) => e.id).map((e) => e.id!));
  const children = new Map<string, TimelineEntry[]>();
  const top: TimelineEntry[] = [];
  for (const e of entries) {
    if (e.cause && parents.has(e.cause) && e.id !== e.cause) {
      const list = children.get(e.cause) ?? [];
      list.push(e);
      children.set(e.cause, list);
    } else top.push(e);
  }
  const key = keyer();
  const rows: TimelineRow[] = [];
  let i = 0;
  while (i < top.length) {
    const loop = loopAt(top, i);
    if (loop) {
      rows.push(loop.row);
      i = loop.next;
      continue;
    }
    const e = top[i];
    rows.push({ kind: "entry", key: key(e), entry: e, children: e.id ? (children.get(e.id) ?? []) : [] });
    i++;
  }
  return withGaps(rows, periods);
}

const crash = (e: TimelineEntry) => e.kind === "die" && e.by.kind === "engine" && (e.outcome === "failed" || e.outcome === "warn");
const restart = (e: TimelineEntry) => e.kind === "start" && e.by.kind === "engine";
/** Part of a crash loop: a crash, the engine's restart, or running out of memory just before a crash. */
const looping = (e: TimelineEntry) => crash(e) || restart(e) || (e.kind === "oom" && e.by.kind === "engine");

/** A run of crashes and restarts of one container starting at `i`, newest first, if it's long enough. */
function loopAt(top: TimelineEntry[], i: number): { row: LoopRow; next: number } | null {
  const first = top[i];
  if (!first.container || !looping(first)) return null;
  let j = i;
  while (j < top.length && top[j].container === first.container && looping(top[j]) && first.at - top[j].at <= LOOP_SPAN) j++;
  const run = top.slice(i, j);
  const crashes = run.filter(crash).length;
  if (crashes < LOOP_MIN) return null;
  return {
    row: { kind: "loop", key: `loop-${first.at}-${first.container}`, container: first.container, service: first.service, entries: run, crashes, at: first.at, from: run[run.length - 1].at },
    next: j,
  };
}

const rowAt = (r: TimelineRow) => (r.kind === "entry" ? r.entry.at : r.at);

/** Gaps where recording was off, between the periods, placed among the rows by time. */
function withGaps(rows: TimelineRow[], periods: Period[]): TimelineRow[] {
  const gaps: GapRow[] = [];
  const sorted = [...periods].sort((a, b) => a.from - b.from);
  for (let i = 0; i + 1 < sorted.length; i++) {
    const end = sorted[i].to;
    if (end != null && sorted[i + 1].from > end) gaps.push({ kind: "gap", key: `gap-${end}`, at: end, from: end, to: sorted[i + 1].from });
  }
  if (rows.length === 0 || gaps.length === 0) return rows;
  const oldest = rowAt(rows[rows.length - 1]);
  const placed = gaps.filter((g) => g.to >= oldest);
  return [...rows, ...placed].sort((a, b) => rowAt(b) - rowAt(a));
}

/**
 * The latest change someone made before a problem, within two hours: what probably broke it. An
 * engine event an action set off points at the action.
 */
export function changedBefore(problem: { at: number }, entries: TimelineEntry[]): TimelineEntry | null {
  const found = entries.find((e) => e.at < problem.at && problem.at - e.at <= 2 * 60 * 60_000 && isChange(e) && e.by.kind !== "engine");
  if (!found?.cause) return found ?? null;
  return entries.find((e) => e.id === found.cause) ?? found;
}

// ───────────── Time ─────────────

const DAY = 24 * 60 * 60 * 1000;
const startOfDay = (ms: number) => {
  const d = new Date(ms);
  d.setHours(0, 0, 0, 0);
  return d.getTime();
};

/** A day heading: "Today", "Yesterday", or the date. */
export function dayLabel(at: number, now = Date.now()): string {
  const days = Math.round((startOfDay(now) - startOfDay(at)) / DAY);
  if (days === 0) return t("timeline.dayLabel.today", "Today");
  if (days === 1) return t("timeline.dayLabel.yesterday", "Yesterday");
  const sameYear = new Date(at).getFullYear() === new Date(now).getFullYear();
  return new Date(at).toLocaleDateString(formatLocale(), { weekday: "long", month: "long", day: "numeric", ...(sameYear ? {} : { year: "numeric" }) });
}

/** Rows grouped by the day they happened, newest day first. */
export function byDay(rows: TimelineRow[], now = Date.now()): { day: string; key: number; rows: TimelineRow[] }[] {
  const out: { day: string; key: number; rows: TimelineRow[] }[] = [];
  for (const r of rows) {
    const key = startOfDay(rowAt(r));
    const last = out[out.length - 1];
    if (last?.key === key) last.rows.push(r);
    else out.push({ day: dayLabel(rowAt(r), now), key, rows: [r] });
  }
  return out;
}

export function clock(ms: number): string {
  return new Date(ms).toLocaleTimeString(formatLocale(), { hour: "numeric", minute: "2-digit", second: "2-digit" });
}

/** How long an action took: "840 ms", "3.8 s", "4 min 11 s". */
export function took(ms: number): string {
  if (ms < 1000) return t("timeline.took.milliseconds", "{{ms}} ms", { ms: Math.round(ms) });
  if (ms < 60_000) return t("timeline.took.seconds", "{{seconds}} s", { seconds: new Intl.NumberFormat(formatLocale(), { minimumFractionDigits: 1, maximumFractionDigits: 1 }).format(ms / 1000) });
  const s = Math.round(ms / 1000);
  return s % 60 ? t("timeline.took.minutesSeconds", "{{minutes}} min {{seconds}} s", { minutes: Math.floor(s / 60), seconds: s % 60 }) : t("timeline.took.minutes", "{{minutes}} min", { minutes: s / 60 });
}

/** "4 min after", "2 h after": how long before a problem a change came. */
export function gapLabel(ms: number): string {
  const s = Math.round(ms / 1000);
  if (s < 60) return t("timeline.gapLabel.seconds", "{{seconds}} s", { seconds: s });
  const m = Math.round(s / 60);
  if (m < 60) return t("timeline.gapLabel.minutes", "{{minutes}} min", { minutes: m });
  const h = Math.round(m / 60);
  if (h < 48) return t("timeline.gapLabel.hours", "{{hours}} h", { hours: h });
  return t("timeline.gapLabel.days", { one: "{{count}} day", other: "{{count}} days" }, { count: Math.round(h / 24) });
}

/** An image ID shortened as Quayside shows IDs. */
export function shortDigest(id: string): string {
  return id.replace(/^sha256:/, "").slice(0, 12);
}
