/**
 * A cluster Quayside can't reach (docs/specs/kube-recovery.md): Quayside's own cluster stopped,
 * without its network, missing parts or unregistered from WSL, and other contexts that refuse,
 * time out, distrust the cluster's certificate, have their credentials refused or don't resolve.
 * kubectl's answers fail for the scenario's context until the cluster is brought back, so the
 * Kubernetes page shows what's wrong and the way back, and Start, Repair and Reset stream their
 * steps as setting up does.
 */
import type { EngineErrorPayload, KubeClusterStatus, KubeReach, KubeStatus } from "../../../src/lib/api";
import type { SetupEvent, StepStatus } from "../../../src/lib/clusterSetup";
import { job, sender, type Args, type Handler } from "../plumbing";
import { scenario } from "../world";

const id = "kube-recovery";

export const scenarios: Record<string, string> = {
  [`${id}-wsl-stopped`]: "Quayside's cluster in its WSL distro is stopped, so kubectl can't reach the quayside context: Start Cluster streams its steps and the page loads.",
  [`${id}-autostart`]: "Quayside's cluster is stopped and set to start when Kubernetes opens: the page starts it on its own.",
  [`${id}-start-fails`]: "Quayside's cluster is stopped, and starting it fails: k3s stops while it starts.",
  [`${id}-k3d-network`]: "Quayside's cluster in containers on Docker Engine lost its network to a prune: Repair makes it again and starts the cluster.",
  [`${id}-k3d-parts`]: "Quayside's cluster in containers lost its server container and that node's data volume: Reset Cluster makes it again, empty.",
  [`${id}-unregistered`]: "The quayside-k3s distro was unregistered outside Quayside: Set Up Again.",
  [`${id}-refused`]: "Another context, kind-quayside, refuses connections: Try Again and Switch Context.",
  [`${id}-timeout`]: "The prod-admin context times out.",
  [`${id}-certificate`]: "The prod-admin cluster's certificate isn't one the context trusts.",
  [`${id}-credentials`]: "The prod-admin cluster refuses the context's credentials.",
  [`${id}-dns`]: "The prod-admin cluster's name doesn't resolve.",
};

const is = (name: string) => scenario === `${id}-${name}`;
const mine = scenario.startsWith(`${id}-`);
const QUAYSIDE = "quayside";
/** The context each scenario opens on: Quayside's own cluster, or one Quayside didn't make. */
const opensOn = is("refused") ? "kind-quayside" : is("timeout") || is("certificate") || is("credentials") || is("dns") ? "prod-admin" : QUAYSIDE;
const ours = opensOn === QUAYSIDE;

let switched = false;
let recovered = false;
let startOnOpen = is("autostart");

/** What kubectl says for the scenario's context while it can't reach the cluster. */
function unreachable(): EngineErrorPayload {
  const reach = (kind: KubeReach["kind"], address: string | null = null, host: string | null = null): KubeReach => ({ kind, address, host });
  const say = (reachOf: KubeReach, message: string, detail: string): EngineErrorPayload => ({ code: "unreachable", message, detail, reach: reachOf });
  if (is("refused")) {
    return say(
      reach("refused", "127.0.0.1:43521"),
      "Nothing answers at 127.0.0.1:43521. The cluster may be stopped, or this context points at an old address.",
      "Unable to connect to the server: dial tcp 127.0.0.1:43521: connectex: No connection could be made because the target machine actively refused it.",
    );
  }
  if (is("timeout")) {
    return say(
      reach("timeout", "10.40.12.7:443"),
      "10.40.12.7:443 didn't answer in time. The cluster may be busy or starting, or this network can't reach it.",
      "Unable to connect to the server: dial tcp 10.40.12.7:443: i/o timeout",
    );
  }
  if (is("certificate")) {
    return say(
      reach("certificate"),
      "The cluster has a certificate this context doesn't trust. If the cluster was made again, its kubeconfig needs the new certificate authority.",
      "Unable to connect to the server: tls: failed to verify certificate: x509: certificate signed by unknown authority",
    );
  }
  if (is("credentials")) {
    return say(
      reach("credentials"),
      "The cluster refused this context's credentials, or they've expired. Sign in again with the tool that made the context.",
      "error: You must be logged in to the server (Unauthorized)",
    );
  }
  if (is("dns")) {
    return say(
      reach("dns", null, "prod.k8s.example.com"),
      "prod.k8s.example.com doesn't resolve to an address. The cluster may be gone, or it's only reachable on another network, such as a VPN.",
      "Unable to connect to the server: dial tcp: lookup prod.k8s.example.com: no such host",
    );
  }
  // Quayside's own cluster, stopped: what the maintainer saw.
  return say(
    reach("refused", "127.0.0.1:6443"),
    "Nothing answers at 127.0.0.1:6443. The cluster may be stopped, or this context points at an old address.",
    "Unable to connect to the server: dial tcp 127.0.0.1:6443: connectex: No connection could be made because the target machine actively refused it.",
  );
}

