/**
 * A kind cluster with two Kubernetes apps, as `kube_apps` maps them: `shop` (a Deployment with an
 * init container, a native sidecar and an exporter, a StatefulSet with its claim, and a seed Job)
 * and `payments`, whose worker runs out of memory, so Diagnose has something to explain.
 */
import type { AppContainer, AppModel, AppWorkload, CanI, CanIAnswer, KubeApps, KubeClusterStatus, KubeForward, KubeStatus, LogLine } from "../../src/lib/api";

const CONTEXT = "kind-quayside";
const now = Date.now();
const ago = (ms: number) => new Date(now - ms).toISOString();

let selected: { context: string | null; namespace: string | null } = { context: CONTEXT, namespace: null };
const forwards: KubeForward[] = [];

export function kubeStatus(): KubeStatus {
  return {
    kubectl: "C:\\Program Files\\Docker\\Docker\\resources\\bin\\kubectl.exe",
    version: "v1.33.1",
    contexts: [
      { name: CONTEXT, cluster: CONTEXT, server: "https://127.0.0.1:43521", namespace: null },
      { name: "prod-admin", cluster: "prod", server: "https://prod.k8s.example.com", namespace: "payments" },
      { name: "quayside", cluster: "quayside", server: "https://127.0.0.1:6443", namespace: null },
    ],
    current: CONTEXT,
    context: selected.context,
    namespace: selected.namespace,
    problem: null,
  };
}

/** Quayside's own cluster, running on D:. */
export function kubeClusterStatus(): KubeClusterStatus {
  return {
    support: "available",
    state: "running",
    version: "v1.37.4+k3s1",
    location: "D:\\Quayside\\kubernetes",
    diskBytes: 612 * 1024 * 1024,
    port: 6443,
    context: "quayside",
    inKubeconfig: true,
    addContext: true,
    startWithQuayside: false,
    kubectl: "C:\\Program Files\\Docker\\Docker\\resources\\bin\\kubectl.exe",
    kubectlDownloaded: false,
    kubectlVersion: "v1.37.4",
    error: null,
  };
}

export function kubeSelect(context: string | null, namespace: string | null) {
  selected = { context, namespace };
}

export const kubeNamespaces = () => ["default", "kube-node-lease", "kube-public", "kube-system", "local-path-storage", "payments", "shop"];

function container(name: string, c: Partial<AppContainer>): AppContainer {
  return {
    name,
    role: "main",
    sidecarOf: null,
    containerId: null,
    containerName: name,
    image: null,
    build: false,
    state: "running",
    health: null,
    healthcheck: false,
    exitCode: null,
    ports: [],
    networks: [],
    mounts: [],
    restarts: 0,
    ...c,
  };
}

function pod(name: string, ready: number, containers: number, restarts = 0, reason: string | null = null, phase = "Running") {
  return { name, phase, ready, containers, restarts, node: "quayside-control-plane", reason };
}

function forwardPort(target: string, port: number) {
  return forwards.find((f) => f.target === target && f.remotePort === port)?.localPort ?? null;
}

