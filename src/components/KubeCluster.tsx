import { useQueryClient } from "@tanstack/react-query";
import { ArrowUpCircle, ChartLine, CircleCheck, Circle, Download, Play, RefreshCw, Server, Square, Trash } from "lucide-react";
import { useState, type ReactNode } from "react";
import type { KubeClusterStatus, KubeStatus, ResetLevel } from "../lib/api";
import { engineNames } from "../lib/api";
import { useActivity } from "../lib/activity";
import { clusterApi, nodesText, supportLine, useClusterVersions } from "../lib/clusterSetup";
import { useActiveKind } from "../lib/engine";
import { formatBytes, pluralize } from "../lib/format";
import { HELM_STATUS_KEY, helmApi, useHelmStatus } from "../lib/helm";
import { KUBE_CLUSTER_KEY, KUBE_STATUS_KEY, kubeApi, useKubeCluster } from "../lib/kube";
import { useUi } from "../lib/ui";
import { CopyButton } from "./DetailLayout";
import { ResetBody, ResetMenu } from "./EngineReset";
import { ClusterSetupDialog, ClusterUpgradeDialog, showCluster, supportLamp } from "./KubeClusterSetup";
import { Lamp } from "./status";
import { Banner, Button, SwitchControl } from "./ui";

/** Where the cluster runs, in a few words: "in containers on Docker Engine" or "in its WSL distro". */
function where(s: KubeClusterStatus): string {
  if (s.kind === "k3d") return `in containers on ${s.engine ? engineNames[s.engine] : "the engine"}`;
  return "in its WSL distro";
}

/** One line on how Quayside's cluster is, for the setting's preview. */
export function clusterLine(s: KubeClusterStatus | undefined): { tone?: string; text: string } | null {
  if (!s) return null;
  if (s.support === "unsupported" && s.state === "notInstalled") return { text: s.reason };
  const disk = s.kind === "wsl" && s.diskBytes ? `, ${formatBytes(s.diskBytes)} on disk` : "";
  const nodes = s.kind === "k3d" ? `, ${nodesText(s.agents)}` : "";
  switch (s.state) {
    case "notInstalled":
      return null;
    case "starting":
      return { tone: "info", text: s.kind ? "Starting…" : "Setting up…" };
    case "running":
      return { tone: "ok", text: `Running ${where(s)} on https://127.0.0.1:${s.port}${nodes}${disk}.` };
    case "failed":
      return { tone: "danger", text: s.error ?? "It stopped while starting." };
    default:
      return { text: s.error ?? `Stopped${disk}.` };
  }
}

export function KubeClusterLine() {
  const line = clusterLine(useKubeCluster().data);
  if (!line) return null;
  return (
    <span className="setting-hint" data-tone={line.tone} aria-live="polite">
      {line.text}
    </span>
  );
}

export function clusterHint(s: KubeClusterStatus | undefined): string {
  const base = "A local k3s cluster for trying manifests and Helm charts, with images loaded from the engine without a registry.";
  if (!s || s.state === "notInstalled") {
    const k3d = s?.runtimes.find((r) => r.kind === "k3d" && r.support === "available");
    const wsl = s?.runtimes.some((r) => r.kind === "wsl" && r.support === "available");
    if (k3d?.engine && wsl) return `${base} It runs in a WSL distro of its own or in containers on ${engineNames[k3d.engine]}.`;
    if (k3d?.engine) return `${base} It runs in containers on ${engineNames[k3d.engine]}.`;
    if (wsl) return `${base} It runs in a WSL distro of its own and works with every engine, WSL Containers included.`;
    return base;
  }
  if (s.kind === "k3d") return `${base} It runs as containers named k3d-quayside-* on ${s.engine ? engineNames[s.engine] : "the engine"}, which keep running after Quayside quits.`;
  return `${base} Its disk is in ${s.location ?? "its folder"}.`;
}

/** What Start with Quayside does, which depends on where the cluster runs. */
export function autostartHint(s: KubeClusterStatus | undefined): string {
  if (s?.kind === "k3d") return "Its containers keep running after Quayside quits. With this on, Quayside starts them when it opens if they're stopped.";
  return "It stops when Quayside quits either way.";
}