/** Whether kubectl fails for `context` now. */
const failing = (context: unknown) => mine && !recovered && context === opensOn;

/** Quayside's cluster as the scenario has it, laid over what the Kubernetes fixture answers. */
function cluster(s: KubeClusterStatus): KubeClusterStatus {
  const withSetting = { ...s, startOnOpen };
  if (!mine || !ours) return withSetting;
  const k3d = is("k3d-network") || is("k3d-parts");
  const shape = k3d
    ? { kind: "k3d" as const, engine: "docker" as const, location: null, diskBytes: null, agents: is("k3d-parts") ? 1 : 0, metrics: false }
    : { kind: "wsl" as const, engine: null, location: "D:\\Quayside\\kubernetes", diskBytes: 612 * 1024 * 1024, agents: 0, metrics: s.metrics };
  if (recovered) return { ...withSetting, ...shape, state: "running", damage: null, error: null, inKubeconfig: true };
  if (is("k3d-network")) {
    return {
      ...withSetting,
      ...shape,
      state: "stopped",
      damage: { kind: "network", network: "k3d-quayside" },
      error: "Its network, k3d-quayside, was removed, so it can't start. Start makes it again as k3d made it.",
    };
  }
  if (is("k3d-parts")) {
    return {
      ...withSetting,
      ...shape,
      state: "failed",
      damage: { kind: "parts", containers: ["k3d-quayside-server-0"], volumes: ["k3d-quayside-server-0-data"] },
      error: "It can't start: k3d-quayside-server-0 and the volume k3d-quayside-server-0-data are gone. Reset makes the cluster again, empty.",
    };
  }
  if (is("unregistered")) {
    return { ...withSetting, ...shape, state: "notInstalled", kind: null, diskBytes: null, damage: { kind: "unregistered", distro: "quayside-k3s" }, error: null };
  }
  return { ...withSetting, ...shape, state: "stopped", damage: null, error: null };
}

