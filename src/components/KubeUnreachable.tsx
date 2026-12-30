import { useQueryClient } from "@tanstack/react-query";
import { ArrowLeftRight, Ban, Cable, Check, CircleCheck, CircleX, GlobeX, Hourglass, KeyRound, LoaderCircle, Play, RefreshCw, RouteOff, Server, ServerOff, ShieldX, Square, Unplug, Wrench, type LucideIcon } from "lucide-react";
import { useEffect, useRef, useState, type ReactNode } from "react";
import { Checkbox, Menu, MenuItem, MenuTrigger, Popover, type Key } from "react-aria-components";
import { useActivity } from "../lib/activity";
import { api, engineNames, type EngineErrorPayload, type KubeClusterStatus, type KubeReach, type KubeReachKind } from "../lib/api";
import { nodesText, useClusterRun, type ClusterRun } from "../lib/clusterSetup";
import { useT } from "../lib/i18n";
import { KUBE_CLUSTER_KEY, kubeApi, useKubeSelect, useKubeStatus } from "../lib/kube";
import { canStart, QUAYSIDE_CONTEXT, reachOf, reachText, recoveryOf, serverOf, useClusterWhenUnreachable, useRecover, useStartCluster } from "../lib/kubeRecovery";
import { useUi } from "../lib/ui";
import { ClusterRunSteps, ClusterSetupDialog } from "./KubeClusterSetup";
import { Lamp, type LampSpec } from "./status";
import { Banner, Button, SkeletonRows } from "./ui";

/**
 * The Kubernetes page when kubectl can't reach its context (docs/specs/kube-recovery.md): for
 * Quayside's own cluster, what's wrong with it and the way back, with the run's steps as they
 * happen; for any other, what kubectl's error means and what to try. kubectl's words stay under
 * Details.
 */

const REACH_ICONS: Record<KubeReachKind, LucideIcon> = {
  refused: Unplug,
  timeout: Hourglass,
  noRoute: RouteOff,
  certificate: ShieldX,
  credentials: KeyRound,
  dns: GlobeX,
  closed: Cable,
};

/** What kubectl printed, for Details. */
function kubectlSaid(error: unknown): string {
  const e = error as Partial<EngineErrorPayload> | null;
  return e?.detail ?? e?.message ?? String(error);
}

/** Whether the page shows Quayside's cluster rather than kubectl's error. */
function needsUs(s: KubeClusterStatus): boolean {
  return s.state === "stopped" || s.state === "failed" || s.state === "starting" || s.damage !== null;
}

function Details({ said }: { said: string }) {
  const t = useT();
  return (
    <details className="kube-reach-details">
      <summary>{t("kubeRecovery.details", "Details")}</summary>
      <pre className="mono" translate="no">
        {said}
      </pre>
    </details>
  );
}

/** The panel: a lamp and the context, the heading, a sentence, what to do, then anything under it. */
function Frame({ lamp, context, title, body, actions, children }: { lamp: LampSpec; context: string; title: string; body?: string; actions?: ReactNode; children?: ReactNode }) {
  return (
    <section className="kube-reach" aria-labelledby="kube-reach-title">
      <div className="kube-reach-head">
        <Lamp spec={lamp} />
        <span className="kube-reach-context mono truncate" translate="no" title={context}>
          {context}
        </span>
      </div>
      <h2 id="kube-reach-title" className="kube-reach-title">
        {title}
      </h2>
      {body && <p className="kube-reach-body">{body}</p>}
      {actions && <div className="kube-actions">{actions}</div>}
      {children}
    </section>
  );
}

/** Switch Context: every other context kubectl has. */
function SwitchContext({ context }: { context: string }) {
  const t = useT();
  const status = useKubeStatus().data;
  const select = useKubeSelect();
  const others = (status?.contexts ?? []).filter((c) => c.name !== context);
  if (others.length === 0) return null;
  return (
    <MenuTrigger>
      <Button icon={ArrowLeftRight}>{t("kubeRecovery.switchContext", "Switch Context")}</Button>
      <Popover className="popover" placement="bottom start" offset={4}>
        <Menu
          className="menu"
          aria-label={t("kubeRecovery.switchContextMenu", "Contexts")}
          onAction={(key: Key) => {
            const next = others.find((c) => c.name === String(key));
            if (next) void select(next.name, next.namespace ?? "default");
          }}
        >
          {others.map((c) => (
            <MenuItem key={c.name} id={c.name} className="menu-item" textValue={c.name}>
              <span className="menu-item-label mono" translate="no">
                {c.name}
              </span>
              {c.server && (
                <span className="menu-item-hint mono" translate="no">
                  {c.server}
                </span>
              )}
            </MenuItem>
          ))}
        </Menu>
      </Popover>
    </MenuTrigger>
  );
}

