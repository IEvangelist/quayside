import { useQuery } from "@tanstack/react-query";
import { Channel } from "@tauri-apps/api/core";
import { useSyncExternalStore } from "react";
import { call, type EngineErrorPayload, type EngineKind, type KubeClusterStatus } from "./api";
import { t } from "./i18n";
import { formatLocale } from "./locale";

/**
 * Quayside's cluster on any OS (docs/specs/w2-kube-everywhere.md): setting it up in a WSL distro or
 * in containers on Docker Engine or Podman, its k3s version and upgrades, and metrics-server.
 */

export type ClusterKind = "wsl" | "k3d";
export type SupportStatus = "supported" | "endsSoon" | "endOfLife";

/** A k3s release Quayside can run, with where upstream support for it stands. */
export interface VersionInfo {
  version: string;
  kubernetes: string;
  status: SupportStatus;
  endOfLife: string | null;
  released: string | null;
  default: boolean;
}

/** A port the k3d cluster's load balancer publishes on 127.0.0.1. */
export interface PortMap {
  host: number;
  cluster: number;
}

export interface SetupRequest {
  kind: ClusterKind;
  version: string;
  metrics: boolean;
  addContext: boolean;
  location: string | null;
  agents: number;
  ports: PortMap[];
}

export type PlanIcon = "download" | "create" | "volume" | "lock" | "kubeconfig" | "metrics" | "keep";

export interface PlanLine {
  icon: PlanIcon;
  text: string;
}

/** What setting up would change, before it does. */
export interface ClusterPlan {
  lines: PlanLine[];
  problems: string[];
  steps: { id: string; title: string }[];
  apiPort: number;
}

export type StepStatus = "running" | "done" | "skipped" | "warn" | "failed";

export type SetupEvent =
  | { kind: "steps"; steps: { id: string; title: string }[] }
  | { kind: "step"; id: string; status: StepStatus; summary: string | null; elapsedMs: number | null }
  | { kind: "log"; line: string };

export const clusterApi = {
  plan: (request: SetupRequest) => call<ClusterPlan>("kube_cluster_plan", { request }),
  setup: (request: SetupRequest, jobId: string, onEvent: (e: SetupEvent) => void) => call<KubeClusterStatus>("kube_cluster_setup", { request, jobId, onEvent: events(onEvent) }),
  upgrade: (version: string, jobId: string, onEvent: (e: SetupEvent) => void) => call<KubeClusterStatus>("kube_cluster_upgrade", { version, jobId, onEvent: events(onEvent) }),
  versions: () => call<VersionInfo[]>("kube_cluster_versions"),
  newer: () => call<string[]>("kube_cluster_newer"),
  metrics: (on: boolean, jobId: string, onOutput: (line: string) => void) => {
    const channel = new Channel<string>();
    channel.onmessage = onOutput;
    return call<KubeClusterStatus>("kube_cluster_metrics", { on, jobId, onOutput: channel });
  },
};

function events(onEvent: (e: SetupEvent) => void) {
  const channel = new Channel<SetupEvent>();
  channel.onmessage = onEvent;
  return channel;
}

/** The bundled version table. It never changes while Quayside runs. */
export function useClusterVersions() {
  return useQuery({ queryKey: ["kube", "clusterVersions"], queryFn: clusterApi.versions, staleTime: Infinity });
}

/** Releases k3s has out that are newer than Quayside's table, asked of update.k3s.io only when the version picker opens. */
export function useNewerReleases(open: boolean) {
  return useQuery({ queryKey: ["kube", "clusterNewer"], queryFn: clusterApi.newer, enabled: open, staleTime: 60 * 60_000, retry: false });
}

export const SUPPORT_LABEL: Record<SupportStatus, string> = {
  get supported() { return t("clusterSetup.supportLabel.supported", "Supported"); },
  get endsSoon() { return t("clusterSetup.supportLabel.endsSoon", "Support ends soon"); },
  get endOfLife() { return t("clusterSetup.supportLabel.endOfLife", "End of life"); },
};

/** "Supported until Oct 28, 2027", "Support ends Feb 28, 2027", "Ended Oct 27, 2026". */
export function supportLine(v: Pick<VersionInfo, "status" | "endOfLife">): string {
  if (!v.endOfLife) return SUPPORT_LABEL[v.status];
  const date = new Date(`${v.endOfLife}T00:00:00Z`).toLocaleDateString(formatLocale(), { year: "numeric", month: "short", day: "numeric", timeZone: "UTC" });
  switch (v.status) {
    case "supported":
      return t("clusterSetup.supportLine.until", "Supported until {{date}}", { date });
    case "endsSoon":
      return t("clusterSetup.supportLine.ends", "Support ends {{date}}", { date });
    default:
      return t("clusterSetup.supportLine.ended", "Support ended {{date}}", { date });
  }
}