function shop(): AppModel {
  const webPod = "web-7d9f8c6b5-x2k4q";
  const local = forwardPort("service/web", 80);
  const workloads: AppWorkload[] = [
    {
      name: "db",
      replicas: 1,
      kind: "StatefulSet",
      ready: 1,
      pods: [pod("db-0", 1, 1)],
      containers: [
        container("db", {
          containerId: "db-0",
          containerName: "postgres",
          image: "postgres:16-alpine",
          ports: [{ hostIp: null, hostPort: null, containerPort: 5432, protocol: "tcp" }],
          mounts: [{ kind: "volume", source: "data-db-0", volume: "data-db-0", target: "/var/lib/postgresql/data", readOnly: false }],
        }),
      ],
    },
    {
      name: "seed",
      replicas: 1,
      kind: "Job",
      ready: 1,
      pods: [pod("seed-4xk2p", 0, 1, 0, null, "Succeeded")],
      containers: [container("seed", { role: "init", containerId: "seed-4xk2p", image: "busybox:1.37", state: "exited", exitCode: 0, reason: "Completed" })],
    },
    {
      name: "web",
      replicas: 2,
      kind: "Deployment",
      ready: 2,
      pods: [pod(webPod, 3, 3), pod("web-7d9f8c6b5-p9m3z", 3, 3, 1)],
      containers: [
        container("web/migrate", { role: "init", containerId: webPod, containerName: "migrate", image: "busybox:1.37", state: "exited", exitCode: 0, reason: "Completed" }),
        container("web/log-shipper", { role: "sidecar", sidecarOf: "web", containerId: webPod, containerName: "log-shipper", image: "fluent/fluent-bit:3.2" }),
        container("web/metrics", {
          role: "sidecar",
          sidecarOf: "web",
          containerId: webPod,
          containerName: "metrics",
          image: "nginx/nginx-prometheus-exporter:1.3",
          ports: [{ hostIp: null, hostPort: null, containerPort: 9113, protocol: "tcp" }],
        }),
        container("web", {
          containerId: webPod,
          image: "nginx:1.27-alpine",
          health: "healthy",
          healthcheck: true,
          restarts: 1,
          ports: [{ hostIp: local ? "127.0.0.1" : null, hostPort: local, containerPort: 8080, protocol: "tcp" }],
          mounts: [{ kind: "volume", source: null, volume: null, target: "/var/cache/nginx", readOnly: false }],
        }),
      ],
    },
  ];
  return {
    name: "shop",
    provider: "kubernetes",
    file: null,
    dir: null,
    workloads,
    networks: [],
    volumes: [{ key: "data-db-0", name: "data-db-0", external: false }],
    endpoints: local ? [{ workload: "web", hostIp: "127.0.0.1", hostPort: local, containerPort: 8080, protocol: "tcp" }] : [],
    edges: [
      { from: "web/migrate", to: "web", kind: "dependsOn", condition: "service_completed_successfully" },
      { from: "web", to: "web/log-shipper", kind: "sharesNetwork", condition: null },
      { from: "web", to: "web/metrics", kind: "sharesNetwork", condition: null },
      { from: "db", to: "data-db-0", kind: "volume", condition: null },
    ],
    status: { phase: "up", longRunning: 4, longRunningUp: 4, inits: 2, initsDone: 2, detail: null },
    running: 4,
    openedMs: null,
    missing: false,
    watch: { workloads: [], issues: [] },
    kube: {
      id: "k8s/shop/shop",
      context: CONTEXT,
      namespace: "shop",
      groupedBy: "app.kubernetes.io/part-of",
      services: [
        { name: "db", kind: "ClusterIP", clusterIp: null, ports: [{ name: "postgres", port: 5432, targetPort: 5432, nodePort: null, protocol: "tcp" }], workloads: ["db"], external: [] },
        { name: "web", kind: "ClusterIP", clusterIp: "10.96.12.34", ports: [{ name: "http", port: 80, targetPort: 8080, nodePort: null, protocol: "tcp" }], workloads: ["web"], external: [] },
      ],
      claims: [{ name: "data-db-0", phase: "Bound", capacity: "1Gi", storageClass: "standard", accessModes: ["ReadWriteOnce"] }],
      events: [
        {
          objectKind: "Pod",
          objectName: "web-7d9f8c6b5-p9m3z",
          reason: "Unhealthy",
          message: 'Readiness probe failed: Get "http://10.244.0.13:8080/": dial tcp 10.244.0.13:8080: connect: connection refused',
          count: 2,
          lastSeen: ago(42 * 60_000),
          warning: true,
        },
      ],
      forwards: forwards.filter((f) => f.namespace === "shop"),
    },
  };
}

