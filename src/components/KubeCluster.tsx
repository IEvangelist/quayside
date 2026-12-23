import { type QueryClient, useQueryClient } from "@tanstack/react-query";
import { open } from "@tauri-apps/plugin-dialog";
import { CircleCheck, Circle, Download, FolderOpen, Play, RefreshCw, Server, Square, Trash } from "lucide-react";
import type { KubeClusterStatus, KubeStatus, ResetLevel } from "../lib/api";
import { useActivity } from "../lib/activity";
import { useActiveKind } from "../lib/engine";
import { formatBytes, pluralize } from "../lib/format";
import { KUBE_CLUSTER_KEY, KUBE_STATUS_KEY, kubeApi, useKubeCluster } from "../lib/kube";
import { useUi } from "../lib/ui";
import type { ReactNode } from "react";
import { CopyButton } from "./DetailLayout";
import { ResetBody, ResetMenu } from "./EngineReset";
import { Button, SwitchControl } from "./ui";

/** One line on how Quayside's cluster is, for the setting's preview. */
export function clusterLine(s: KubeClusterStatus | undefined): { tone?: string; text: string } | null {
  if (!s) return null;
  if (s.support === "unsupported") return { text: s.reason };
  switch (s.state) {
    case "notInstalled":
      return null;
    case "starting":
      return { tone: "info", text: "Starting…" };
    case "running":
      return { tone: "ok", text: `Running on https://127.0.0.1:${s.port}${s.diskBytes ? `, ${formatBytes(s.diskBytes)} on disk` : ""}.` };
    case "failed":
      return { tone: "danger", text: s.error ?? "It stopped while starting." };
    default:
      return { text: `Stopped${s.diskBytes ? `, ${formatBytes(s.diskBytes)} on disk` : ""}.` };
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
  const base = "A single-node k3s cluster in its own WSL distro, for trying manifests and Helm charts locally. It works with every engine, WSL Containers included, and loads images from the engine without a registry.";
  if (!s || s.state === "notInstalled") return `${base} Setting it up downloads about 85 MB.`;
  return `${base} Its disk is in ${s.location ?? "its folder"}.`;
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
          .then((status) => {
            client.setQueryData(KUBE_CLUSTER_KEY, status);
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

/** Shows Quayside's cluster on the Apps and Kubernetes pages once it's up, unless a context is already picked. */
async function showCluster(client: QueryClient, s: KubeClusterStatus): Promise<KubeClusterStatus> {
  if (s.state === "running" && s.inKubeconfig && !client.getQueryData<KubeStatus>(KUBE_STATUS_KEY)?.context) {
    await kubeApi.select(s.context, "default").catch(() => undefined);
  }
  return s;
}

/** Sets up Quayside's cluster with its disk in `folder` (or the default one), after asking. */
export function useClusterSetUp() {
  const { data } = useKubeCluster();
  const { confirm } = useUi();
  const client = useQueryClient();
  const run = useRun();
  return async (folder?: string) => {
    if (!data) return;
    const location = folder ?? data.defaultLocation;
    const ok = await confirm({
      title: "Set up Quayside's cluster?",
      body: `Quayside downloads Alpine Linux and k3s ${data.version} (about 85 MB), checks each against a pinned checksum, and creates a WSL distro named quayside-k3s in ${location}. Its disk grows with the images and data you put in the cluster. ${data.addContext ? "A quayside context goes into your kubeconfig, so kubectl and other tools can use it." : ""}`,
      confirmLabel: "Set Up",
      tone: "primary",
    });
    if (!ok) return;
    run("Set up Quayside's cluster", "Quayside's cluster is running", (id, out) => kubeApi.clusterInstall(location, data.addContext, id, out).then((s) => showCluster(client, s)));
  };
}

/** Asks for a folder for the cluster's disk; null when the dialog is dismissed. */
async function pickClusterFolder(): Promise<string | null> {
  const folder = await open({ directory: true, title: "Choose a folder for the cluster's disk" });
  return typeof folder === "string" ? folder : null;
}

/** Set Up, Start, Stop, Reset and Remove, as the cluster's state allows. */
export function KubeClusterActions() {
  const { data } = useKubeCluster();
  const { confirm } = useUi();
  const { notify } = useActivity();
  const client = useQueryClient();
  const run = useRun();
  const clusterSetUp = useClusterSetUp();
  if (!data || data.support === "unsupported") return null;

  const setUp = async () => {
    const folder = await pickClusterFolder();
    if (folder) await clusterSetUp(folder);
  };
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
          restart="The quayside-k3s WSL distro stops, and k3s starts again in it."
          deleted={[]}
          keeps="Pods stop and start again with the cluster. Workloads, volumes and images loaded into the cluster stay."
        />
      ) : (
        <>
          <p>Quayside deletes everything in the cluster, and it can't be brought back: every workload, Service and other object, persistent volumes and their data, and images loaded into it.</p>
          <p>k3s itself stays and starts again empty.</p>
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
      body: `Quayside deletes the quayside-k3s distro and its disk${data.diskBytes ? ` (${formatBytes(data.diskBytes)})` : ""}, and takes the quayside context out of your kubeconfig.`,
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
    <span style={{ display: "inline-flex", gap: "var(--s2)", flexWrap: "wrap" }}>
      {data.state === "notInstalled" ? (
        <Button size="sm" icon={Server} onPress={() => void setUp()}>
          Set Up…
        </Button>
      ) : (
        <>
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
        </>
      )}
    </span>
  );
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
  const client = useQueryClient();
  const run = useRun();
  const setUp = useClusterSetUp();
  const hasKubectl = !!(status.kubectl ?? cluster?.kubectl);
  const hasCluster = status.contexts.length > 0;
  const start = () => run("Start Quayside's cluster", "Quayside's cluster is running", (id, out) => kubeApi.clusterStart(id, out).then((s) => showCluster(client, s)));

  const clusterStep = () => {
    if (hasCluster) return <p className="subtle">{pluralize(status.contexts.length, "context")} in your kubeconfig.</p>;
    if (!cluster) return null;
    if (cluster.support === "unsupported") {
      return (
        <>
          <p className="subtle">{cluster.reason} Make one in a terminal, then check again:</p>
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
      case "notInstalled":
        return (
          <>
            <p className="subtle">A single-node k3s cluster in its own WSL distro, about 85 MB to download. Its disk goes in {cluster.defaultLocation}.</p>
            <div className="kube-actions">
              <Button size="sm" variant="primary" icon={Server} onPress={() => void setUp()}>
                Set Up Cluster
              </Button>
              <Button size="sm" variant="quiet" icon={FolderOpen} onPress={() => void pickClusterFolder().then((f) => (f ? setUp(f) : undefined))}>
                Choose Folder…
              </Button>
            </div>
          </>
        );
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
    </>
  );
}
