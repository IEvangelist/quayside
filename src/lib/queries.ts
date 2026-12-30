import { queryOptions, useMutation, useMutationState, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useState, useSyncExternalStore } from "react";
import { api, type Container, type ContainerAction, type ContainerStats, type EngineErrorPayload, type EngineKind, type ObjectType } from "./api";
import { useActivity } from "./activity";
import { useActiveKind, useEngine } from "./engine";
import { t } from "./i18n";
import { useLiveUpdatesPaused, useWindowAway } from "./liveUpdates";
import { LIST_POLL, type MAIN_LIST } from "./queryDefaults";

declare module "@tanstack/react-query" {
  interface Register {
    defaultError: EngineErrorPayload;
  }
}

const LIST_STALE = 5_000;

/** While a container restarts, starts its health check or is being removed, the list is read this often… */
export const SETTLING_POLL = 2_000;
/** …for this long, then every SETTLED_POLL until it settles. */
export const SETTLING_FOR = 30_000;
export const SETTLED_POLL = 10_000;
/** When each settling container, by engine and ID, was first and last seen settling. */
const settling = new Map<string, [since: number, seen: number]>();

/**
 * How soon to read the containers list again. Engines don't always send events for health changes,
 * so the list is read often while a container settles, but only for its first SETTLING_FOR: one in a
 * crash loop would otherwise cost 30 lists a minute. One not seen settling for that long starts over.
 */
export function listInterval(engine: EngineKind, list: Container[] | undefined, now = Date.now()): number {
  for (const [key, [, seen]] of settling) if (now - seen > SETTLING_FOR) settling.delete(key);
  let wait = LIST_POLL;
  for (const c of list ?? []) {
    if (c.state !== "restarting" && c.state !== "removing" && c.health !== "starting") continue;
    const since = settling.get(engine + c.id)?.[0] ?? now;
    settling.set(engine + c.id, [since, now]);
    wait = Math.min(wait, now - since < SETTLING_FOR ? SETTLING_POLL : SETTLED_POLL);
  }
  return wait;
}

/** The containers list's query, for reading it outside a component: a bulk action asks it which containers use what. */
export const containersQuery = (engine: EngineKind) =>
  queryOptions({
    queryKey: [engine, "containers"],
    // Quayside's short-lived volume helpers aren't the user's containers.
    queryFn: () => api.containers(engine).then((list) => list.filter((c) => !c.name.startsWith("quayside-helper-"))),
    staleTime: LIST_STALE,
    refetchInterval: (query) => listInterval(engine, query.state.data),
  });

/** The containers. A page passes MAIN_LIST to the hook for its own list, here and below. */
export function useContainers(main?: typeof MAIN_LIST) {
  const engine = useActiveKind();
  return useQuery({ ...containersQuery(engine), ...main });
}

export function useImages(main?: typeof MAIN_LIST) {
  const engine = useActiveKind();
  return useQuery({ queryKey: [engine, "images"], queryFn: () => api.images(engine), staleTime: LIST_STALE, ...main });
}

export function useVolumes(main?: typeof MAIN_LIST) {
  const engine = useActiveKind();
  return useQuery({ queryKey: [engine, "volumes"], queryFn: () => api.volumes(engine), staleTime: LIST_STALE, ...main });
}

export function useNetworks(main?: typeof MAIN_LIST) {
  const engine = useActiveKind();
  return useQuery({ queryKey: [engine, "networks"], queryFn: () => api.networks(engine), staleTime: LIST_STALE, ...main });
}

export function useInspect(object: ObjectType, id: string | undefined) {
  const engine = useActiveKind();
  return useQuery({
    queryKey: [engine, `${object}s`, "inspect", id],
    queryFn: () => api.inspect(engine, object, id!),
    enabled: !!id,
    // Engine events and actions invalidate it (its key sits under the list's), so flipping panels needn't re-run inspect.
    staleTime: LIST_STALE,
  });
}

/**
 * Whether the page is on screen with live updates running: what every poller on a timer waits for.
 * Pause Live Updates turns it false as hiding the window does (src/lib/liveUpdates.ts), and so does
 * the window going to the tray or being minimized, where WebView2 still calls the page visible.
 */
export function usePageVisible() {
  const [visible, setVisible] = useState(() => document.visibilityState === "visible");
  useEffect(() => {
    const onChange = () => setVisible(document.visibilityState === "visible");
    document.addEventListener("visibilitychange", onChange);
    return () => document.removeEventListener("visibilitychange", onChange);
  }, []);
  const paused = useLiveUpdatesPaused();
  const away = useWindowAway();
  return visible && !paused && !away;
}

