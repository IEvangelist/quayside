/**
 * Every engine at once (docs/specs/w3-engine-overview.md, src-tauri/src/overview): the Engines
 * page's glance at each running engine, on this computer or another one, and finding containers
 * and images on all of them.
 *
 * Each running engine is glanced at once every `GLANCE_INTERVAL` while the page shows, and never
 * while the window is hidden or another page shows. A glance never starts an engine: a stopped or
 * resting one isn't asked, and the search says which engines it didn't search and why. CPU and
 * memory trends come from the same glances, kept for as long as the page stays open.
 */
import { useQueries } from "@tanstack/react-query";
import { useCallback, useEffect, useMemo, useState } from "react";
import { call, type ActiveEngine, type ContainerState, type EngineErrorPayload, type EngineInfo, type EngineKind, type Health } from "./api";
import type { RemoteView } from "./remoteEngines";
import { isOpenHere, type Forward } from "./remotePorts";

/** How often a running engine is glanced at while the Engines page shows. */
export const GLANCE_INTERVAL = 10_000;
/** How long one engine's image list serves searches before a search reads it again. */
export const IMAGES_STALE = 60_000;
/** Readings each engine's trend keeps: an hour of glances. */
export const TREND_KEEP = 360;
/** Rows of apps and containers a tile shows before "and N more". */
export const TILE_ROWS = 5;

export type Reach = "answered" | "stopped" | "resting";
export type Happened = "created" | "started" | "stopped" | "paused" | "restarting" | "removed";

/** A container as a glance carries it. */
export interface GlanceItem {
  id: string;
  name: string;
  image: string;
  state: ContainerState;
  health: Health | null;
  /** Its Compose app. */
  app: string | null;
  status: string;
}

/** The latest change Quayside knows of on an engine. */
export interface Change {
  name: string;
  what: Happened;
  atMs: number;
  /** Read from the container's status text, so as exact as the engine rounds. */
  about: boolean;
  exitCode: number | null;
  /** Other changes the same glance saw. */
  more: number;
}

export interface Disk {
  bytes: number;
  /** `drive`: the engine's data on this computer's drive; `engine`: what the engine counts. */
  source: "drive" | "engine";
  detail: string | null;
  atMs: number;
}

/** One engine at a glance (`overview::Glance`). */
export interface Glance {
  reach: Reach;
  why: string | null;
  atMs: number;
  tookMs: number;
  containers: GlanceItem[];
  running: number;
  total: number;
  /** What its running containers use, added up as `stats` reads them: 100 is one CPU. */
  cpuPercent: number | null;
  memoryBytes: number | null;
  disk: Disk | null;
  measuring: boolean;
  last: Change | null;
  problem: string | null;
}

/** A tagged image, for finding one on every engine. */
export interface Tagged {
  reference: string;
  id: string;
  sizeBytes: number | null;
}

/** An engine the page shows: one on this computer, by kind, or a remote engine, by id. */
export type Target = { kind: "here"; engine: EngineKind } | { kind: "remote"; engine: EngineKind; id: string };

/** The engine's key, as Move names engines: `docker`, or `remote:<id>`. */
export const targetKey = (t: Target): string => (t.kind === "here" ? t.engine : `remote:${t.id}`);

const args = (t: Target) => (t.kind === "here" ? { engine: t.engine } : { remote: t.id });

export const overviewApi = {
  glance: (t: Target) => call<Glance>("overview_glance", args(t)),
  images: (t: Target) => call<Tagged[]>("overview_images", args(t)),
};

// ───────────── The engines ─────────────

/** One engine as the page lays it out. */
export interface EngineRow {
  key: string;
  target: Target;
  /** Its name: the kind's for this computer's engines, its own for a remote one. */
  name: string;
  info: EngineInfo;
  remote: RemoteView | null;
  inUse: boolean;
  /** Resource saver rests it: it's the engine in use, stopped until something needs it. */
  resting: boolean;
  /** Glanced at: ready, and not resting. */
  running: boolean;
}

/**
 * Every engine, in a steady order: this computer's as detection lists them, then remote engines
 * as they were added. A remote engine counts as running once its last check found it ready, or
 * while it's in use.
 */
export function engineRows(engines: EngineInfo[], remotes: RemoteView[], active: ActiveEngine | null, resting: EngineKind | null): EngineRow[] {
  const here = engines.map((info): EngineRow => {
    const inUse = !!active && !active.remote && active.kind === info.kind;
    const restingNow = inUse && resting === info.kind;
    return {
      key: info.kind,
      target: { kind: "here", engine: info.kind },
      name: info.displayName,
      info,
      remote: null,
      inUse,
      resting: restingNow,
      running: info.state.kind === "ready" && !restingNow,
    };
  });
  const far = remotes.map((view): EngineRow => {
    const inUse = active?.remote?.id === view.id;
    return {
      key: `remote:${view.id}`,
      target: { kind: "remote", engine: view.kind, id: view.id },
      name: view.name,
      info: view.info,
      remote: view,
      inUse,
      resting: false,
      running: inUse || view.info.state.kind === "ready",
    };
  });
  return [...here, ...far];
}

