import { useQuery } from "@tanstack/react-query";
import { Channel } from "@tauri-apps/api/core";
import { call } from "./api";
import type { DiffLine } from "./ai";
import { t } from "./i18n";

/**
 * Helm releases in the cluster browser (docs/kubernetes.md#helm): each release's history, values
 * and manifest, read from Helm's own Secrets; upgrades, rollbacks, uninstalls and installs through
 * Quayside's pinned helm, each previewed as a diff of the rendered manifests first; Artifact Hub
 * search and Helm's repositories.
 */

export interface HelmStatus {
  path: string | null;
  version: string | null;
  ours: boolean;
  pinned: string;
  problem: string | null;
}

export interface HelmRevision {
  revision: number;
  status: string;
  chart: string | null;
  chartVersion: string | null;
  appVersion: string | null;
  updated: string | null;
  description: string | null;
}

export interface ManifestObject {
  kind: string;
  name: string;
  namespace: string | null;
  source: string | null;
}

export interface HelmReleaseDetail extends HelmRevision {
  name: string;
  namespace: string;
  notes: string | null;
  history: HelmRevision[];
  values: string;
  computed: string;
  manifest: string;
  objects: ManifestObject[];
  hasSchema: boolean;
}

export type ObjectChange = "changed" | "added" | "removed" | "unchanged";

export interface ObjectDiff extends ManifestObject {
  change: ObjectChange;
  added: number;
  removed: number;
  lines: DiffLine[];
}

/** What a change would do, before it does. */
export interface HelmPreview {
  objects: ObjectDiff[];
  chart: string | null;
  chartVersion: string | null;
  appVersion: string | null;
  revision: number | null;
  notes: string | null;
}

export interface ChangeRequest {
  namespace: string;
  release: string;
  chart: string;
  version: string | null;
  values: string;
  createNamespace: boolean;
}

export interface ChartInfo {
  name: string;
  version: string;
  appVersion: string | null;
  description: string | null;
  defaults: string;
  hasSchema: boolean;
}

export interface ValuesCheck {
  ok: boolean;
  problems: string[];
}

export interface ChartVersion {
  version: string;
  appVersion: string | null;
}

export interface HelmRepo {
  name: string;
  url: string;
}

export interface HubPackage {
  name: string;
  description: string | null;
  version: string | null;
  appVersion: string | null;
  stars: number;
  repo: string;
  repoUrl: string;
  repoDisplay: string | null;
  chart: string;
  needsRepo: boolean;
  official: boolean;
  verifiedPublisher: boolean;
  url: string;
}

function lines(onOutput: (line: string) => void) {
  const channel = new Channel<string>();
  channel.onmessage = onOutput;
  return channel;
}

export const helmApi = {
  status: () => call<HelmStatus>("helm_status"),
  get: (jobId: string, onOutput: (line: string) => void) => call<HelmStatus>("helm_get", { jobId, onOutput: lines(onOutput) }),
  release: (context: string, namespace: string, name: string, revision: number | null = null) => call<HelmReleaseDetail>("kube_helm_release", { context, namespace, name, revision }),
  upgradePreview: (context: string, request: ChangeRequest, jobId: string) => call<HelmPreview>("kube_helm_upgrade_preview", { context, request, jobId }),
  upgrade: (context: string, request: ChangeRequest, jobId: string, onOutput: (line: string) => void) => call<number>("kube_helm_upgrade", { context, request, jobId, onOutput: lines(onOutput) }),
  rollbackPreview: (context: string, namespace: string, name: string, revision: number) => call<HelmPreview>("kube_helm_rollback_preview", { context, namespace, name, revision }),
  rollback: (context: string, namespace: string, name: string, revision: number, jobId: string, onOutput: (line: string) => void) =>
    call<number>("kube_helm_rollback", { context, namespace, name, revision, jobId, onOutput: lines(onOutput) }),
  uninstall: (context: string, namespace: string, name: string, jobId: string, onOutput: (line: string) => void) =>
    call<void>("kube_helm_uninstall", { context, namespace, name, jobId, onOutput: lines(onOutput) }),
  installPreview: (context: string, request: ChangeRequest, jobId: string) => call<HelmPreview>("kube_helm_install_preview", { context, request, jobId }),
  install: (context: string, request: ChangeRequest, jobId: string, onOutput: (line: string) => void) => call<number>("kube_helm_install", { context, request, jobId, onOutput: lines(onOutput) }),
  chart: (chart: string, version: string | null) => call<ChartInfo>("helm_chart", { chart, version }),
  checkValues: (chart: string, version: string | null, values: string) => call<ValuesCheck>("helm_check_values", { chart, version, values }),
  chartVersions: (chart: string) => call<ChartVersion[]>("helm_chart_versions", { chart }),
  chartsNamed: (name: string) => call<string[]>("helm_charts_named", { name }),
  repos: () => call<HelmRepo[]>("helm_repos"),
  repoAdd: (name: string, url: string, jobId: string, onOutput: (line: string) => void) => call<HelmRepo[]>("helm_repo_add", { name, url, jobId, onOutput: lines(onOutput) }),
  repoRemove: (name: string) => call<HelmRepo[]>("helm_repo_remove", { name }),
  repoUpdate: (jobId: string, onOutput: (line: string) => void) => call<void>("helm_repo_update", { jobId, onOutput: lines(onOutput) }),
  hubSearch: (query: string) => call<HubPackage[]>("helm_hub_search", { query }),
};

