import { Channel } from "@tauri-apps/api/core";
import { useQuery } from "@tanstack/react-query";
import { useMemo, useSyncExternalStore } from "react";
import { call, type EngineKind } from "./api";
import { useActiveKind, useEngine } from "./engine";
import { isCdiName, type GpuDriver, type Gpus } from "./gpuSpec";
import { t } from "./i18n";
import type { StepStatus, TraceVerdict } from "./netdiag";
import { usePageVisible } from "./queries";

/**
 * GPUs for containers (`src-tauri/src/host/gpu.rs`, `src-tauri/src/engine/gpus.rs`). The Containers
 * list loads this at startup, so Check GPU lives in `gpuCheck.ts` and the UI in components loaded on demand.
 */

export type GpuVendor = "nvidia" | "amd" | "intel" | "apple" | "qualcomm" | "other";

export interface Gpu {
  /** NVIDIA's UUID when `nvidia-smi` knows it, otherwise where it was found. */
  id: string;
  vendor: GpuVendor;
  name: string;
  memoryBytes: number | null;
  /** System memory an integrated GPU borrows. */
  sharedBytes: number | null;
  driver: string | null;
  integrated: boolean;
  /** NVIDIA's index, what `--gpus device=` takes. */
  index: number | null;
  uuid: string | null;
}

export interface GpuHost {
  gpus: Gpu[];
  /** The newest CUDA version NVIDIA's driver supports. */
  cuda: string | null;
  /** NVIDIA's driver gave WSL its CUDA libraries. */
  wslCuda: boolean;
  cdi: string[];
  renderNodes: string[];
  elapsedMs: number;
  notes: string[];
  sources: { command: string; output: string }[];
}

export type GpuReadiness = "ready" | "setup" | "noGpu" | "unsupported" | "notRunning" | "unknown";
export type GpuApiKind = "cuda" | "directx" | "dri" | "vulkan";
export type { GpuDriver, Gpus };
export { gpusFromInspect, isCdiName } from "./gpuSpec";

export interface GpuChoice {
  /** What the engine takes: an index or a CDI name. */
  id: string;
  /** The GPU's id in `GpuHost`, when Quayside knows which one it is. */
  gpu: string | null;
  label: string;
}

export interface GpuChecklistItem {
  id: string;
  title: string;
  /** Null when Quayside can't tell. */
  done: boolean | null;
  detail: string;
  command: string | null;
}

export type GpuCheckPlan = { kind: "cuda"; image: string; shown: string; bytes: number; present: boolean } | { kind: "directx" } | { kind: "none"; reason: string };

export interface EngineGpus {
  engine: EngineKind;
  name: string;
  state: GpuReadiness;
  summary: string;
  apis: GpuApiKind[];
  /** The Run dialog's All works here, passing GPUs with `driver` (null is the engine's own). */
  all: boolean;
  driver: GpuDriver | null;
  choices: GpuChoice[];
  chooseNote: string | null;
  notes: string[];
  checklist: GpuChecklistItem[];
  check: GpuCheckPlan;
}

export interface ContainerGpus {
  id: string;
  gpus: Gpus;
  driver: GpuDriver | null;
}

export interface GpuReading {
  index: number;
  uuid: string | null;
  name: string;
  /** Percent of the time the GPU was busy, across everything that uses it. */
  utilization: number | null;
  memoryUsedBytes: number | null;
  memoryTotalBytes: number | null;
  temperatureC: number | null;
  powerW: number | null;
}

export interface GpuSample {
  gpus: GpuReading[];
  /** Why there are no readings. */
  unavailable: string | null;
}

export interface GpuCheckStep {
  id: string;
  title: string;
  status: StepStatus;
  summary: string;
  explanation: string | null;
  evidence: { command: string; output: string }[];
  elapsedMs: number | null;
}

export interface GpuCheckReport {
  engine: EngineKind;
  name: string;
  startedMs: number;
  steps: GpuCheckStep[];
  verdict: TraceVerdict | null;
  cuda: { driver: string | null; cuda: string | null; gpus: string[] } | null;
}

export const gpuApi = {
  host: () => call<GpuHost>("gpu_host"),
  engine: (engine: EngineKind, refresh = false) => call<EngineGpus>("gpu_engine", { engine, refresh }),
  sample: (ids: string[]) => call<GpuSample>("gpu_sample", { ids }),
  containers: (engine: EngineKind, ids: string[]) => call<ContainerGpus[]>("containers_gpus", { engine, ids }),
  check: (engine: EngineKind, allowPull: boolean, jobId: string, onReport: (report: GpuCheckReport) => void) => {
    const channel = new Channel<GpuCheckReport>();
    channel.onmessage = onReport;
    return call<GpuCheckReport>("gpu_check", { engine, allowPull, jobId, onReport: channel });
  },
};

export const GPU_SAMPLE_INTERVAL = 2_000;

// ───────────── Words ─────────────

// i18n-ignore: the APIs' own names, and a path
export const apiLabels: Record<GpuApiKind, string> = { cuda: "CUDA", directx: "DirectX 12", dri: "/dev/dri", vulkan: "Vulkan" };

