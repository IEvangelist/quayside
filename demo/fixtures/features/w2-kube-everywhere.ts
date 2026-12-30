/**
 * Kubernetes on every OS (docs/specs/w2-kube-everywhere.md): Quayside's cluster in a WSL distro or
 * in containers on Docker Engine or Podman, its k3s versions and upgrades, metrics-server's CPU and
 * memory readings, and Helm releases with their history, values and manifests, changed through
 * previews. It all answers from memory, so setting up, upgrading, turning metrics on and changing
 * releases work in the demo.
 */
import type { DiffLine } from "../../../src/lib/ai";
import type { EngineErrorPayload, EngineKind, HelmRelease, KubeClusterRuntime, KubeClusterStatus } from "../../../src/lib/api";
import type { ClusterPlan, PlanLine, SetupEvent, SetupRequest, StepStatus, VersionInfo } from "../../../src/lib/clusterSetup";
import type { ChangeRequest, ChartInfo, ChartVersion, HelmPreview, HelmReleaseDetail, HelmRepo, HelmRevision, HelmStatus, HubPackage, ManifestObject, ObjectChange, ObjectDiff, ValuesCheck } from "../../../src/lib/helm";
import { recordMetrics, type KubeMetrics, type MetricsScope, type PodUsage } from "../../../src/lib/kubeMetrics";
import { kubeGotKubectl, kubeQuaysideContext } from "../kube";
import { job, sender, type Args, type Handler } from "../plumbing";
import { onLinux, onMac, scenario } from "../world";

const id = "w2-kube-everywhere";

export const scenarios: Record<string, string> = {
  [`${id}-docker`]: "Docker Engine in use and no cluster yet: Quayside's cluster can run in containers, or on Windows in a WSL distro of its own.",
  [`${id}-k3d`]: "Quayside's cluster in containers on Docker Engine: k3s 1.36 with an agent and metrics-server, and an upgrade to 1.37.",
  [`${id}-eol`]: "Quayside's cluster on k3s 1.34, past the end of upstream support.",
  [`${id}-no-metrics`]: "Quayside's cluster without metrics-server: Nodes and Pods offer to turn it on.",
  [`${id}-no-helm`]: "No helm on this computer: releases show, and changing them offers to get Helm.",
  [`${id}-hub-down`]: "Artifact Hub doesn't answer searches.",
  [`${id}-fails`]: "Setting up the cluster in containers fails while k3d creates it.",
};

const is = (name: string) => scenario === `${id}-${name}`;
const mine = scenario.startsWith(`${id}-`);
const windows = !onMac && !onLinux;
/** The engine Quayside uses, as handlers.ts starts it: Docker Engine in this feature's scenarios. */
const active: EngineKind = mine ? "docker" : onMac ? "apple" : onLinux ? "docker" : "wslc";
const NAMES: Record<EngineKind, string> = { wslc: "WSL Containers", docker: "Docker Engine", podman: "Podman", apple: "Apple Containers", windows: "Windows Containers" };
const home = onMac ? "/Users/dev" : onLinux ? "/home/dev" : "C:\\Users\\dev";
const path = (...parts: string[]) => parts.join(windows ? "\\" : "/");
const exe = (name: string) => (windows ? `${name}.exe` : name);
const KUBECTL = onMac ? "/opt/homebrew/bin/kubectl" : onLinux ? "/usr/local/bin/kubectl" : "C:\\Program Files\\Docker\\Docker\\resources\\bin\\kubectl.exe";
const MIB = 1024 * 1024;
const fail = (message: string, code: EngineErrorPayload["code"] = "invalidInput", detail: string | null = null) => Promise.reject({ code, message, detail } satisfies EngineErrorPayload);
const isoAgo = (ms: number) => new Date(Date.now() - ms).toISOString();

/** Runs `beats` one after another, `gap` ms apart, then settles as `end` says; cancellable like any job. */
function play<T>(jobId: string | undefined, gap: number, beats: (() => void)[], end: (resolve: (v: T) => void, reject: (e: EngineErrorPayload) => void) => void): Promise<T> {
  return job<T>(jobId, (resolve, reject) => {
    let i = 0;
    const timer = window.setInterval(() => {
      if (i < beats.length) beats[i++]();
      else {
        window.clearInterval(timer);
        end(resolve, reject);
      }
    }, gap);
    return () => window.clearInterval(timer);
  });
}

function lines(onOutput: unknown, text: string[], gap: number, result: () => unknown, jobId?: string) {
  const send = sender<string>(onOutput);
  return play(
    jobId,
    gap,
    text.map((t) => () => send(t)),
    (resolve) => resolve(result()),
  );
}

// ───────────── Versions ─────────────

const VERSIONS: VersionInfo[] = [
  { version: "v1.37.4+k3s1", kubernetes: "1.37.4", status: "supported", endOfLife: "2027-10-28", released: "2026-08-26", default: true },
  { version: "v1.36.8+k3s1", kubernetes: "1.36.8", status: "supported", endOfLife: "2027-06-28", released: "2026-04-22", default: false },
  { version: "v1.35.12+k3s1", kubernetes: "1.35.12", status: "endsSoon", endOfLife: "2027-02-28", released: "2025-12-17", default: false },
  { version: "v1.34.13+k3s1", kubernetes: "1.34.13", status: "endOfLife", endOfLife: "2026-10-27", released: "2025-08-27", default: false },
];
const parts = (v: string) => v.replace(/^v/, "").split("+")[0].split(".").map(Number);
const newer = (a: string, b: string) => {
  const [x, y] = [parts(a), parts(b)];
  for (let i = 0; i < 3; i++) if (x[i] !== y[i]) return x[i] > y[i];
  return false;
};
/** Newer releases of the same minor version or the next, as Kubernetes moves one minor at a time. */
const upgradesFrom = (v: string) => VERSIONS.filter((x) => newer(x.version, v) && parts(x.version)[1] - parts(v)[1] <= 1).map((x) => x.version);

// ───────────── Quayside's cluster ─────────────

interface Cluster {
  state: KubeClusterStatus["state"];
  kind: "wsl" | "k3d" | null;
  engine: EngineKind | null;
  version: string;
  metrics: boolean;
  agents: number;
  ports: { host: number; cluster: number }[];
  location: string | null;
  diskBytes: number | null;
  port: number;
  inKubeconfig: boolean;
  addContext: boolean;
  startWithQuayside: boolean;
  kubectl: string | null;
}

const empty = (): Cluster => ({
  state: "notInstalled",
  kind: null,
  engine: null,
  version: VERSIONS[0].version,
  metrics: false,
  agents: 0,
  ports: [],
  location: null,
  diskBytes: null,
  port: 6443,
  inKubeconfig: false,
  addContext: true,
  startWithQuayside: false,
  kubectl: scenario === "kube-setup" ? null : KUBECTL,
});

function initial(): Cluster {
  if (scenario === "kube-setup" || is("docker") || is("fails") || (onMac && !mine)) return empty();
  if (mine || onLinux) {
    const version = is("k3d") ? "v1.36.8+k3s1" : is("eol") ? "v1.34.13+k3s1" : VERSIONS[0].version;
    return { ...empty(), state: "running", kind: "k3d", engine: active, version, metrics: !is("no-metrics"), agents: is("k3d") ? 1 : 0, ports: is("k3d") ? [{ host: 8080, cluster: 80 }] : [], inKubeconfig: true };
  }
  return { ...empty(), state: "running", kind: "wsl", location: "D:\\Quayside\\kubernetes", diskBytes: 612 * MIB, metrics: true, inKubeconfig: true };
}

