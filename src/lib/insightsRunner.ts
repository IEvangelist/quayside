import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useQueryClient, type QueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useState } from "react";
import { toEngineError, type AppModel, type Container, type DiskUsage, type EngineKind, type EngineResources, type Image, type KubeApps, type Preflight } from "./api";
import { recordIpc } from "./diagnostics";
import { useActiveKind } from "./engine";
import { setInsights } from "./insights";
import { onInsightsRequest } from "./insightActions";
import { bindListener } from "./listen";
import type { NetOverview } from "./netdiag";
import { statsSnapshot, useContainers, useImages, usePageVisible, useStatsTrendVersion } from "./queries";

/**
 * Runs Quayside's insight detectors (src-tauri/src/insights) over what the app already has. Loaded
 * after startup, so it never weighs on first paint; lib/insights.ts holds what the UI reads.
 */
// ───────────── What the backend is sent ─────────────

/** Everything Quayside already has, in the shape the detectors read. Lists it hasn't read stay out. */
export function observe(engine: EngineKind, queryClient: QueryClient, containers: Container[], images: Image[] | undefined, stats = statsSnapshot(engine)) {
  const disk = queryClient.getQueryData<DiskUsage>([engine, "disk"]);
  const apps = queryClient.getQueryData<AppModel[]>([engine, "apps"]);
  const resources = queryClient.getQueryData<EngineResources>(["engine", "resources", engine]);
  const kube = observeKube(engine, queryClient);
  const live = new Set(containers.filter((c) => c.state === "running").map((c) => c.id));
  return {
    containers: containers.map((c) => ({
      id: c.id,
      name: c.name,
      image: c.image,
      state: c.state,
      health: c.health,
      status: c.status,
      ports: c.ports,
      composeProject: c.composeProject,
      composeService: c.composeService,
    })),
    images: images?.map((i) => ({ id: i.id, repository: i.repository, tag: i.tag, sizeBytes: i.sizeBytes, containers: i.containers })) ?? null,
    disk: disk?.categories ?? null,
    stats: stats
      .filter((s) => [...live].some((id) => id.startsWith(s.id) || s.id.startsWith(id)))
      .map((s) => ({ id: s.id, memoryLimit: s.memoryLimit, recent: s.recent.map(({ t, cpu, memory }) => ({ t, cpu, memory })), trend: s.trend.map(({ t, cpu, memory }) => ({ t, cpu, memory })) })),
    cpus: resources?.values.cpus ?? null,
    apps:
      apps || kube.length
        ? [
            ...(apps ?? []).map((a) => ({
              name: a.name,
              file: a.file,
              phase: a.status.phase,
              endpoints: a.endpoints,
              checks: (a.file ? queryClient.getQueryData<Preflight>([engine, "preflight", a.file])?.findings : undefined) ?? [],
              network: queryClient.getQueryData<NetOverview>([engine, "netdiag", "app", a.name])?.findings ?? [],
            })),
            ...kube,
          ]
        : null,
  };
}

/** Kubernetes apps the Apps page has listed, with what their containers and events say. */
function observeKube(engine: EngineKind, queryClient: QueryClient) {
  const seen = new Set<string>();
  return queryClient
    .getQueriesData<KubeApps>({ queryKey: [engine, "kubeApps"] })
    .flatMap(([, data]) => data?.apps ?? [])
    .filter((a) => a.kube && !seen.has(a.kube.id) && seen.add(a.kube.id))
    .map((a) => ({
      name: a.name,
      file: null,
      phase: a.status.phase,
      endpoints: [],
      checks: [],
      network: [],
      kube: {
        id: a.kube!.id,
        context: a.kube!.context,
        containers: a.workloads.flatMap((w) => w.containers.map((c) => ({ workload: w.name, name: c.name, reason: c.reason ?? null, restarts: c.restarts ?? null, exitCode: c.exitCode }))),
        events: a.kube!.events.filter((e) => e.warning).map((e) => ({ objectKind: e.objectKind, objectName: e.objectName, reason: e.reason, message: e.message, count: e.count })),
      },
    }));
}

export type Observed = ReturnType<typeof observe>;

async function detect(engine: EngineKind, observed: Observed): Promise<unknown> {
  const at = Date.now();
  const started = performance.now();
  try {
    const list = await invoke<unknown>("insights_detect", { engine, observed });
    recordIpc("insights_detect", at, performance.now() - started, null);
    return list;
  } catch (error) {
    const e = toEngineError(error);
    recordIpc("insights_detect", at, performance.now() - started, e);
    throw e;
  }
}

/** Caches whose new data can change an insight; reading them never fetches. */
const WATCHED = new Set(["disk", "apps", "preflight", "netdiag", "resources", "kubeApps", "imageUpdates"]);

/**
 * Keeps insights current: re-runs the detectors when what they read changes, only while the window
 * shows. Mount once, beside the routes. Costs no engine command of its own beyond inspecting a
 * container that's already in trouble (cached in the backend until its state changes). The Docker
 * API's endpoints change in the backend, which says so with an event.
 */
export function useInsightsRunner() {
  const engine = useActiveKind();
  const queryClient = useQueryClient();
  const containers = useContainers().data;
  const images = useImages().data;
  const visible = usePageVisible();
  const trend = useStatsTrendVersion();
  const [cached, setCached] = useState(0);
  const last = useRef("");

  useEffect(
    () =>
      queryClient.getQueryCache().subscribe((event) => {
        if (event.type !== "updated" || event.action.type !== "success") return;
        const key = event.query.queryKey;
        if (WATCHED.has(String(key[1])) && (key[0] === engine || key[2] === engine)) setCached((n) => n + 1);
      }),
    [queryClient, engine],
  );

  // An alert rule firing, or a change to the Docker API's endpoints, is news the lists don't carry.
  useEffect(() => {
    const rerun = () => {
      last.current = "";
      setCached((n) => n + 1);
    };
    const stopRequests = onInsightsRequest(rerun);
    const stopEndpoints = bindListener(listen("docker-api://status", rerun), "docker-api://status");
    return () => {
      stopRequests();
      stopEndpoints();
    };
  }, []);

  useEffect(() => {
    if (!containers || !visible) return;
    const observed = observe(engine, queryClient, containers, images);
    // Image update results live in the backend's own file; when they change, the detectors read them again.
    const signature = `${JSON.stringify(observed)}|${queryClient.getQueryState([engine, "imageUpdates"])?.dataUpdatedAt ?? 0}`;
    if (signature === last.current) return;
    const timer = window.setTimeout(() => {
      last.current = signature;
      detect(engine, observed).then(
        (list) => setInsights(engine, list),
        () => {
          // Try again with the next change.
          last.current = "";
        },
      );
    }, 400);
    return () => window.clearTimeout(timer);
  }, [engine, queryClient, containers, images, visible, trend, cached]);
}
/** Runs the detectors; renders nothing. A leaf of its own, so its updates re-render nothing else. */
export default function InsightsRunner(): null {
  useInsightsRunner();
  return null;
}
