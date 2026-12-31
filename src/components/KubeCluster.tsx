import { useQueryClient } from "@tanstack/react-query";
import { ArrowUpCircle, ChartLine, CircleCheck, Circle, Download, Play, RefreshCw, Server, Square, Trash } from "lucide-react";
import { useState, type ReactNode } from "react";
import type { KubeClusterStatus, KubeStatus, ResetLevel } from "../lib/api";
import { engineNames } from "../lib/api";
import { useActivity } from "../lib/activity";
import { clusterApi, nodesText, supportLine, useClusterVersions } from "../lib/clusterSetup";
import { useActiveKind } from "../lib/engine";
import { formatBytes } from "../lib/format";
import { HELM_STATUS_KEY, helmApi, useHelmStatus } from "../lib/helm";
import { t, useT } from "../lib/i18n";
import { KUBE_CLUSTER_KEY, KUBE_STATUS_KEY, kubeApi, useKubeCluster } from "../lib/kube";
import { useUi } from "../lib/ui";
import { CopyButton } from "./DetailLayout";
import { ResetBody, ResetMenu } from "./EngineReset";
import { ClusterSetupDialog, ClusterUpgradeDialog, showCluster, supportLamp } from "./KubeClusterSetup";
import { Lamp } from "./status";
import { Banner, Button } from "./ui";
import { SwitchControl } from "./pageControls";

/** Where a running cluster runs and its address: "Running in containers on Docker Engine on https://127.0.0.1:6443, 1 server." */
function runningLine(s: KubeClusterStatus, disk: string | null): string {
  const address = `https://127.0.0.1:${s.port}`;
  if (s.kind === "k3d") {
    const nodes = nodesText(s.agents);
    return s.engine
      ? t("kubeCluster.line.runningContainers", "Running in containers on {{engine}} on {{address}}, {{nodes}}.", { engine: engineNames[s.engine], address, nodes })
      : t("kubeCluster.line.runningContainersTheEngine", "Running in containers on the engine on {{address}}, {{nodes}}.", { address, nodes });
  }
  return disk
    ? t("kubeCluster.line.runningDistroDisk", "Running in its WSL distro on {{address}}, {{disk}} on disk.", { address, disk })
    : t("kubeCluster.line.runningDistro", "Running in its WSL distro on {{address}}.", { address });
}

/** One line on how Quayside's cluster is, for the setting's preview. */
export function clusterLine(s: KubeClusterStatus | undefined): { tone?: string; text: string } | null {
  if (!s) return null;
  if (s.damage?.kind === "unregistered") {
    return { tone: "danger", text: t("kubeCluster.line.unregistered", "Its WSL distro, {{distro}}, was removed outside Quayside. Set it up again for a new cluster.", { distro: s.damage.distro }) };
  }
  if (s.damage?.kind === "network" && s.state !== "starting") {
    return { tone: "warn", text: t("kubeCluster.line.network", "Its network, {{network}}, was removed. Start makes it again as k3d made it.", { network: s.damage.network }) };
  }
  if (s.damage?.kind === "parts" && s.state !== "starting") {
    return { tone: "danger", text: t("kubeCluster.line.parts", "Part of it is gone from the engine, so it can't start. Reset > Delete Everything makes it again, empty.") };
  }
  if (s.support === "unsupported" && s.state === "notInstalled") return { text: s.reason };
  const disk = s.kind === "wsl" && s.diskBytes ? formatBytes(s.diskBytes) : null;
  switch (s.state) {
    case "notInstalled":
      return null;
    case "starting":
      return { tone: "info", text: s.kind ? t("kubeCluster.line.starting", "Starting…") : t("kubeCluster.line.settingUp", "Setting up…") };
    case "running":
      return { tone: "ok", text: runningLine(s, disk) };
    case "failed":
      return { tone: "danger", text: s.error ?? t("kubeCluster.line.failed", "It stopped while starting.") };
    default:
      return { text: s.error ?? (disk ? t("kubeCluster.line.stoppedDisk", "Stopped, {{disk}} on disk.", { disk }) : t("kubeCluster.line.stopped", "Stopped.")) };
  }
}