let cluster = initial();
/** A first setup in flight, which the backend reports as starting. */
let settingUp = false;

const CANT: Partial<Record<EngineKind, string>> = {
  wslc: "WSL Containers can't run the privileged containers k3s needs. Quayside's cluster can run in a WSL distro of its own instead, or in containers on Docker Engine or Podman.",
  apple: "Apple's containers can't run the privileged containers k3s needs. Choose Docker Engine or Podman to run Quayside's cluster.",
};

function runtimes(): KubeClusterRuntime[] {
  const list: KubeClusterRuntime[] = windows ? [{ kind: "wsl", engine: null, support: "available" }] : [];
  list.push(active === "docker" || active === "podman" ? { kind: "k3d", engine: active, support: "available" } : { kind: "k3d", engine: active, support: "unsupported", reason: CANT[active] ?? "" });
  return list;
}

function status(): KubeClusterStatus {
  const list = runtimes();
  const reasons = list.flatMap((r) => (r.support === "unsupported" ? [r.reason] : []));
  const support = list.some((r) => r.support === "available") ? ({ support: "available" } as const) : ({ support: "unsupported", reason: reasons[reasons.length - 1] ?? "" } as const);
  return {
    ...support,
    state: settingUp && cluster.state === "notInstalled" ? "starting" : cluster.state,
    kind: cluster.kind,
    runtimes: list,
    version: cluster.version,
    versionStatus: VERSIONS.find((v) => v.version === cluster.version)?.status ?? "supported",
    upgrades: cluster.kind ? upgradesFrom(cluster.version) : [],
    metrics: cluster.metrics,
    engine: cluster.engine,
    agents: cluster.agents,
    ports: cluster.ports,
    location: cluster.location,
    defaultLocation: path(home, ".quayside", "k3s"),
    diskBytes: cluster.diskBytes,
    port: cluster.port,
    context: "quayside",
    inKubeconfig: cluster.inKubeconfig,
    addContext: cluster.addContext,
    startWithQuayside: cluster.startWithQuayside,
    kubectl: cluster.kubectl,
    kubectlDownloaded: !!cluster.kubectl?.includes(".quayside"),
    kubectlVersion: "v1.37.4",
    error: null,
    // Quayside's cluster when kubectl can't reach it is demo/fixtures/features/kube-recovery.ts's.
    startOnOpen: false,
    damage: null,
  };
}

const nodesText = (agents: number) => (agents === 0 ? "1 server" : `1 server and ${agents} agent${agents === 1 ? "" : "s"}`);
const andList = (items: string[]) => (items.length < 2 ? items.join("") : `${items.slice(0, -1).join(", ")} and ${items[items.length - 1]}`);
const nodeNames = (agents: number) => ["k3d-quayside-server-0", ...Array.from({ length: agents }, (_, i) => `k3d-quayside-agent-${i}`)];
/** Ports something on this demo computer already listens on. */
const BUSY = new Set([5432, 6379]);

function setupSteps(r: SetupRequest) {
  const steps = [{ id: "kubectl", title: "Get kubectl" }];
  if (r.kind === "wsl") {
    steps.push(
      { id: "download", title: `Download Alpine Linux and k3s ${r.version}` },
      { id: "distro", title: "Create the quayside-k3s WSL distro" },
      { id: "disk", title: "Give it a data disk of its own" },
      { id: "start", title: "Start k3s" },
    );
  } else {
    steps.push({ id: "tool", title: "Get k3d 5.9.0" }, { id: "create", title: `Create ${nodesText(r.agents)} on ${NAMES[active]}` }, { id: "ready", title: "Wait for the nodes" });
  }
  steps.push({ id: "context", title: "Add the quayside context" }, { id: "metrics", title: "Start metrics-server" });
  return steps;
}

function plan(r: SetupRequest): ClusterPlan {
  const problems: string[] = [];
  const out: PlanLine[] = [];
  const apiPort = 6443;
  if (cluster.state !== "notInstalled") problems.push("Quayside's cluster is set up already. Remove it to set it up another way.");
  const runtime = runtimes().find((x) => x.kind === r.kind);
  if (!runtime) problems.push(r.kind === "wsl" ? "A cluster in a WSL distro needs Windows." : "Choose Docker Engine or Podman as Quayside's engine first.");
  else if (runtime.support === "unsupported") problems.push(runtime.reason);
  if (!cluster.kubectl) out.push({ icon: "download", text: "Downloads kubectl v1.37.4 into Quayside's tools folder, checked against a pinned checksum." });
  if (r.kind === "wsl") {
    const location = r.location?.trim() || path(home, ".quayside", "k3s");
    out.push(
      { icon: "download", text: `Downloads Alpine Linux 3.25.1 and k3s ${r.version} (about 85 MB), each checked against a pinned checksum.` },
      { icon: "create", text: `Creates a WSL distro named quayside-k3s with its disk in ${location}.` },
      { icon: "lock", text: `Its API server listens on 127.0.0.1:${apiPort}, reachable from this computer only.` },
      { icon: "keep", text: "It stops when Quayside quits." },
    );
  } else {
    const on = NAMES[active];
    const seen = new Set<number>([apiPort]);
    for (const p of r.ports) {
      if (seen.has(p.host)) problems.push(`Port ${p.host} is published twice. Each port on this computer goes to one place.`);
      else if (BUSY.has(p.host)) problems.push(`Port ${p.host} is in use on this computer.`);
      seen.add(p.host);
    }
    out.push(
      { icon: "download", text: "Downloads k3d 5.9.0 into Quayside's tools folder, checked against a pinned checksum." },
      { icon: "download", text: `${on} pulls rancher/k3s ${r.version.replace("+", "-")} (about 70 MB), pinned by its digest.` },
      { icon: "create", text: `Creates ${nodesText(r.agents)} as containers on ${on}: ${andList(nodeNames(r.agents))}, with a load balancer, k3d-quayside-serverlb.` },
      { icon: "volume", text: "Keeps each node's data in volumes named k3d-quayside-*-data and -node, so an upgrade keeps it." },
      { icon: "lock", text: `Publishes ${andList([`the API server on 127.0.0.1:${apiPort}`, ...r.ports.map((p) => `127.0.0.1:${p.host} to port ${p.cluster}`)])}, reachable from this computer only.` },
      { icon: "keep", text: "Its containers keep running after Quayside quits, like any others. Stop stops them." },
    );
  }
  if (r.addContext) out.push({ icon: "kubeconfig", text: `Adds a quayside context to ${path(home, ".kube", "config")}, keeping a copy of the file as it was.` });
  if (r.metrics) out.push({ icon: "metrics", text: "Runs metrics-server v0.9.2 in kube-system, which asks for about 70 MB of memory." });
  return { lines: out, problems, steps: setupSteps(r), apiPort };
}

/** A run of steps as the backend reports them: the plan, then each step starting, its output and how it ended. */
function stepper(onEvent: unknown) {
  const send = sender<SetupEvent>(onEvent);
  const beats: (() => void)[] = [];
  return {
    beats,
    plan: (steps: { id: string; title: string }[]) => beats.push(() => send({ kind: "steps", steps })),
    step(stepId: string, output: string[], summary: string | null, ms: number, status: StepStatus = "done") {
      beats.push(() => send({ kind: "step", id: stepId, status: "running", summary: null, elapsedMs: null }));
      for (const line of output) beats.push(() => send({ kind: "log", line }));
      beats.push(() => send({ kind: "step", id: stepId, status, summary, elapsedMs: ms }));
    },
    skip: (stepId: string, why: string) => beats.push(() => send({ kind: "step", id: stepId, status: "skipped", summary: why, elapsedMs: null })),
  };
}