function useRun() {
  const engine = useActiveKind();
  const { runTask } = useActivity();
  const client = useQueryClient();
  return (title: string, done: string, start: (id: string, onOutput: (line: string) => void) => Promise<KubeClusterStatus>, starts = true) => {
    if (starts) client.setQueryData<KubeClusterStatus>(KUBE_CLUSTER_KEY, (s) => (s ? { ...s, state: "starting", error: null } : s));
    runTask(
      engine ?? "wslc",
      title,
      (id, onOutput) =>
        start(id, onOutput)
          .then(async (status) => {
            client.setQueryData(KUBE_CLUSTER_KEY, await showCluster(client, status));
            void client.invalidateQueries({ queryKey: KUBE_STATUS_KEY });
          })
          .catch((e) => {
            void client.invalidateQueries({ queryKey: KUBE_CLUSTER_KEY });
            throw e;
          }),
      { title: done, invalidate: [] },
    );
  };
}

/** Set Up…, then Start, Stop, Reset and Remove, as the cluster's state allows. */
export function KubeClusterActions() {
  const { data } = useKubeCluster();
  const { confirm } = useUi();
  const { notify } = useActivity();
  const client = useQueryClient();
  const run = useRun();
  const [setUp, setSetUp] = useState(false);
  if (!data) return null;
  // The dialog stays in one place in the tree, so it stays open as the cluster goes from set up to running.
  const dialog = setUp && <ClusterSetupDialog onClose={() => setSetUp(false)} />;
  // A first setup in flight has no cluster to start or remove yet; its progress opens instead.
  if (data.state === "notInstalled" || (data.state === "starting" && !data.kind)) {
    const settingUp = data.state === "starting";
    return (
      <>
        <Button size="sm" icon={Server} isDisabled={data.support === "unsupported" && !settingUp} onPress={() => setSetUp(true)}>
          {settingUp ? "Show Progress" : "Set Up…"}
        </Button>
        {dialog}
      </>
    );
  }

  const k3d = data.kind === "k3d";
  const engine = data.engine ? engineNames[data.engine] : "the engine";
  const stop = async () => {
    try {
      client.setQueryData(KUBE_CLUSTER_KEY, await kubeApi.clusterStop());
    } catch (e) {
      notify({ tone: "danger", title: "Couldn't stop the cluster", description: (e as { message: string }).message }, "failure");
    }
  };
  const reset = async (level: ResetLevel) => {
    const body =
      level === "system" ? (
        <ResetBody
          name="Quayside's cluster"
          level="system"
          restart={k3d ? `Its containers on ${engine} stop and start again.` : "The quayside-k3s WSL distro stops, and k3s starts again in it."}
          deleted={[]}
          keeps="Pods stop and start again with the cluster. Workloads, volumes and images loaded into the cluster stay."
        />
      ) : (
        <>
          <p>Quayside deletes everything in the cluster, and it can't be brought back: every workload, Service and other object, persistent volumes and their data, and images loaded into it.</p>
          <p>{k3d ? `It then makes the cluster again on k3s ${data.version}, empty${data.metrics ? ", with metrics-server" : ""}.` : "k3s itself stays and starts again empty."}</p>
        </>
      );
    const ok = await confirm(
      level === "system"
        ? { title: "Reset the cluster's system?", body, confirmLabel: "Reset System", tone: "danger" }
        : { title: "Delete everything in Quayside's cluster?", body, confirmLabel: "Delete Everything", tone: "danger" },
    );
    if (ok) run(level === "system" ? "Reset Quayside's cluster" : "Delete everything in Quayside's cluster", level === "system" ? "Quayside's cluster is running" : "Quayside's cluster is running, empty", (id, out) => kubeApi.clusterReset(level, id, out));
  };
  const remove = async () => {
    const ok = await confirm({
      title: "Remove Quayside's cluster?",
      body: k3d
        ? `Quayside deletes the cluster's containers on ${engine} and their volumes, with everything the cluster stores, and takes the quayside context out of your kubeconfig.`
        : `Quayside deletes the quayside-k3s distro and its disk${data.diskBytes ? ` (${formatBytes(data.diskBytes)})` : ""}, and takes the quayside context out of your kubeconfig.`,
      confirmLabel: "Remove",
      tone: "danger",
    });
    if (!ok) return;
    try {
      client.setQueryData(KUBE_CLUSTER_KEY, await kubeApi.clusterRemove());
      void client.invalidateQueries({ queryKey: KUBE_STATUS_KEY });
    } catch (e) {
      notify({ tone: "danger", title: "Couldn't remove the cluster", description: (e as { message: string }).message }, "failure");
    }
  };

  const running = data.state === "running";
  const busy = data.state === "starting";
  return (
    <>
      <span style={{ display: "inline-flex", gap: "var(--s2)", flexWrap: "wrap" }}>
        {running ? (
          <Button size="sm" icon={Square} onPress={() => void stop()}>
            Stop
          </Button>
        ) : (
          <Button size="sm" icon={Play} isDisabled={busy} onPress={() => run("Start Quayside's cluster", "Quayside's cluster is running", kubeApi.clusterStart)}>
            Start
          </Button>
        )}
        <ResetMenu name="Quayside's cluster" isDisabled={busy} onReset={(level) => void reset(level)} />
        <Button size="sm" variant="quiet" icon={Trash} isDisabled={busy} onPress={() => void remove()}>
          Remove…
        </Button>
      </span>
      {dialog}
    </>
  );
}