export function KubeClusterLine() {
  useT();
  const line = clusterLine(useKubeCluster().data);
  if (!line) return null;
  return (
    <span className="setting-hint" data-tone={line.tone} aria-live="polite">
      {line.text}
    </span>
  );
}

export function clusterHint(s: KubeClusterStatus | undefined): string {
  const base = t("kubeCluster.hint.base", "A local k3s cluster for trying manifests and Helm charts, with images loaded from the engine without a registry.");
  if (!s || s.state === "notInstalled") {
    const k3d = s?.runtimes.find((r) => r.kind === "k3d" && r.support === "available");
    const wsl = s?.runtimes.some((r) => r.kind === "wsl" && r.support === "available");
    if (k3d?.engine && wsl) return `${base} ${t("kubeCluster.hint.distroOrContainers", "It runs in a WSL distro of its own or in containers on {{engine}}.", { engine: engineNames[k3d.engine] })}`;
    if (k3d?.engine) return `${base} ${t("kubeCluster.hint.containers", "It runs in containers on {{engine}}.", { engine: engineNames[k3d.engine] })}`;
    if (wsl) return `${base} ${t("kubeCluster.hint.distro", "It runs in a WSL distro of its own and works with every engine, WSL Containers included.")}`;
    return base;
  }
  if (s.kind === "k3d") {
    return `${base} ${
      s.engine
        ? t("kubeCluster.hint.k3d", "It runs as containers named k3d-quayside-* on {{engine}}, which keep running after Quayside quits.", { engine: engineNames[s.engine] })
        : t("kubeCluster.hint.k3dTheEngine", "It runs as containers named k3d-quayside-* on the engine, which keep running after Quayside quits.")
    }`;
  }
  return `${base} ${s.location != null ? t("kubeCluster.hint.disk", "Its disk is in {{location}}.", { location: s.location }) : t("kubeCluster.hint.diskFolder", "Its disk is in its folder.")}`;
}