/**
 * Whether an item missing from a cached list is really gone. A list read before the item appeared
 * (opened through the API or MCP, or a deep link) doesn't have it yet, so refetch once and only call
 * it missing when a list read since then still lacks it.
 */
export function missingState(present: boolean, known: boolean, checkedAt: number | null, readAt: number): "present" | "checking" | "missing" {
  if (present) return "present";
  return known && checkedAt !== null && readAt >= checkedAt ? "missing" : "checking";
}

export function useConfirmedMissing(
  query: { data: unknown; isError: boolean; dataUpdatedAt: number; errorUpdatedAt: number; refetch: () => Promise<unknown> },
  present: boolean,
  key: string,
) {
  const [check, setCheck] = useState<{ key: string; at: number } | null>(null);
  const known = query.data !== undefined || query.isError;
  const checkedAt = check?.key === key ? check.at : null;
  const { refetch } = query;
  useEffect(() => {
    if (present || !known || checkedAt !== null) return;
    setCheck({ key, at: Date.now() });
    void refetch();
  }, [present, known, checkedAt, key, refetch]);
  return missingState(present, known, checkedAt, Math.max(query.dataUpdatedAt, query.errorUpdatedAt));
}

export const STATS_INTERVAL = 3_000;
const HISTORY = 40;

export interface StatsSample {
  t: number;
  cpu: number;
  memory: number;
  rx: number;
  tx: number;
}

/** One sample every 30 seconds, kept for an hour, so insights can see a trend the short history can't. */
export const TREND_EVERY = 30_000;
const TREND_KEEP = 120;

/**
 * Samples from every stats reader, shared: the short rolling history per container, the sparse
 * trend and the memory each may use. Only filled while something on screen polls stats, and only
 * for one engine at a time: a sample from another engine starts over.
 */
let statsEngine: EngineKind | null = null;
const statsHistory = new Map<string, StatsSample[]>();
const statsTrend = new Map<string, StatsSample[]>();
const memoryLimits = new Map<string, number>();
/** Each container's last reading and when it came, kept a few samples after one leaves it out. */
const latestStats = new Map<string, { stats: ContainerStats; at: number }>();
let samplesTaken = 0;
const sampleListeners = new Set<() => void>();
let trendVersion = 0;
const trendListeners = new Set<() => void>();

export function recordStats(engine: EngineKind, stats: ContainerStats[], t: number) {
  if (engine !== statsEngine) {
    statsEngine = engine;
    for (const map of [statsHistory, statsTrend, memoryLimits, latestStats]) map.clear();
  }
  const seen = new Set<string>();
  let trended = false;
  // A single sample occasionally omits a running container; its last reading stays a little while rather than flash "—".
  for (const [id, held] of latestStats) if (t - held.at >= STATS_INTERVAL * 3) latestStats.delete(id);
  samplesTaken += 1;
  for (const s of stats) {
    seen.add(s.id);
    latestStats.set(s.id, { stats: s, at: t });
    // Charts need a number; a reading the engine didn't have plots as 0, and the current value
    // still shows "—" from `cpuPercent` itself.
    const sample = { t, cpu: s.cpuPercent ?? 0, memory: s.memoryUsedBytes, rx: s.netRxBytes, tx: s.netTxBytes };
    // A new array each sample, so readers holding the last one can tell it changed.
    statsHistory.set(s.id, [...(statsHistory.get(s.id) ?? []), sample].slice(-HISTORY));
    memoryLimits.set(s.id, s.memoryLimitBytes);
    const trend = statsTrend.get(s.id) ?? [];
    if (!trend.length || t - trend[trend.length - 1].t >= TREND_EVERY) {
      statsTrend.set(s.id, [...trend, sample].slice(-TREND_KEEP));
      trended = true;
    }
  }
  for (const map of [statsHistory, statsTrend, memoryLimits]) for (const id of map.keys()) if (!seen.has(id)) map.delete(id);
  sampleListeners.forEach((l) => l());
  if (trended) {
    trendVersion += 1;
    trendListeners.forEach((l) => l());
  }
}

const NO_SAMPLES: StatsSample[] = [];