/** The k3s release it runs and where support for it stands, with Upgrade… when there's somewhere to go. */
export function KubeClusterVersion() {
  const { data } = useKubeCluster();
  const versions = useClusterVersions().data;
  const [open, setOpen] = useState(false);
  if (!data) return null;
  const info = versions?.find((v) => v.version === data.version);
  return (
    <span className="kcs-version-row">
      <Lamp spec={supportLamp(data.versionStatus, info ? supportLine(info) : undefined)} />
      <Button size="sm" icon={ArrowUpCircle} isDisabled={data.upgrades.length === 0 || data.state === "starting"} onPress={() => setOpen(true)}>
        Upgrade…
      </Button>
      {open && <ClusterUpgradeDialog onClose={() => setOpen(false)} />}
    </span>
  );
}

export function clusterVersionHint(s: KubeClusterStatus | undefined): string {
  if (!s) return "";
  const kube = s.version.replace(/^v/, "").split("+")[0];
  const next = s.upgrades.length ? ` It can move to ${s.upgrades[0]}${s.upgrades.length > 1 ? " and others" : ""}.` : " It's on the newest version Quayside has.";
  return `k3s ${s.version}, which is Kubernetes ${kube}.${next}`;
}

/** Turns Quayside's metrics-server on or off as a job with its output in Activity; `pending` is the state it's going to. */
export function useMetricsSwitch() {
  const { runTask } = useActivity();
  const engine = useActiveKind();
  const client = useQueryClient();
  const [pending, setPending] = useState<boolean | null>(null);
  const toggle = (on: boolean) => {
    setPending(on);
    runTask(
      engine ?? "wslc",
      on ? "Turn on metrics-server" : "Turn off metrics-server",
      (id, onOutput) =>
        clusterApi
          .metrics(on, id, onOutput)
          .then((status) => {
            client.setQueryData(KUBE_CLUSTER_KEY, status);
            void client.invalidateQueries({ queryKey: ["kube", "metrics"] });
          })
          .finally(() => setPending(null)),
      { title: on ? "metrics-server is running" : "metrics-server is off", invalidate: [] },
    );
  };
  return { pending, toggle };
}

export function KubeClusterMetrics() {
  const { data } = useKubeCluster();
  const { pending, toggle } = useMetricsSwitch();
  if (!data) return null;
  return <SwitchControl label="Run metrics-server" isSelected={pending ?? data.metrics} isDisabled={pending !== null || data.state !== "running"} onChange={toggle} />;
}