/** What Start with Quayside does, which depends on where the cluster runs. */
export function autostartHint(s: KubeClusterStatus | undefined): string {
  if (s?.kind === "k3d") return t("kubeCluster.autostart.k3d", "Its containers keep running after Quayside quits. With this on, Quayside starts them when it opens if they're stopped.");
  return t("kubeCluster.autostart.distro", "It stops when Quayside quits either way.");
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
  const t = useT();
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
          {settingUp ? t("kubeCluster.actions.showProgress", "Show Progress") : t("kubeCluster.actions.setUp", "Set Up…")}
        </Button>
        {dialog}
      </>
    );
  }

  const k3d = data.kind === "k3d";
  const name = t("kubeCluster.name", "Quayside's cluster");
  const engine = data.engine ? engineNames[data.engine] : null;
  const stop = async () => {
    try {
      client.setQueryData(KUBE_CLUSTER_KEY, await kubeApi.clusterStop());
    } catch (e) {
      notify({ tone: "danger", title: t("kubeCluster.stop.failed", "Couldn't stop the cluster"), description: (e as { message: string }).message }, "failure");
    }
  };
  const reset = async (level: ResetLevel) => {
    const body =
      level === "system" ? (
        <ResetBody
          name={name}
          level="system"
          restart={
            k3d
              ? engine
                ? t("kubeCluster.reset.restartContainers", "Its containers on {{engine}} stop and start again.", { engine })
                : t("kubeCluster.reset.restartContainersTheEngine", "Its containers on the engine stop and start again.")
              : t("kubeCluster.reset.restartDistro", "The quayside-k3s WSL distro stops, and k3s starts again in it.")
          }
          deleted={[]}
          keeps={t("kubeCluster.reset.keeps", "Pods stop and start again with the cluster. Workloads, volumes and images loaded into the cluster stay.")}
        />
      ) : (
        <>
          <p>
            {t(
              "kubeCluster.reset.everythingBody",
              "Quayside deletes everything in the cluster, and it can't be brought back: every workload, Service and other object, persistent volumes and their data, and images loaded into it.",
            )}
          </p>
          <p>
            {k3d
              ? data.metrics
                ? t("kubeCluster.reset.remakeMetrics", "It then makes the cluster again on k3s {{version}}, empty, with metrics-server.", { version: data.version })
                : t("kubeCluster.reset.remake", "It then makes the cluster again on k3s {{version}}, empty.", { version: data.version })
              : t("kubeCluster.reset.startsEmpty", "k3s itself stays and starts again empty.")}
          </p>
        </>
      );
    const ok = await confirm(
      level === "system"
        ? { title: t("kubeCluster.reset.systemTitle", "Reset the cluster's system?"), body, confirmLabel: t("kubeCluster.reset.systemConfirm", "Reset System"), tone: "danger" }
        : { title: t("kubeCluster.reset.everythingTitle", "Delete everything in Quayside's cluster?"), body, confirmLabel: t("kubeCluster.reset.everythingConfirm", "Delete Everything"), tone: "danger" },
    );
    if (ok)
      run(
        level === "system" ? t("kubeCluster.task.reset", "Reset Quayside's cluster") : t("kubeCluster.task.deleteEverything", "Delete everything in Quayside's cluster"),
        level === "system" ? t("kubeCluster.task.running", "Quayside's cluster is running") : t("kubeCluster.task.runningEmpty", "Quayside's cluster is running, empty"),
        (id, out) => kubeApi.clusterReset(level, id, out),
      );
  };
  const remove = async () => {
    const ok = await confirm({
      title: t("kubeCluster.remove.title", "Remove Quayside's cluster?"),
      body: k3d
        ? engine
          ? t("kubeCluster.remove.containers", "Quayside deletes the cluster's containers on {{engine}} and their volumes, with everything the cluster stores, and takes the quayside context out of your kubeconfig.", { engine })
          : t("kubeCluster.remove.containersTheEngine", "Quayside deletes the cluster's containers on the engine and their volumes, with everything the cluster stores, and takes the quayside context out of your kubeconfig.")
        : data.diskBytes
          ? t("kubeCluster.remove.distroSize", "Quayside deletes the quayside-k3s distro and its disk ({{size}}), and takes the quayside context out of your kubeconfig.", { size: formatBytes(data.diskBytes) })
          : t("kubeCluster.remove.distro", "Quayside deletes the quayside-k3s distro and its disk, and takes the quayside context out of your kubeconfig."),
      confirmLabel: t("kubeCluster.remove.confirm", "Remove"),
      tone: "danger",
    });
    if (!ok) return;
    try {
      client.setQueryData(KUBE_CLUSTER_KEY, await kubeApi.clusterRemove());
      void client.invalidateQueries({ queryKey: KUBE_STATUS_KEY });
    } catch (e) {
      notify({ tone: "danger", title: t("kubeCluster.remove.failed", "Couldn't remove the cluster"), description: (e as { message: string }).message }, "failure");
    }
  };

  const running = data.state === "running";
  const busy = data.state === "starting";
  const partsGone = data.damage?.kind === "parts";
  return (
    <>
      <span style={{ display: "inline-flex", gap: "var(--s2)", flexWrap: "wrap" }}>
        {running ? (
          <Button size="sm" icon={Square} onPress={() => void stop()}>
            {t("kubeCluster.actions.stop", "Stop")}
          </Button>
        ) : (
          <Button size="sm" icon={Play} isDisabled={busy || partsGone} onPress={() => run(t("kubeCluster.task.start", "Start Quayside's cluster"), t("kubeCluster.task.running", "Quayside's cluster is running"), kubeApi.clusterStart)}>
            {t("kubeCluster.actions.start", "Start")}
          </Button>
        )}
        <ResetMenu name={name} isDisabled={busy} onReset={(level) => void reset(level)} />
        <Button size="sm" variant="quiet" icon={Trash} isDisabled={busy} onPress={() => void remove()}>
          {t("kubeCluster.actions.remove", "Remove…")}
        </Button>
      </span>
      {dialog}
    </>
  );
}

/** The k3s release it runs and where support for it stands, with Upgrade… when there's somewhere to go. */
export function KubeClusterVersion() {
  const t = useT();
  const { data } = useKubeCluster();
  const versions = useClusterVersions().data;
  const [open, setOpen] = useState(false);
  if (!data) return null;
  const info = versions?.find((v) => v.version === data.version);
  return (
    <span className="kcs-version-row">
      <Lamp spec={supportLamp(data.versionStatus, info ? supportLine(info) : undefined)} />
      <Button size="sm" icon={ArrowUpCircle} isDisabled={data.upgrades.length === 0 || data.state === "starting"} onPress={() => setOpen(true)}>
        {t("kubeCluster.actions.upgrade", "Upgrade…")}
      </Button>
      {open && <ClusterUpgradeDialog onClose={() => setOpen(false)} />}
    </span>
  );
}

