import { CircleCheck, CircleDashed, CircleX, LoaderCircle, TriangleExclamationPoint } from "lucide-react";
import { containerLamp, type LampSpec } from "../components/status";
import type { AppContainer, AppModel } from "./api";
import { depthColumns } from "./graph";
import type { AppModelInfo } from "./models";

/** Reading the app model (docs/app-model.md) for the UI: containers in order, and lamps that know about roles. */

export const NOT_STARTED: LampSpec = { tone: "idle", label: "Not started", icon: CircleDashed };

export const ROLE_LABEL: Record<AppContainer["role"], string> = { main: "Main", init: "Init", sidecar: "Sidecar" };

/**
 * Every container in an app, by name, with each sidecar right after the main whose network it
 * shares, so a list reads the way the graph groups them.
 */
export function appContainers(app: Pick<AppModel, "workloads">): AppContainer[] {
  const all = app.workloads.flatMap((w) => w.containers).sort((a, b) => a.name.localeCompare(b.name));
  const sidecars = all.filter((c) => c.role === "sidecar" && c.sidecarOf && all.some((m) => m.name === c.sidecarOf));
  const out: AppContainer[] = [];
  for (const c of all) {
    if (sidecars.includes(c)) continue;
    out.push(c, ...sidecars.filter((s) => s.sidecarOf === c.name));
  }
  return out;
}

/** Kubernetes reasons that won't clear by themselves. */
const STUCK = new Set(["CrashLoopBackOff", "OOMKilled", "ImagePullBackOff", "ErrImagePull", "ErrImageNeverPull", "InvalidImageName", "CreateContainerConfigError", "CreateContainerError", "RunContainerError"]);
const WAITING: Record<string, string> = { ContainerCreating: "Creating", PodInitializing: "Initializing", Pending: "Pending" };

/** A container's lamp, read for its role: an init container completes or fails rather than stops. */
export function serviceLamp(c: Pick<AppContainer, "role" | "state" | "health" | "exitCode" | "reason">): LampSpec {
  if (!c.state) return NOT_STARTED;
  if (c.reason && STUCK.has(c.reason)) return { tone: "danger", label: c.reason, icon: CircleX };
  if (c.reason === "Unschedulable") return { tone: "warn", label: "Can't be scheduled", icon: TriangleExclamationPoint };
  if (c.reason === "Scaled to 0") return { tone: "idle", label: "Scaled to 0", icon: CircleDashed };
  if (c.state === "created" && c.reason) return { tone: "info", label: WAITING[c.reason] ?? c.reason, icon: LoaderCircle, spin: true };
  if (c.role === "init") {
    if (c.state === "running") return { tone: "info", label: "Running", icon: LoaderCircle, spin: true };
    if ((c.state === "exited" || c.state === "dead") && c.exitCode !== null) {
      return c.exitCode === 0 ? { tone: "ok", label: "Completed", icon: CircleCheck } : { tone: "danger", label: `Failed (exit ${c.exitCode})`, icon: CircleX };
    }
  }
  return containerLamp({ state: c.state, health: c.health });
}

/**
 * One lamp for a whole app. It's up when every main and sidecar runs (healthy where checked) and
 * every init container completed, so finished init containers never read as "partly running".
 */
export function appLamp(app: Pick<AppModel, "status">): LampSpec {
  const s = app.status;
  switch (s.phase) {
    case "missing":
      return { tone: "warn", label: "File missing", icon: TriangleExclamationPoint };
    case "notStarted":
      return NOT_STARTED;
    case "stopped":
      return { ...containerLamp({ state: "exited", health: null }), label: "Stopped" };
    case "failed":
      return { tone: "danger", label: "Init failed", icon: CircleX };
    case "unhealthy":
      return { tone: "danger", label: "Unhealthy", icon: TriangleExclamationPoint };
    case "starting":
      return { tone: "warn", label: "Starting", icon: LoaderCircle, spin: true };
    case "partial":
      return { tone: "warn", label: `${s.longRunningUp} of ${s.longRunning} running`, icon: CircleDashed };
    case "up":
      return containerLamp({ state: "running", health: null });
  }
}

/** Every main and sidecar is running (healthy or not), so Stop is the useful action. */
export function allRunning(app: Pick<AppModel, "workloads">): boolean {
  const long = app.workloads.flatMap((w) => w.containers).filter((c) => c.role !== "init");
  return long.length > 0 && long.every((c) => c.state === "running");
}

/** What a role means for this container, in a few words. */
export function roleNote(c: Pick<AppContainer, "role" | "sidecarOf">): string | null {
  if (c.role === "init") return "Runs once, before what waits on it";
  if (c.role === "sidecar") return c.sidecarOf ? `Shares ${c.sidecarOf}'s network` : "Shares another container's network";
  return null;
}

