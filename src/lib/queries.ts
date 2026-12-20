import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useCallback, useEffect, useMemo, useRef, useState, useSyncExternalStore } from "react";
import { api, type ContainerAction, type ContainerStats, type EngineErrorPayload, type ObjectType, type PruneTarget } from "./api";
import { useActivity } from "./activity";
import { useActiveKind, useEngine } from "./engine";

declare module "@tanstack/react-query" {
  interface Register {
    defaultError: EngineErrorPayload;
  }
}

const LIST_STALE = 5_000;

export function useContainers() {
  const engine = useActiveKind();
  return useQuery({
    queryKey: [engine, "containers"],
    // Quayside's short-lived volume helpers aren't the user's containers.
    queryFn: () => api.containers(engine).then((list) => list.filter((c) => !c.name.startsWith("quayside-helper-"))),
    staleTime: LIST_STALE,
    // Engines don't always emit events for health transitions, so poll quickly while anything is settling.
    refetchInterval: (query) =>
      query.state.data?.some((c) => c.state === "restarting" || c.state === "removing" || c.health === "starting")
        ? 2_000
        : 15_000,
  });
}

export function useImages() {
  const engine = useActiveKind();
  return useQuery({ queryKey: [engine, "images"], queryFn: () => api.images(engine), staleTime: LIST_STALE });
}

export function useVolumes() {
  const engine = useActiveKind();
  return useQuery({ queryKey: [engine, "volumes"], queryFn: () => api.volumes(engine), staleTime: LIST_STALE });
}

export function useNetworks() {
  const engine = useActiveKind();
  return useQuery({ queryKey: [engine, "networks"], queryFn: () => api.networks(engine), staleTime: LIST_STALE });
}

export function useInspect(object: ObjectType, id: string | undefined) {
  const engine = useActiveKind();
  return useQuery({
    queryKey: [engine, `${object}s`, "inspect", id],
    queryFn: () => api.inspect(engine, object, id!),
    enabled: !!id,
  });
}