export function clusterVersionHint(s: KubeClusterStatus | undefined): string {
  if (!s) return "";
  const kube = s.version.replace(/^v/, "").split("+")[0];
  const next = s.upgrades.length
    ? s.upgrades.length > 1
      ? t("kubeCluster.version.canMoveOthers", "It can move to {{version}} and others.", { version: s.upgrades[0] })
      : t("kubeCluster.version.canMove", "It can move to {{version}}.", { version: s.upgrades[0] })
    : t("kubeCluster.version.newest", "It's on the newest version Quayside has.");
  return `${t("kubeCluster.version.hint", "k3s {{version}}, which is Kubernetes {{kubernetes}}.", { version: s.version, kubernetes: kube })} ${next}`;
}

/** Turns Quayside's metrics-server on or off as a job with its output in Activity; `pending` is the state it's going to. */
export function useMetricsSwitch() {
  const t = useT();
  const { runTask } = useActivity();
  const engine = useActiveKind();
  const client = useQueryClient();
  const [pending, setPending] = useState<boolean | null>(null);
  const toggle = (on: boolean) => {
    setPending(on);
    runTask(
      engine ?? "wslc",
      on ? t("kubeCluster.metrics.turnOn", "Turn on metrics-server") : t("kubeCluster.metrics.turnOff", "Turn off metrics-server"),
      (id, onOutput) =>
        clusterApi
          .metrics(on, id, onOutput)
          .then((status) => {
            client.setQueryData(KUBE_CLUSTER_KEY, status);
            void client.invalidateQueries({ queryKey: ["kube", "metrics"] });
          })
          .finally(() => setPending(null)),
      { title: on ? t("kubeCluster.metrics.running", "metrics-server is running") : t("kubeCluster.metrics.off", "metrics-server is off"), invalidate: [] },
    );
  };
  return { pending, toggle };
}

export function KubeClusterMetrics() {
  const t = useT();
  const { data } = useKubeCluster();
  const { pending, toggle } = useMetricsSwitch();
  if (!data) return null;
  return <SwitchControl label={t("kubeCluster.metrics.switch", "Run metrics-server")} isSelected={pending ?? data.metrics} isDisabled={pending !== null || data.state !== "running"} onChange={toggle} />;
}

/** Where a cluster has no metrics API: a switch for Quayside's own, and what to do for any other. */
export function MetricsOff({ context, reason }: { context: string; reason: string | null }) {
  const t = useT();
  const cluster = useKubeCluster().data;
  const { pending, toggle } = useMetricsSwitch();
  const ours = !!cluster && cluster.state === "running" && cluster.context === context;
  if (ours) {
    return (
      <Banner
        tone="info"
        icon={ChartLine}
        title={t("kubeCluster.metricsOff.title", "Turn on metrics-server for CPU and memory")}
        actions={
          <Button size="sm" icon={ChartLine} isPending={pending === true} onPress={() => toggle(true)}>
            {t("kubeCluster.metricsOff.turnOn", "Turn On")}
          </Button>
        }
      >
        {t("kubeCluster.metricsOff.ours", "Quayside's cluster can run it. It reads every node and pod every 15 seconds and asks for about 70 MB of memory.")}
      </Banner>
    );
  }
  return (
    <Banner tone="info" icon={ChartLine} title={t("kubeCluster.metricsOff.otherTitle", "This cluster doesn't report CPU and memory")}>
      {reason ? `${reason} ` : ""}
      {t("kubeCluster.metricsOff.install", "Install metrics-server in it, and they show here.")}
    </Banner>
  );
}

export function metricsHint(s: KubeClusterStatus | undefined): string {
  const base = t("kubeCluster.metrics.hint", "CPU and memory for nodes and pods in the cluster browser and on Kubernetes apps. metrics-server asks for about 70 MB of memory.");
  if (s && s.state !== "running") return `${base} ${t("kubeCluster.metrics.startToChange", "Start the cluster to change it.")}`;
  return base;
}

