import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Channel } from "@tauri-apps/api/core";
import { useEffect, useMemo, useState } from "react";
import {
  api,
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
import { usePageVisible } from "./queries";

/** Kubernetes apps on the Apps page (docs/app-model.md#kubernetes): the context, discovery, actions and permissions. */

/** What a watch of a context's pods tells the window (src-tauri/src/kube/watch.rs). */
export type KubeAppsWatch = { kind: "watching" } | { kind: "changed" } | { kind: "lost" };

/** The backend's Kubernetes commands; here rather than in api.ts so they load with the Apps page. */
export const kubeApi = {
  status: () => call<KubeStatus>("kube_status"),
  select: (context: string | null, namespace: string | null) => call<void>("kube_select", { context, namespace }),
  namespaces: (context: string) => call<string[]>("kube_namespaces", { context }),
  apps: (context: string, namespace: string | null) => call<KubeApps>("kube_apps", { context, namespace }),
  appsWatch: (context: string, namespace: string | null, jobId: string, onEvent: (event: KubeAppsWatch) => void) => {
    const channel = new Channel<KubeAppsWatch>();
    channel.onmessage = onEvent;
    return call<void>("kube_apps_watch", { context, namespace, jobId, onEvent: channel });
  },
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

/** How long Quayside's cluster's status is kept before a page that shows it reads it again. */
export const CLUSTER_STALE = 5 * 60_000;

/**
 * What every read of Quayside's cluster's status shares. Once read, the status stays for the session,
 * so the palette and an image's menus still have it after the page that read it closes.
 */
export const KUBE_CLUSTER_QUERY = { queryKey: KUBE_CLUSTER_KEY, queryFn: kubeApi.clusterStatus, gcTime: Infinity };

/**
 * Quayside's cluster. Read when something first shows it and kept: Quayside's own start, stop,
 * setup, reset, removal and recovery set it as they finish. With `poll` (Settings), it's read every
 * 2 s while the cluster starts, which can happen without Quayside (Start with Quayside, `quayside cluster start`).
 */
export function useKubeCluster({ poll = false }: { poll?: boolean } = {}) {
  return useQuery<KubeClusterStatus>({
    ...KUBE_CLUSTER_QUERY,
    staleTime: CLUSTER_STALE,
    refetchOnWindowFocus: false,
    refetchInterval: poll ? (q) => (q.state.data?.state === "starting" ? 2_000 : false) : false,
  });
}

/** The cluster's status as last read, for an image's menus, which read it only as they open (`refreshKubeCluster`). */
export function useKnownKubeCluster() {
  return useQuery<KubeClusterStatus>({ ...KUBE_CLUSTER_QUERY, enabled: false }).data;
}

/** The cluster's status for the palette: what a page read, or, when nothing has this session, read once as the palette opens. */
export function useKubeClusterOnce() {
  return useQuery<KubeClusterStatus>({ ...KUBE_CLUSTER_QUERY, staleTime: Infinity }).data;
}

/** Reads the cluster's status if it's older than `CLUSTER_STALE`: what a menu that offers something for it calls as it opens. */
export function refreshKubeCluster(client: ReturnType<typeof useQueryClient>) {
  void client.prefetchQuery({ ...KUBE_CLUSTER_QUERY, staleTime: CLUSTER_STALE });
}

export const KUBE_STATUS_KEY = ["kube", "status"] as const;

/** kubectl, its contexts and the one Quayside shows. Contexts change rarely, so this is read on demand. */
export function useKubeStatus() {
  return useQuery<KubeStatus>({ queryKey: KUBE_STATUS_KEY, queryFn: kubeApi.status, staleTime: 60_000 });
}

/**
 * How often a page reads a context's apps, each read two kubectl calls (the objects, and Warning
 * events): at most once a `gap` while pods keep changing, and once a `poll` while Quayside can't
 * watch them (docs/performance.md#kubernetes-apps).
 */
export interface KubeReads {
  gap: number;
  poll: number;
}

/** A Kubernetes app's page: 4 reads a minute at most, with the watch, 8 kubectl calls. */
export const APP_READS: KubeReads = { gap: 15_000, poll: 20_000 };
/** The Apps page: 3 reads a minute at most, 6 kubectl calls. */
export const LIST_READS: KubeReads = { gap: 20_000, poll: 30_000 };
/** With the watch up and no pod changing, the apps are read once a minute, for what changes without its pods, such as a Service. */
export const KUBE_SAFETY_READ = 60_000;

/** When to read a context's apps next: from the last read, whether the pods are watched, and when they last changed. */
export function nextKubeRead(read: number, watching: boolean, changed: number | null, reads: KubeReads): number {
  if (!watching) return read + reads.poll;
  if (changed !== null && changed > read) return Math.max(changed, read + reads.gap);
  return read + KUBE_SAFETY_READ;
}

/** Follows a context's pods while the page shows, and says whether it's watching and when they last changed. */
function useKubeWatch(context: string | null | undefined, namespace: string | null | undefined) {
  const visible = usePageVisible();
  const [watch, setWatch] = useState<{ watching: boolean; changed: number | null }>({ watching: false, changed: null });
  useEffect(() => {
    if (!context || !visible) return;
    const jobId = `kube-watch-${crypto.randomUUID()}`;
    let live = true;
    setWatch({ watching: false, changed: null });
    kubeApi
      .appsWatch(context, namespace ?? null, jobId, (event) => {
        if (!live) return;
        if (event.kind === "changed") setWatch((w) => ({ ...w, changed: Date.now() }));
        else setWatch((w) => ({ ...w, watching: event.kind === "watching" }));
      })
      // Without kubectl, or once the watch ends for good, the page reads on a timer.
      .catch(() => undefined)
      .finally(() => live && setWatch((w) => ({ ...w, watching: false })));
    return () => {
      live = false;
      void api.cancelJob(jobId).catch(() => undefined);
    };
  }, [context, namespace, visible]);
  return watch;
}

/**
 * A context's apps, in one namespace or all. Clusters send Quayside no events, so it watches the
 * context's pods while the page shows and reads the apps again when they change, at most once a
 * `reads.gap`, and once a minute besides; without a watch, once a `reads.poll`.
 */
export function useKubeApps(context: string | null | undefined, namespace: string | null | undefined, reads: KubeReads = LIST_READS) {
  const engine = useActiveKind();
  const client = useQueryClient();
  const key = useMemo(() => [engine, "kubeApps", context ?? null, namespace ?? null], [engine, context, namespace]);
  const query = useQuery<KubeApps>({
    queryKey: key,
    queryFn: () => kubeApi.apps(context!, namespace ?? null),
    enabled: !!context,
    staleTime: 3_000,
    retry: false,
    // Reads are timed here, and one is due at once when the window shows or live updates resume.
    refetchOnWindowFocus: false,
  });
  const { watching, changed } = useKubeWatch(context, namespace);
  const visible = usePageVisible();
  const read = Math.max(query.dataUpdatedAt, query.errorUpdatedAt);
  const { refetch } = query;
  const { gap, poll } = reads;
  useEffect(() => {
    if (!context || !visible || !read) return;
    const due = nextKubeRead(read, watching, changed, { gap, poll });
    const timer = window.setTimeout(() => {
      // A read already under way, or one since, sets the next.
      const now = client.getQueryState(key);
      if (now?.fetchStatus === "fetching" || Math.max(now?.dataUpdatedAt ?? 0, now?.errorUpdatedAt ?? 0) > read) return;
      void refetch({ cancelRefetch: false });
    }, Math.max(0, due - Date.now()));
    return () => window.clearTimeout(timer);
  }, [client, key, context, visible, read, watching, changed, gap, poll, refetch]);
  return query;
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