// ───────────── Glances ─────────────

export interface GlanceState {
  data: Glance | undefined;
  error: EngineErrorPayload | null;
  pending: boolean;
  fetching: boolean;
}

/** Glances at each running engine every `GLANCE_INTERVAL`, by key, while the window shows. `hold` waits on one of them. */
export function useGlances(rows: EngineRow[], hold: string | null = null): Map<string, GlanceState> {
  const running = rows.filter((r) => r.running);
  return useQueries({
    queries: running.map((row) => ({
      queryKey: ["overview", "glance", row.key],
      queryFn: () => overviewApi.glance(row.target),
      enabled: row.key !== hold,
      refetchInterval: GLANCE_INTERVAL,
      refetchIntervalInBackground: false,
      refetchOnWindowFocus: false,
      staleTime: GLANCE_INTERVAL / 2,
      // A failing engine is glanced at again on the next interval, not twice in each one.
      retry: false,
    })),
    combine: (results) => new Map(results.map((r, i) => [running[i].key, { data: r.data, error: r.error, pending: r.isPending, fetching: r.isFetching }] as const)),
  });
}

/** Each running engine's tagged images, read once a search starts and kept `IMAGES_STALE`. */
export function useImageLists(rows: EngineRow[], enabled: boolean): Map<string, { data: Tagged[] | undefined; error: EngineErrorPayload | null; pending: boolean }> {
  const running = rows.filter((r) => r.running);
  return useQueries({
    queries: running.map((row) => ({
      queryKey: ["overview", "images", row.key],
      queryFn: () => overviewApi.images(row.target),
      enabled,
      staleTime: IMAGES_STALE,
      refetchOnWindowFocus: false,
      retry: false,
    })),
    combine: (results) => new Map(results.map((r, i) => [running[i].key, { data: r.data, error: r.error, pending: enabled && r.isPending }] as const)),
  });
}

/** One reading of an engine's trend. */
export interface Sample {
  at: number;
  cpu: number | null;
  memory: number | null;
}

/** Adds a glance's reading to a trend, once, keeping the newest `keep`. */
export function addSample(trend: Sample[], glance: Glance | undefined, since: number, keep = TREND_KEEP): Sample[] {
  if (!glance || glance.reach !== "answered" || glance.atMs < since) return trend;
  if (trend.length && trend[trend.length - 1].at >= glance.atMs) return trend;
  return [...trend, { at: glance.atMs, cpu: glance.cpuPercent, memory: glance.memoryBytes }].slice(-keep);
}

/** Every engine's trend with its latest glance added: the same map when no glance is new. */
export function addSamples(trends: Map<string, Sample[]>, glances: Map<string, GlanceState>, since: number): Map<string, Sample[]> {
  let next: Map<string, Sample[]> | null = null;
  for (const [key, state] of glances) {
    const was = trends.get(key) ?? [];
    const now = addSample(was, state.data, since);
    if (now !== was) (next ??= new Map(trends)).set(key, now);
  }
  return next ?? trends;
}

/**
 * Each engine's CPU and memory readings since the page opened, by key. They live with the page, so
 * a tile that a search hides, or that shows a failed glance for a moment, keeps its line.
 */
export function useTrends(glances: Map<string, GlanceState>, since: number): Map<string, Sample[]> {
  const [trends, setTrends] = useState<Map<string, Sample[]>>(() => new Map());
  // A new glance has a new reading time, so this runs only when there's a reading to add.
  const stamp = [...glances].map(([key, g]) => `${key}@${g.data?.atMs ?? 0}`).join(" ");
  useEffect(() => setTrends((t) => addSamples(t, glances, since)), [stamp, since]);
  return trends;
}

/** The values of a trend that have a reading. */
export const series = (trend: Sample[], pick: (s: Sample) => number | null): number[] => trend.map(pick).filter((v): v is number => v != null);

// ───────────── Finding things ─────────────

/** Whether `query` is in any of `fields`, ignoring case. */
export function matches(query: string, ...fields: (string | null | undefined)[]): boolean {
  const q = query.trim().toLowerCase();
  if (!q) return true;
  return fields.some((f) => !!f && f.toLowerCase().includes(q));
}