function payments(): AppModel {
  const workerPod = "worker-6c8d9e7f5-m4n5b";
  return {
    name: "payments",
    provider: "kubernetes",
    file: null,
    dir: null,
    workloads: [
      {
        name: "api",
        replicas: 1,
        kind: "Deployment",
        ready: 1,
        pods: [pod("api-5f6d7c8b9-q7w8e", 1, 1)],
        containers: [container("api", { containerId: "api-5f6d7c8b9-q7w8e", image: "ghcr.io/acme/payments-api:3.2", ports: [{ hostIp: null, hostPort: null, containerPort: 3000, protocol: "tcp" }] })],
      },
      {
        name: "worker",
        replicas: 1,
        kind: "Deployment",
        ready: 0,
        pods: [pod(workerPod, 0, 1, 6, "CrashLoopBackOff")],
        containers: [container("worker", { containerId: workerPod, image: "python:3.12-slim", state: "restarting", exitCode: 137, reason: "OOMKilled", restarts: 6 })],
      },
    ],
    networks: [],
    volumes: [],
    endpoints: [],
    edges: [],
    status: { phase: "unhealthy", longRunning: 2, longRunningUp: 1, inits: 0, initsDone: 0, detail: "worker ran out of memory (OOMKilled) and restarted 6 times." },
    running: 1,
    openedMs: null,
    missing: false,
    watch: { workloads: [], issues: [] },
    kube: {
      id: "k8s/payments/payments",
      context: CONTEXT,
      namespace: "payments",
      groupedBy: "app.kubernetes.io/part-of",
      services: [{ name: "api", kind: "ClusterIP", clusterIp: "10.96.40.2", ports: [{ name: "http", port: 80, targetPort: 3000, nodePort: null, protocol: "tcp" }], workloads: ["api"], external: [] }],
      claims: [],
      events: [
        {
          objectKind: "Pod",
          objectName: workerPod,
          reason: "BackOff",
          message: `Back-off restarting failed container worker in pod ${workerPod}_payments(b2000000-0000-4000-8000-000000000003)`,
          count: 27,
          lastSeen: ago(40_000),
          warning: true,
        },
      ],
      forwards: forwards.filter((f) => f.namespace === "payments"),
    },
  };
}

export function kubeApps(context: string, namespace: string | null): KubeApps {
  const all = context === CONTEXT ? [shop(), payments()] : [];
  return { context, namespace, apps: all.filter((a) => !namespace || a.kube?.namespace === namespace), warnings: [] };
}

export const kubeCanI = (checks: CanI[]): CanIAnswer[] => checks.map((c) => ({ ...c, allowed: true, reason: null }));

let nextPort = 18080;
export function kubeForwardStart(context: string, namespace: string, target: string, remotePort: number): KubeForward {
  const f: KubeForward = { id: `pf-${nextPort}`, context, namespace, target, remotePort, localPort: nextPort++, state: "running" };
  forwards.push(f);
  return f;
}

export function kubeForwardStop(id: string) {
  const at = forwards.findIndex((f) => f.id === id);
  if (at >= 0) forwards.splice(at, 1);
  return at >= 0;
}

const LINES: Record<string, (i: number) => string> = {
  web: (i) => `10.244.0.1 - - [${new Date(now - (40 - i) * 1500).toUTCString()}] "GET /${["", "products", "cart", "health"][i % 4]} HTTP/1.1" 200 ${612 + i * 7} "-" "kube-probe/1.33"`,
  "log-shipper": (i) => `[${new Date(now - (40 - i) * 1500).toISOString()}] [ info] [output:stdout:stdout.0] flushed ${3 + (i % 5)} records`,
  metrics: (i) => `level=info ts=${new Date(now - (40 - i) * 1500).toISOString()} msg="scraped nginx stub_status" connections=${2 + (i % 3)}`,
  migrate: (i) => ["migrating", "applied 0007_orders_index.sql", "schema is up to date"][i % 3],
  postgres: (i) => `${new Date(now - (40 - i) * 1500).toISOString()} UTC [${60 + i}] LOG:  checkpoint complete: wrote ${i} buffers`,
  seed: (i) => ["seeding the catalog", "inserted 48 products", "done"][i % 3],
  api: (i) => JSON.stringify({ level: 30, time: now - (40 - i) * 1500, msg: "request completed", res: { statusCode: 200 }, responseTime: 4 + (i % 9) }),
  worker: (i) =>
    [
      "Loading the fraud model (1.2 GB)…",
      "Traceback (most recent call last):",
      '  File "/app/worker.py", line 31, in <module>',
      "    model = load_model(MODEL_PATH)",
      "MemoryError",
    ][i % 5],
};

/** Lines for one container, the way the backend hands them over: timestamped and leveled. */
export function kubeLogLines(container: string, from: number, count: number): LogLine[] {
  const gen = LINES[container] ?? ((i: number) => `${container} line ${i}`);
  return Array.from({ length: count }, (_, k) => {
    const i = from + k;
    const text = gen(i);
    const error = /Traceback|Error/.test(text);
    return { stream: error ? "stderr" : "stdout", timestamp: new Date(now - (40 - i) * 1500).toISOString(), text, level: error ? "error" : "info" } as LogLine;
  });
}

export const kubeRunning = (container: string) => !["migrate", "seed", "worker"].includes(container);
