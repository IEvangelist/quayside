import { useQuery } from "@tanstack/react-query";
import { Channel } from "@tauri-apps/api/core";
import { call, type EngineKind, type KubeClusterStatus, type KubeStatus } from "./api";
import type { ObjectDiff } from "./helm";
import { t } from "./i18n";

/**
 * Compose to Kubernetes (docs/compose-to-kubernetes.md): an app's compose file as Kubernetes
 * objects, with a parity report of what changes on the way; a plan that checks them with the
 * cluster first; deploying exactly what the plan showed; and saving them as a Kustomize folder.
 */

export type Verdict = "check" | "changed" | "leftOut" | "kept";
export type Role = "main" | "init" | "sidecar";
export type ImageHow = "import" | "push" | "asIs";

export interface ConvertChoices {
  namespace: string | null;
  /** An item's id to the id of the option picked. */
  picks: Record<string, string>;
  registry: string | null;
}

export interface ParityOption {
  id: string;
  label: string;
  hint: string | null;
  /** Why it can't be picked here, when it can't. */
  unavailable: string | null;
}

export interface ParityItem {
  id: string;
  feature: string;
  verdict: Verdict;
  title: string;
  detail: string;
  services: string[];
  options: ParityOption[];
  chosen: string | null;
}

export interface ConvertedObject {
  kind: string;
  apiVersion: string;
  name: string;
  file: string;
  services: string[];
  /** A Secret's values show as their size. */
  yaml: string;
}

export interface ObjectRef {
  kind: string;
  name: string;
}

export interface ConvertedService {
  name: string;
  k8sName: string;
  role: Role;
  runsIn: string[];
  image: string;
  build: boolean;
  written: string | null;
  objects: ObjectRef[];
  leftOut: string | null;
  items: string[];
}

export interface ImageNeed {
  service: string;
  local: string;
  image: string;
  how: ImageHow;
}

export interface FolderFile {
  path: string;
  objects: ObjectRef[];
  secret: boolean;
}

export interface Conversion {
  app: string;
  namespace: string;
  file: string;
  context: string | null;
  services: ConvertedService[];
  report: ParityItem[];
  objects: ConvertedObject[];
  files: FolderFile[];
  images: ImageNeed[];
  summary: { objects: number; check: number; changed: number; leftOut: number; kept: number };
}

export interface ImageStep extends ImageNeed {
  buildFirst: boolean;
}

export interface DeployPlan {
  id: string;
  app: string;
  context: string;
  namespace: string;
  objects: ObjectDiff[];
  /** `server`: a dry run on the cluster; `local`: the namespace isn't there yet. */
  checked: "server" | "local";
  images: ImageStep[];
  replaces: string[];
  restarts: string[];
  summary: string;
}

export interface Deployed {
  appId: string;
  context: string;
  namespace: string;
  ready: boolean;
  waiting: string[];
}

export interface SavedFolder {
  folder: string;
  written: string[];
  /** Files that are there and differ: nothing was written, and replacing them needs a yes. */
  held: string[];
  same: string[];
}

/** Quayside's own cluster, as a context. */
export const OWN_CONTEXT = "quayside";

/** Deploy output arrives gathered, at most a batch every 100 ms, so a fast build updates its job once a batch. */
function lines(onOutput: (line: string) => void) {
  const channel = new Channel<string[]>();
  channel.onmessage = (batch) => batch.forEach(onOutput);
  return channel;
}

export const convertApi = {
  preview: (engine: EngineKind | null, file: string, choices: ConvertChoices, context: string | null) => call<Conversion>("kube_convert_preview", { engine, file, choices, context }),
  plan: (engine: EngineKind | null, file: string, choices: ConvertChoices, context: string, jobId: string) => call<DeployPlan>("kube_convert_plan", { engine, file, choices, context, jobId }),
  deploy: (planId: string, jobId: string, onOutput: (line: string) => void) => call<Deployed>("kube_convert_deploy", { planId, jobId, onOutput: lines(onOutput) }),
  save: (engine: EngineKind | null, file: string, choices: ConvertChoices, context: string | null, folder: string, overwrite: boolean) =>
    call<SavedFolder>("kube_convert_save", { engine, file, choices, context, folder, overwrite }),
};

/** The conversion for these choices. It reads files and nothing changes, so it runs on demand and is never polled. */
export function useConversion(engine: EngineKind | null, file: string | null | undefined, choices: ConvertChoices, context: string | null, enabled = true) {
  return useQuery({
    queryKey: ["convert", engine, file ?? null, choices, context],
    queryFn: () => convertApi.preview(engine, file!, choices, context),
    enabled: !!file && enabled,
    staleTime: 60_000,
    retry: false,
    placeholderData: (previous) => previous,
  });
}