/** Docker's spelling of an image, so the same image reads the same on every engine. */
export function spelled(reference: string): string {
  const r = reference.startsWith("docker.io/") ? reference.slice("docker.io/".length) : reference;
  return r.startsWith("library/") ? r.slice("library/".length) : r;
}

/** Containers whose name, image or app has the query, by engine, running ones first. */
export function findContainers(rows: EngineRow[], glances: Map<string, GlanceState>, query: string): { row: EngineRow; items: GlanceItem[] }[] {
  if (!query.trim()) return [];
  return rows.flatMap((row) => {
    const items = (glances.get(row.key)?.data?.containers ?? [])
      .filter((c) => matches(query, c.name, c.image, spelled(c.image), c.app))
      .sort((a, b) => Number(b.state === "running") - Number(a.state === "running") || a.name.localeCompare(b.name));
    return items.length ? [{ row, items }] : [];
  });
}

/** An image the search found, with every engine that has it. */
export interface ImageHit {
  reference: string;
  on: { row: EngineRow; image: Tagged }[];
}

/** Images whose name has the query, each once with the engines that have it, the most widely held first. */
export function findImages(rows: EngineRow[], lists: Map<string, { data: Tagged[] | undefined }>, query: string): ImageHit[] {
  if (!query.trim()) return [];
  const hits = new Map<string, ImageHit>();
  for (const row of rows) {
    for (const image of lists.get(row.key)?.data ?? []) {
      if (!matches(query, image.reference)) continue;
      const hit = hits.get(image.reference) ?? { reference: image.reference, on: [] };
      hit.on.push({ row, image });
      hits.set(image.reference, hit);
    }
  }
  return [...hits.values()].sort((a, b) => b.on.length - a.on.length || a.reference.localeCompare(b.reference));
}

/** Why a search left an engine out. `stopped` without `why` and `notReady` take their words from the engine's state. */
export type Skip = { kind: "stopped"; why: string | null } | { kind: "resting" } | { kind: "notReady" } | { kind: "failed"; why: string } | { kind: "reading" };

/**
 * Which engines a search didn't search, and why: stopped, resting or not ready ones it never asks,
 * ones whose glance or image list failed, and ones it's still reading.
 */
export function notSearched(
  rows: EngineRow[],
  glances: Map<string, GlanceState>,
  lists: Map<string, { data: Tagged[] | undefined; error: EngineErrorPayload | null; pending: boolean }>,
): { row: EngineRow; skip: Skip }[] {
  return rows.flatMap((row): { row: EngineRow; skip: Skip }[] => {
    if (row.resting) return [{ row, skip: { kind: "resting" } }];
    if (!row.running) return [{ row, skip: row.info.state.kind === "stopped" ? { kind: "stopped", why: null } : { kind: "notReady" } }];
    const glance = glances.get(row.key);
    if (glance?.data?.reach === "stopped") return [{ row, skip: { kind: "stopped", why: glance.data.why } }];
    if (glance?.data?.reach === "resting") return [{ row, skip: { kind: "resting" } }];
    const list = lists.get(row.key);
    const error = glance?.error ?? list?.error;
    if (error) return [{ row, skip: { kind: "failed", why: error.detail ?? error.message } }];
    if (!glance?.data || list?.pending) return [{ row, skip: { kind: "reading" } }];
    return [];
  });
}

/** The engines a search has read: the running ones `notSearched` doesn't list. What one it lists answered before isn't shown. */
export function searchedRows(rows: EngineRow[], skipped: { row: EngineRow }[]): EngineRow[] {
  const left = new Set(skipped.map((s) => s.row.key));
  return rows.filter((r) => !left.has(r.key));
}

// ───────────── Ports forwarded from the remote engine in use ─────────────

/** What the tile of the remote engine in use says of its forwards. */
export interface ForwardCount {
  /** Open on this computer, as the Ports page counts them, reconnecting ones too. */
  open: number;
  reconnecting: number;
  failed: number;
}

/** Counts `engine`'s forwards: only the remote engine in use has any, and switching ends them. */
export function countForwards(forwards: Forward[], engine: string): ForwardCount {
  const own = forwards.filter((f) => f.engine === engine);
  return {
    open: own.filter(isOpenHere).length,
    reconnecting: own.filter((f) => f.state.kind === "reconnecting").length,
    failed: own.filter((f) => f.state.kind === "failed").length,
  };
}

// ───────────── Apps and containers on a tile ─────────────

/** An app or a standalone container, as a tile lists them and Move takes them. */
export interface Cargo {
  kind: "app" | "container";
  name: string;
  /** Its containers: an app's, or the container alone. */
  items: GlanceItem[];
  running: number;
}