function setup(a: Args) {
  const r = a.request as SetupRequest;
  const p = plan(r);
  if (p.problems.length) return fail(p.problems[0]);
  const k3d = r.kind === "k3d";
  const on = NAMES[active];
  const s = stepper(a.onEvent);
  s.plan(p.steps);
  s.step("kubectl", [], cluster.kubectl ? `Using ${cluster.kubectl}` : "kubectl v1.37.4, verified against its pinned checksum", cluster.kubectl ? 40 : 3_200);
  const location = r.location?.trim() || path(home, ".quayside", "k3s");
  if (k3d) {
    s.step("tool", ["Downloading k3d 5.9.0…", "k3d 5.9.0 matches its pinned checksum"], "Verified against its pinned checksum", 2_100);
    const making = [
      `Pulling image 'docker.io/rancher/k3s:${r.version.replace("+", "-")}'`,
      ...nodeNames(r.agents).map((n) => `Creating node '${n}'`),
      "Creating LoadBalancer 'k3d-quayside-serverlb'",
      "Starting servers...",
      ...(r.agents ? ["Starting agents..."] : []),
    ];
    if (is("fails")) {
      s.step("create", making, "Ports are not available: 127.0.0.1:6443 was taken while k3d made the load balancer.", 14_600, "failed");
      return play(a.jobId, 160, s.beats, (_, reject) =>
        reject({ code: "command", message: "k3d couldn't create the cluster, so Quayside removed what it had made.", detail: "Error response from daemon: Ports are not available: exposing port TCP 127.0.0.1:6443 -> 127.0.0.1:0: listen tcp 127.0.0.1:6443: bind: address already in use" }),
      );
    }
    s.step("create", [...making, "Cluster 'quayside' created successfully!"], `${nodesText(r.agents)} on ${on}, API server on 127.0.0.1:${p.apiPort}`, 24_800);
    s.step("ready", [], `${r.agents + 1} node${r.agents ? "s" : ""} Ready`, 9_400);
  } else {
    s.step("download", ["Downloading Alpine Linux 3.25.1…", `Downloading k3s ${r.version}…`], `Alpine Linux 3.25.1 and k3s ${r.version}, verified`, 14_200);
    s.step("distro", [], `quayside-k3s, in ${location}`, 2_900);
    s.step("disk", ["Making a data disk…"], "Its data lives on a disk of its own", 3_100);
    s.step("start", ["Starting k3s…"], `Ready on https://127.0.0.1:${p.apiPort}`, 18_600);
  }
  if (r.addContext) s.step("context", [], "kubectl, Helm and your editor reach it as quayside", 60);
  else s.skip("context", "Off: Quayside reaches the cluster on its own");
  if (r.metrics) s.step("metrics", ["Applying metrics-server v0.9.2 in kube-system…", "Waiting for its first readings…"], "CPU and memory show in the cluster browser", 31_000);
  else s.skip("metrics", "Off: turn it on in Settings > Kubernetes for CPU and memory");
  return play(a.jobId, 160, s.beats, (resolve) => {
    cluster = {
      ...cluster,
      state: "running",
      kind: r.kind,
      engine: k3d ? active : null,
      version: r.version,
      metrics: r.metrics,
      agents: k3d ? r.agents : 0,
      ports: k3d ? r.ports : [],
      location: k3d ? null : location,
      diskBytes: k3d ? null : 180 * MIB,
      port: p.apiPort,
      inKubeconfig: r.addContext,
      addContext: r.addContext,
      kubectl: cluster.kubectl ?? path(home, ".quayside", "bin", exe("kubectl")),
    };
    kubeGotKubectl(cluster.kubectl!);
    if (r.addContext) kubeQuaysideContext(`https://127.0.0.1:${p.apiPort}`);
    resolve(status());
  });
}

function upgrade(a: Args) {
  const to = String(a.version);
  if (cluster.state === "notInstalled") return fail("Set up Quayside's cluster first.");
  if (!upgradesFrom(cluster.version).includes(to)) return fail(`Quayside's cluster can't move from ${cluster.version} to ${to}.`);
  const s = stepper(a.onEvent);
  if (cluster.kind === "k3d") {
    s.plan([
      { id: "tool", title: "Get k3d 5.9.0" },
      { id: "token", title: "Read the cluster's join token" },
      { id: "delete", title: "Remove its containers, keeping its data volumes" },
      { id: "create", title: `Create ${nodesText(cluster.agents)} on k3s ${to}` },
      { id: "ready", title: "Wait for the nodes" },
      { id: "context", title: "Refresh the quayside context" },
    ]);
    s.step("tool", [], null, 30);
    s.step("token", [], "The new containers join the data with it", 410);
    s.step("delete", ["Deleting cluster 'quayside'", "Deleting cluster network 'k3d-quayside'"], null, 2_600);
    s.step("create", [`Pulling image 'docker.io/rancher/k3s:${to.replace("+", "-")}'`, "Starting servers...", "Cluster 'quayside' created successfully!"], `Running k3s ${to}`, 21_300);
    s.step("ready", [], `${cluster.agents + 1} node${cluster.agents ? "s" : ""} Ready on ${to}`, 8_800);
  } else {
    s.plan([
      { id: "download", title: `Download k3s ${to}` },
      { id: "stop", title: `Stop k3s ${cluster.version}` },
      { id: "swap", title: `Put k3s ${to} in place` },
      { id: "start", title: `Start k3s ${to}` },
      { id: "context", title: "Refresh the quayside context" },
    ]);
    s.step("download", [`Downloading k3s ${to}…`], "Verified against its pinned checksum", 6_400);
    s.step("stop", [], null, 1_900);
    s.step("swap", [], `/usr/local/bin/k3s is k3s ${to}`, 700);
    s.step("start", ["Starting k3s…"], `Ready on k3s ${to}`, 16_200);
  }
  if (cluster.addContext) s.step("context", [], null, 50);
  else s.skip("context", "Off");
  return play(a.jobId, 160, s.beats, (resolve) => {
    cluster = { ...cluster, version: to, state: "running" };
    resolve(status());
  });
}