export function KubeClusterSwitch({ field, label }: { field: "addContext" | "startWithQuayside" | "startOnOpen"; label: string }) {
  const t = useT();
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
          .catch((e: { message: string }) => notify({ tone: "danger", title: t("kubeCluster.switch.failed", "Couldn't save the setting"), description: e.message }, "failure"))
      }
    />
  );
}

export function kubectlHint(s: KubeClusterStatus | undefined): string {
  if (!s) return "";
  if (s.kubectl) {
    return s.kubectlDownloaded
      ? t("kubeCluster.kubectl.ours", "Quayside's copy of kubectl {{version}}, in {{path}}.", { version: s.kubectlVersion, path: s.kubectl })
      : t("kubeCluster.kubectl.found", "Quayside uses the kubectl at {{path}}.", { path: s.kubectl });
  }
  return t(
    "kubeCluster.kubectl.missing",
    "Quayside works with clusters through kubectl, and there isn't one on your PATH. Get kubectl {{version}} from dl.k8s.io, checked against a pinned checksum, into the folder Quayside keeps the docker CLI in.",
    { version: s.kubectlVersion },
  );
}

export function KubectlActions() {
  const t = useT();
  const { data } = useKubeCluster();
  const run = useRun();
  if (!data || data.kubectl) return null;
  return (
    <Button size="sm" icon={Download} onPress={() => run(t("kubeCluster.kubectl.get", "Get kubectl"), t("kubeCluster.kubectl.ready", "kubectl is ready"), kubeApi.kubectlInstall, false)}>
      {t("kubeCluster.kubectl.get", "Get kubectl")}
    </Button>
  );
}

export function helmHint(h: ReturnType<typeof useHelmStatus>["data"]): string {
  if (!h) return "";
  if (h.path && h.ours) return t("kubeCluster.helm.ours", "Quayside's copy of Helm {{version}}, in {{path}}. It upgrades, rolls back, installs and uninstalls Helm releases.", { version: String(h.version), path: h.path });
  if (h.path) return t("kubeCluster.helm.found", "Quayside uses the helm at {{path}} ({{version}}) to change Helm releases.", { path: h.path, version: String(h.version) });
  return `${h.problem ? `${h.problem} ` : ""}${t("kubeCluster.helm.missing", "Quayside reads Helm releases without it, and changes them with Helm. Get Helm {{version}} from get.helm.sh, checked against a pinned checksum.", { version: h.pinned })}`;
}

export function HelmActions() {
  const t = useT();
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
        runTask(engine ?? "wslc", t("kubeCluster.helm.get", "Get Helm"), (id, out) => helmApi.get(id, out).then((s) => void client.setQueryData(HELM_STATUS_KEY, s)), {
          title: t("kubeCluster.helm.ready", "Helm is ready"),
          invalidate: [],
        })
      }
    >
      {t("kubeCluster.helm.get", "Get Helm")}
    </Button>
  );
}

/** How kube::status words a kubeconfig kubectl couldn't read; the steps explain every other problem. */
// i18n-ignore: matches the backend's English, never shown
const CONFIG_ERROR = "kubectl couldn't read its configuration";

/** Commands that make a local cluster where Quayside's own can't run. */
// i18n-ignore: commands
const OTHER_CLUSTERS = ["kind create cluster", "minikube start"];

function SetupStep({ done, title, children }: { done: boolean; title: string; children?: ReactNode }) {
  const t = useT();
  const Icon = done ? CircleCheck : Circle;
  return (
    <li className="kube-step" data-done={done || undefined}>
      <Icon size={16} aria-hidden="true" className="kube-step-icon" />
      <div className="kube-step-body">
        <span className="kube-step-title">
          {title}
          <span className="visually-hidden">{done ? t("kubeCluster.setup.done", ", done") : t("kubeCluster.setup.toDo", ", to do")}</span>
        </span>
        {children}
      </div>
    </li>
  );
}

