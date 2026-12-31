import { useQuery } from "@tanstack/react-query";
import { useMemo, useSyncExternalStore } from "react";
import { gpuApi, gpusLabel, idsKey, type ContainerGpus, type Gpu, type GpuChoice, type GpuHost, type GpuReading, type GpuReadiness, type GpuSample, type Gpus } from "./gpus";
import { t } from "./i18n";
import { usePageVisible } from "./queries";

/**
 * What the Run dialog, Settings > Engines > GPUs, Check GPU and the Stats tab use: this computer's
 * GPUs in words, the Run dialog's field and GPU use over time. Apart from gpus.ts, whose chip the
 * Containers list shows at startup, so they load with those.
 */

export const GPU_SAMPLE_INTERVAL = 2_000;

export const readinessLabels: Record<GpuReadiness, string> = {
  get ready() { return t("gpus.readiness.ready", "Ready"); },
  get setup() { return t("gpus.readiness.setup", "Needs setup"); },
  get noGpu() { return t("gpus.readiness.noGpu", "No GPU"); },
  get unsupported() { return t("gpus.readiness.unsupported", "Not supported"); },
  get notRunning() { return t("gpus.readiness.notRunning", "Not running"); },
  get unknown() { return t("gpus.readiness.unknown", "Can't tell"); },
};

/** "every GPU", "2 GPUs", "GPU 0", as a sentence says it. */
export function gpusPhrase(gpus: Gpus): string {
  if (gpus === null) return t("gpus.phrase.noGpu", "no GPU");
  if (gpus === "all") return t("gpus.phrase.everyGpu", "every GPU");
  return gpusLabel(gpus);
}

/** GPU memory in the binary units GPU makers and Task Manager use, so a 24 GB card reads "24 GB". */
export function formatGpuMemory(bytes: number | null | undefined): string {
  if (bytes == null || !Number.isFinite(bytes)) return "—";
  const gib = bytes / 1024 ** 3;
  if (gib >= 1) return t("gpus.memory.gb", "{{size}} GB", { size: String(Number(gib.toFixed(gib >= 10 ? 0 : 1))) });
  return t("gpus.memory.mb", "{{size}} MB", { size: String(Math.round(bytes / 1024 ** 2)) });
}

/** A GPU's memory, as the Run dialog's choices and Settings list it. */
export function gpuMemory(gpu: Gpu): string | null {
  if (gpu.memoryBytes && !(gpu.integrated && gpu.memoryBytes < 1024 ** 3)) return t("gpus.memory.own", "{{size}} memory", { size: formatGpuMemory(gpu.memoryBytes) });
  if (gpu.sharedBytes) return t("gpus.memory.shared", "shares {{size}} of system memory", { size: formatGpuMemory(gpu.sharedBytes) });
  return gpu.memoryBytes ? t("gpus.memory.own", "{{size}} memory", { size: formatGpuMemory(gpu.memoryBytes) }) : null;
}

/** "AMD Radeon(TM) 860M Graphics · 512 MB memory · driver 32.0.31044.1004". */
export function gpuLine(gpu: Gpu): string {
  return [gpu.name, gpuMemory(gpu), gpu.driver ? t("gpus.line.driver", "driver {{version}}", { version: gpu.driver }) : null].filter(Boolean).join(" · ");
}

/** A GPU choice with what's known about the GPU behind it. */
export function choiceLine(choice: GpuChoice, host: GpuHost | undefined): { label: string; detail: string | null } {
  const gpu = host?.gpus.find((g) => g.id === choice.gpu);
  if (!gpu) return { label: choice.label, detail: null };
  return { label: choice.label, detail: [gpuMemory(gpu), gpu.driver ? t("gpus.line.driver", "driver {{version}}", { version: gpu.driver }) : null].filter(Boolean).join(" · ") || null };
}

/** The run spec's GPUs from the Run dialog's field. */
export function specGpus(mode: "none" | "all" | "choose", chosen: string[]): Gpus {
  if (mode === "all") return "all";
  if (mode === "choose" && chosen.length > 0) return chosen;
  return null;
}

/** The Run dialog's field from a run spec's GPUs. A count reads as All, which is what it gives on one GPU. */
export function fieldOf(gpus: Gpus | undefined): { mode: "none" | "all" | "choose"; chosen: string[] } {
  if (gpus === null || gpus === undefined) return { mode: "none", chosen: [] };
  if (Array.isArray(gpus)) return { mode: "choose", chosen: gpus };
  return { mode: "all", chosen: [] };
}

/** This computer's GPUs, found once per launch. */
export function useGpuHost(enabled = true) {
  return useQuery({ queryKey: ["gpus", "host"], queryFn: gpuApi.host, enabled, staleTime: Infinity, refetchOnWindowFocus: false });
}

// ───────────── GPU use, for the Stats tab ─────────────

export interface GpuPoint {
  t: number;
  utilization: number;
  memory: number;
}

const HISTORY = 40;
const gpuHistory = new Map<string, GpuPoint[]>();
const historyListeners = new Set<() => void>();
const readingKey = (r: GpuReading) => r.uuid ?? String(r.index);

export function recordGpuSample(sample: GpuSample, t: number) {
  for (const r of sample.gpus) {
    const point = { t, utilization: r.utilization ?? 0, memory: r.memoryUsedBytes ?? 0 };
    gpuHistory.set(readingKey(r), [...(gpuHistory.get(readingKey(r)) ?? []), point].slice(-HISTORY));
  }
  historyListeners.forEach((l) => l());
}

const NO_POINTS: GpuPoint[] = [];

export function useGpuHistory(reading: GpuReading | undefined): GpuPoint[] {
  const read = () => (reading ? (gpuHistory.get(readingKey(reading)) ?? NO_POINTS) : NO_POINTS);
  return useSyncExternalStore((l) => (historyListeners.add(l), () => void historyListeners.delete(l)), read, read);
}

/**
 * GPU use for a container's GPUs, every 2 seconds, only while `enabled` (its Stats tab is open)
 * and Quayside is visible. `ids` are the GPUs it has; empty reads every GPU.
 */
export function useGpuSample(ids: string[], enabled: boolean) {
  const visible = usePageVisible();
  const key = useMemo(() => idsKey(ids), [ids]);
  return useQuery({
    queryKey: ["gpus", "sample", key],
    queryFn: async () => {
      const sample = await gpuApi.sample(ids);
      recordGpuSample(sample, Date.now());
      return sample;
    },
    enabled: enabled && visible,
    refetchInterval: (query) => (query.state.data?.unavailable ? false : GPU_SAMPLE_INTERVAL),
    refetchIntervalInBackground: false,
    staleTime: GPU_SAMPLE_INTERVAL - 500,
    refetchOnWindowFocus: false,
  });
}

/** The GPUs a container's sample should read: its indexes or UUIDs, or every GPU. */
export function sampleIds(g: ContainerGpus | undefined): string[] {
  return Array.isArray(g?.gpus) ? g.gpus : [];
}

/** Test hook: forgets every GPU sample. */
export function resetGpuHistory() {
  gpuHistory.clear();
  historyListeners.forEach((l) => l());
}