const clusterHandlers: Record<string, Handler> = {
  kube_cluster_status: () => status(),
  kube_cluster_versions: () => VERSIONS,
  kube_cluster_newer: () => (is("docker") ? ["v1.38.1+k3s1"] : []),
  kube_cluster_plan: (a) => plan(a.request as SetupRequest),
  kube_cluster_setup: (a) => {
    const run = setup(a);
    settingUp = true;
    return run.finally(() => (settingUp = false));
  },
  kube_cluster_upgrade: (a) => upgrade(a),
  kube_cluster_start: (a) =>
    lines(a.onOutput, cluster.kind === "k3d" ? ["Starting cluster 'quayside'", "Starting servers...", "Started cluster 'quayside'"] : ["Starting k3s…", "The cluster is ready on https://127.0.0.1:6443"], 220, () => {
      cluster = { ...cluster, state: "running" };
      return status();
    }, a.jobId),
  kube_cluster_stop: () => {
    cluster = { ...cluster, state: "stopped" };
    return status();
  },
  kube_cluster_reset: (a) =>
    lines(a.onOutput, a.level === "system" ? ["Stopping the cluster…", "Starting it again…"] : ["Deleting the cluster's workloads and data…", "Starting it again, empty…"], 260, () => {
      cluster = { ...cluster, state: "running" };
      return status();
    }, a.jobId),
  kube_cluster_remove: () => {
    cluster = { ...empty(), kubectl: cluster.kubectl, startWithQuayside: cluster.startWithQuayside };
    kubeQuaysideContext(null);
    return status();
  },
  kube_cluster_set: (a) => {
    if (typeof a.addContext === "boolean") cluster = { ...cluster, addContext: a.addContext };
    if (typeof a.startWithQuayside === "boolean") cluster = { ...cluster, startWithQuayside: a.startWithQuayside };
    return status();
  },
  kube_cluster_metrics: (a) =>
    lines(
      a.onOutput,
      a.on ? ["Applying metrics-server v0.9.2 in kube-system…", "deployment.apps/metrics-server created", "Waiting for its first readings…", "metrics-server is reading 2 nodes"] : ["Deleting metrics-server from kube-system…", "deployment.apps \"metrics-server\" deleted"],
      300,
      () => {
        cluster = { ...cluster, metrics: !!a.on };
        return status();
      },
      a.jobId,
    ),
  kube_cluster_load_image: (a) =>
    lines(a.onOutput, [`Copying ${a.image} from ${NAMES[a.engine as EngineKind] ?? "the engine"} into the cluster's nodes…`, `${a.image} is in the cluster`], 300, () => null, a.jobId),
  kubectl_install: (a) =>
    lines(a.onOutput, ["Downloading kubectl v1.37.4…", "kubectl v1.37.4 matches its pinned checksum"], 300, () => {
      cluster = { ...cluster, kubectl: path(home, ".quayside", "bin", exe("kubectl")) };
      kubeGotKubectl(cluster.kubectl!);
      return status();
    }, a.jobId),
};

// ───────────── Metrics ─────────────

const NODES = [
  { name: "kind-quayside-control-plane", cpu: 412, memory: 2_310 * MIB, cpuOf: 8_000, memoryOf: 15_800 * MIB },
  { name: "kind-quayside-worker", cpu: 268, memory: 1_640 * MIB, cpuOf: 8_000, memoryOf: 15_800 * MIB },
];
const PODS: { namespace: string; name: string; cpu: number; memory: number; containers: string[] }[] = [
  { namespace: "shop", name: "db-0", cpu: 57, memory: 486 * MIB, containers: ["postgres"] },
  { namespace: "shop", name: "web-7d9f8c6b5-x2k4q", cpu: 41, memory: 96 * MIB, containers: ["web", "log-shipper", "metrics"] },
  { namespace: "shop", name: "web-7d9f8c6b5-p9m3z", cpu: 36, memory: 91 * MIB, containers: ["web", "log-shipper", "metrics"] },
  { namespace: "shop", name: "redis-master-0", cpu: 12, memory: 24 * MIB, containers: ["redis"] },
  { namespace: "payments", name: "api-5f6d7c8b9-q7w8e", cpu: 118, memory: 212 * MIB, containers: ["api"] },
  { namespace: "payments", name: "worker-6c8d9e7f5-m4n5b", cpu: 4, memory: 58 * MIB, containers: ["worker"] },
  { namespace: "cert-manager", name: "cert-manager-7c9d8f6b5-k2j4l", cpu: 3, memory: 33 * MIB, containers: ["cert-manager-controller"] },
  { namespace: "kube-system", name: "metrics-server-5985cbc9d7-h7x2m", cpu: 6, memory: 22 * MIB, containers: ["metrics-server"] },
  { namespace: "kube-system", name: "coredns-6f8b5c7d4-r8t2w", cpu: 4, memory: 18 * MIB, containers: ["coredns"] },
];
const SYSTEM = new Set(["kube-system", "kube-public", "kube-node-lease", "local-path-storage"]);
const TICK = 15_000;

/** One of metrics-server's readings, `tick` 15-second steps from the epoch: CPU wanders, memory creeps. */
function reading(tick: number, namespace: string | null, scope: MetricsScope): KubeMetrics {
  const wave = (i: number, cpu: boolean) => (cpu ? 1 + 0.28 * Math.sin(tick * 0.9 + i * 1.7) + 0.12 * Math.sin(tick * 2.3 + i) : 1 + 0.03 * Math.sin(tick * 0.4 + i) + 0.0008 * (tick % 500));
  const pods: PodUsage[] = PODS.filter((p) => (namespace ? p.namespace === namespace : !SYSTEM.has(p.namespace))).map((p, i) => {
    const cpu = Math.max(1, p.cpu * wave(i, true));
    const memory = Math.round(p.memory * wave(i, false));
    return { namespace: p.namespace, name: p.name, cpuMillis: cpu, memoryBytes: memory, containers: p.containers.map((c, k) => ({ name: c, cpuMillis: k === 0 ? cpu * 0.85 : cpu * 0.15 / Math.max(1, p.containers.length - 1), memoryBytes: k === 0 ? Math.round(memory * 0.8) : Math.round((memory * 0.2) / Math.max(1, p.containers.length - 1)) })) };
  });
  const nodes = NODES.map((n, i) => ({ name: n.name, cpuMillis: n.cpu * wave(i + 20, true), memoryBytes: Math.round(n.memory * wave(i + 20, false)), cpuAllocatableMillis: n.cpuOf, memoryAllocatableBytes: n.memoryOf }));
  return { available: true, reason: null, nodes: scope === "pods" ? [] : nodes, pods: scope === "nodes" ? [] : pods, at: new Date(tick * TICK).toISOString() };
}

function metricsOn(context: string): boolean {
  if (context === "quayside") return cluster.state === "running" && cluster.metrics;
  return !is("no-metrics");
}

/** Contexts the demo has already given a few minutes of readings to, so sparklines draw on the first look. */
const seeded = new Set<string>();

function metrics(a: Args): KubeMetrics {
  const context = String(a.context);
  if (!metricsOn(context)) return { available: false, reason: "The cluster doesn't serve the metrics API, which needs metrics-server.", nodes: [], pods: [], at: null };
  const tick = Math.floor(Date.now() / TICK);
  if (!seeded.has(context)) {
    seeded.add(context);
    for (let back = 14; back >= 1; back--) recordMetrics(context, reading(tick - back, null, "all"));
  }
  return reading(tick, (a.namespace as string | null) ?? null, (a.scope as MetricsScope) ?? "all");
}

// ───────────── Helm ─────────────

interface Doc {
  kind: string;
  name: string;
  namespace: string | null;
  source: string;
  text: string;
}

interface Chart {
  name: string;
  versions: [version: string, app: string][];
  description: string;
  schema: boolean;
  defaults: string;
}

const REDIS_DEFAULTS = `## Redis chart defaults (abridged)
architecture: replication
auth:
  enabled: true
  password: ""
master:
  count: 1
  persistence:
    enabled: true
    size: 8Gi
replica:
  replicaCount: 3
networkPolicy:
  enabled: true
metrics:
  enabled: false
`;