/** Getting from nothing to a cluster to look at: kubectl, then a cluster, each a click where Quayside can do it. */
export function KubeSetup({ status, checking, onRecheck }: { status: KubeStatus; checking: boolean; onRecheck: () => void }) {
  const t = useT();
  const cluster = useKubeCluster().data;
  const run = useRun();
  const [setUp, setSetUp] = useState(false);
  const hasKubectl = !!(status.kubectl ?? cluster?.kubectl);
  const hasCluster = status.contexts.length > 0;
  const start = () => run(t("kubeCluster.task.start", "Start Quayside's cluster"), t("kubeCluster.task.running", "Quayside's cluster is running"), kubeApi.clusterStart);

  const clusterStep = () => {
    if (hasCluster) {
      return <p className="subtle">{t("kubeCluster.setup.contexts", { one: "{{count}} context in your kubeconfig.", other: "{{count}} contexts in your kubeconfig." }, { count: status.contexts.length })}</p>;
    }
    if (!cluster) return null;
    if (cluster.support === "unsupported" && cluster.state === "notInstalled") {
      return (
        <>
          <p className="subtle">
            {cluster.reason} {t("kubeCluster.setup.otherClusters", "Or make one in a terminal, then check again:")}
          </p>
          <ul className="kube-commands">
            {OTHER_CLUSTERS.map((c) => (
              <li key={c}>
                <code translate="no">{c}</code>
                <CopyButton value={c} label={t("kubeCluster.setup.copyCommand", "Copy {{command}}", { command: c })} />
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
                ? cluster.runtimes.some((r) => r.kind === "wsl" && r.support === "available")
                  ? t("kubeCluster.setup.containersOrDistro", "A k3s cluster in containers on {{engine}}, or in a WSL distro of its own.", { engine: engineNames[k3d.engine] })
                  : t("kubeCluster.setup.containers", "A k3s cluster in containers on {{engine}}.", { engine: engineNames[k3d.engine] })
                : t("kubeCluster.setup.distro", "A single-node k3s cluster in its own WSL distro, about 85 MB to download.")}
            </p>
            <div className="kube-actions">
              <Button size="sm" variant="primary" icon={Server} onPress={() => setSetUp(true)}>
                {t("kubeCluster.setup.setUpCluster", "Set Up Cluster…")}
              </Button>
            </div>
          </>
        );
      }
      case "starting":
        return <p className="subtle">{t("kubeCluster.setup.starting", "Starting Quayside's cluster…")}</p>;
      case "running":
        return (
          <p className="subtle">
            {t("kubeCluster.setup.notInKubeconfig", "Quayside's cluster is running, but its context isn't in your kubeconfig. Turn on \"Add the quayside context\" in Settings > Kubernetes.")}
          </p>
        );
      default:
        return (
          <>
            <p className="subtle">{cluster.error ?? t("kubeCluster.setup.stopped", "Quayside's cluster is set up and stopped.")}</p>
            <div className="kube-actions">
              <Button size="sm" variant="primary" icon={Play} onPress={start}>
                {t("kubeCluster.setup.startCluster", "Start Cluster")}
              </Button>
            </div>
          </>
        );
    }
  };

  return (
    <>
      <ol className="kube-steps">
        {/* i18n-ignore: the tool's name */}
        <SetupStep done={hasKubectl} title="kubectl">
          {hasKubectl ? (
            <p className="subtle mono truncate" translate="no" title={status.kubectl ?? cluster?.kubectl ?? undefined}>
              {status.kubectl ?? cluster?.kubectl}
            </p>
          ) : (
            <>
              <p className="subtle">{t("kubeCluster.setup.noKubectl", "Quayside works with clusters through kubectl, and it isn't on PATH.")}</p>
              <div className="kube-actions">
                <KubectlActions />
              </div>
            </>
          )}
        </SetupStep>
        <SetupStep done={hasCluster} title={t("kubeCluster.setup.clusterStep", "A cluster")}>
          {clusterStep()}
        </SetupStep>
      </ol>
      {hasKubectl && status.problem?.startsWith(CONFIG_ERROR) && <p className="subtle">{status.problem}</p>}
      <div className="kube-actions">
        <Button size="sm" variant="quiet" icon={RefreshCw} isPending={checking} onPress={onRecheck}>
          {t("kubeCluster.setup.checkAgain", "Check Again")}
        </Button>
      </div>
      {setUp && <ClusterSetupDialog onClose={() => setSetUp(false)} />}
    </>
  );
}