/** The last segment of a path, for chips: `C:\src\shop\data` → `data`. */
export function baseName(path: string): string {
  return path.replace(/[\\/]+$/, "").split(/[\\/]/).pop() || path;
}

export interface GraphBox {
  x: number;
  y: number;
  w: number;
  h: number;
}

export const APP_GRAPH = { w: 208, h: 92, colGap: 88, rowGap: 18, sideH: 46, sideGap: 8, indent: 20, modelH: 72 };

/** A model's node id in the app graph, apart from service names. */
export const modelNode = (key: string) => `model:${key}`;

/** The service of this app that serves a model, when Quayside runs Ollama in the app for it. */
function servingService(m: AppModelInfo, services: Set<string>): string | null {
  return m.servedBy?.kind === "ollama" && services.has(m.servedBy.service) ? m.servedBy.service : null;
}

/**
 * The app graph's layout: columns by dependency depth (init containers land left of what waits on
 * them), and each sidecar stacked under its main, indented, so the pair reads as one group. A model
 * the compose file declares (Compose `models:`) is a node its services wait on, right of the
 * app's Ollama service when that serves it.
 */
export function layoutAppGraph(app: Pick<AppModel, "workloads" | "edges" | "models">, size = APP_GRAPH) {
  const all = appContainers(app);
  const names = new Set(all.map((c) => c.name));
  const attached = (c: AppContainer) => c.role === "sidecar" && !!c.sidecarOf && c.sidecarOf !== c.name && names.has(c.sidecarOf);
  const placed = all.filter((c) => !attached(c));
  const placedNames = new Set(placed.map((c) => c.name));
  const deps = app.edges.filter((e) => e.kind === "dependsOn" && names.has(e.from) && names.has(e.to));
  const models = [...(app.models ?? [])].sort((a, b) => a.key.localeCompare(b.key));
  const usesOf = (service: string) => models.filter((m) => m.usedBy.includes(service)).map((m) => modelNode(m.key));
  const depth = depthColumns([
    ...placed.map((c) => ({ id: c.name, deps: [...deps.filter((e) => e.to === c.name && placedNames.has(e.from)).map((e) => e.from), ...usesOf(c.name)] })),
    ...models.map((m) => ({ id: modelNode(m.key), deps: [servingService(m, placedNames)].filter((s): s is string => !!s) })),
  ]);
  type Item = { kind: "container"; c: AppContainer } | { kind: "model"; m: AppModelInfo };
  const columns: Item[][] = [];
  for (const c of [...placed].sort((a, b) => a.name.localeCompare(b.name))) (columns[depth.get(c.name) ?? 0] ??= []).push({ kind: "container", c });
  for (const m of models) (columns[depth.get(modelNode(m.key)) ?? 0] ??= []).push({ kind: "model", m });
  const pos = new Map<string, GraphBox>();
  const sidecars: { main: string; side: string }[] = [];
  let height = 0;
  columns.forEach((col, ci) => {
    const x = ci * (size.w + size.colGap);
    let y = 0;
    for (const item of col) {
      if (item.kind === "model") {
        pos.set(modelNode(item.m.key), { x, y, w: size.w, h: size.modelH });
        y += size.modelH;
        height = Math.max(height, y);
        y += size.rowGap;
        continue;
      }
      const c = item.c;
      pos.set(c.name, { x, y, w: size.w, h: size.h });
      y += size.h;
      for (const s of all.filter((s) => attached(s) && s.sidecarOf === c.name)) {
        y += size.sideGap;
        pos.set(s.name, { x: x + size.indent, y, w: size.w - size.indent, h: size.sideH });
        sidecars.push({ main: c.name, side: s.name });
        y += size.sideH;
      }
      height = Math.max(height, y);
      y += size.rowGap;
    }
  });
  const used = columns.reduce((n, col, i) => (col?.length ? i + 1 : n), 0);
  return {
    containers: all,
    pos,
    deps: deps.map((e) => ({ from: e.from, to: e.to, condition: e.condition })),
    sidecars,
    models: models.map((m) => ({ id: modelNode(m.key), info: m })),
    /** From each model to the services that use it. */
    uses: models.flatMap((m) => m.usedBy.filter((u) => names.has(u)).map((u) => ({ from: modelNode(m.key), to: u }))),
    /** From the app's Ollama service to each model it serves. */
    serves: models.flatMap((m) => {
      const s = servingService(m, placedNames);
      return s ? [{ from: s, to: modelNode(m.key) }] : [];
    }),
    width: Math.max(size.w, used * (size.w + size.colGap) - size.colGap),
    height: Math.max(size.h, height),
  };
}