/** What's on an engine as Move takes it: each Compose app whole, then containers outside apps, running first. */
export function cargoOf(items: GlanceItem[]): Cargo[] {
  const apps = new Map<string, GlanceItem[]>();
  const loose: GlanceItem[] = [];
  for (const item of items) {
    if (item.app) apps.set(item.app, [...(apps.get(item.app) ?? []), item]);
    else loose.push(item);
  }
  const running = (list: GlanceItem[]) => list.filter((i) => i.state === "running").length;
  const all: Cargo[] = [
    ...[...apps].map(([name, list]): Cargo => ({ kind: "app", name, items: list, running: running(list) })),
    ...loose.map((item): Cargo => ({ kind: "container", name: item.name, items: [item], running: running([item]) })),
  ];
  return all.sort((a, b) => Number(b.running > 0) - Number(a.running > 0) || a.name.localeCompare(b.name));
}

/** What Move Here brings: an app whole, a container outside apps, or an image. */
export interface Moving {
  kind: "app" | "container" | "image";
  name: string;
}

/** Why Move can't bring something from `from` to the engine in use now, or null when it can. */
export type MoveRefusal = "noEngine" | "same" | "windows" | "remote" | "notRunning";

/** Whether two engines run the same kind of image: Windows Containers runs Windows images, every other engine Linux ones. */
export const sameImages = (a: EngineRow, b: EngineRow) => (a.info.kind === "windows") === (b.info.kind === "windows");

export function moveRefusal(from: EngineRow, to: EngineRow | undefined): MoveRefusal | null {
  if (!to) return "noEngine";
  if (from.key === to.key) return "same";
  if (!sameImages(from, to)) return "windows";
  // Move reaches engines on this computer; remote engines join it when Move can reach them.
  if (from.remote || to.remote) return "remote";
  if (!from.running || !to.running) return "notRunning";
  return null;
}

/** The Move page with this app, container or image ticked, from its engine to the one in use. */
export function moveHref(from: EngineRow, to: EngineRow, moving: Moving): string {
  const params = new URLSearchParams({ from: from.key, to: to.key, [moving.kind]: moving.name });
  return `/move?${params}`;
}

// ───────────── Dragging to move ─────────────

/** What's being dragged to another engine's tile. */
export interface Dragged {
  from: string;
  cargo: Moving;
}

export interface DragState {
  dragged: Dragged;
  x: number;
  y: number;
  /** The tile under the pointer that takes it, by engine key. */
  over: string | null;
}

/** How far the pointer moves before a press becomes a drag, in CSS pixels. */
const DRAG_START = 5;

/**
 * Drag and drop for Move Here, with the pointer rather than HTML drag and drop, which the desktop
 * window keeps for files. Dropping on a tile that `accepts` the item calls `onDrop`; Esc cancels.
 * Move Here on each row does the same from the keyboard.
 */
export function useDragToMove(accepts: (target: string, dragged: Dragged) => boolean, onDrop: (target: string, dragged: Dragged) => void) {
  const [drag, setDrag] = useState<DragState | null>(null);

  const start = useCallback(
    (event: React.PointerEvent, dragged: Dragged) => {
      if (event.button !== 0) return;
      const origin = { x: event.clientX, y: event.clientY };
      let live = false;
      const targetAt = (x: number, y: number) => {
        const el = document.elementFromPoint(x, y)?.closest<HTMLElement>("[data-drop-engine]");
        const key = el?.dataset.dropEngine ?? null;
        return key && accepts(key, dragged) ? key : null;
      };
      const move = (e: PointerEvent) => {
        if (!live && Math.hypot(e.clientX - origin.x, e.clientY - origin.y) < DRAG_START) return;
        live = true;
        document.documentElement.dataset.dragging = "move";
        setDrag({ dragged, x: e.clientX, y: e.clientY, over: targetAt(e.clientX, e.clientY) });
      };
      const end = (drop: boolean) => (e: Event) => {
        window.removeEventListener("pointermove", move);
        window.removeEventListener("pointerup", up);
        window.removeEventListener("pointercancel", cancel);
        window.removeEventListener("keydown", key, true);
        delete document.documentElement.dataset.dragging;
        setDrag(null);
        if (!live || !drop || !(e instanceof PointerEvent)) return;
        const target = targetAt(e.clientX, e.clientY);
        if (target) onDrop(target, dragged);
      };
      const up = end(true);
      const cancel = end(false);
      const key = (e: KeyboardEvent) => {
        if (e.key !== "Escape" || !live) return;
        e.preventDefault();
        e.stopPropagation();
        cancel(e);
      };
      window.addEventListener("pointermove", move);
      window.addEventListener("pointerup", up);
      window.addEventListener("pointercancel", cancel);
      window.addEventListener("keydown", key, true);
    },
    [accepts, onDrop],
  );

  return useMemo(() => ({ drag, start }), [drag, start]);
}
