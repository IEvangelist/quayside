import { Channel } from "@tauri-apps/api/core";
import { useQuery } from "@tanstack/react-query";
import { useMemo } from "react";
import { call, type EngineKind } from "./api";
import { useActiveKind, useEngine } from "./engine";
import { isCdiName, type GpuDriver, type Gpus } from "./gpuSpec";
import { t } from "./i18n";
import { formatList } from "./lists";
import type { StepStatus, TraceVerdict } from "./netdiag";

/**
 * GPUs for containers (`src-tauri/src/host/gpu.rs`, `src-tauri/src/engine/gpus.rs`). The Containers
 * list loads this at startup, so Check GPU lives in `gpuCheck.ts`, the GPUs' words, the Run dialog's
 * field and the Stats tab's samples in `gpuDetails.ts`, and the UI in components loaded on demand.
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
export { isCdiName } from "./gpuSpec";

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

// ───────────── Words ─────────────

// i18n-ignore: the APIs' own names, and a path
export const apiLabels: Record<GpuApiKind, string> = { cuda: "CUDA", directx: "DirectX 12", dri: "/dev/dri", vulkan: "Vulkan" };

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
      return names.length ? formatList(names) : "DirectX 12";
    }
  }
}

/** "Every GPU", "2 GPUs", "GPU 0", "GPUs 0 and 1". */
export function gpusLabel(gpus: Gpus): string {
  if (gpus === null) return t("gpus.devices.none", "No GPU");
  if (gpus === "all") return t("gpus.devices.every", "Every GPU");
  if (typeof gpus === "number") return t("gpus.devices.count", { one: "{{count}} GPU", other: "{{count}} GPUs" }, { count: gpus });
  const names = gpus.map((g) => g.replace(/^nvidia\.com\/gpu=/, ""));
  return t("gpus.devices.chosen", { one: "GPU {{names}}", other: "GPUs {{names}}" }, { count: names.length, names: formatList(names) });
}

/** The chip's tooltip: "Every GPU, with CUDA and DirectX 12." */
export function chipTitle(g: ContainerGpus, apis: GpuApiKind[] | undefined): string {
  return t("gpus.chip.title", "{{gpus}}, with {{apis}}.", { gpus: gpusLabel(g.gpus), apis: gpuReach(g, apis) });
}

// ───────────── Queries ─────────────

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