/** Where a cluster has no metrics API: a switch for Quayside's own, and what to do for any other. */
export function MetricsOff({ context, reason }: { context: string; reason: string | null }) {
  const cluster = useKubeCluster().data;
  const { pending, toggle } = useMetricsSwitch();
  const ours = !!cluster && cluster.state === "running" && cluster.context === context;
  if (ours) {
    return (
      <Banner
        tone="info"
        icon={ChartLine}
        title="Turn on metrics-server for CPU and memory"
        actions={
          <Button size="sm" icon={ChartLine} isPending={pending === true} onPress={() => toggle(true)}>
            Turn On
          </Button>
        }
      >
        Quayside's cluster can run it. It reads every node and pod every 15 seconds and asks for about 70 MB of memory.
      </Banner>
    );
  }
  return (
    <Banner tone="info" icon={ChartLine} title="This cluster doesn't report CPU and memory">
      {reason ? `${reason} ` : ""}Install metrics-server in it, and they show here.
    </Banner>
  );
}

export function metricsHint(s: KubeClusterStatus | undefined): string {
  const base = "CPU and memory for nodes and pods in the cluster browser and on Kubernetes apps. metrics-server asks for about 70 MB of memory.";
  if (s && s.state !== "running") return `${base} Start the cluster to change it.`;
  return base;
}

export function KubeClusterSwitch({ field, label }: { field: "addContext" | "startWithQuayside"; label: string }) {
  const { data } = useKubeCluster();
  const client = useQueryClient();
  const { notify } = useActivity();
  if (!data) return null;
  return (
    <SwitchControl
      label={label}
      isSelected={data[field]}
      onChange={(value) =>
        void kubeApi
          .clusterSet({ [field]: value })
          .then((s) => client.setQueryData(KUBE_CLUSTER_KEY, s))
          .catch((e: { message: string }) => notify({ tone: "danger", title: "Couldn't save the setting", description: e.message }, "failure"))
      }
    />
  );
}

export function kubectlHint(s: KubeClusterStatus | undefined): string {
  if (!s) return "";
  if (s.kubectl) return s.kubectlDownloaded ? `Quayside's copy of kubectl ${s.kubectlVersion}, in ${s.kubectl}.` : `Quayside uses the kubectl at ${s.kubectl}.`;
  return `Quayside works with clusters through kubectl, and there isn't one on your PATH. Get kubectl ${s.kubectlVersion} from dl.k8s.io, checked against a pinned checksum, into the folder Quayside keeps the docker CLI in.`;
}

export function KubectlActions() {
  const { data } = useKubeCluster();
  const run = useRun();
  if (!data || data.kubectl) return null;
  return (
    <Button size="sm" icon={Download} onPress={() => run("Get kubectl", "kubectl is ready", kubeApi.kubectlInstall, false)}>
      Get kubectl
    </Button>
  );
}

export function helmHint(h: ReturnType<typeof useHelmStatus>["data"]): string {
  if (!h) return "";
  if (h.path && h.ours) return `Quayside's copy of Helm ${h.version}, in ${h.path}. It upgrades, rolls back, installs and uninstalls Helm releases.`;
  if (h.path) return `Quayside uses the helm at ${h.path} (${h.version}) to change Helm releases.`;
  return `${h.problem ? `${h.problem} ` : ""}Quayside reads Helm releases without it, and changes them with Helm. Get Helm ${h.pinned} from get.helm.sh, checked against a pinned checksum.`;
}

export function HelmActions() {
  const { data } = useHelmStatus();
  const engine = useActiveKind();
  const { runTask } = useActivity();
  const client = useQueryClient();
  if (!data || (data.path && data.ours)) return null;
  return (
    <Button
      size="sm"
      icon={Download}
      onPress={() =>
        runTask(engine ?? "wslc", "Get Helm", (id, out) => helmApi.get(id, out).then((s) => void client.setQueryData(HELM_STATUS_KEY, s)), { title: "Helm is ready", invalidate: [] })
      }
    >
      Get Helm
    </Button>
  );
}

/** How kube::status words a kubeconfig kubectl couldn't read; the steps explain every other problem. */
const CONFIG_ERROR = "kubectl couldn't read its configuration";

/** Commands that make a local cluster where Quayside's own can't run. */
const OTHER_CLUSTERS = ["kind create cluster", "minikube start"];

