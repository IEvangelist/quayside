import { queryOptions, useMutation, useMutationState, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useMemo, useRef, useState, useSyncExternalStore } from "react";
import { api, type Container, type ContainerAction, type ContainerStats, type EngineErrorPayload, type EngineKind, type ObjectType, type PruneTarget } from "./api";
import { useActivity } from "./activity";
import { useActiveKind, useEngine } from "./engine";
import { t } from "./i18n";
import { useLiveUpdatesPaused } from "./liveUpdates";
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
 * Pause Live Updates turns it false as hiding the window does (src/lib/liveUpdates.ts).
 */
export function usePageVisible() {
  const [visible, setVisible] = useState(() => document.visibilityState === "visible");
  useEffect(() => {
    const onChange = () => setVisible(document.visibilityState === "visible");
    document.addEventListener("visibilitychange", onChange);
    return () => document.removeEventListener("visibilitychange", onChange);
  }, []);
  const paused = useLiveUpdatesPaused();
  return visible && !paused;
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
const sampleListeners = new Set<() => void>();
let trendVersion = 0;
const trendListeners = new Set<() => void>();

export function recordStats(engine: EngineKind, stats: ContainerStats[], t: number) {
  if (engine !== statsEngine) {
    statsEngine = engine;
    for (const map of [statsHistory, statsTrend, memoryLimits]) map.clear();
  }
  const seen = new Set<string>();
  let trended = false;
  for (const s of stats) {
    seen.add(s.id);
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

/**
 * Polls resource usage only while the window is visible and something needs it. Keeps a short
 * rolling history per container so detail charts have a trend to draw.
 */
export function useStats(enabled = true) {
  const engine = useActiveKind();
  const { connected } = useEngine();
  const visible = usePageVisible();
  const lastSeen = useRef(new Map<string, { stats: ContainerStats; at: number }>());
  const query = useQuery({
    ...statsQuery(engine),
    enabled: enabled && visible && connected,
    refetchInterval: STATS_INTERVAL,
    refetchIntervalInBackground: false,
    staleTime: STATS_INTERVAL - 500,
  });

  // Built once per sample, so the lookups are stable between samples and tables can skip re-rendering.
  const data = query.data;
  const find = useMemo(() => {
    const byId = new Map<string, ContainerStats>();
    for (const s of data ?? []) byId.set(s.id, s);
    const lookup = (id: string) => byId.get(id) ?? [...byId.values()].find((s) => s.id.startsWith(id) || id.startsWith(s.id));
    // A single sample occasionally omits a running container; hold its last reading briefly rather than flash "—".
    return (id: string) => {
      const fresh = lookup(id);
      if (fresh) {
        lastSeen.current.set(id, { stats: fresh, at: Date.now() });
        return fresh;
      }
      const held = lastSeen.current.get(id);
      return held && Date.now() - held.at < STATS_INTERVAL * 3 ? held.stats : undefined;
    };
  }, [data]);
  // Only what callers use: spreading the query would also re-render them whenever a fetch starts or ends.
  return { data, error: query.error, isError: query.isError, find };
}

/**
 * A container's rolling history, for charts. Shared by every stats reader, and re-renders with each
 * sample whichever reader took it, even when the readings didn't change. Pair it with `useStats`,
 * which does the sampling.
 */
export function useStatsHistory(id: string): StatsSample[] {
  const engine = useActiveKind();
  const read = () => statsHistoryFor(engine, id);
  return useSyncExternalStore(subscribeStats, read, read);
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

/** The lists a prune changes. */
const pruneKeys: Record<PruneTarget, string[]> = {
  containers: ["containers"],
  danglingImages: ["images"],
  unusedImages: ["images"],
  volumes: ["volumes"],
  networks: ["networks"],
  buildCache: [],
};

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

export function usePrune(target: PruneTarget) {
  return useEngineMutation((engine) => api.prune(engine, target), {
    invalidate: [...pruneKeys[target], "disk"],
    failure: () =>
      t(
        "queries.prune.failed",
        {
          containers: "Couldn't remove stopped containers",
          danglingImages: "Couldn't remove dangling images",
          unusedImages: "Couldn't remove unused images",
          volumes: "Couldn't remove unused volumes",
          networks: "Couldn't remove unused networks",
          other: "Couldn't clear the build cache",
        },
        { select: target },
      ),
    // With pinned images kept, the engine's summary says which ones stayed.
    success: (_, result) =>
      typeof result === "string" && result.includes(" pinned: ")
        ? result
        : t(
            "queries.prune.done",
            {
              containers: "Removed stopped containers",
              danglingImages: "Removed dangling images",
              unusedImages: "Removed unused images",
              volumes: "Removed unused volumes",
              networks: "Removed unused networks",
              other: "Cleared the build cache",
            },
            { select: target },
          ),
  });
}

export function useDiskUsage() {
  const engine = useActiveKind();
  return useQuery({ queryKey: [engine, "disk"], queryFn: () => api.diskUsage(engine), staleTime: 10_000 });
}