/** Where the preview page for an app is. */
export function convertHref(app: string): string {
  return `/apps/${encodeURIComponent(app)}/kubernetes`;
}

/** "a, b and c". */
export function listOf(items: string[]): string {
  if (items.length <= 1) return items.join("");
  return t("convert.listOf.and", "{{items}} and {{last}}", { items: items.slice(0, -1).join(", "), last: items[items.length - 1] });
}

/** "3 to check, 8 that change": what the report says, most pressing first, leaving out what's zero. */
export function reportSummary(s: Conversion["summary"]): string {
  const parts = [
    s.check && t("convert.reportSummary.check", { one: "{{count}} to check", other: "{{count}} to check" }, { count: s.check }),
    s.changed && t("convert.reportSummary.changed", { one: "{{count}} that change", other: "{{count}} that change" }, { count: s.changed }),
    s.leftOut && t("convert.reportSummary.leftOut", { one: "{{count}} left out", other: "{{count}} left out" }, { count: s.leftOut }),
    s.kept && t("convert.reportSummary.kept", { one: "{{count}} kept", other: "{{count}} kept" }, { count: s.kept }),
  ].filter(Boolean);
  return parts.length ? parts.join(", ") : t("convert.reportSummary.nothing", "Nothing changes meaning");
}

/** A namespace name, or why it isn't one. */
export function namespaceProblem(ns: string): string | null {
  if (!ns.trim()) return t("convert.namespaceProblem.empty", "Enter a namespace.");
  if (ns.length > 63) return t("convert.namespaceProblem.tooLong", "Up to 63 characters.");
  if (!/^[a-z0-9]([a-z0-9-]*[a-z0-9])?$/.test(ns)) return t("convert.namespaceProblem.characters", "Lowercase letters, digits and dashes, starting and ending with a letter or digit.");
  return null;
}

/** The picks with one item's choice changed. */
export function withPick(choices: ConvertChoices, item: string, option: string): ConvertChoices {
  return { ...choices, picks: { ...choices.picks, [item]: option } };
}

/** A cluster the app can go to: Quayside's own, or a context in your kubeconfig. */
export interface DeployTarget {
  /** The context, as the backend takes it: `quayside` for Quayside's cluster. */
  id: string;
  label: string;
  hint: string;
  own: boolean;
  /** Why deploying there can't start now, when it can't. */
  blocked: string | null;
}

const OWN_STATE: Record<KubeClusterStatus["state"], string> = {
  get running() { return t("convert.ownState.running", "Running"); },
  get starting() { return t("convert.ownState.starting", "Starting"); },
  get stopped() { return t("convert.ownState.stopped", "Stopped"); },
  get failed() { return t("convert.ownState.failed", "Didn't start"); },
  get notInstalled() { return t("convert.ownState.notInstalled", "Not set up"); },
};

/**
 * Where the app can be deployed: Quayside's cluster once it's set up, then every kubeconfig
 * context (Quayside's own context only once, as its cluster).
 */
export function deployTargets(status: KubeStatus | undefined, cluster: KubeClusterStatus | undefined): DeployTarget[] {
  const list: DeployTarget[] = [];
  const own = cluster && cluster.support === "available" && cluster.state !== "notInstalled" ? cluster : null;
  if (own) {
    const blocked =
      own.state === "running"
        ? !own.kubectl && !status?.kubectl
          ? t("convert.deployTarget.needsKubectl", "Quayside needs kubectl to deploy. Get it in Settings > Kubernetes.")
          : null
        : own.state === "starting"
          ? t("convert.deployTarget.ownStarting", "Quayside's cluster is starting.")
          : t("convert.deployTarget.ownNotRunning", "Quayside's cluster isn't running. Start it first.");
    list.push({ id: OWN_CONTEXT, label: t("convert.deployTarget.ownCluster", "Quayside's cluster"), hint: OWN_STATE[own.state], own: true, blocked });
  }
  for (const c of status?.contexts ?? []) {
    if (own && c.name === OWN_CONTEXT) continue;
    list.push({ id: c.name, label: c.name, hint: c.server ?? c.cluster ?? "", own: false, blocked: status?.kubectl ? null : (status?.problem ?? t("convert.deployTarget.noKubectl", "Quayside works with Kubernetes through kubectl, and it isn't on PATH.")) });
  }
  return list;
}

/** The cluster to start with: Quayside's while it runs, else the context the Apps page shows, else kubectl's current one. */
export function defaultTarget(targets: DeployTarget[], status: KubeStatus | undefined): DeployTarget | null {
  const own = targets.find((t) => t.own);
  if (own && !own.blocked) return own;
  return targets.find((t) => t.id === status?.context) ?? targets.find((t) => t.id === status?.current) ?? targets[0] ?? null;
}