function SetupStep({ done, title, children }: { done: boolean; title: string; children?: ReactNode }) {
  const Icon = done ? CircleCheck : Circle;
  return (
    <li className="kube-step" data-done={done || undefined}>
      <Icon size={16} aria-hidden="true" className="kube-step-icon" />
      <div className="kube-step-body">
        <span className="kube-step-title">
          {title}
          <span className="visually-hidden">{done ? ", done" : ", to do"}</span>
        </span>
        {children}
      </div>
    </li>
  );
}

/** Getting from nothing to a cluster to look at: kubectl, then a cluster, each a click where Quayside can do it. */
export function KubeSetup({ status, checking, onRecheck }: { status: KubeStatus; checking: boolean; onRecheck: () => void }) {
  const cluster = useKubeCluster().data;
  const run = useRun();
  const [setUp, setSetUp] = useState(false);
  const hasKubectl = !!(status.kubectl ?? cluster?.kubectl);
  const hasCluster = status.contexts.length > 0;
  const start = () => run("Start Quayside's cluster", "Quayside's cluster is running", kubeApi.clusterStart);

  const clusterStep = () => {
    if (hasCluster) return <p className="subtle">{pluralize(status.contexts.length, "context")} in your kubeconfig.</p>;
    if (!cluster) return null;
    if (cluster.support === "unsupported" && cluster.state === "notInstalled") {
      return (
        <>
          <p className="subtle">{cluster.reason} Or make one in a terminal, then check again:</p>
          <ul className="kube-commands">
            {OTHER_CLUSTERS.map((c) => (
              <li key={c}>
                <code translate="no">{c}</code>
                <CopyButton value={c} label={`Copy ${c}`} />
              </li>
            ))}
          </ul>
        </>
      );
    }
    switch (cluster.state) {
      case "notInstalled": {
        const k3d = cluster.runtimes.find((r) => r.kind === "k3d" && r.support === "available");
        return (
          <>
            <p className="subtle">
              {k3d?.engine
                ? `A k3s cluster in containers on ${engineNames[k3d.engine]}${cluster.runtimes.some((r) => r.kind === "wsl" && r.support === "available") ? ", or in a WSL distro of its own" : ""}.`
                : "A single-node k3s cluster in its own WSL distro, about 85 MB to download."}
            </p>
            <div className="kube-actions">
              <Button size="sm" variant="primary" icon={Server} onPress={() => setSetUp(true)}>
                Set Up Cluster…
              </Button>
            </div>
          </>
        );
      }
      case "starting":
        return <p className="subtle">Starting Quayside's cluster…</p>;
      case "running":
        return <p className="subtle">Quayside's cluster is running, but its context isn't in your kubeconfig. Turn on "Add the quayside context" in Settings &gt; Kubernetes.</p>;
      default:
        return (
          <>
            <p className="subtle">{cluster.error ?? "Quayside's cluster is set up and stopped."}</p>
            <div className="kube-actions">
              <Button size="sm" variant="primary" icon={Play} onPress={start}>
                Start Cluster
              </Button>
            </div>
          </>
        );
    }
  };

  return (
    <>
      <ol className="kube-steps">
        <SetupStep done={hasKubectl} title="kubectl">
          {hasKubectl ? (
            <p className="subtle mono truncate" translate="no" title={status.kubectl ?? cluster?.kubectl ?? undefined}>
              {status.kubectl ?? cluster?.kubectl}
            </p>
          ) : (
            <>
              <p className="subtle">Quayside works with clusters through kubectl, and it isn't on PATH.</p>
              <div className="kube-actions">
                <KubectlActions />
              </div>
            </>
          )}
        </SetupStep>
        <SetupStep done={hasCluster} title="A cluster">
          {clusterStep()}
        </SetupStep>
      </ol>
      {hasKubectl && status.problem?.startsWith(CONFIG_ERROR) && <p className="subtle">{status.problem}</p>}
      <div className="kube-actions">
        <Button size="sm" variant="quiet" icon={RefreshCw} isPending={checking} onPress={onRecheck}>
          Check Again
        </Button>
      </div>
      {setUp && <ClusterSetupDialog onClose={() => setSetUp(false)} />}
    </>
  );
}