const CHARTS: Record<string, Chart> = {
  redis: {
    name: "redis",
    versions: [
      ["21.2.3", "8.0.3"],
      ["21.2.2", "8.0.3"],
      ["21.2.1", "8.0.2"],
      ["21.2.0", "8.0.2"],
      ["21.1.4", "8.0.1"],
    ],
    description: "Redis(R) is an open source, advanced key-value store.",
    schema: true,
    defaults: REDIS_DEFAULTS,
  },
  "cert-manager": {
    name: "cert-manager",
    versions: [
      ["v1.19.2", "v1.19.2"],
      ["v1.19.1", "v1.19.1"],
      ["v1.18.4", "v1.18.4"],
    ],
    description: "A Helm chart for cert-manager",
    schema: true,
    defaults: "crds:\n  enabled: false\nreplicaCount: 1\nprometheus:\n  enabled: true\nwebhook:\n  replicaCount: 1\n",
  },
  nginx: {
    name: "nginx",
    versions: [
      ["22.1.1", "1.29.3"],
      ["22.1.0", "1.29.2"],
    ],
    description: "NGINX Open Source is a web server that can be also used as a reverse proxy, load balancer, and HTTP cache.",
    schema: true,
    defaults: "replicaCount: 1\nservice:\n  type: LoadBalancer\n  ports:\n    http: 80\n",
  },
  postgresql: {
    name: "postgresql",
    versions: [
      ["17.0.2", "18.1.0"],
      ["17.0.1", "18.0.0"],
    ],
    description: "PostgreSQL (Postgres) is an open source object-relational database known for reliability and data integrity.",
    schema: true,
    defaults: "architecture: standalone\nauth:\n  database: \"\"\nprimary:\n  persistence:\n    size: 8Gi\n",
  },
  "ingress-nginx": {
    name: "ingress-nginx",
    versions: [["4.14.1", "1.14.1"]],
    description: "Ingress controller for Kubernetes using NGINX as a reverse proxy and load balancer",
    schema: true,
    defaults: "controller:\n  replicaCount: 1\n  service:\n    type: LoadBalancer\n",
  },
  grafana: {
    name: "grafana",
    versions: [
      ["10.1.4", "12.2.1"],
      ["10.1.2", "12.2.0"],
    ],
    description: "The leading tool for querying and visualizing time series and metrics.",
    schema: false,
    defaults: "replicas: 1\nadminUser: admin\npersistence:\n  enabled: false\n",
  },
};

const chartNameOf = (ref: string) => ref.replace(/\/+$/, "").split("/").pop()!.replace(/-\d+\.\d+\.\d+\.tgz$/, "");
const chartOf = (ref: string) => CHARTS[chartNameOf(ref)];
const appOf = (chart: string, version: string) => chartOf(chart)?.versions.find(([v]) => v === version)?.[1] ?? "1.0.0";

const labels = (release: string, chart: string, extra = "") => `  labels:\n    app.kubernetes.io/name: ${chart}\n    app.kubernetes.io/instance: ${release}\n    app.kubernetes.io/managed-by: Helm${extra}\n`;
const meta = (kind: string, name: string, namespace: string, release: string, chart: string, api = "v1", extra = "") => `apiVersion: ${api}\nkind: ${kind}\nmetadata:\n  name: ${name}\n  namespace: ${namespace}\n${labels(release, chart, extra)}`;
const pick = (values: string, key: RegExp, fallback: string) => values.match(key)?.[1]?.trim() ?? fallback;

function redisDocs(release: string, ns: string, version: string, app: string, values: string): Doc[] {
  const replication = pick(values, /^architecture:\s*(\S+)/m, "replication") === "replication";
  const replicas = pick(values, /^\s+replicaCount:\s*(\S+)/m, "3");
  const size = pick(values, /^\s+size:\s*(\S+)/m, "8Gi");
  const chartLabel = `\n    helm.sh/chart: redis-${version}\n    app.kubernetes.io/version: ${app}`;
  const statefulSet = (role: string, count: string) =>
    `${meta("StatefulSet", `${release}-${role}`, ns, release, "redis", "apps/v1", chartLabel)}spec:\n  replicas: ${count}\n  serviceName: ${release}-headless\n  template:\n    spec:\n      containers:\n        - name: redis\n          image: registry-1.docker.io/bitnami/redis:${app}\n          ports:\n            - name: redis\n              containerPort: 6379\n          resources:\n            requests:\n              cpu: 100m\n              memory: 128Mi\n  volumeClaimTemplates:\n    - metadata:\n        name: redis-data\n      spec:\n        accessModes: [ReadWriteOnce]\n        resources:\n          requests:\n            storage: ${size}\n`;
  const docs: Doc[] = [
    { kind: "ServiceAccount", name: release, namespace: ns, source: "redis/templates/serviceaccount.yaml", text: `${meta("ServiceAccount", release, ns, release, "redis")}automountServiceAccountToken: false\n` },
    { kind: "Secret", name: release, namespace: ns, source: "redis/templates/secret.yaml", text: `${meta("Secret", release, ns, release, "redis")}type: Opaque\ndata:\n  redis-password: <hidden, 16 bytes, 3f9a1c>\n` },
    { kind: "ConfigMap", name: `${release}-configuration`, namespace: ns, source: "redis/templates/configmap.yaml", text: `${meta("ConfigMap", `${release}-configuration`, ns, release, "redis", "v1", chartLabel)}data:\n  redis.conf: |-\n    appendonly yes\n    save ""\n    ${version >= "21.2.2" ? "maxmemory-policy allkeys-lru" : "maxmemory-policy noeviction"}\n` },
    { kind: "Service", name: `${release}-headless`, namespace: ns, source: "redis/templates/headless-svc.yaml", text: `${meta("Service", `${release}-headless`, ns, release, "redis")}spec:\n  clusterIP: None\n  ports:\n    - name: tcp-redis\n      port: 6379\n` },
    { kind: "Service", name: `${release}-master`, namespace: ns, source: "redis/templates/master/service.yaml", text: `${meta("Service", `${release}-master`, ns, release, "redis")}spec:\n  type: ClusterIP\n  ports:\n    - name: tcp-redis\n      port: 6379\n      targetPort: redis\n` },
    { kind: "StatefulSet", name: `${release}-master`, namespace: ns, source: "redis/templates/master/application.yaml", text: statefulSet("master", "1") },
  ];
  if (replication) {
    docs.push(
      { kind: "Service", name: `${release}-replicas`, namespace: ns, source: "redis/templates/replicas/service.yaml", text: `${meta("Service", `${release}-replicas`, ns, release, "redis")}spec:\n  type: ClusterIP\n  ports:\n    - name: tcp-redis\n      port: 6379\n` },
      { kind: "StatefulSet", name: `${release}-replicas`, namespace: ns, source: "redis/templates/replicas/application.yaml", text: statefulSet("replicas", replicas) },
    );
  }
  if (version >= "21.2.2") {
    docs.push({ kind: "NetworkPolicy", name: release, namespace: ns, source: "redis/templates/networkpolicy.yaml", text: `${meta("NetworkPolicy", release, ns, release, "redis", "networking.k8s.io/v1")}spec:\n  podSelector:\n    matchLabels:\n      app.kubernetes.io/instance: ${release}\n  policyTypes: [Ingress, Egress]\n  ingress:\n    - ports:\n        - port: 6379\n` });
  }
  return docs;
}