/** A cluster Quayside didn't make, or its own while it runs: what kubectl's error means, with Try Again and Switch Context. */
function OtherCluster({ context, reach, said, onRetry, retrying }: { context: string; reach: KubeReach | null; said: string; onRetry: () => void; retrying: boolean }) {
  const t = useT();
  const status = useKubeStatus().data;
  const actions = (
    <>
      <Button variant="primary" icon={RefreshCw} isPending={retrying} onPress={onRetry}>
        {t("kubeRecovery.tryAgain", "Try Again")}
      </Button>
      <SwitchContext context={context} />
    </>
  );
  if (!reach) {
    return (
      <Frame lamp={{ tone: "danger", label: t("kubeRecovery.lamp.failed", "Failed"), icon: CircleX }} context={context} title={t("kubeRecovery.unknownError.title", "kubectl couldn't read this cluster")} actions={actions}>
        <Details said={said} />
      </Frame>
    );
  }
  const text = reachText(t, reach, context, serverOf(status, context));
  return (
    <Frame lamp={{ tone: "danger", label: t("kubeRecovery.lamp.unreachable", "Unreachable"), icon: REACH_ICONS[reach.kind] }} context={context} title={text.title} body={text.body} actions={actions}>
      <Details said={said} />
    </Frame>
  );
}

/** The run that's starting or making the cluster again, and how it ended. */
function RunState({ run, onAgain }: { run: ClusterRun; onAgain: () => void }) {
  const t = useT();
  return (
    <>
      <ClusterRunSteps run={run} />
      {run.status === "running" ? (
        <div className="kube-actions">
          <Button variant="quiet" onPress={() => void api.cancelJob(run.jobId)}>
            {t("kubeRecovery.cancel", "Cancel")}
          </Button>
        </div>
      ) : run.status === "succeeded" ? (
        <Banner tone="ok" icon={CircleCheck} title={t("kubeRecovery.run.running", "Quayside's cluster is running")}>
          {t("kubeRecovery.run.loading", "Loading what's in it…")}
        </Banner>
      ) : run.status === "cancelled" ? (
        <Banner
          tone="warn"
          icon={Ban}
          title={t("kubeRecovery.run.cancelled", "Cancelled")}
          actions={
            <Button size="sm" icon={RefreshCw} onPress={onAgain}>
              {t("kubeRecovery.tryAgain", "Try Again")}
            </Button>
          }
        />
      ) : (
        <Banner
          tone="danger"
          icon={CircleX}
          title={run.error?.message ?? t("kubeRecovery.run.failed", "It didn't finish")}
          actions={
            <Button size="sm" icon={RefreshCw} onPress={onAgain}>
              {t("kubeRecovery.tryAgain", "Try Again")}
            </Button>
          }
        >
          {run.error?.detail ?? run.log.slice(-3).join(" ")}
        </Banner>
      )}
    </>
  );
}

/** Start it when I open Kubernetes, kept with the cluster's settings. */
function StartOnOpen({ cluster }: { cluster: KubeClusterStatus }) {
  const t = useT();
  const client = useQueryClient();
  const { notify } = useActivity();
  return (
    <Checkbox
      className="checkbox kube-reach-autostart"
      isSelected={cluster.startOnOpen}
      onChange={(startOnOpen) =>
        void kubeApi
          .clusterSet({ startOnOpen })
          .then((s) => client.setQueryData(KUBE_CLUSTER_KEY, s))
          .catch((e: { message: string }) => notify({ tone: "danger", title: t("kubeRecovery.autostart.failed", "Couldn't save the setting"), description: e.message }, "failure"))
      }
    >
      {({ isSelected }) => (
        <>
          <span className="checkbox-box" aria-hidden="true">
            {isSelected && <Check size={12} strokeWidth={3} />}
          </span>
          <span>{t("kubeRecovery.autostart.label", "Start it when I open Kubernetes")}</span>
        </>
      )}
    </Checkbox>
  );
}