/** The rolling history sampled for a container on `engine`, oldest first; empty until sampled. */
export function statsHistoryFor(engine: EngineKind, id: string): StatsSample[] {
  if (engine !== statsEngine) return NO_SAMPLES;
  return statsHistory.get(id) ?? [...statsHistory.entries()].find(([k]) => k.startsWith(id) || id.startsWith(k))?.[1] ?? NO_SAMPLES;
}

/** Calls `listener` after every stats sample, whichever reader took it. Returns the unsubscribe. */
export function subscribeStats(listener: () => void): () => void {
  sampleListeners.add(listener);
  return () => void sampleListeners.delete(listener);
}

/** A container's latest reading on `engine`, matching a short id to a long one either way round. */
export function latestStatsFor(engine: EngineKind, id: string): ContainerStats | undefined {
  if (engine !== statsEngine) return undefined;
  const exact = latestStats.get(id);
  if (exact) return exact.stats;
  for (const [key, held] of latestStats) if (key.startsWith(id) || id.startsWith(key)) return held.stats;
  return undefined;
}

/**
 * What `read` makes of a container's latest reading, following every sample. The caller renders
 * again only when that changes, so return text or a number: a cell showing CPU renders when its
 * figure does, and the row and the page around it don't render at all (docs/performance.md).
 */
export function useLatestStats<T>(id: string, read: (stats: ContainerStats | undefined) => T): T {
  const engine = useActiveKind();
  const get = () => read(latestStatsFor(engine, id));
  return useSyncExternalStore(subscribeStats, get, get);
}

const subscribeNowhere = () => () => {};

/** Counts stats samples while `on`, so a list sorted by a reading can sort again; 0 while off. */
export function useStatsTick(on: boolean): number {
  return useSyncExternalStore(on ? subscribeStats : subscribeNowhere, () => (on ? samplesTaken : 0), () => 0);
}

/** What's been sampled on `engine`, by container: the last couple of minutes and the hour-long trend. */
export function statsSnapshot(engine: EngineKind): { id: string; memoryLimit: number; recent: StatsSample[]; trend: StatsSample[] }[] {
  if (engine !== statsEngine) return [];
  return [...statsHistory.entries()].map(([id, recent]) => ({ id, memoryLimit: memoryLimits.get(id) ?? 0, recent: [...recent], trend: [...(statsTrend.get(id) ?? [])] }));
}

/** Changes once per trend sample (every 30 seconds while stats are polled). */
export function useStatsTrendVersion(): number {
  return useSyncExternalStore(
    (l) => (trendListeners.add(l), () => void trendListeners.delete(l)),
    () => trendVersion,
    () => trendVersion,
  );
}

/** The shared stats query: whichever reader's fetch runs records the sample for all of them. */
export function statsQuery(engine: EngineKind) {
  return {
    queryKey: [engine, "stats"],
    queryFn: async () => {
      const stats = await api.stats(engine);
      recordStats(engine, stats, Date.now());
      return stats;
    },
  };
}

/** The stats query's polling: only while the window is visible, the engine connected and something needs it. */
export function useStatsQuery(enabled: boolean) {
  const engine = useActiveKind();
  const { connected } = useEngine();
  const visible = usePageVisible();
  return useQuery({
    ...statsQuery(engine),
    enabled: enabled && visible && connected,
    refetchInterval: STATS_INTERVAL,
    refetchIntervalInBackground: false,
    staleTime: STATS_INTERVAL - 500,
  });
}

/**
 * Polls resource usage without rendering its caller again for each sample: a page whose cells
 * follow the readings themselves (`useLatestStats`) renders only when sampling starts or stops
 * failing. A container's own page reads the samples with `useStats` (containerStats.ts).
 */
export function useStatsSampling(enabled = true): { isError: boolean } {
  // Reading nothing else keeps React Query from rendering this caller when the data changes.
  return { isError: useStatsQuery(enabled).isError };
}

function useEngineMutation<TVars>(
  run: (engine: ReturnType<typeof useActiveKind>, vars: TVars) => Promise<unknown>,
  options: { invalidate: string[]; failure: (vars: TVars) => string; success?: (vars: TVars, result: unknown) => string | null; key?: readonly unknown[] },
) {
  const engine = useActiveKind();
  const queryClient = useQueryClient();
  const { notify } = useActivity();
  return useMutation({
    mutationKey: options.key ? [engine, ...options.key] : undefined,
    mutationFn: (vars: TVars) => run(engine, vars),
    onSuccess: (result, vars) => {
      const message = options.success?.(vars, result);
      if (message) notify({ tone: "ok", title: message }, "info");
    },
    onError: (error: EngineErrorPayload, vars) => {
      if (error.code === "engineChanged") return;
      notify({ tone: "danger", title: options.failure(vars), description: error.message }, "failure");
    },
    onSettled: () => {
      for (const key of options.invalidate) void queryClient.invalidateQueries({ queryKey: [engine, key] });
    },
  });
}