/** "1 server", "1 server and 2 agents". */
export function nodesText(agents: number): string {
  return agents === 0 ? t("clusterSetup.nodesText.server", "1 server") : t("clusterSetup.nodesText.agents", { one: "1 server and {{count}} agent", other: "1 server and {{count}} agents" }, { count: agents });
}

/** The name a runtime goes by in a sentence. */
export function runtimeName(kind: ClusterKind, engine: EngineKind | null, names: Partial<Record<EngineKind, string>>): string {
  if (kind === "wsl") return t("clusterSetup.runtimeName.wsl", "a WSL distro");
  return engine ? t("clusterSetup.runtimeName.containersOn", "containers on {{engine}}", { engine: names[engine] ?? engine }) : t("clusterSetup.runtimeName.containers", "containers");
}

// ───────────── Setups and upgrades in flight ─────────────

export interface RunStep {
  id: string;
  title: string;
  status: StepStatus | "waiting";
  summary: string | null;
  elapsedMs: number | null;
  /** The latest line a tool printed while it runs. */
  last?: string;
}

/** A setup, upgrade or recovery, kept while it runs so its dialog or page can close and open again. */
export interface ClusterRun {
  key: "setup" | "upgrade" | "recover";
  title: string;
  jobId: string;
  steps: RunStep[];
  log: string[];
  status: "running" | "succeeded" | "failed" | "cancelled";
  error: EngineErrorPayload | null;
  startedAt: number;
}

const MAX_LOG = 200;
let runs: ClusterRun[] = [];
const listeners = new Set<() => void>();

function publish(next: ClusterRun[]) {
  runs = next;
  for (const listener of listeners) listener();
}

/** A setup event applied to its run. */
export function applySetupEvent(run: Pick<ClusterRun, "steps" | "log">, event: SetupEvent): Pick<ClusterRun, "steps" | "log"> {
  switch (event.kind) {
    case "steps":
      return { steps: event.steps.map((s) => ({ id: s.id, title: s.title, status: "waiting", summary: null, elapsedMs: null })), log: run.log };
    case "step":
      return { steps: run.steps.map((s) => (s.id === event.id ? { ...s, status: event.status, summary: event.summary, elapsedMs: event.elapsedMs } : s)), log: run.log };
    case "log":
      return { steps: run.steps.map((s) => (s.status === "running" ? { ...s, last: event.line.trim() } : s)), log: [...run.log, event.line].slice(-MAX_LOG) };
  }
}

/** How a step reads once the run has ended: one still running was cut short, and one waiting never ran. */
export function shownStepStatus(step: Pick<RunStep, "status">, run: Pick<ClusterRun, "status">): RunStep["status"] | "cancelled" {
  if (run.status === "running" || run.status === "succeeded") return step.status;
  if (step.status === "running") return run.status === "cancelled" ? "cancelled" : "failed";
  return step.status === "waiting" ? "skipped" : step.status;
}

/** One Activity line for a step that ended. */
export function runStepLine(step: RunStep): string | null {
  const time = step.elapsedMs != null ? ` (${t("clusterSetup.runStepLine.seconds", "{{seconds}} s", { seconds: (step.elapsedMs / 1000).toFixed(1) })})` : "";
  switch (step.status) {
    case "done":
      return `${step.title}${time}${step.summary ? `: ${step.summary}` : ""}`;
    case "warn":
      return `${step.title}${time}: ${step.summary ?? ""}`;
    case "skipped":
      return `${step.title}: ${step.summary ?? t("clusterSetup.runStepLine.skipped", "skipped")}`;
    case "failed":
      return `${t("clusterSetup.runStepLine.failed", "{{step}} failed", { step: step.title })}${time}${step.summary ? `: ${step.summary}` : ""}`;
    default:
      return null;
  }
}

export const clusterRuns = {
  list: () => runs,
  subscribe(listener: () => void) {
    listeners.add(listener);
    return () => void listeners.delete(listener);
  },
  start(key: ClusterRun["key"], title: string, jobId: string): ClusterRun {
    const run: ClusterRun = { key, title, jobId, steps: [], log: [], status: "running", error: null, startedAt: Date.now() };
    publish([run, ...runs.filter((r) => r.key !== key)]);
    return run;
  },
  event(jobId: string, event: SetupEvent) {
    publish(runs.map((r) => (r.jobId === jobId ? { ...r, ...applySetupEvent(r, event) } : r)));
  },
  finish(jobId: string, status: ClusterRun["status"], error: EngineErrorPayload | null = null) {
    publish(runs.map((r) => (r.jobId === jobId ? { ...r, status, error } : r)));
  },
  dismiss(key: ClusterRun["key"]) {
    publish(runs.filter((r) => r.key !== key || r.status === "running"));
  },
};

export function useClusterRun(key: ClusterRun["key"]): ClusterRun | undefined {
  const all = useSyncExternalStore(clusterRuns.subscribe, clusterRuns.list, clusterRuns.list);
  return all.find((r) => r.key === key);
}