/** Quayside's own cluster, stopped, starting, failed or missing a part: what's wrong and the way back. */
function OurCluster({ cluster, run, said, onRetry }: { cluster: KubeClusterStatus; run: ClusterRun | undefined; said: string; onRetry: () => void }) {
  const t = useT();
  const start = useStartCluster();
  const recover = useRecover();
  const { confirm } = useUi();
  const [setUp, setSetUp] = useState(false);
  // The setting as it was when the page opened: ticking it here doesn't start the cluster too.
  const [startsOnOpen] = useState(cluster.startOnOpen);
  const autoStarted = useRef(false);
  const running = run?.status === "running";
  const engine = cluster.engine ? engineNames[cluster.engine] : null;
  const context = cluster.context;
  const damage = cluster.damage;

  // Start it when I open Kubernetes: once, when the page finds it stopped.
  useEffect(() => {
    if (autoStarted.current || running || !startsOnOpen || cluster.state !== "stopped" || !canStart(cluster)) return;
    autoStarted.current = true;
    start();
  }, [cluster, running, start, startsOnOpen]);

  const reset = async () => {
    const gone = damage?.kind === "parts" ? [...damage.containers, ...damage.volumes] : [];
    const nodes = nodesText(cluster.agents);
    const ok = await confirm({
      title: t("kubeRecovery.reset.title", "Make Quayside's cluster again, empty?"),
      body: (
        <>
          <p>
            {t(
              "kubeRecovery.reset.lost",
              "What the cluster stored is lost: every workload, Service and other object, persistent volumes and their data, and images loaded into it.",
            )}
          </p>
          {gone.length > 0 && (
            <p>
              {t("kubeRecovery.reset.goneAlready", "Gone already:")}{" "}
              <span className="mono" translate="no">
                {gone.join(", ")}
              </span>
            </p>
          )}
          <p>
            {engine
              ? t("kubeRecovery.reset.remake", "Quayside deletes what's left of it on {{engine}}, then makes {{nodes}} again on k3s {{version}}.", { engine, nodes, version: cluster.version })
              : t("kubeRecovery.reset.remakeTheEngine", "Quayside deletes what's left of it, then makes {{nodes}} again on k3s {{version}}.", { nodes, version: cluster.version })}
          </p>
        </>
      ),
      confirmLabel: t("kubeRecovery.reset.confirm", "Reset Cluster"),
      tone: "danger",
    });
    if (ok) recover("reset", t("kubeRecovery.task.reset", "Make Quayside's cluster again"), t("kubeRecovery.task.runningEmpty", "Quayside's cluster is running, empty"));
  };

  if (run && (running || run.status !== "succeeded" || cluster.state === "running")) {
    const remaking = recoveryOf(run) === "reset";
    const title = running
      ? remaking
        ? t("kubeRecovery.run.remaking", "Making Quayside's cluster again")
        : t("kubeRecovery.run.starting", "Starting Quayside's cluster")
      : run.status === "succeeded"
        ? t("kubeRecovery.run.running", "Quayside's cluster is running")
        : t("kubeRecovery.run.stopped", "Quayside's cluster didn't start");
    const lamp: LampSpec = running
      ? { tone: "info", label: t("kubeRecovery.lamp.starting", "Starting"), icon: LoaderCircle, spin: true }
      : run.status === "succeeded"
        ? { tone: "ok", label: t("kubeRecovery.lamp.running", "Running"), icon: CircleCheck }
        : { tone: "danger", label: t("kubeRecovery.lamp.failed", "Failed"), icon: CircleX };
    return (
      <Frame lamp={lamp} context={context} title={title}>
        <RunState run={run} onAgain={damage?.kind === "parts" ? () => void reset() : start} />
      </Frame>
    );
  }

  const details = <Details said={said} />;
  if (damage?.kind === "unregistered") {
    return (
      <Frame
        lamp={{ tone: "danger", label: t("kubeRecovery.lamp.removed", "Removed"), icon: Ban }}
        context={context}
        title={t("kubeRecovery.unregistered.title", "Quayside's cluster was removed from WSL")}
        body={t("kubeRecovery.unregistered.body", "Its distro, {{distro}}, isn't registered in WSL anymore, and its disk went with it. Set it up again for a new, empty cluster.", {
          distro: damage.distro,
        })}
        actions={
          <Button variant="primary" icon={Server} onPress={() => setSetUp(true)}>
            {t("kubeRecovery.unregistered.setUp", "Set Up Again…")}
          </Button>
        }
      >
        {details}
        {setUp && <ClusterSetupDialog onClose={() => setSetUp(false)} />}
      </Frame>
    );
  }
  if (damage?.kind === "parts") {
    return (
      <Frame
        lamp={{ tone: "danger", label: t("kubeRecovery.lamp.partsGone", "Parts gone"), icon: ServerOff }}
        context={context}
        title={t("kubeRecovery.parts.title", "Part of Quayside's cluster is gone, so it can't start")}
        body={
          engine
            ? t("kubeRecovery.parts.body", "Something removed these from {{engine}}, such as a prune. Reset Cluster makes the cluster again as it was set up, empty.", { engine })
            : t("kubeRecovery.parts.bodyTheEngine", "Something removed these from the engine, such as a prune. Reset Cluster makes the cluster again as it was set up, empty.")
        }
        actions={
          <Button variant="primary" icon={RefreshCw} onPress={() => void reset()}>
            {t("kubeRecovery.parts.reset", "Reset Cluster…")}
          </Button>
        }
      >
        <ul className="kube-reach-gone" aria-label={t("kubeRecovery.parts.list", "What's gone")}>
          {damage.containers.map((c) => (
            <li key={c}>
              <span className="subtle">{t("kubeRecovery.parts.container", "Container")}</span>
              <span className="mono truncate" translate="no" title={c}>
                {c}
              </span>
            </li>
          ))}
          {damage.volumes.map((v) => (
            <li key={v}>
              <span className="subtle">{t("kubeRecovery.parts.volume", "Volume")}</span>
              <span className="mono truncate" translate="no" title={v}>
                {v}
              </span>
            </li>
          ))}
        </ul>
        {details}
      </Frame>
    );
  }
  if (damage?.kind === "network") {
    return (
      <Frame
        lamp={{ tone: "warn", label: t("kubeRecovery.lamp.networkGone", "Network gone"), icon: Unplug }}
        context={context}
        title={t("kubeRecovery.network.title", "Its network was removed, so it can't start")}
        body={t(
          "kubeRecovery.network.body",
          "k3d connects the cluster's containers through a network named {{network}}, and something removed it, such as a prune. Repair makes it again as k3d made it and starts the cluster. What the cluster stores stays.",
          { network: damage.network },
        )}
        actions={
          <Button variant="primary" icon={Wrench} onPress={start}>
            {t("kubeRecovery.network.repair", "Repair")}
          </Button>
        }
      >
        {details}
      </Frame>
    );
  }
  if (cluster.state === "starting") {
    return (
      <Frame
        lamp={{ tone: "info", label: t("kubeRecovery.lamp.starting", "Starting"), icon: LoaderCircle, spin: true }}
        context={context}
        title={t("kubeRecovery.starting.title", "Quayside's cluster is starting")}
        body={t("kubeRecovery.starting.body", "This page loads once its API server answers.")}
        actions={
          <Button icon={RefreshCw} onPress={onRetry}>
            {t("kubeRecovery.checkAgain", "Check Again")}
          </Button>
        }
      />
    );
  }
  const failed = cluster.state === "failed";
  const how =
    cluster.kind === "k3d"
      ? engine
        ? t("kubeRecovery.stopped.containers", "Start Cluster starts its containers on {{engine}}, and this page loads when its API server answers.", { engine })
        : t("kubeRecovery.stopped.containersTheEngine", "Start Cluster starts its containers, and this page loads when its API server answers.")
      : t("kubeRecovery.stopped.distro", "Start Cluster starts k3s in its WSL distro, and this page loads when its API server answers.");
  return (
    <Frame
      lamp={failed ? { tone: "danger", label: t("kubeRecovery.lamp.failed", "Failed"), icon: CircleX } : { tone: "idle", label: t("kubeRecovery.lamp.stopped", "Stopped"), icon: Square }}
      context={context}
      title={failed ? t("kubeRecovery.failed.title", "Quayside's cluster stopped while starting") : t("kubeRecovery.stopped.title", "Quayside's cluster is stopped")}
      body={failed && cluster.error ? cluster.error : how}
      actions={
        <Button variant="primary" icon={Play} onPress={start}>
          {t("kubeRecovery.start", "Start Cluster")}
        </Button>
      }
    >
      <StartOnOpen cluster={cluster} />
      {details}
    </Frame>
  );
}

