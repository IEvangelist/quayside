import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Channel } from "@tauri-apps/api/core";
import { useCallback } from "react";
import { call, type EngineErrorPayload, type KubeClusterStatus, type KubeReach, type KubeStatus } from "./api";
import { useActivity } from "./activity";
import { clusterRuns, runStepLine, type ClusterRun, type SetupEvent } from "./clusterSetup";
import { useActiveKind } from "./engine";
import { useT, type Translate } from "./i18n";
import { KUBE_CLUSTER_KEY, KUBE_STATUS_KEY, kubeApi } from "./kube";

/**
 * A cluster kubectl can't reach (docs/specs/kube-recovery.md): why, from kubectl's error as the
 * backend reads it, and for Quayside's own cluster, what's wrong with it and the run that brings it
 * back. Nothing here polls: the cluster's status is read once, when kubectl fails.
 */

/** Start the cluster (making its network again when a prune took it), or make it again, empty. */
export type Recovery = "start" | "reset";

export const recoveryApi = {
  recover: (recovery: Recovery, jobId: string, onEvent: (e: SetupEvent) => void) => {
    const channel = new Channel<SetupEvent>();
    channel.onmessage = onEvent;
    return call<KubeClusterStatus>("kube_cluster_recover", { recovery, jobId, onEvent: channel });
  },
};

/** The context Quayside's cluster goes by in the kubeconfig (`CONTEXT` in src-tauri/src/kube/cluster.rs). */
export const QUAYSIDE_CONTEXT = "quayside";

/** Why kubectl couldn't reach the cluster, or null when it reached it and the cluster said no, or it failed some other way. */
export function reachOf(error: unknown): KubeReach | null {
  const e = error as Partial<EngineErrorPayload> | null | undefined;
  return e?.code === "unreachable" && e.reach ? e.reach : null;
}

/** `https://127.0.0.1:6443` → `127.0.0.1:6443`, for a context whose error didn't name its address. */
export function addressOf(server: string | null | undefined): string | null {
  if (!server) return null;
  try {
    const url = new URL(server);
    return url.port ? url.host : `${url.hostname}:${url.protocol === "http:" ? 80 : 443}`;
  } catch {
    return null;
  }
}

/** Where a context points, from kubectl's own list. */
export function serverOf(status: KubeStatus | undefined, context: string | null): string | null {
  return addressOf(status?.contexts.find((c) => c.name === context)?.server);
}

/**
 * What kubectl's error means, in a heading and a sentence, for a cluster Quayside didn't make.
 * `server` is where the context points, for an error that didn't name its address.
 */
export function reachText(t: Translate, reach: KubeReach, context: string, server: string | null): { title: string; body: string } {
  const address = reach.address ?? server;
  switch (reach.kind) {
    case "refused":
      return {
        title: address
          ? t("kubeRecovery.reach.refused.title", "Nothing answers at {{address}}", { address })
          : t("kubeRecovery.reach.refused.titleUnknown", "Nothing answers at {{context}}'s address", { context }),
        body: t("kubeRecovery.reach.refused.body", "The cluster may be stopped, or this context points at an old address."),
      };
    case "timeout":
      return {
        title: address
          ? t("kubeRecovery.reach.timeout.title", "{{address}} didn't answer in time", { address })
          : t("kubeRecovery.reach.timeout.titleUnknown", "{{context}} didn't answer in time", { context }),
        body: t("kubeRecovery.reach.timeout.body", "The cluster may be busy or starting, or this network can't reach it. A VPN or firewall can be in the way."),
      };
    case "noRoute":
      return {
        title: address
          ? t("kubeRecovery.reach.noRoute.title", "No route to {{address}}", { address })
          : t("kubeRecovery.reach.noRoute.titleUnknown", "No route to {{context}}'s address", { context }),
        body: t("kubeRecovery.reach.noRoute.body", "The cluster may be on a network this computer isn't connected to, such as a VPN."),
      };
    case "certificate":
      return {
        title: address
          ? t("kubeRecovery.reach.certificate.title", "{{address}} has a certificate this context doesn't trust", { address })
          : t("kubeRecovery.reach.certificate.titleUnknown", "The cluster has a certificate {{context}} doesn't trust", { context }),
        body: t(
          "kubeRecovery.reach.certificate.body",
          "If the cluster was made again, its kubeconfig needs the new certificate authority. Get a fresh kubeconfig from the tool that made the cluster.",
        ),
      };
    case "credentials":
      return {
        title: t("kubeRecovery.reach.credentials.title", "The cluster refused {{context}}'s credentials", { context }),
        body: t("kubeRecovery.reach.credentials.body", "They may have expired. Sign in again with the tool that made this context, such as az, aws or gcloud, then try again."),
      };
    case "dns":
      return {
        title: reach.host
          ? t("kubeRecovery.reach.dns.title", "{{host}} doesn't resolve to an address", { host: reach.host })
          : t("kubeRecovery.reach.dns.titleUnknown", "{{context}}'s cluster name doesn't resolve to an address", { context }),
        body: t("kubeRecovery.reach.dns.body", "The cluster may be gone, or it's only reachable on another network, such as a VPN."),
      };
    case "closed":
      return {
        title: address
          ? t("kubeRecovery.reach.closed.title", "The connection to {{address}} closed", { address })
          : t("kubeRecovery.reach.closed.titleUnknown", "The connection to {{context}}'s cluster closed", { context }),
        body: t("kubeRecovery.reach.closed.body", "The cluster may be starting, or a load balancer in front of it has nothing to send it to."),
      };
  }
}