/** The steps of a start or a remake, as the backend streams them, then how it ends. */
function recover(a: Args, base: () => KubeClusterStatus): Promise<KubeClusterStatus> {
  const send = sender<SetupEvent>(a.onEvent);
  const beats: (() => void)[] = [];
  const plan = (steps: [string, string][]) => beats.push(() => send({ kind: "steps", steps: steps.map(([stepId, title]) => ({ id: stepId, title })) }));
  const step = (stepId: string, lines: string[], summary: string | null, ms: number, status: StepStatus = "done") => {
    beats.push(() => send({ kind: "step", id: stepId, status: "running", summary: null, elapsedMs: null }));
    for (const line of lines) beats.push(() => send({ kind: "log", line }));
    beats.push(() => send({ kind: "step", id: stepId, status, summary, elapsedMs: ms }));
  };
  let fails: EngineErrorPayload | null = null;
  if (a.recovery === "reset") {
    plan([
      ["delete", "Delete what's left of it, its volumes too"],
      ["create", "Create 1 server and 1 agent on k3s v1.37.4+k3s1 on Docker Engine"],
      ["ready", "Wait for the nodes"],
      ["context", "Add the quayside context"],
      ["metrics", "Start metrics-server"],
    ]);
    step("delete", ["Deleting cluster 'quayside'", "Deleting cluster network 'k3d-quayside'"], null, 2_400);
    step("create", ["Creating node 'k3d-quayside-server-0'", "Creating node 'k3d-quayside-agent-0'", "Starting servers...", "Cluster 'quayside' created successfully!"], "1 server and 1 agent on Docker Engine, empty", 23_900);
    step("ready", [], "2 nodes Ready", 8_100);
    step("context", [], "kubectl reaches it as the quayside context", 60);
    beats.push(() => send({ kind: "step", id: "metrics", status: "skipped", summary: "Off", elapsedMs: null }));
  } else if (is("k3d-network")) {
    plan([
      ["network", "Make its network, k3d-quayside, again"],
      ["start", "Start its containers on Docker Engine"],
      ["ready", "Wait for the nodes"],
      ["context", "Add the quayside context"],
    ]);
    step("network", [], "k3d-quayside is back, made as k3d made it", 900);
    step("start", ["Starting cluster 'quayside'", "Starting servers...", "Started cluster 'quayside'"], "Its containers run on Docker Engine", 6_400);
    step("ready", [], "1 node Ready", 3_200);
    step("context", [], "kubectl reaches it as the quayside context", 50);
  } else {
    plan([
      ["start", "Start k3s in the quayside-k3s WSL distro"],
      ["context", "Add the quayside context"],
    ]);
    if (is("start-fails")) {
      step("start", ["Starting k3s v1.37.4+k3s1…", "Waiting for the API server and node (15s)…"], "k3s stopped while starting (exit status: 1).", 17_400, "failed");
      fails = {
        code: "command",
        message: "k3s stopped while starting (exit status: 1).",
        detail: 'level=fatal msg="Error: failed to create listener: failed to listen on 127.0.0.1:6443: listen tcp 127.0.0.1:6443: bind: address already in use"',
      };
    } else {
      step("start", ["Starting k3s v1.37.4+k3s1…", "Waiting for the API server and node (15s)…", "The cluster is ready on https://127.0.0.1:6443"], "Ready on https://127.0.0.1:6443", 18_600);
      step("context", [], "kubectl reaches it as the quayside context", 40);
    }
  }
  return job<KubeClusterStatus>(a.jobId, (resolve, reject) => {
    let i = 0;
    const timer = window.setInterval(() => {
      if (i < beats.length) beats[i++]();
      else {
        window.clearInterval(timer);
        if (fails) reject(fails);
        else {
          recovered = true;
          resolve(cluster(base()));
        }
      }
    }, 350);
    return () => window.clearInterval(timer);
  });
}

/** kubectl fails for the scenario's context until the cluster is back. */
const reaching =
  (base: Handler): Handler =>
  (a) =>
    failing(a.context) ? Promise.reject(unreachable()) : base(a);

export const handlers: Record<string, Handler> = {
  // The Kubernetes fixture's state lives there; this only says how the run went.
  kube_cluster_recover: (a) => recover(a, () => statusNow()),
};

let statusNow: () => KubeClusterStatus = () => {
  throw new Error("kube_cluster_status isn't answered");
};

export const wraps: Record<string, (base: Handler) => Handler> = {
  kube_cluster_status: (base) => {
    statusNow = () => base({}) as KubeClusterStatus;
    return (a) => cluster(base(a) as KubeClusterStatus);
  },
  kube_cluster_set: (base) => (a) => {
    if (typeof a.startOnOpen === "boolean") startOnOpen = a.startOnOpen;
    return cluster(base(a) as KubeClusterStatus);
  },
  kube_cluster_start: (base) => (a) => {
    recovered = true;
    return base(a);
  },
  kube_status: (base) => (a) => {
    const s = base(a) as KubeStatus;
    return mine && !switched && !s.problem ? { ...s, context: opensOn, namespace: null } : s;
  },
  kube_select: (base) => (a) => {
    switched = true;
    return base(a);
  },
  kube_kinds: reaching,
  kube_objects: reaching,
  kube_namespaces: reaching,
  kube_apps: reaching,
  kube_helm_releases: reaching,
};