function genericDocs(release: string, ns: string, chart: string, version: string, app: string, values: string): Doc[] {
  const replicas = pick(values, /^replica(?:Count|s):\s*(\S+)/m, "1");
  const image = chart === "cert-manager" ? `quay.io/jetstack/cert-manager-controller:${app}` : `registry-1.docker.io/bitnami/${chart}:${app}`;
  return [
    { kind: "ServiceAccount", name: release, namespace: ns, source: `${chart}/templates/serviceaccount.yaml`, text: meta("ServiceAccount", release, ns, release, chart) },
    { kind: "ConfigMap", name: `${release}-config`, namespace: ns, source: `${chart}/templates/configmap.yaml`, text: `${meta("ConfigMap", `${release}-config`, ns, release, chart)}data:\n  chart-version: "${version}"\n` },
    { kind: "Service", name: release, namespace: ns, source: `${chart}/templates/service.yaml`, text: `${meta("Service", release, ns, release, chart)}spec:\n  type: ClusterIP\n  ports:\n    - name: http\n      port: 80\n` },
    {
      kind: "Deployment",
      name: release,
      namespace: ns,
      source: `${chart}/templates/deployment.yaml`,
      text: `${meta("Deployment", release, ns, release, chart, "apps/v1", `\n    helm.sh/chart: ${chart}-${version}`)}spec:\n  replicas: ${replicas}\n  template:\n    spec:\n      containers:\n        - name: ${chart}\n          image: ${image}\n`,
    },
  ];
}

const render = (release: string, ns: string, chart: string, version: string, values: string): Doc[] =>
  chartNameOf(chart) === "redis" ? redisDocs(release, ns, version, appOf(chart, version), values) : genericDocs(release, ns, chartNameOf(chart), version, appOf(chart, version), values);

const manifestOf = (docs: Doc[]) => docs.map((d) => `---\n# Source: ${d.source}\n${d.text}`).join("");

/** A line diff of two texts, with three lines of context around each change and gaps between. */
function lineDiff(before: string, after: string): DiffLine[] {
  const x = before ? before.replace(/\n$/, "").split("\n") : [];
  const y = after ? after.replace(/\n$/, "").split("\n") : [];
  const dp = Array.from({ length: x.length + 1 }, () => new Array<number>(y.length + 1).fill(0));
  for (let i = x.length - 1; i >= 0; i--) for (let j = y.length - 1; j >= 0; j--) dp[i][j] = x[i] === y[j] ? dp[i + 1][j + 1] + 1 : Math.max(dp[i + 1][j], dp[i][j + 1]);
  const all: DiffLine[] = [];
  let i = 0;
  let j = 0;
  while (i < x.length || j < y.length) {
    if (i < x.length && j < y.length && x[i] === y[j]) all.push({ kind: "context", old: ++i, new: ++j, text: x[i - 1] });
    else if (i < x.length && (j === y.length || dp[i + 1][j] >= dp[i][j + 1])) all.push({ kind: "remove", old: ++i, new: null, text: x[i - 1] });
    else all.push({ kind: "add", old: null, new: ++j, text: y[j - 1] });
  }
  const near = all.map((_, k) => all.slice(Math.max(0, k - 3), k + 4).some((l) => l.kind !== "context"));
  const out: DiffLine[] = [];
  all.forEach((l, k) => {
    if (near[k]) out.push(l);
    else if (out.length === 0 || out[out.length - 1].kind !== "gap") out.push({ kind: "gap", old: null, new: null, text: "" });
  });
  while (out.length && out[out.length - 1].kind === "gap") out.pop();
  return out;
}

const ORDER: Record<ObjectChange, number> = { changed: 0, added: 1, removed: 2, unchanged: 3 };

function diffDocs(before: Doc[], after: Doc[]): ObjectDiff[] {
  const key = (d: Doc) => `${d.kind}/${d.namespace ?? ""}/${d.name}`;
  const was = new Map(before.map((d) => [key(d), d]));
  const now = new Map(after.map((d) => [key(d), d]));
  const out: ObjectDiff[] = [];
  const object = (d: Doc): ManifestObject => ({ kind: d.kind, name: d.name, namespace: d.namespace, source: d.source });
  for (const [k, d] of now) {
    const old = was.get(k);
    const lines = old ? (old.text === d.text ? [] : lineDiff(old.text, d.text)) : lineDiff("", d.text);
    const change: ObjectChange = !old ? "added" : old.text === d.text ? "unchanged" : "changed";
    out.push({ ...object(d), change, added: lines.filter((l) => l.kind === "add").length, removed: lines.filter((l) => l.kind === "remove").length, lines });
  }
  for (const [k, d] of was) {
    if (now.has(k)) continue;
    const lines = lineDiff(d.text, "");
    out.push({ ...object(d), change: "removed", added: 0, removed: lines.length, lines });
  }
  return out.sort((a, b) => ORDER[a.change] - ORDER[b.change] || a.kind.localeCompare(b.kind) || a.name.localeCompare(b.name));
}

interface Rev extends HelmRevision {
  chartRef: string;
  values: string;
}

interface Release {
  name: string;
  namespace: string;
  /** Newest first. */
  revisions: Rev[];
}

const HOUR = 3_600_000;
const REDIS_VALUES = "architecture: standalone\nauth:\n  enabled: true\nmaster:\n  persistence:\n    size: 2Gi\n";

const rev = (revision: number, status: string, chartRef: string, version: string, updatedAgo: number, description: string, values: string): Rev => ({
  revision,
  status,
  chart: chartNameOf(chartRef),
  chartVersion: version,
  appVersion: appOf(chartRef, version),
  updated: isoAgo(updatedAgo),
  description,
  chartRef,
  values,
});

let releases: Release[] = [
  {
    name: "redis",
    namespace: "shop",
    revisions: [
      rev(3, "deployed", "bitnami/redis", "21.2.0", 5 * HOUR, "Upgrade complete", REDIS_VALUES),
      rev(2, "superseded", "bitnami/redis", "21.1.4", 30 * HOUR, "Upgrade complete", REDIS_VALUES),
      rev(1, "superseded", "bitnami/redis", "21.1.4", 52 * HOUR, "Install complete", "architecture: standalone\n"),
    ],
  },
  { name: "cert-manager", namespace: "cert-manager", revisions: [rev(1, "deployed", "jetstack/cert-manager", "v1.19.1", 30 * HOUR, "Install complete", "crds:\n  enabled: true\n")] },
];

const listItem = (r: Release): HelmRelease => {
  const top = r.revisions[0];
  return { name: r.name, namespace: r.namespace, revision: top.revision, status: top.status, chart: top.chart, chartVersion: top.chartVersion, appVersion: top.appVersion, updated: top.updated };
};

/** The chart's defaults with your values' top-level keys in their place, as `helm get values --all` reads. */
function computed(chartRef: string, values: string): string {
  const defaults = chartOf(chartRef)?.defaults ?? "";
  const yours = new Set([...values.matchAll(/^([\w-]+):/gm)].map((m) => m[1]));
  const blocks: string[] = [];
  let keep = true;
  for (const line of defaults.split("\n")) {
    const top = line.match(/^([\w-]+):/);
    if (top) keep = !yours.has(top[1]);
    if (keep && line && !line.startsWith("#")) blocks.push(line);
  }
  return `${values.trimEnd()}\n${blocks.join("\n")}\n`.replace(/^\n/, "");
}

const NOTES: Record<string, (r: Release) => string> = {
  redis: (r) =>
    `CHART NAME: redis\n\n** Please be patient while the chart is being deployed **\n\nRedis can be accessed on port 6379 at:\n\n    ${r.name}-master.${r.namespace}.svc.cluster.local\n\nTo get your password run:\n\n    export REDIS_PASSWORD=$(kubectl get secret --namespace ${r.namespace} ${r.name} -o jsonpath="{.data.redis-password}" | base64 -d)\n`,
  "cert-manager": () => "cert-manager v1.19.1 has been deployed successfully!\n\nIn order to begin issuing certificates, you will need to set up a ClusterIssuer or Issuer resource.\n",
};