type ContainerActionVars = { id: string; name: string; action: ContainerAction };
type RemoveVars = { id: string; name: string; force?: boolean };

export function useContainerAction() {
  return useEngineMutation((engine, v: ContainerActionVars) => api.containerAction(engine, v.id, v.action), {
    invalidate: ["containers", "stats"],
    failure: (v) =>
      t(
        "queries.action.failed",
        { start: "Couldn't start {{name}}", stop: "Couldn't stop {{name}}", restart: "Couldn't restart {{name}}", kill: "Couldn't kill {{name}}", pause: "Couldn't pause {{name}}", other: "Couldn't resume {{name}}" },
        { select: v.action, name: v.name },
      ),
    key: ["containerAction"],
  });
}

export function useRemove(object: ObjectType) {
  const plural = `${object}s`;
  return useEngineMutation((engine, v: RemoveVars) => api.remove(engine, object, v.id, v.force ?? false), {
    invalidate: [plural, ...(object === "container" ? ["images", "volumes"] : [])],
    failure: (v) => t("queries.remove.failed", "Couldn't remove {{name}}", { name: v.name }),
    success: (v) => t("queries.remove.done", "Removed {{name}}", { name: v.name }),
    key: ["remove", object],
  });
}

/**
 * What's in flight for each container on the active engine: its id → the action, or "remove".
 * Read from the mutation cache, so every row and group sees actions started anywhere, several at once.
 */
export function useContainerPending(): Map<string, ContainerAction | "remove"> {
  const engine = useActiveKind();
  const actions = useMutationState({ filters: { mutationKey: [engine, "containerAction"], status: "pending" }, select: (m) => m.state.variables as ContainerActionVars });
  const removes = useMutationState({ filters: { mutationKey: [engine, "remove", "container"], status: "pending" }, select: (m) => m.state.variables as RemoveVars });
  const pending = new Map<string, ContainerAction | "remove">();
  for (const v of actions) pending.set(v.id, v.action);
  for (const v of removes) pending.set(v.id, "remove");
  return pending;
}

export function useCreateVolume() {
  return useEngineMutation((engine, v: { name: string }) => api.createVolume(engine, v.name), {
    invalidate: ["volumes"],
    failure: (v) => t("queries.createVolume.failed", "Couldn't create volume {{name}}", { name: v.name }),
    success: (v) => t("queries.createVolume.done", "Created volume {{name}}", { name: v.name }),
  });
}

/** Pins apply on every engine, so every engine's image list refreshes. */
export function usePin() {
  const queryClient = useQueryClient();
  const { notify } = useActivity();
  return useMutation({
    /** `repository` is a reference, or a held image's ID; `label` names it in the toast when that reads better. */
    mutationFn: (v: { repository: string; pinned: boolean; label?: string }) => api.pinImage(v.repository, v.pinned),
    onSuccess: (_, v) =>
      notify(
        {
          tone: "ok",
          title:
            v.label && !v.pinned
              ? t("queries.pin.stoppedKeeping", "Stopped keeping {{name}}", { name: v.label })
              : t("queries.pin.done", { pin: "Pinned {{name}}", other: "Unpinned {{name}}" }, { select: v.pinned ? "pin" : "unpin", name: v.label ?? v.repository }),
        },
        "info",
      ),
    onError: (error: EngineErrorPayload, v) =>
      notify(
        {
          tone: "danger",
          title: t("queries.pin.failed", { pin: "Couldn't pin {{name}}", other: "Couldn't unpin {{name}}" }, { select: v.pinned ? "pin" : "unpin", name: v.label ?? v.repository }),
          description: error.message,
        },
        "failure",
      ),
    onSettled: () => void queryClient.invalidateQueries({ predicate: (q) => q.queryKey[1] === "images" || q.queryKey[1] === "disk" }),
  });
}

export function useDiskUsage() {
  const engine = useActiveKind();
  return useQuery({ queryKey: [engine, "disk"], queryFn: () => api.diskUsage(engine), staleTime: 10_000 });
}