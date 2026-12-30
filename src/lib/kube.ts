import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Channel } from "@tauri-apps/api/core";
import {
  call,
  type AppModel,
  type AppWorkload,
  type CanI,
  type CanIAnswer,
  type EngineKind,
  type HelmRelease,
  type KubeApps,
  type KubeClusterStatus,
  type KubeEvent,
  type KubeForward,
  type KubeObjectList,
  type KubeOp,
  type KubeResourceKind,
  type KubeStatus,
  type LogLine,
  type ResetLevel,
  type TerminalEvent,
} from "./api";
import type { DiffLine } from "./ai";
import { useActivity, type JobSubject } from "./activity";
import { useActiveKind } from "./engine";
import { t } from "./i18n";
import type { FeedSpec } from "./logquery";

/** Kubernetes apps on the Apps page (docs/app-model.md#kubernetes): the context, discovery, actions and permissions. */

/** The backend's Kubernetes commands; here rather than in api.ts so they load with the Apps page. */
export const kubeApi = {
  status: () => call<KubeStatus>("kube_status"),
  select: (context: string | null, namespace: string | null) => call<void>("kube_select", { context, namespace }),
  namespaces: (context: string) => call<string[]>("kube_namespaces", { context }),
  apps: (context: string, namespace: string | null) => call<KubeApps>("kube_apps", { context, namespace }),
  job: (context: string, op: KubeOp, jobId: string, onOutput: (line: string) => void) => {
    const channel = new Channel<string>();
    channel.onmessage = onOutput;
    return call<void>("kube_job", { context, op, jobId, onOutput: channel });
  },
  canI: (context: string, namespace: string, checks: CanI[]) => call<CanIAnswer[]>("kube_can_i", { context, namespace, checks }),
  followLogs: (context: string, namespace: string, pod: string, container: string, tail: number, jobId: string, onLines: (lines: LogLine[]) => void, view?: FeedSpec) => {
    const channel = new Channel<LogLine[]>();
    channel.onmessage = onLines;
    return call<void>("kube_logs_follow", { context, namespace, pod, container, tail, jobId, onLines: channel, view: view ?? null });
  },
  terminalOpen: (context: string, namespace: string, pod: string, container: string, sessionId: string, cols: number, rows: number, onEvent: (event: TerminalEvent) => void) => {
    const channel = new Channel<TerminalEvent>();
    channel.onmessage = onEvent;
    return call<void>("kube_terminal_open", { context, namespace, pod, container, sessionId, cols, rows, onEvent: channel });
  },
  forwardStart: (context: string, namespace: string, target: string, remotePort: number, localPort: number | null) =>
    call<KubeForward>("kube_forward_start", { context, namespace, target, remotePort, localPort }),
  forwardStop: (id: string) => call<boolean>("kube_forward_stop", { id }),
  clusterStatus: () => call<KubeClusterStatus>("kube_cluster_status"),
  clusterStart: (jobId: string, onOutput: (line: string) => void) => call<KubeClusterStatus>("kube_cluster_start", { jobId, onOutput: lines(onOutput) }),
  clusterStop: () => call<KubeClusterStatus>("kube_cluster_stop"),
  clusterReset: (level: ResetLevel, jobId: string, onOutput: (line: string) => void) => call<KubeClusterStatus>("kube_cluster_reset", { level, jobId, onOutput: lines(onOutput) }),
  clusterRemove: () => call<KubeClusterStatus>("kube_cluster_remove"),
  clusterSet: (change: { addContext?: boolean; startWithQuayside?: boolean; startOnOpen?: boolean }) => call<KubeClusterStatus>("kube_cluster_set", change),
  clusterLoadImage: (engine: EngineKind, image: string, jobId: string, onOutput: (line: string) => void) =>
    call<void>("kube_cluster_load_image", { engine, image, jobId, onOutput: lines(onOutput) }),
  kubectlInstall: (jobId: string, onOutput: (line: string) => void) => call<KubeClusterStatus>("kubectl_install", { jobId, onOutput: lines(onOutput) }),
  kinds: (context: string) => call<KubeResourceKind[]>("kube_kinds", { context }),
  objects: (context: string, resource: string, namespace: string | null) => call<KubeObjectList>("kube_objects", { context, resource, namespace }),
  objectYaml: (context: string, resource: string, namespace: string | null, name: string, reveal: boolean) =>
    call<string>("kube_object_yaml", { context, resource, namespace, name, reveal }),
  objectDescribe: (context: string, resource: string, namespace: string | null, name: string) => call<string>("kube_object_describe", { context, resource, namespace, name }),
  objectEvents: (context: string, namespace: string | null, kind: string, name: string) => call<KubeEvent[]>("kube_object_events", { context, namespace, kind, name }),
  objectPreview: (context: string, yaml: string) => call<DiffLine[]>("kube_object_preview", { context, yaml }),
  objectReplace: (context: string, yaml: string) => call<string>("kube_object_replace", { context, yaml }),
  objectDelete: (context: string, resource: string, namespace: string | null, name: string) => call<string>("kube_object_delete", { context, resource, namespace, name }),
  helmReleases: (context: string, namespace: string | null) => call<HelmRelease[]>("kube_helm_releases", { context, namespace }),
};