/** Whether the cluster can start as it is: not when parts of it, or its distro, are gone. */
export function canStart(s: Pick<KubeClusterStatus, "state" | "damage">): boolean {
  return (s.state === "stopped" || s.state === "failed") && s.damage?.kind !== "parts" && s.damage?.kind !== "unregistered";
}

/**
 * Quayside's cluster as it is when kubectl can't reach it, read once: no timer, so the page waits
 * without polling. A run's result, or Settings', lands in the same cache entry.
 */
export function useClusterWhenUnreachable(enabled: boolean) {
  return useQuery<KubeClusterStatus>({ queryKey: KUBE_CLUSTER_KEY, queryFn: kubeApi.clusterStatus, staleTime: 5_000, refetchInterval: false, enabled });
}

/** Which recovery each run is, by its job, so the page names what's happening. */
const recoveries = new Map<string, Recovery>();

export function recoveryOf(run: Pick<ClusterRun, "jobId">): Recovery {
  return recoveries.get(run.jobId) ?? "start";
}

/** Starts Quayside's cluster or makes it again as an Activity job, its steps kept under the `recover` run for the page to show. */
export function useRecover() {
  const t = useT();
  const { runTask } = useActivity();
  const engine = useActiveKind();
  const client = useQueryClient();
  return useCallback(
    (recovery: Recovery, title: string, done: string) => {
      client.setQueryData<KubeClusterStatus>(KUBE_CLUSTER_KEY, (s) => (s ? { ...s, state: "starting", error: null } : s));
      runTask(
        engine ?? "wslc",
        title,
        async (jobId, onOutput) => {
          recoveries.set(jobId, recovery);
          clusterRuns.start("recover", title, jobId);
          try {
            const status = await recoveryApi.recover(recovery, jobId, (event) => {
              clusterRuns.event(jobId, event);
              if (event.kind === "step" && event.status !== "running") {
                const step = clusterRuns.list().find((r) => r.jobId === jobId)?.steps.find((s) => s.id === event.id);
                const line = step && runStepLine(step);
                if (line) onOutput(line);
              } else if (event.kind === "log") {
                onOutput(event.line);
              }
            });
            clusterRuns.finish(jobId, "succeeded");
            client.setQueryData(KUBE_CLUSTER_KEY, status);
            void client.invalidateQueries({ queryKey: KUBE_STATUS_KEY });
            // The API server answers now, so the Kubernetes page loads.
            void client.invalidateQueries({ queryKey: ["kube", "kinds"] });
            void client.invalidateQueries({ queryKey: ["kube", "namespaces"] });
          } catch (e) {
            const error = e as EngineErrorPayload;
            clusterRuns.finish(jobId, error.code === "cancelled" ? "cancelled" : "failed", error);
            void client.invalidateQueries({ queryKey: KUBE_CLUSTER_KEY });
            throw e;
          }
        },
        { title: done, invalidate: ["kubeApps"], action: { label: t("kubeRecovery.openBrowser", "Open Cluster Browser"), href: "/kubernetes" } },
      );
    },
    [client, engine, runTask, t],
  );
}

/** Starts Quayside's cluster as the Kubernetes page and the palette do, with each step in Activity. */
export function useStartCluster() {
  const t = useT();
  const recover = useRecover();
  return useCallback(() => recover("start", t("kubeRecovery.task.start", "Start Quayside's cluster"), t("kubeRecovery.task.running", "Quayside's cluster is running")), [recover, t]);
}