export function usePageVisible() {
  const [visible, setVisible] = useState(() => document.visibilityState === "visible");
  useEffect(() => {
    const onChange = () => setVisible(document.visibilityState === "visible");
    document.addEventListener("visibilitychange", onChange);
    return () => document.removeEventListener("visibilitychange", onChange);
  }, []);
  return visible;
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
 * trend and the memory each may use. Only filled while something on screen polls stats.
 */
const statsHistory = new Map<string, StatsSample[]>();
const statsTrend = new Map<string, StatsSample[]>();
const memoryLimits = new Map<string, number>();
let trendVersion = 0;
const trendListeners = new Set<() => void>();

export function recordStats(stats: ContainerStats[], t: number) {
  const seen = new Set<string>();
  let trended = false;
  for (const s of stats) {
    seen.add(s.id);
    const sample = { t, cpu: s.cpuPercent, memory: s.memoryUsedBytes, rx: s.netRxBytes, tx: s.netTxBytes };
    const samples = statsHistory.get(s.id) ?? [];
    samples.push(sample);
    if (samples.length > HISTORY) samples.shift();
    statsHistory.set(s.id, samples);
    memoryLimits.set(s.id, s.memoryLimitBytes);
    const trend = statsTrend.get(s.id) ?? [];
    if (!trend.length || t - trend[trend.length - 1].t >= TREND_EVERY) {
      trend.push(sample);
      if (trend.length > TREND_KEEP) trend.shift();
      statsTrend.set(s.id, trend);
      trended = true;
    }
  }
  for (const map of [statsHistory, statsTrend, memoryLimits]) for (const id of map.keys()) if (!seen.has(id)) map.delete(id);
  if (trended) {
    trendVersion += 1;
    trendListeners.forEach((l) => l());
  }
}

/** What's been sampled, by container: the last couple of minutes and the hour-long trend. */
export function statsSnapshot(): { id: string; memoryLimit: number; recent: StatsSample[]; trend: StatsSample[] }[] {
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
    queryKey: [engine, "stats"],
    queryFn: async () => {
      const stats = await api.stats(engine);
      recordStats(stats, Date.now());
      return stats;
    },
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
  const historyFor = useCallback(
    (id: string) => statsHistory.get(id) ?? [...statsHistory.entries()].find(([k]) => k.startsWith(id) || id.startsWith(k))?.[1] ?? [],
    // History is shared and grows with each sample, so a new sample is what makes this stale.
    [data],
  );
  // Only what callers use: spreading the query would also re-render them whenever a fetch starts or ends.
  return { data, error: query.error, isError: query.isError, find, historyFor };
}

function useEngineMutation<TVars>(
  run: (engine: ReturnType<typeof useActiveKind>, vars: TVars) => Promise<unknown>,
  options: { invalidate: string[]; failure: (vars: TVars) => string; success?: (vars: TVars, result: unknown) => string | null },
) {
  const engine = useActiveKind();
  const queryClient = useQueryClient();
  const { notify } = useActivity();
  return useMutation({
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

const actionVerb: Record<ContainerAction, string> = {
  start: "start",
  stop: "stop",
  restart: "restart",
  kill: "kill",
  pause: "pause",
  unpause: "resume",
};

export function useContainerAction() {
  return useEngineMutation((engine, v: { id: string; name: string; action: ContainerAction }) => api.containerAction(engine, v.id, v.action), {
    invalidate: ["containers", "stats"],
    failure: (v) => `Couldn't ${actionVerb[v.action]} ${v.name}`,
  });
}

export function useRemove(object: ObjectType) {
  const plural = `${object}s`;
  return useEngineMutation((engine, v: { id: string; name: string; force?: boolean }) => api.remove(engine, object, v.id, v.force ?? false), {
    invalidate: [plural, ...(object === "container" ? ["images", "volumes"] : [])],
    failure: (v) => `Couldn't remove ${v.name}`,
    success: (v) => `Removed ${v.name}`,
  });
}

export function useCreateVolume() {
  return useEngineMutation((engine, v: { name: string }) => api.createVolume(engine, v.name), {
    invalidate: ["volumes"],
    failure: (v) => `Couldn't create volume ${v.name}`,
    success: (v) => `Created volume ${v.name}`,
  });
}

export function useCreateNetwork() {
  return useEngineMutation((engine, v: { name: string; internal: boolean }) => api.createNetwork(engine, v.name, v.internal), {
    invalidate: ["networks"],
    failure: (v) => `Couldn't create network ${v.name}`,
    success: (v) => `Created network ${v.name}`,
  });
}

const pruneLabels: Record<PruneTarget, { done: string; failed: string; keys: string[] }> = {
  containers: { done: "Removed stopped containers", failed: "Couldn't remove stopped containers", keys: ["containers"] },
  danglingImages: { done: "Removed dangling images", failed: "Couldn't remove dangling images", keys: ["images"] },
  unusedImages: { done: "Removed unused images", failed: "Couldn't remove unused images", keys: ["images"] },
  volumes: { done: "Removed unused volumes", failed: "Couldn't remove unused volumes", keys: ["volumes"] },
  networks: { done: "Removed unused networks", failed: "Couldn't remove unused networks", keys: ["networks"] },
  buildCache: { done: "Cleared the build cache", failed: "Couldn't clear the build cache", keys: [] },
};

export function usePrune(target: PruneTarget) {
  return useEngineMutation((engine) => api.prune(engine, target), {
    invalidate: [...pruneLabels[target].keys, "disk"],
    failure: () => pruneLabels[target].failed,
    success: () => pruneLabels[target].done,
  });
}

export function useDiskUsage() {
  const engine = useActiveKind();
  return useQuery({ queryKey: [engine, "disk"], queryFn: () => api.diskUsage(engine), staleTime: 10_000 });
}