function detail(r: Release, revision: number | null): HelmReleaseDetail {
  const shown = r.revisions.find((x) => x.revision === (revision ?? r.revisions[0].revision)) ?? r.revisions[0];
  const docs = render(r.name, r.namespace, shown.chartRef, shown.chartVersion ?? "", shown.values);
  const { chartRef, values, ...revisionFields } = shown;
  return {
    ...revisionFields,
    name: r.name,
    namespace: r.namespace,
    notes: NOTES[chartNameOf(chartRef)]?.(r) ?? null,
    history: r.revisions.map(({ chartRef: _ref, values: _values, ...h }) => h),
    values,
    computed: computed(chartRef, values),
    manifest: manifestOf(docs),
    objects: docs.map((d) => ({ kind: d.kind, name: d.name, namespace: d.namespace, source: d.source })),
    hasSchema: chartOf(chartRef)?.schema ?? false,
  };
}

const findRelease = (namespace: string, name: string) => releases.find((r) => r.namespace === namespace && r.name === name);
const missing = (namespace: string, name: string) => fail(`Helm has no release named ${name} in ${namespace}.`, "command");

let helmPath: string | null = is("no-helm") ? null : path(home, ".quayside", "bin", exe("helm"));
let repos: HelmRepo[] = is("no-helm")
  ? []
  : [
      { name: "bitnami", url: "https://charts.bitnami.com/bitnami" },
      { name: "jetstack", url: "https://charts.jetstack.io" },
    ];

const helmStatus = (): HelmStatus => ({ path: helmPath, version: helmPath ? "v4.3.3" : null, ours: !!helmPath, pinned: "4.3.3", problem: helmPath ? null : "Helm isn't on your PATH." });