function lines(onOutput: (line: string) => void) {
  const channel = new Channel<string>();
  channel.onmessage = onOutput;
  return channel;
}

export const KUBE_CLUSTER_KEY = ["kube", "cluster"] as const;

/** Quayside's own cluster. Polls while it starts. */
export function useKubeCluster() {
  return useQuery<KubeClusterStatus>({
    queryKey: KUBE_CLUSTER_KEY,
    queryFn: kubeApi.clusterStatus,
    staleTime: 5_000,
    refetchInterval: (q) => (q.state.data?.state === "starting" ? 2_000 : 30_000),
  });
}

export const KUBE_STATUS_KEY = ["kube", "status"] as const;

/** kubectl, its contexts and the one Quayside shows. Contexts change rarely, so this is read on demand. */
export function useKubeStatus() {
  return useQuery<KubeStatus>({ queryKey: KUBE_STATUS_KEY, queryFn: kubeApi.status, staleTime: 60_000 });
}

/** A context's apps, in one namespace or all. Clusters send Quayside no events, so this polls while it's on screen. */
export function useKubeApps(context: string | null | undefined, namespace: string | null | undefined, every = 10_000) {
  const engine = useActiveKind();
  return useQuery<KubeApps>({
    queryKey: [engine, "kubeApps", context ?? null, namespace ?? null],
    queryFn: () => kubeApi.apps(context!, namespace ?? null),
    enabled: !!context,
    refetchInterval: every,
    staleTime: 3_000,
    retry: false,
  });
}

export function kubeHref(app: Pick<AppModel, "name" | "kube">): string {
  return `/apps/k8s/${encodeURIComponent(app.kube?.namespace ?? "")}/${encodeURIComponent(app.name)}`;
}

/** A workload's object name: `web` for `web (statefulset)`, which tells two kinds of one name apart in an app. */
export function objectName(workload: string): string {
  return workload.split(" (")[0];
}

const RESOURCE: Record<string, string> = {
  Deployment: "deployments.apps",
  StatefulSet: "statefulsets.apps",
  DaemonSet: "daemonsets.apps",
  Job: "jobs.batch",
  Pod: "pods",
};

export const canRestart = (w: Pick<AppWorkload, "kind">) => w.kind === "Deployment" || w.kind === "StatefulSet" || w.kind === "DaemonSet";
export const canScale = (w: Pick<AppWorkload, "kind">) => w.kind === "Deployment" || w.kind === "StatefulSet";

export type KubeVerb = "restart" | "scale" | "delete" | "logs" | "exec" | "forward";