/**
 * In place of the Kubernetes page's content when kubectl can't reach `context`. Only Quayside's own
 * context asks for the cluster's status, once, and nothing polls while it waits: a run's result,
 * or one from Settings or the palette, loads the page.
 */
export function KubeUnreachable({ context, error, onRetry, retrying }: { context: string; error: unknown; onRetry: () => void; retrying: boolean }) {
  const t = useT();
  const ours = context === QUAYSIDE_CONTEXT;
  const cluster = useClusterWhenUnreachable(ours);
  const run = useClusterRun("recover");
  const [mounted] = useState(() => Date.now());
  const shown = run && (run.status === "running" || run.startedAt >= mounted) ? run : undefined;
  const state = cluster.data?.state;
  const seen = useRef(state);
  // Started somewhere else: the page loads once the cluster runs. A run of this page's loads it itself.
  useEffect(() => {
    if (!ours || state === seen.current) return;
    const was = seen.current;
    seen.current = state;
    if (state === "running" && was !== undefined && !shown) onRetry();
  }, [ours, state, shown, onRetry]);
  if (ours && cluster.isPending) return <SkeletonRows rows={3} label={t("kubeRecovery.checking", "Checking Quayside's cluster")} />;
  if (ours && cluster.data && (shown || needsUs(cluster.data))) return <OurCluster cluster={cluster.data} run={shown} said={kubectlSaid(error)} onRetry={onRetry} />;
  return <OtherCluster context={context} reach={reachOf(error)} said={kubectlSaid(error)} onRetry={onRetry} retrying={retrying} />;
}