/** Why Helm can't find `chart`, or null when it can. */
function unresolvable(chart: string): string | null {
  if (/^(oci|https?):\/\//.test(chart) || chart.startsWith("/") || /^[A-Za-z]:\\/.test(chart)) return null;
  const [repo, name] = chart.split("/");
  if (!name) return `Enter the chart as repo/chart, like bitnami/${repo}, an oci:// reference or a URL.`;
  if (!repos.some((r) => r.name === repo)) return `Helm has no repository named ${repo}. Add it in Repositories, or use an oci:// reference.`;
  if (!CHARTS[name]) return `${repo} has no chart named ${name}.`;
  return null;
}

/** A values.schema.json check for the charts that have one, worded as Helm words it. */
function checkValues(chart: string, values: string): ValuesCheck {
  const problems: string[] = [];
  if (values.includes("\t")) problems.push("yaml: found a tab character that violates indentation");
  const name = chartNameOf(chart);
  const architecture = values.match(/^architecture:\s*(\S+)/m)?.[1];
  if ((name === "redis" || name === "postgresql") && architecture && !["standalone", "replication"].includes(architecture)) problems.push("architecture: value must be one of 'standalone', 'replication'");
  const count = values.match(/^\s*replicaCount:\s*(\S+)/m)?.[1];
  if (count && !/^\d+$/.test(count)) problems.push(`${name === "redis" ? "replica.replicaCount" : "replicaCount"}: got string, want integer`);
  const enabled = values.match(/^\s+enabled:\s*(\S+)/m)?.[1];
  if (enabled && !["true", "false"].includes(enabled)) problems.push(`auth.enabled: got string, want boolean`);
  return { ok: problems.length === 0, problems };
}

function preview(objects: ObjectDiff[], chart: string, version: string | null, revision: number | null, notes: string | null): HelmPreview {
  return { objects, chart: chartNameOf(chart), chartVersion: version, appVersion: version ? appOf(chart, version) : null, revision, notes };
}

/** A dry run as a short job, so the dialog shows it working and can cancel it. */
const dryRun = <T>(jobId: string | undefined, result: () => T) => play<T>(jobId, 700, [() => undefined], (resolve) => resolve(result()));

const HUB: HubPackage[] = [
  hub("redis", "bitnami", "https://charts.bitnami.com/bitnami", "Bitnami", "21.2.3", "8.0.3", 312, "Redis(R) is an open source, advanced key-value store. It is often referred to as a data structure server.", { verified: true }),
  hub("redis", "cloudpirates", "oci://registry-1.docker.io/cloudpirates/redis", "CloudPirates", "0.6.1", "8.2.1", 18, "Redis is an open source, in-memory data structure store used as a database, cache, and message broker.", { oci: true }),
  hub("redis-ha", "dandydev", "https://dandydeveloper.github.io/charts", null, "4.33.7", "8.0.2", 141, "Highly available Kubernetes implementation of Redis with Sentinel for failover."),
  hub("nginx", "bitnami", "https://charts.bitnami.com/bitnami", "Bitnami", "22.1.1", "1.29.3", 198, "NGINX Open Source is a web server that can be also used as a reverse proxy, load balancer, and HTTP cache.", { verified: true }),
  hub("ingress-nginx", "ingress-nginx", "https://kubernetes.github.io/ingress-nginx", "Ingress NGINX", "4.14.1", "1.14.1", 1203, "Ingress controller for Kubernetes using NGINX as a reverse proxy and load balancer.", { official: true }),
  hub("postgresql", "bitnami", "https://charts.bitnami.com/bitnami", "Bitnami", "17.0.2", "18.1.0", 287, "PostgreSQL (Postgres) is an open source object-relational database known for reliability and data integrity.", { verified: true }),
  hub("cert-manager", "cert-manager", "https://charts.jetstack.io", "cert-manager", "v1.19.2", "v1.19.2", 534, "A Helm chart for cert-manager, which issues and renews TLS certificates.", { official: true, verified: true }),
  hub("grafana", "grafana", "https://grafana.github.io/helm-charts", "Grafana", "10.1.4", "12.2.1", 765, "The leading tool for querying and visualizing time series and metrics.", { official: true }),
];

function hub(name: string, repo: string, repoUrl: string, repoDisplay: string | null, version: string, appVersion: string, stars: number, description: string, o: { verified?: boolean; official?: boolean; oci?: boolean } = {}): HubPackage {
  return {
    name,
    description,
    version,
    appVersion,
    stars,
    repo,
    repoUrl,
    repoDisplay,
    chart: o.oci ? repoUrl : `${repo}/${name}`,
    needsRepo: !o.oci,
    official: !!o.official,
    verifiedPublisher: !!o.verified,
    url: `https://artifacthub.io/packages/helm/${repo}/${name}`,
  };
}

function installed(r: ChangeRequest, version: string, description: string): Rev {
  return rev(1, "deployed", r.chart, version, 0, description, r.values);
}

const helmHandlers: Record<string, Handler> = {
  helm_status: () => helmStatus(),
  helm_get: (a) =>
    lines(a.onOutput, ["Downloading Helm 4.3.3…", "Helm 4.3.3 matches its pinned checksum"], 300, () => {
      helmPath = path(home, ".quayside", "bin", exe("helm"));
      if (repos.length === 0) repos = [{ name: "bitnami", url: "https://charts.bitnami.com/bitnami" }];
      return helmStatus();
    }, a.jobId),
  kube_helm_releases: (a) => releases.filter((r) => !a.namespace || r.namespace === a.namespace).map(listItem),
  kube_helm_release: (a) => {
    const r = findRelease(a.namespace, a.name);
    return r ? detail(r, a.revision ?? null) : missing(a.namespace, a.name);
  },
  kube_helm_upgrade_preview: (a) => {
    const req = a.request as ChangeRequest;
    const r = findRelease(req.namespace, req.release);
    if (!r) return missing(req.namespace, req.release);
    const why = unresolvable(req.chart) ?? (checkValues(req.chart, req.values).problems[0] ? `values don't meet the chart's schema: ${checkValues(req.chart, req.values).problems[0]}` : null);
    if (why) return fail(why, "command");
    const top = r.revisions[0];
    const version = req.version ?? chartOf(req.chart)?.versions[0][0] ?? "1.0.0";
    return dryRun(a.jobId, () => preview(diffDocs(render(r.name, r.namespace, top.chartRef, top.chartVersion ?? "", top.values), render(r.name, r.namespace, req.chart, version, req.values)), req.chart, version, top.revision + 1, NOTES[chartNameOf(req.chart)]?.(r) ?? null));
  },
  kube_helm_upgrade: (a) => {
    const req = a.request as ChangeRequest;
    const r = findRelease(req.namespace, req.release);
    if (!r) return missing(req.namespace, req.release);
    const version = req.version ?? chartOf(req.chart)?.versions[0][0] ?? "1.0.0";
    const next = r.revisions[0].revision + 1;
    return lines(a.onOutput, [`Release "${r.name}" has been upgraded. Happy Helming!`, `NAME: ${r.name}`, `NAMESPACE: ${r.namespace}`, "STATUS: deployed", `REVISION: ${next}`], 260, () => {
      r.revisions = [{ ...installed(req, version, "Upgrade complete"), revision: next }, ...r.revisions.map((x) => ({ ...x, status: x.status === "deployed" ? "superseded" : x.status }))];
      return next;
    }, a.jobId);
  },
  kube_helm_rollback_preview: (a) => {
    const r = findRelease(a.namespace, a.name);
    if (!r) return missing(a.namespace, a.name);
    const to = r.revisions.find((x) => x.revision === a.revision);
    if (!to) return fail(`${a.name} has no revision ${a.revision}.`);
    const top = r.revisions[0];
    return preview(diffDocs(render(r.name, r.namespace, top.chartRef, top.chartVersion ?? "", top.values), render(r.name, r.namespace, to.chartRef, to.chartVersion ?? "", to.values)), to.chartRef, to.chartVersion, top.revision + 1, null);
  },
  kube_helm_rollback: (a) => {
    const r = findRelease(a.namespace, a.name);
    const to = r?.revisions.find((x) => x.revision === a.revision);
    if (!r || !to) return missing(a.namespace, a.name);
    const next = r.revisions[0].revision + 1;
    return lines(a.onOutput, ["Rollback was a success! Happy Helming!"], 400, () => {
      r.revisions = [{ ...to, revision: next, status: "deployed", updated: isoAgo(0), description: `Rollback to ${to.revision}` }, ...r.revisions.map((x) => ({ ...x, status: x.status === "deployed" ? "superseded" : x.status }))];
      return next;
    }, a.jobId);
  },
  kube_helm_uninstall: (a) =>
    lines(a.onOutput, [`release "${a.name}" uninstalled`], 400, () => {
      releases = releases.filter((r) => !(r.namespace === a.namespace && r.name === a.name));
      return null;
    }, a.jobId),
  kube_helm_install_preview: (a) => {
    const req = a.request as ChangeRequest;
    if (findRelease(req.namespace, req.release)) return fail(`cannot re-use a name that is still in use: ${req.release} is in ${req.namespace} already.`, "command");
    const why = unresolvable(req.chart);
    if (why) return fail(why, "command");
    const version = req.version ?? chartOf(req.chart)?.versions[0][0] ?? "1.0.0";
    return dryRun(a.jobId, () => preview(diffDocs([], render(req.release, req.namespace, req.chart, version, req.values)), req.chart, version, 1, null));
  },
  kube_helm_install: (a) => {
    const req = a.request as ChangeRequest;
    const version = req.version ?? chartOf(req.chart)?.versions[0][0] ?? "1.0.0";
    return lines(a.onOutput, [`NAME: ${req.release}`, `NAMESPACE: ${req.namespace}`, "STATUS: deployed", "REVISION: 1"], 300, () => {
      releases = [...releases, { name: req.release, namespace: req.namespace, revisions: [installed(req, version, "Install complete")] }];
      return 1;
    }, a.jobId);
  },
  helm_chart: (a) => {
    const why = unresolvable(String(a.chart));
    if (why) return fail(why, "command");
    const c = chartOf(String(a.chart));
    const version = (a.version as string | null) ?? c?.versions[0][0] ?? "1.0.0";
    return { name: chartNameOf(String(a.chart)), version, appVersion: appOf(String(a.chart), version), description: c?.description ?? null, defaults: c?.defaults ?? "", hasSchema: c?.schema ?? false } satisfies ChartInfo;
  },
  helm_check_values: (a) => {
    const why = unresolvable(String(a.chart));
    return why ? fail(why, "command") : checkValues(String(a.chart), String(a.values ?? ""));
  },
  helm_chart_versions: (a) => {
    const why = unresolvable(String(a.chart));
    if (why) return fail(why, "command");
    return (chartOf(String(a.chart))?.versions ?? [["1.0.0", "1.0.0"]]).map(([version, appVersion]): ChartVersion => ({ version, appVersion }));
  },
  helm_charts_named: (a) => repos.filter((r) => CHARTS[a.name] && (r.name === "bitnami" ? a.name !== "cert-manager" : r.name === "jetstack" && a.name === "cert-manager")).map((r) => `${r.name}/${a.name}`),
  helm_repos: () => (helmPath ? repos : fail("Quayside changes releases with Helm, which isn't on this computer. Get it in Settings > Kubernetes.", "unsupported")),
  helm_repo_add: (a) => {
    const name = String(a.name);
    if (!/^[a-z0-9][a-z0-9._-]*$/i.test(name)) return fail("A repository's name is letters, digits, dots, dashes and underscores.");
    if (!/^(https?|oci):\/\//.test(String(a.url))) return fail("Enter the repository's address, starting with https://.");
    return lines(a.onOutput, [`"${name}" has been added to your repositories`], 300, () => {
      repos = [...repos.filter((r) => r.name !== name), { name, url: String(a.url) }].sort((x, y) => x.name.localeCompare(y.name));
      return repos;
    }, a.jobId);
  },
  helm_repo_remove: (a) => {
    repos = repos.filter((r) => r.name !== a.name);
    return repos;
  },
  helm_repo_update: (a) => lines(a.onOutput, [...repos.map((r) => `...Successfully got an update from the "${r.name}" chart repository`), "Update Complete. Happy Helming!"], 250, () => null, a.jobId),
  helm_hub_search: (a) => {
    if (is("hub-down")) return fail("Artifact Hub didn't answer. Check your connection, or try again later.", "io", "GET https://artifacthub.io/api/v1/packages/search: operation timed out");
    const q = String(a.query ?? "").toLowerCase().trim();
    return HUB.filter((h) => h.name.includes(q) || h.repo.includes(q) || (h.description ?? "").toLowerCase().includes(q));
  },
};

export const handlers: Record<string, Handler> = {
  ...clusterHandlers,
  kube_metrics: (a) => metrics(a),
  ...helmHandlers,
};