/** The `kubectl auth can-i` checks behind each action, for the kinds in an app. */
export function permissionChecks(app: Pick<AppModel, "workloads">): { action: KubeVerb; kind: string | null; check: CanI }[] {
  const kinds = [...new Set(app.workloads.map((w) => w.kind).filter((k): k is string => !!k && k in RESOURCE))];
  return [
    ...kinds.filter((k) => canRestart({ kind: k })).map((k) => ({ action: "restart" as const, kind: k, check: { verb: "patch", resource: RESOURCE[k] } })),
    ...kinds.filter((k) => canScale({ kind: k })).map((k) => ({ action: "scale" as const, kind: k, check: { verb: "patch", resource: `${RESOURCE[k]}/scale` } })),
    ...kinds.map((k) => ({ action: "delete" as const, kind: k, check: { verb: "delete", resource: RESOURCE[k] } })),
    { action: "logs", kind: null, check: { verb: "get", resource: "pods/log" } },
    { action: "exec", kind: null, check: { verb: "create", resource: "pods/exec" } },
    { action: "forward", kind: null, check: { verb: "create", resource: "pods/portforward" } },
  ];
}

/** Why an action isn't allowed, or null when it is (or isn't known yet). */
export type Permission = (action: KubeVerb, kind?: string | null) => string | null;

export function readPermissions(checks: ReturnType<typeof permissionChecks>, answers: CanIAnswer[] | undefined): Permission {
  return (action, kind = null) => {
    if (!answers) return null;
    const i = checks.findIndex((c) => c.action === action && (c.kind === null || kind === null || c.kind === kind));
    const answer = i >= 0 ? answers[i] : undefined;
    return answer && !answer.allowed ? (answer.reason ?? t("kube.readPermissions.notAllowed", "This account isn't allowed to do that.")) : null;
  };
}

/** What the account may do in an app's namespace, checked once when the app is opened. */
export function useKubePermissions(app: AppModel | undefined): Permission {
  const checks = app ? permissionChecks(app) : [];
  const context = app?.kube?.context;
  const namespace = app?.kube?.namespace;
  const answers = useQuery<CanIAnswer[]>({
    queryKey: ["kube", "canI", context, namespace, checks.map((c) => `${c.check.verb} ${c.check.resource}`).join(",")],
    queryFn: () => kubeApi.canI(context!, namespace!, checks.map((c) => c.check)),
    enabled: !!context && !!namespace && checks.length > 0,
    staleTime: 5 * 60_000,
    retry: false,
  });
  return readPermissions(checks, answers.data);
}

/** What a Kubernetes app's jobs work on, `app.kube.id` on a context, so its page shows them whichever screen started them. */
export const kubeSubject = (context: string, id: string) => `kube:${context}/${id}`;

/** Kubernetes actions run as Activity jobs, like Compose apps' do; `subject` says what they act on, for the app's lamp. */
export function useKubeJob() {
  const engine = useActiveKind();
  const { runTask } = useActivity();
  return (context: string, op: KubeOp, title: string, done: string, options: { href?: string; subject?: JobSubject } = {}) =>
    runTask(
      engine,
      title,
      (id, onOutput) => kubeApi.job(context, op, id, onOutput),
      {
        title: done,
        action: options.href ? { label: t("kube.kubeJob.viewApp", "View App"), href: options.href } : undefined,
        invalidate: ["kubeApps"],
      },
      options.subject,
    );
}

/** Saves the context and namespace, and shows them. */
export function useKubeSelect() {
  const queryClient = useQueryClient();
  return async (context: string | null, namespace: string | null) => {
    await kubeApi.select(context, namespace);
    queryClient.setQueryData<KubeStatus>(KUBE_STATUS_KEY, (s) => (s ? { ...s, context, namespace } : s));
  };
}

/** `2026-12-20T16:05:00Z` → "3m ago". */
export function since(iso: string | null, now = Date.now()): string {
  if (!iso) return "";
  const ms = now - Date.parse(iso);
  if (!Number.isFinite(ms)) return "";
  const s = Math.max(0, Math.round(ms / 1000));
  if (s < 60) return t("kube.sinceAgo.seconds", "{{count}}s ago", { count: s });
  if (s < 3600) return t("kube.sinceAgo.minutes", "{{count}}m ago", { count: Math.round(s / 60) });
  if (s < 86_400) return t("kube.sinceAgo.hours", "{{count}}h ago", { count: Math.round(s / 3600) });
  return t("kube.sinceAgo.days", "{{count}}d ago", { count: Math.round(s / 86_400) });
}
