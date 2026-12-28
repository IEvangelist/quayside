import { useQuery } from "@tanstack/react-query";
import { useEffect, useSyncExternalStore } from "react";
import { call } from "./api";

/**
 * CPU and memory from a cluster's metrics API (`metrics.k8s.io`), for the cluster browser's Nodes
 * and Pods and an app's workloads. Asked every 15 seconds, only while one of those is on screen and
 * the window shows; the readings kept while it does draw each row's sparklines.
 */

export interface NodeUsage {
  name: string;
  cpuMillis: number;
  memoryBytes: number;
  cpuAllocatableMillis: number | null;
  memoryAllocatableBytes: number | null;
}

export interface ContainerUsage {
  name: string;
  cpuMillis: number;
  memoryBytes: number;
}

export interface PodUsage {
  namespace: string;
  name: string;
  cpuMillis: number;
  memoryBytes: number;
  containers: ContainerUsage[];
}

export interface KubeMetrics {
  /** Whether the metrics API answered; `reason` says why it didn't. */
  available: boolean;
  reason: string | null;
  nodes: NodeUsage[];
  pods: PodUsage[];
  at: string | null;
}

export type MetricsScope = "nodes" | "pods" | "all";

export const metricsApi = {
  read: (context: string, namespace: string | null, scope: MetricsScope) => call<KubeMetrics>("kube_metrics", { context, namespace, scope }),
};

/** metrics-server reads every 15 seconds, so asking more often learns nothing new. */
export const METRICS_INTERVAL = 15_000;
/** Without a metrics API, asking again once a minute notices one that's been turned on. */
const UNAVAILABLE_INTERVAL = 60_000;
/** Readings kept per row: five minutes at one every 15 seconds. */
export const HISTORY = 20;

// ───────────── Readings over time ─────────────

interface Series {
  cpu: number[];
  memory: number[];
  at: string | null;
}

const series = new Map<string, Series>();
let version = 0;
const listeners = new Set<() => void>();

export const usageKey = (context: string, kind: "node" | "pod", namespace: string | null, name: string) => `${context}|${kind}|${namespace ?? ""}/${name}`;

function push(key: string, at: string | null, cpu: number, memory: number) {
  const s = series.get(key) ?? { cpu: [], memory: [], at: null };
  // The same reading again (a refetch before metrics-server's next one) adds nothing.
  if (at && s.at === at) return;
  series.set(key, { cpu: [...s.cpu, cpu].slice(-HISTORY), memory: [...s.memory, memory].slice(-HISTORY), at });
}

/** Keeps a reading of every node and pod in `m`, for their sparklines. */
export function recordMetrics(context: string, m: KubeMetrics) {
  if (!m.available) return;
  for (const n of m.nodes) push(usageKey(context, "node", null, n.name), m.at, n.cpuMillis, n.memoryBytes);
  for (const p of m.pods) push(usageKey(context, "pod", p.namespace, p.name), m.at, p.cpuMillis, p.memoryBytes);
  version += 1;
  for (const l of listeners) l();
}

export function usageSeries(key: string): Series | undefined {
  return series.get(key);
}

/** The summed readings of several rows, newest last: a workload's, from its pods'. */
export function sumSeries(keys: string[], pick: "cpu" | "memory"): number[] {
  const all = keys.map((k) => series.get(k)?.[pick] ?? []);
  const n = Math.max(0, ...all.map((s) => s.length));
  return Array.from({ length: n }, (_, i) => all.reduce((sum, s) => sum + (s[s.length - n + i] ?? 0), 0));
}

/** Forgets every reading, for tests. */
export function clearUsage() {
  series.clear();
  version += 1;
}

/** Re-renders when new readings arrive. */
export function useUsageVersion(): number {
  return useSyncExternalStore(
    (l) => {
      listeners.add(l);
      return () => void listeners.delete(l);
    },
    () => version,
    () => version,
  );
}

/** A context's metrics while something on screen shows them. */
export function useKubeMetrics(context: string | null | undefined, namespace: string | null, scope: MetricsScope, enabled = true) {
  const q = useQuery<KubeMetrics>({
    queryKey: ["kube", "metrics", context ?? null, namespace, scope],
    queryFn: () => metricsApi.read(context!, namespace, scope),
    enabled: !!context && enabled,
    refetchInterval: (query) => (query.state.data?.available === false ? UNAVAILABLE_INTERVAL : METRICS_INTERVAL),
    staleTime: 10_000,
    retry: false,
  });
  useEffect(() => {
    if (context && q.data) recordMetrics(context, q.data);
  }, [context, q.data]);
  return q;
}

// ───────────── Words ─────────────

/** `187m`, or `1.9 CPU` from a whole one up, as `kubectl top` and Docker read. */
export function formatCpu(millis: number | null | undefined): string {
  if (millis == null || !Number.isFinite(millis)) return "—";
  if (millis < 1) return millis > 0 ? "<1m" : "0m";
  if (millis < 1000) return `${Math.round(millis)}m`;
  return `${(millis / 1000).toFixed(millis >= 10_000 ? 0 : 1)} CPU`;
}

/** `128 MiB`, `1.5 GiB`: memory in the binary units Kubernetes requests and limits use. */
export function formatMemory(bytes: number | null | undefined): string {
  if (bytes == null || !Number.isFinite(bytes)) return "—";
  const units = ["B", "KiB", "MiB", "GiB", "TiB"];
  let value = Math.max(0, bytes);
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit += 1;
  }
  return `${value >= 100 || unit === 0 ? Math.round(value) : value.toFixed(1)} ${units[unit]}`;
}

/** A use as a share of what's there, `6%`, or nothing when the whole isn't known. */
export function share(used: number, of: number | null | undefined): string | null {
  if (!of || of <= 0) return null;
  const pct = (used / of) * 100;
  return pct > 0 && pct < 1 ? "<1%" : `${Math.round(pct)}%`;
}

/** The usage of each workload in an app: the sum of its pods'. */
export function workloadUsage(pods: Pick<PodUsage, "namespace" | "name" | "cpuMillis" | "memoryBytes">[], namespace: string, podNames: string[]): { cpuMillis: number; memoryBytes: number; pods: number } | null {
  const mine = pods.filter((p) => p.namespace === namespace && podNames.includes(p.name));
  if (mine.length === 0) return null;
  return { cpuMillis: mine.reduce((a, p) => a + p.cpuMillis, 0), memoryBytes: mine.reduce((a, p) => a + p.memoryBytes, 0), pods: mine.length };
}