export const HELM_STATUS_KEY = ["helm", "status"] as const;

export function useHelmStatus() {
  return useQuery({ queryKey: HELM_STATUS_KEY, queryFn: helmApi.status, staleTime: 5 * 60_000 });
}

export function useHelmRelease(context: string | null, namespace: string | null, name: string | null) {
  return useQuery({
    queryKey: ["kube", "helmRelease", context, namespace, name],
    queryFn: () => helmApi.release(context!, namespace!, name!),
    enabled: !!context && !!namespace && !!name,
    retry: false,
  });
}

export function useHelmRepos(enabled = true) {
  return useQuery({ queryKey: ["helm", "repos"], queryFn: helmApi.repos, enabled, retry: false, staleTime: 60_000 });
}

/** A lamp's tone for a release or revision status. */
export function statusTone(status: string): "ok" | "warn" | "danger" | "idle" | "info" {
  if (status === "deployed") return "ok";
  if (status === "failed") return "danger";
  if (status.startsWith("pending")) return "info";
  if (status === "superseded" || status === "uninstalled") return "idle";
  return "warn";
}

/** "2 changed, 1 added, 1 removed", or that nothing changes. */
export function changeSummary(objects: Pick<ObjectDiff, "change">[]): string {
  const count = (c: ObjectChange) => objects.filter((o) => o.change === c).length;
  const parts = [
    count("changed") && t("helm.changeSummary.changed", { one: "{{count}} changed", other: "{{count}} changed" }, { count: count("changed") }),
    count("added") && t("helm.changeSummary.added", { one: "{{count}} added", other: "{{count}} added" }, { count: count("added") }),
    count("removed") && t("helm.changeSummary.removed", { one: "{{count}} removed", other: "{{count}} removed" }, { count: count("removed") }),
  ].filter(Boolean);
  return parts.length ? parts.join(", ") : t("helm.changeSummary.nothing", "Nothing changes");
}

/** The chart reference to suggest for a release whose source Helm didn't record. */
export function suggestChart(chart: string | null, candidates: string[]): string {
  if (!chart) return "";
  return candidates.find((c) => c.endsWith(`/${chart}`)) ?? "";
}

/** A release name a chart's name makes: lowercase, letters, digits and hyphens. */
export function releaseNameFor(chart: string): string {
  const base = chart.split("/").pop() ?? chart;
  return base.toLowerCase().replace(/[^a-z0-9-]+/g, "-").replace(/^-+|-+$/g, "").slice(0, 53) || "release";
}

/** Why a release name won't do, or null when it will. */
export function releaseNameProblem(name: string): string | null {
  if (!name.trim()) return t("helm.releaseNameProblem.empty", "Enter a name.");
  if (name.length > 53) return t("helm.releaseNameProblem.tooLong", "Up to 53 characters.");
  if (!/^[a-z0-9]([a-z0-9.-]*[a-z0-9])?$/.test(name)) return t("helm.releaseNameProblem.characters", "Lowercase letters, digits, hyphens and dots, starting and ending with a letter or digit.");
  return null;
}