export const readinessLabels: Record<GpuReadiness, string> = {
  get ready() { return t("gpus.readiness.ready", "Ready"); },
  get setup() { return t("gpus.readiness.setup", "Needs setup"); },
  get noGpu() { return t("gpus.readiness.noGpu", "No GPU"); },
  get unsupported() { return t("gpus.readiness.unsupported", "Not supported"); },
  get notRunning() { return t("gpus.readiness.notRunning", "Not running"); },
  get unknown() { return t("gpus.readiness.unknown", "Can't tell"); },
};

/** What a container's GPUs give it: "CUDA and DirectX 12", "DirectX 12", "CUDA". WSL Containers'
 * `--gpus all` (no driver) gives what the engine's row says it does. */
export function gpuReach(g: ContainerGpus, apis: GpuApiKind[] | undefined): string {
  switch (g.driver) {
    case "nvidia":
      return "CUDA";
    case "cdi":
      return Array.isArray(g.gpus) && g.gpus.some((id) => isCdiName(id) && !id.startsWith("nvidia.com/"))
        ? t("gpus.reach.cdiDevices", "CDI devices")
        : t("gpus.reach.cudaThroughCdi", "CUDA through CDI");
    case "directx":
      return "DirectX 12";
    case "dri":
      return "/dev/dri";
    default: {
      const names = (apis ?? []).filter((a) => a === "cuda" || a === "directx").map((a) => apiLabels[a]);
      return names.length ? names.reduce((first, second) => t("gpus.reach.both", "{{first}} and {{second}}", { first, second })) : "DirectX 12";
    }
  }
}

/** "every GPU", "2 GPUs", "GPU 0", as a sentence says it. */
export function gpusPhrase(gpus: Gpus): string {
  if (gpus === null) return t("gpus.phrase.noGpu", "no GPU");
  if (gpus === "all") return t("gpus.phrase.everyGpu", "every GPU");
  return gpusLabel(gpus);
}

/** "Every GPU", "2 GPUs", "GPU 0", "GPUs 0 and 1". */
export function gpusLabel(gpus: Gpus): string {
  if (gpus === null) return t("gpus.devices.none", "No GPU");
  if (gpus === "all") return t("gpus.devices.every", "Every GPU");
  if (typeof gpus === "number") return t("gpus.devices.count", { one: "{{count}} GPU", other: "{{count}} GPUs" }, { count: gpus });
  const names = gpus.map((g) => g.replace(/^nvidia\.com\/gpu=/, ""));
  const list = names.length === 1 ? names[0] : t("gpus.devices.list", "{{names}} and {{last}}", { names: names.slice(0, -1).join(", "), last: names[names.length - 1] });
  return t("gpus.devices.chosen", { one: "GPU {{names}}", other: "GPUs {{names}}" }, { count: names.length, names: list });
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

/** The chip's tooltip: "Every GPU, with CUDA and DirectX 12." */
export function chipTitle(g: ContainerGpus, apis: GpuApiKind[] | undefined): string {
  return t("gpus.chip.title", "{{gpus}}, with {{apis}}.", { gpus: gpusLabel(g.gpus), apis: gpuReach(g, apis) });
}

// ───────────── Queries ─────────────

/** This computer's GPUs, found once per launch. */
export function useGpuHost(enabled = true) {
  return useQuery({ queryKey: ["gpus", "host"], queryFn: gpuApi.host, enabled, staleTime: Infinity, refetchOnWindowFocus: false });
}

export const engineGpusKey = (engine: EngineKind) => [engine, "gpus", "engine"];

/** What an engine can do with this computer's GPUs. The backend keeps an answer for a minute. */
export function useEngineGpus(engine: EngineKind | null, enabled = true) {
  return useQuery({
    queryKey: engineGpusKey(engine ?? "wslc"),
    queryFn: () => gpuApi.engine(engine!),
    enabled: enabled && !!engine,
    staleTime: 60_000,
    refetchOnWindowFocus: false,
  });
}

/** A short, stable key for a set of ids (FNV-1a), so long lists don't make long query keys. */
export function idsKey(ids: string[]): string {
  let hash = 0x811c9dc5;
  for (const id of [...ids].sort()) {
    for (let i = 0; i < id.length; i++) hash = Math.imul(hash ^ id.charCodeAt(i), 0x01000193);
    hash = Math.imul(hash ^ 44, 0x01000193);
  }
  return `${ids.length}:${(hash >>> 0).toString(36)}`;
}

/**
 * Which of these containers have GPUs. A container's GPUs never change, and the backend inspects
 * each container once, so this asks again only when the set of containers changes.
 */
export function useContainersGpus(ids: string[]) {
  const engine = useActiveKind();
  const { connected } = useEngine();
  const key = useMemo(() => idsKey(ids), [ids]);
  const query = useQuery({
    queryKey: [engine, "gpus", "containers", key],
    queryFn: () => gpuApi.containers(engine, ids),
    enabled: connected && ids.length > 0,
    staleTime: Infinity,
    refetchOnWindowFocus: false,
    placeholderData: (previous) => previous,
  });
  const data = query.data;
  return useMemo(() => {
    const byId = new Map<string, ContainerGpus>();
    for (const g of data ?? []) byId.set(g.id, g);
    return (id: string) => byId.get(id) ?? [...byId.values()].find((g) => g.id.startsWith(id) || id.startsWith(g.id));
  }, [data]);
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
