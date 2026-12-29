/**
 * Pods, Kubernetes YAML, Quadlet units, secrets, and checkpoint and restore for Podman
 * (docs/specs/w2-podman-extras.md), answered from memory so each one changes what the demo shows.
 *
 * `?engine=podman` starts the demo on Podman, with three pods beside the usual containers: ledger,
 * played from Kubernetes YAML and run by a systemd unit; metrics, made from two containers whose
 * originals Quayside kept, degraded because Grafana exited, so the Ports page finds nothing
 * listening behind its port; and nightly, stopped. Two secrets, and a failed unit. On another
 * engine there are no pods, and each Podman action says why.
 *
 * Quayside's Podman machine on Windows and a Mac is rootful, so its units are the system's; on
 * Linux (`?os=linux`), Podman is rootless and its units are your user's.
 */
import type { Container, EngineErrorPayload, EngineInfo, PortBinding } from "../../../src/lib/api";
import type {
  CheckpointRequest,
  GenerateRequest,
  InstallRequest,
  Inside,
  KubeContainer,
  KubePlan,
  KubePod,
  KubePort,
  PlannedMember,
  PlannedPodPort,
  PlayRequest,
  Pod,
  PodAction,
  PodDetail,
  PodPlan,
  PodRequest,
  PodStatus,
  QuadletList,
  QuadletStatus,
  QuadletUnit,
  RestoreRequest,
  Secret,
  UnitAction,
  UnitPreview,
} from "../../../src/lib/podman";
import { findImage } from "../images";
import { demoEngine } from "../params";
import { job, saveAnswers, sender, timeline, type Handler } from "../plumbing";
import { addContainer, allDefs, containerId, containerList, defOf, engines, nameOf, netDefs, networks, onLinux, onMac, scenario, setState, type ContainerDef } from "../world";
import { ago, DAY, hex, HOUR, MIN, NOW } from "../util";

const ID = "w2-podman-extras";

export const scenarios = {
  [`${ID}-empty`]: "Podman with no pods, secrets or systemd units yet",
  [`${ID}-fail`]: "Podman refuses: nightly won't start, the YAML's image won't pull, the secret's name is taken and the unit won't start",
  [`${ID}-no-systemd`]: "The Podman machine runs without systemd, so systemd units say why they're missing",
  [`${ID}-rootful`]: "Rootful Podman on Linux with CRIU, so containers can be checkpointed and restored",
};

const is = (name: string) => scenario === `${ID}-${name}`;
const failing = is("fail");
const rootful = is("rootful");
/** The pods, secrets and units exist only in the Podman world. */
const world = demoEngine === "podman" && !is("empty");

const refusal = (code: EngineErrorPayload["code"], message: string, detail: string | null = null): EngineErrorPayload => ({ code, message, detail });

// ───────────── What each engine can do (src-tauri/src/podman/mod.rs) ─────────────

const CHECKPOINT_ROOTLESS = "Rootless Podman can't checkpoint containers: CRIU needs root. Run Podman as root to checkpoint and restore containers.";
const CHECKPOINT_MACHINE = "Checkpoint and restore need rootful Podman on Linux with CRIU. A Podman machine doesn't include CRIU, so Quayside can't checkpoint containers here.";

type Capability = EngineInfo["capabilities"][number];

for (const engine of engines) {
  const podman = engine.kind === "podman";
  const name = engine.displayName;
  const no = (feature: string, reason: string): Capability => ({ feature, support: "unsupported", reason });
  const yes = (feature: string): Capability => ({ feature, support: "available" });
  engine.capabilities.push(
    podman ? yes("pods") : no("pods", `${name} has no pods. Group containers in a Compose app, or switch to Podman for pods.`),
    podman ? yes("kube.play") : no("kube.play", `${name} can't run Kubernetes YAML. Switch to Podman, which can.`),
    podman ? yes("kube.generate") : no("kube.generate", `${name} can't write Kubernetes YAML for a container. Switch to Podman, which can.`),
    podman ? yes("quadlet") : no("quadlet", `Quadlet runs Podman containers as systemd services, and ${name} isn't Podman.`),
    podman
      ? yes("secrets")
      : engine.kind === "docker"
        ? no("secrets", "Docker Engine keeps secrets for Swarm services only, not for the containers you run. Podman keeps them for any container.")
        : no("secrets", `${name} has no secrets. Podman keeps them for any container.`),
    !podman
      ? no("containers.checkpoint", `Checkpoint and restore need rootful Podman on Linux with CRIU, and ${name} isn't Podman.`)
      : onLinux
        ? rootful
          ? yes("containers.checkpoint")
          : no("containers.checkpoint", CHECKPOINT_ROOTLESS)
        : no("containers.checkpoint", CHECKPOINT_MACHINE),
  );
}

// ───────────── The pods ─────────────

const PAUSE = "localhost/podman-pause:5.6.2-1758110400";
const MACHINE = "podman-machine-default";

interface PodState {
  name: string;
  createdAgo: number;
  /** Its containers' names, yours first. */
  members: string[];
  infra: string;
  how: "kube" | "made" | "cli";
  networks: string[];
  labels: Record<string, string>;
}

const podId = (name: string) => hex(`pod:${name}`);
const infraName = (pod: string) => `${podId(pod).slice(0, 12)}-infra`;
const port = (hostPort: number, containerPort: number): PortBinding => ({ hostIp: "0.0.0.0", hostPort, containerPort, protocol: "tcp" });

function def(d: Partial<ContainerDef> & Pick<ContainerDef, "name" | "image" | "state">): ContainerDef {
  return {
    command: "",
    health: null,
    upFor: d.state === "running" ? 6 * HOUR : 0,
    createdAgo: 2 * DAY,
    ports: [],
    project: null,
    service: null,
    networks: ["podman"],
    ips: {},
    env: [],
    mounts: [],
    restart: "no",
    cpu: d.state === "running" ? 0.8 : 0,
    mem: d.state === "running" ? 48_000_000 : 0,
    limit: 8_250_000_000,
    pids: d.state === "running" ? 6 : 0,
    ...d,
  };
}

const infraDef = (pod: string, state: ContainerDef["state"], ports: PortBinding[], createdAgo: number) =>
  def({ name: infraName(pod), image: PAUSE, command: "/catatonit -P", state, ports, createdAgo, upFor: state === "running" ? createdAgo - MIN : 0, cpu: 0, mem: 400_000, pids: 1 });

const pods: PodState[] = [];

// Podman's default network, which its containers join.
if (demoEngine === "podman") {
  netDefs().push({ name: "podman", driver: "bridge", builtin: true, internal: false, subnet: "10.88.0.0/16", gateway: "10.88.0.1", createdAgo: 41 * DAY });
  networks.push({ id: hex("net:podman"), name: "podman", driver: "bridge", internal: false, ipv6: false, builtin: true, createdAt: ago(41 * DAY) });
}

if (world) {
  const ledger = 2 * DAY + 3 * HOUR;
  addContainer(infraDef("ledger", "running", [port(8085, 8080)], ledger));
  addContainer(def({ name: "ledger-api", image: "ghcr.io/contoso/ledger-api:1.4", command: "/app/ledger-api --listen :8080", state: "running", createdAgo: ledger, upFor: ledger - MIN, env: ["LEDGER_DB=postgres://ledger@localhost:5432/ledger", "LOG_LEVEL=info"], cpu: 1.6, mem: 92_000_000, pids: 11 }));
  addContainer(
    def({
      name: "ledger-db",
      image: "postgres:17-alpine",
      command: "docker-entrypoint.sh postgres",
      state: "running",
      health: "healthy",
      healthcheck: ["CMD-SHELL", "pg_isready -U ledger"],
      createdAgo: ledger,
      upFor: ledger - MIN,
      env: ["POSTGRES_USER=ledger", "POSTGRES_DB=ledger"],
      mounts: [{ type: "volume", name: "ledger-pgdata", source: "/var/lib/containers/storage/volumes/ledger-pgdata/_data", target: "/var/lib/postgresql/data", rw: true }],
      cpu: 0.9,
      mem: 58_000_000,
      pids: 9,
    }),
  );
  pods.push({ name: "ledger", createdAgo: ledger, members: ["ledger-api", "ledger-db"], infra: infraName("ledger"), how: "kube", networks: ["podman"], labels: { app: "ledger" } });

  const metrics = 5 * HOUR;
  addContainer(infraDef("metrics", "running", [port(9090, 9090), port(3001, 3000)], metrics));
  addContainer(def({ name: "metrics-prometheus", image: "docker.io/prom/prometheus:v3.5.0", command: "/bin/prometheus --config.file=/etc/prometheus/prometheus.yml", state: "running", createdAgo: metrics, upFor: metrics - MIN, cpu: 2.4, mem: 186_000_000, pids: 14 }));
  addContainer(def({ name: "metrics-grafana", image: "docker.io/grafana/grafana:12.1.0", command: "/run.sh", state: "exited", exitCode: 1, createdAgo: metrics }));
  addContainer(def({ name: "metrics-prometheus-before-pod", image: "docker.io/prom/prometheus:v3.5.0", command: "/bin/prometheus --config.file=/etc/prometheus/prometheus.yml", state: "exited", createdAgo: 3 * DAY, ports: [port(9090, 9090)] }));
  addContainer(def({ name: "metrics-grafana-before-pod", image: "docker.io/grafana/grafana:12.1.0", command: "/run.sh", state: "exited", createdAgo: 3 * DAY, ports: [port(3001, 3000)] }));
  pods.push({ name: "metrics", createdAgo: metrics, members: ["metrics-prometheus", "metrics-grafana"], infra: infraName("metrics"), how: "made", networks: ["podman"], labels: {} });

  const nightly = 9 * DAY;
  addContainer(infraDef("nightly", "exited", [], nightly));
  addContainer(def({ name: "nightly-backup", image: "docker.io/library/alpine:3.22", command: "sh -c 'pg_dump -h ledger-db ledger | gzip > /backup/ledger.sql.gz'", state: "exited", exitCode: 0, createdAgo: nightly }));
  pods.push({ name: "nightly", createdAgo: nightly, members: ["nightly-backup"], infra: infraName("nightly"), how: "cli", networks: ["podman"], labels: {} });
}

const byName = (name: string) => containerList().find((c) => c.name === name);

function findPod(name: string): PodState {
  const pod = pods.find((p) => p.name === name || podId(p.name).startsWith(name));
  if (!pod) throw refusal("command", `Error: no pod with name or ID ${name} found: no such pod`);
  return pod;
}

function statusOf(pod: PodState): PodStatus {
  const states = pod.members.map((m) => byName(m)?.state ?? "exited");
  const running = states.filter((s) => s === "running").length;
  if (states.length === 0) return byName(pod.infra)?.state === "running" ? "running" : "created";
  if (running === states.length) return "running";
  if (running > 0) return "degraded";
  if (states.every((s) => s === "created")) return "created";
  if (states.some((s) => s === "paused")) return "paused";
  return "exited";
}

function toPod(pod: PodState): Pod {
  const member = (name: string, infra: boolean) => {
    const c = byName(name);
    return { id: c?.id ?? containerId(name), name, state: c?.state ?? "exited", infra };
  };
  return {
    id: podId(pod.name),
    name: pod.name,
    status: statusOf(pod),
    createdAt: ago(pod.createdAgo),
    infraId: containerId(pod.infra),
    members: [...pod.members.map((m) => member(m, false)), member(pod.infra, true)],
    networks: pod.networks,
    labels: pod.labels,
  };
}

function podDetail(pod: PodState): PodDetail {
  const infra = byName(pod.infra);
  const created: Record<PodState["how"], string> = {
    kube: `podman kube play ${onLinux ? "/home/dev/src/ledger/ledger.yaml" : "/mnt/c/Users/dev/src/ledger/ledger.yaml"}`,
    made: `podman pod create --name ${pod.name} ${(infra?.ports ?? []).map((p) => `--publish ${p.hostPort}:${p.containerPort}/${p.protocol}`).join(" ")} --network podman`.replace(/ +/g, " "),
    cli: `podman pod create --name ${pod.name}`,
  };
  return {
    ...toPod(pod),
    ports: infra?.ports ?? [],
    shared: ["net", "ipc", "uts"],
    exitPolicy: pod.how === "kube" ? "stop" : "continue",
    restartPolicy: pod.how === "kube" ? "always" : null,
    hostname: pod.name,
    cgroup: `machine.slice/machine-libpod_pod_${podId(pod.name)}.slice`,
    createCommand: created[pod.how],
    dns: [],
    hosts: [],
  };
}

function setPod(pod: PodState, action: PodAction) {
  const running = action === "start" || action === "restart" || action === "unpause";
  for (const name of [pod.infra, ...pod.members]) {
    const c = byName(name);
    if (c) setState(c.id, action === "pause" ? "paused" : running ? "running" : "exited");
  }
}

function removeContainers(names: string[]) {
  const defs = allDefs();
  for (const name of names) {
    const at = defs.findIndex((d) => nameOf(d) === name);
    if (at >= 0) defs.splice(at, 1);
  }
}

// ───────────── Making a pod from containers ─────────────

function podPlan(request: PodRequest): PodPlan {
  const name = request.name.trim();
  const list = containerList();
  const plan: PodPlan = { name, members: [], ports: [], networks: [], hostname: null, dns: [], dnsSearch: [], dnsOptions: [], hosts: [], problems: [], notes: [], start: false };
  if (pods.some((p) => p.name === name)) plan.problems.push(`A pod named ${name} already exists. Choose another name.`);
  if (request.containers.length === 0) plan.problems.push("Choose at least one container for the pod.");
  for (const id of request.containers) {
    const c = list.find((x) => x.id === id || x.name === id);
    if (!c) {
      plan.problems.push(`There's no container ${id}.`);
      continue;
    }
    const inPod = pods.find((p) => p.members.includes(c.name));
    if (inPod) plan.problems.push(`${c.name} is already in pod ${inPod.name}. Podman can't move a container from one pod to another.`);
    const taken = new Set(list.map((x) => x.name));
    let keptAs = `${c.name}-before-pod`;
    for (let n = 2; taken.has(keptAs); n++) keptAs = `${c.name}-before-pod-${n}`;
    plan.members.push({ id: c.id, name: c.name, image: c.image, running: c.state === "running", keptAs } satisfies PlannedMember);
    for (const p of c.ports) {
      if (p.hostPort == null) continue;
      const other = plan.ports.find((x) => x.hostPort === p.hostPort && x.protocol === p.protocol);
      if (other) plan.problems.push(`${other.from} and ${c.name} both publish host port ${p.hostPort}.`);
      else plan.ports.push({ hostIp: p.hostIp === "0.0.0.0" ? null : p.hostIp, hostPort: p.hostPort, containerPort: p.containerPort, protocol: p.protocol, from: c.name } satisfies PlannedPodPort);
    }
    for (const n of c.networks) if (!plan.networks.includes(n) && n !== "bridge" && n !== "podman") plan.networks.push(n);
    if (c.composeProject) plan.notes.push(`${c.name}: Compose's labels, so the copy is a container of its own, outside ${c.composeProject}.`);
    if (c.state === "running") plan.start = true;
  }
  return plan;
}

function makePod(request: PodRequest): string {
  const plan = podPlan(request);
  addContainer(infraDef(plan.name, plan.start ? "running" : "created", plan.ports.map((p) => ({ hostIp: p.hostIp ?? "0.0.0.0", hostPort: p.hostPort, containerPort: p.containerPort, protocol: p.protocol })), 0));
  // The demo keeps each container's record for the copy in the pod and adds the kept original, so
  // what the lists show matches Podman's, where the original keeps its ID under its new name.
  for (const m of plan.members) {
    const original = defOf(m.id);
    if (!original) continue;
    addContainer({ ...original, name: m.keptAs, state: "exited", upFor: 0 });
    Object.assign(original, { project: null, service: null, ports: [] });
    setState(m.id, plan.start ? "running" : "created");
  }
  pods.push({ name: plan.name, createdAgo: 0, members: plan.members.map((m) => m.name), infra: infraName(plan.name), how: "made", networks: ["podman", ...plan.networks], labels: {} });
  return podId(plan.name);
}

// ───────────── Kubernetes YAML ─────────────

const STOREFRONT_YAML = `# The storefront, as it runs on the cluster.
apiVersion: apps/v1
kind: Deployment
metadata:
  name: storefront
  labels:
    app: storefront
spec:
  replicas: 2
  selector:
    matchLabels:
      app: storefront
  template:
    metadata:
      labels:
        app: storefront
    spec:
      containers:
        - name: web
          image: nginx:1.29-alpine
          ports:
            - containerPort: 80
              hostPort: 8090
          volumeMounts:
            - name: config
              mountPath: /etc/nginx/conf.d
        - name: api
          image: ghcr.io/contoso/storefront-api:2.1
          env:
            - name: DATA_DIR
              value: /data
          volumeMounts:
            - name: data
              mountPath: /data
      volumes:
        - name: config
          configMap:
            name: storefront-config
        - name: data
          persistentVolumeClaim:
            claimName: storefront-data
---
apiVersion: v1
kind: Service
metadata:
  name: storefront
spec:
  selector:
    app: storefront
  ports:
    - port: 80
---
apiVersion: v1
kind: PersistentVolumeClaim
metadata:
  name: storefront-data
spec:
  accessModes: [ReadWriteOnce]
  resources:
    requests:
      storage: 1Gi
---
apiVersion: v1
kind: ConfigMap
metadata:
  name: storefront-config
data:
  default.conf: |
    server { listen 80; location /api/ { proxy_pass http://localhost:5000/; } }
`;

const volumes = new Set(world ? ["ledger-pgdata"] : []);
const docs = (yaml: string) => yaml.split(/^---[ \t]*$/m).map((d) => d.replace(/^\s*#.*$/gm, "").trim()).filter(Boolean);
const top = (doc: string, key: string) => new RegExp(`^${key}:[ \\t]*(\\S+)`, "m").exec(doc)?.[1];
/** The first indented `name:` under a top-level `metadata:` block. */
function metaName(doc: string): string | undefined {
  const lines = doc.split("\n");
  for (let i = 0; i < lines.length; i++) {
    if (!lines[i].startsWith("metadata:")) continue;
    for (const line of lines.slice(i + 1)) {
      if (!/^[ \t]/.test(line)) break;
      const name = /^[ \t]+name:[ \t]*(\S+)/.exec(line)?.[1];
      if (name) return name;
    }
  }
  return undefined;
}

/** Settings that reach past the containers into the computer, worded as kube.rs's `host_access` words them. */
function hostAccess(doc: string, object: string, starts: { name: string; at: number }[]): string[] {
  const out: string[] = [];
  const owner = (at: number) => `Container ${[...starts].reverse().find((s) => s.at < at)?.name ?? "without a name"} in ${object}`;
  const keys: [string, string][] = [
    ["hostNetwork", "which puts it on the host's network instead of its own"],
    ["hostPID", "which lets it see and signal the host's processes"],
    ["hostIPC", "which shares the host's shared memory with it"],
  ];
  for (const [key, what] of keys) if (new RegExp(`^[ \\t]*${key}:[ \\t]*true\\b`, "m").test(doc)) out.push(`${object} sets ${key}: true, ${what}.`);
  for (const m of doc.matchAll(/-[ \t]+name:[ \t]*(\S+)\s*\n[ \t]+hostPath:\s*\n[ \t]+path:[ \t]*(\S+)/g)) out.push(`${object} mounts the host folder ${m[2]} as ${m[1]} (hostPath).`);
  for (const m of doc.matchAll(/privileged:[ \t]*true\b/g)) out.push(`${owner(m.index)} sets privileged: true, which gives it the host's devices and every capability.`);
  for (const m of doc.matchAll(/hostPort:[ \t]*(\d+)(?:\s*\n[ \t]+hostIP:[ \t]*"?([^"\s]+)"?)?/g)) {
    const ip = m[2];
    if (ip === "127.0.0.1" || ip === "::1") continue;
    const on = !ip || ip === "0.0.0.0" || ip === "::" ? "on every address" : `on ${ip}`;
    out.push(`${owner(m.index)} publishes host port ${m[1]} ${on}, so other computers can reach it. hostIP: 127.0.0.1 keeps it to this one.`);
  }
  return out;
}

/** What the backend's plan (src-tauri/src/podman/kube.rs) makes of the YAML, read well enough for the demo's files. */
function kubePlan(yaml: string, replace: boolean): KubePlan {
  const plan: KubePlan = { documents: 0, pods: [], volumes: [], secrets: [], configMaps: [], pulls: [], skipped: [], problems: [], warnings: [], host: [], replace };
  const list = docs(yaml);
  plan.documents = list.length;
  list.forEach((doc, i) => {
    const unbalanced = (open: string, close: string) => doc.split(open).length !== doc.split(close).length;
    if (!/^[A-Za-z]/.test(doc) || !/:/.test(doc.split("\n")[0] ?? "") || unbalanced("[", "]") || unbalanced("{", "}")) {
      throw refusal("invalidInput", `${list.length > 1 ? `Document ${i + 1} isn't YAML` : "That isn't YAML"} Quayside can read: did not find expected ',' or ']' at line 1`);
    }
    const kind = top(doc, "kind");
    const name = metaName(doc);
    if (!kind || !name) {
      plan.problems.push("An object has no kind or no metadata.name, which Podman needs.");
      return;
    }
    switch (kind) {
      case "Pod":
      case "Deployment":
      case "DaemonSet":
      case "Job": {
        const pod = kind === "Pod" ? name : `${name}-pod`;
        const containers: KubeContainer[] = [];
        const ports: KubePort[] = [];
        const starts: { name: string; at: number }[] = [];
        for (const m of doc.matchAll(/-[ \t]+name:[ \t]*(\S+)\s*\n[ \t]+image:[ \t]*(\S+)/g)) {
          containers.push({ name: `${pod}-${m[1]}`, image: m[2], init: false });
          starts.push({ name: m[1], at: m.index });
        }
        plan.host.push(...hostAccess(doc, `${kind} ${name}`, starts));
        for (const m of doc.matchAll(/containerPort:[ \t]*(\d+)\s*\n[ \t]+hostPort:[ \t]*(\d+)(?:\s*\n[ \t]+hostIP:[ \t]*"?([^"\s]+)"?)?/g)) {
          const hostPort = Number(m[2]);
          const holder = containerList().find((c) => c.state === "running" && c.ports.some((p) => p.hostPort === hostPort));
          const own = holder && pods.find((p) => p.name === pod && (p.infra === holder.name || p.members.includes(holder.name)));
          ports.push({ hostIp: m[3] ?? null, hostPort, containerPort: Number(m[1]), protocol: "tcp", takenBy: holder && !(own && replace) ? holder.name : null });
        }
        if (containers.length === 0) plan.problems.push(`${kind} ${name} has no containers to run.`);
        const replicas = Number(/^[ \t]+replicas:[ \t]*(\d+)/m.exec(doc)?.[1] ?? 1);
        if (kind === "Deployment" && replicas > 1) plan.warnings.push(`Deployment ${name} asks for ${replicas} replicas. Podman runs one.`);
        const local = (image: string) => image.replace(/^docker\.io\/(library\/)?/, "");
        for (const c of containers) if (!findImage(local(c.image)) && !containerList().some((x) => local(x.image) === local(c.image)) && !plan.pulls.includes(c.image)) plan.pulls.push(c.image);
        plan.pods.push({ name: pod, kind, source: name, exists: pods.some((p) => p.name === pod), containers, ports } satisfies KubePod);
        break;
      }
      case "PersistentVolumeClaim":
        plan.volumes.push({ name, exists: volumes.has(name) });
        break;
      case "Secret":
        plan.secrets.push({ name, exists: secrets.some((s) => s.name === name) });
        break;
      case "ConfigMap":
        plan.configMaps.push(name);
        break;
      case "Service":
        plan.skipped.push(`Service ${name}: Podman doesn't make Services. Reach the pods at their host ports.`);
        break;
      default:
        plan.skipped.push(`${kind} ${name}: Podman's kube play doesn't read this kind.`);
    }
  });
  if (plan.pods.length + plan.volumes.length + plan.secrets.length === 0 && plan.problems.length === 0) {
    plan.problems.push("The YAML has no Pod, Deployment, DaemonSet, Job, PersistentVolumeClaim or Secret for Podman to make.");
  }
  for (const pod of plan.pods) {
    if (pod.exists && !replace) plan.problems.push(`A pod named ${pod.name} already exists. Turn on Replace to remove it and play the YAML again.`);
    for (const p of pod.ports) if (p.takenBy) plan.problems.push(`Host port ${p.hostPort} is already published by ${p.takenBy}.`);
  }
  for (const s of plan.secrets) if (s.exists && !replace) plan.problems.push(`A secret named ${s.name} already exists. Turn on Replace to make it again from the YAML.`);
  return plan;
}

function play(request: PlayRequest): string[] {
  const plan = kubePlan(request.yaml, request.replace);
  for (const v of plan.volumes) volumes.add(v.name);
  for (const pod of plan.pods) {
    const old = pods.findIndex((p) => p.name === pod.name);
    if (old >= 0) {
      removeContainers([pods[old].infra, ...pods[old].members]);
      pods.splice(old, 1);
    }
    const state = request.start ? "running" : "created";
    addContainer(infraDef(pod.name, state, pod.ports.map((p) => port(p.hostPort, p.containerPort)), 0));
    for (const c of pod.containers) addContainer(def({ name: c.name, image: c.image, state, createdAgo: 0, upFor: 0 }));
    pods.push({ name: pod.name, createdAgo: 0, members: pod.containers.map((c) => c.name), infra: infraName(pod.name), how: "kube", networks: ["podman"], labels: { app: pod.source } });
  }
  return plan.pods.map((p) => p.name);
}

function kubeYaml(request: GenerateRequest): string {
  const deployment = request.kind === "deployment";
  const out: string[] = ["# Save the output of this file and use kubectl create -f to import it into Kubernetes.", "#", "# Created with podman-5.6.2"];
  const docsOut: string[] = [];
  for (const name of request.names) {
    const pod = pods.find((p) => p.name === name || podId(p.name) === name);
    const single = pod ? null : containerList().find((c) => c.id === name || c.name === name);
    if (!pod && !single) throw refusal("command", `Error: ${name} does not refer to a container or pod: no pod with name or ID ${name} found: no such pod`);
    const podName = pod ? pod.name : `${single!.name}-pod`;
    const members = pod ? pod.members.map((m) => byName(m)).filter((c): c is Container => !!c) : [single!];
    const ports = pod ? (byName(pod.infra)?.ports ?? []) : single!.ports;
    const containerLines = members.flatMap((c) => {
      const d = defOf(c.id);
      const short = pod ? c.name.replace(new RegExp(`^${pod.name}-`), "") : c.name;
      const lines = [`  - name: ${short}`, `    image: ${c.image.includes("/") && c.image.includes(".") ? c.image : `docker.io/library/${c.image}`}`];
      const own = ports.filter((p) => p.hostPort != null && (members.length === 1 || p === ports[members.indexOf(c)]));
      if (own.length) lines.push("    ports:", ...own.flatMap((p) => [`    - containerPort: ${p.containerPort}`, `      hostPort: ${p.hostPort}`]));
      const env = (d?.env ?? []).filter((e) => !/^PATH=/.test(e));
      if (env.length) lines.push("    env:", ...env.flatMap((e) => [`    - name: ${e.slice(0, e.indexOf("="))}`, `      value: ${e.slice(e.indexOf("=") + 1)}`]));
      return lines;
    });
    const indent = (lines: string[], by: string) => lines.map((l) => `${by}${l}`);
    const body = ["spec:", "  containers:", ...containerLines];
    docsOut.push(
      deployment
        ? [
            "apiVersion: apps/v1",
            "kind: Deployment",
            "metadata:",
            `  creationTimestamp: "${new Date(NOW).toISOString().replace(/\.\d+Z$/, "Z")}"`,
            "  labels:",
            `    app: ${podName}`,
            `  name: ${podName}-deployment`,
            "spec:",
            "  replicas: 1",
            "  selector:",
            "    matchLabels:",
            `      app: ${podName}`,
            "  template:",
            "    metadata:",
            "      labels:",
            `        app: ${podName}`,
            ...indent(body, "    "),
          ].join("\n")
        : ["apiVersion: v1", "kind: Pod", "metadata:", `  creationTimestamp: "${new Date(NOW).toISOString().replace(/\.\d+Z$/, "Z")}"`, "  labels:", `    app: ${podName}`, `  name: ${podName}`, ...body].join("\n"),
    );
    if (request.service && ports.some((p) => p.hostPort != null)) {
      docsOut.push(
        [
          "apiVersion: v1",
          "kind: Service",
          "metadata:",
          "  labels:",
          `    app: ${podName}`,
          `  name: ${podName}`,
          "spec:",
          "  ports:",
          ...ports.filter((p) => p.hostPort != null).flatMap((p) => [`  - name: "${p.containerPort}"`, `    nodePort: ${30000 + ((p.hostPort ?? 0) % 2768)}`, `    port: ${p.containerPort}`, `    targetPort: ${p.containerPort}`]),
          "  selector:",
          `    app: ${podName}`,
          "  type: NodePort",
        ].join("\n"),
      );
    }
  }
  return `${out.join("\n")}\n${docsOut.join("\n---\n")}\n`;
}

// ───────────── Secrets ─────────────

const secrets: Secret[] = world
  ? [
      { id: hex("secret:ledger-db-password", 25), name: "ledger-db-password", driver: "file", createdAt: ago(2 * DAY + 3 * HOUR), updatedAt: ago(2 * DAY + 3 * HOUR), labels: {} },
      { id: hex("secret:grafana-admin", 25), name: "grafana-admin", driver: "file", createdAt: ago(5 * HOUR), updatedAt: ago(5 * HOUR), labels: {} },
    ]
  : [];

// ───────────── Quadlet ─────────────

const local = onLinux;
const status: QuadletStatus = is("no-systemd")
  ? { support: "unsupported", reason: `systemd isn't running in the Podman machine ${MACHINE}, so nothing there can run Quadlet units.`, host: { kind: "machine", name: MACHINE, system: true }, scope: "system", dir: null, generator: null }
  : local
    ? { support: "available", host: { kind: "local", system: false }, scope: "user", dir: "/home/dev/.config/containers/systemd", generator: "/usr/lib/systemd/user-generators/podman-user-generator" }
    : { support: "available", host: { kind: "machine", name: MACHINE, system: true }, scope: "system", dir: "/etc/containers/systemd", generator: "/usr/lib/systemd/system-generators/podman-system-generator" };
const wanted = local ? "default.target" : "multi-user.target";

/** A time as systemd writes it: `Mon 2026-12-28 09:12:44 UTC`. */
function systemdTime(secondsAgo: number) {
  const d = new Date(NOW - secondsAgo * 1000);
  const day = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"][d.getUTCDay()];
  return `${day} ${d.toISOString().slice(0, 19).replace("T", " ")} UTC`;
}

function unit(file: string, kind: string, text: string, extra: Partial<QuadletUnit>): QuadletUnit {
  const base = file.replace(/\.[a-z]+$/, "");
  return {
    file,
    kind,
    service: kind === "container" || kind === "kube" ? `${base}.service` : `${base}-${kind}.service`,
    description: null,
    image: null,
    container: null,
    pod: null,
    ports: [],
    atLogin: /WantedBy=/.test(text),
    byQuayside: text.startsWith("# Written by Quayside"),
    state: { load: "loaded", active: "inactive", sub: "dead", result: "success", since: null },
    text,
    ...extra,
  };
}

const units: QuadletUnit[] =
  world && status.support === "available"
    ? [
        unit(
          "ledger.kube",
          "kube",
          `[Unit]\nDescription=The ledger pod, from its Kubernetes YAML\n\n[Kube]\nYaml=${local ? "/home/dev/src/ledger/ledger.yaml" : "/mnt/c/Users/dev/src/ledger/ledger.yaml"}\nPublishPort=8085:8080\n\n[Service]\nRestart=always\n\n[Install]\nWantedBy=${wanted}\n`,
          { description: "The ledger pod, from its Kubernetes YAML", pod: "ledger", ports: ["8085:8080"], state: { load: "loaded", active: "active", sub: "running", result: "success", since: systemdTime(2 * DAY + 3 * HOUR) } },
        ),
        unit(
          "uptime.container",
          "container",
          `[Unit]\nDescription=Uptime Kuma\n\n[Container]\nContainerName=uptime\nImage=docker.io/louislam/uptime-kuma:2\nPublishPort=3002:3001\nVolume=uptime-data:/app/data\n\n[Service]\nRestart=on-failure\n\n[Install]\nWantedBy=${wanted}\n`,
          {
            description: "Uptime Kuma",
            image: "docker.io/louislam/uptime-kuma:2",
            container: "uptime",
            ports: ["3002:3001"],
            state: { load: "loaded", active: "failed", sub: "failed", result: "exit-code", since: systemdTime(40 * MIN) },
          },
        ),
      ]
    : [];

/** The unit Quayside would write for a container (src-tauri/src/podman/quadlet.rs `container_unit`). */
function preview(id: string, atLogin: boolean): UnitPreview {
  const c = containerList().find((x) => x.id === id || x.name === id);
  if (!c) throw refusal("command", `Error: no container with name or ID "${id}" found: no such container`);
  const d = defOf(c.id);
  const lines = [`ContainerName=${c.name}`, `Image=${c.image}`];
  for (const p of c.ports) if (p.hostPort != null) lines.push(`PublishPort=${p.hostIp && p.hostIp !== "0.0.0.0" ? `${p.hostIp}:` : ""}${p.hostPort}:${p.containerPort}/${p.protocol}`);
  for (const m of d?.mounts ?? []) lines.push(`Volume=${m.type === "volume" ? m.name : m.source}:${m.target}${m.rw ? "" : ":ro"}`);
  for (const n of c.networks.filter((n) => n !== "bridge" && n !== "podman")) lines.push(`Network=${n}`);
  if (d?.user) lines.push(`User=${d.user}`);
  if (d?.workdir) lines.push(`WorkingDir=${d.workdir}`);
  for (const e of d?.env ?? []) lines.push(`Environment=${/\s/.test(e) ? `"${e}"` : e}`);
  if (d?.healthcheck) lines.push(`HealthCmd=${d.healthcheck.slice(1).join(" ")}`);
  const restart = d?.restart === "always" || d?.restart === "unless-stopped" ? "Restart=always\n" : d?.restart === "on-failure" ? "Restart=on-failure\n" : "";
  const date = new Date(NOW).toISOString().slice(0, 10);
  const text = `# Written by Quayside from the container ${c.name} on ${date}.\n[Unit]\nDescription=${c.name}\n\n[Container]\n${lines.join("\n")}\n\n[Service]\n${restart}TimeoutStartSec=900\n${atLogin ? `\n[Install]\nWantedBy=${wanted}\n` : ""}`;
  const leftOut = c.composeProject ? [`Compose's labels: systemd runs it apart from ${c.composeProject}, which can't start or stop it.`] : [];
  const problems = pods.some((p) => p.members.includes(c.name)) ? [`${c.name} is in a pod. Write a .kube unit for the pod's YAML instead.`] : [];
  return { file: `${c.name}.container`, service: `${c.name}.service`, dir: status.dir ?? "", text, container: c.name, containerId: c.id, running: c.state === "running", exists: units.some((u) => u.file === `${c.name}.container`), leftOut, problems };
}

// ───────────── Where a person saves and opens files ─────────────

function downloads(file: string) {
  return onMac ? `/Users/dev/Downloads/${file}` : onLinux ? `/home/dev/Downloads/${file}` : `C:\\Users\\dev\\Downloads\\${file}`;
}

saveAnswers.push((options) =>
  typeof options.title === "string" && /^Save .+'s (Kubernetes YAML|Checkpoint)$/.test(options.title) && typeof options.defaultPath === "string" ? downloads(options.defaultPath) : undefined,
);

const STOREFRONT_FILE = onMac ? "/Users/dev/src/storefront/storefront.yaml" : onLinux ? "/home/dev/src/storefront/storefront.yaml" : "C:\\Users\\dev\\src\\storefront\\storefront.yaml";

export const dialogs: Record<string, () => unknown> = {
  "Open Kubernetes YAML": () => STOREFRONT_FILE,
  "Open a Checkpoint": () => downloads("ledger-api-checkpoint.tar.gz"),
};

// ───────────── What listens inside (the Ports page) ─────────────

/** TCP ports each container listens on, read from its tables; null for one that can't answer. */
function listening(id: string): number[] | null {
  const c = containerList().find((x) => x.id === id || x.name === id);
  if (!c || c.state !== "running") return null;
  const known: Record<string, number[]> = {
    "metrics-prometheus": [9090],
    "ledger-api": [8080],
    "ledger-db": [5432],
    "aspire-dashboard": [18888, 18889],
    "shop-web-1": [80],
    "shop-api-1": [3000],
  };
  return known[c.name] ?? c.ports.map((p) => p.containerPort);
}

// ───────────── Handlers ─────────────

const later = <T>(ms: number, value: () => T) => new Promise<T>((resolve, reject) => setTimeout(() => {
  try {
    resolve(value());
  } catch (e) {
    reject(e);
  }
}, ms));

const lines = (send: (line: string) => void, text: string[]) => text.map((l) => () => send(l));

/** Runs `steps` like `timeline`, then fails with `error`, as a job Cancel can stop. */
function failAfter<T>(jobId: string | undefined, gap: number, steps: (() => void)[], error: EngineErrorPayload): Promise<T> {
  return job<T>(jobId, (_resolve, reject) => {
    let i = 0;
    const timer = window.setInterval(() => {
      if (i < steps.length) steps[i++]();
      else {
        window.clearInterval(timer);
        reject(error);
      }
    }, gap);
    return () => window.clearInterval(timer);
  });
}

export const handlers: Record<string, Handler> = {
  podman_pods: () => later(120, () => pods.map(toPod)),
  podman_pod: (a) => later(120, () => podDetail(findPod(String(a.name)))),
  podman_pod_action: (a) =>
    later(450, () => {
      const pod = findPod(String(a.name));
      const action = a.action as PodAction;
      if (failing && pod.name === "nightly" && action !== "stop") {
        throw refusal("command", "Error: starting some containers: internal libpod error", "Error: OCI runtime error: crun: executable file `pg_dump` not found in $PATH: No such file or directory");
      }
      setPod(pod, action);
      return null;
    }),
  podman_pod_remove: (a) =>
    later(450, () => {
      const pod = findPod(String(a.name));
      if (statusOf(pod) !== "exited" && statusOf(pod) !== "created" && !a.force) throw refusal("command", `Error: ${pod.name} has running containers: pod has active containers`);
      removeContainers([...pod.members, pod.infra]);
      pods.splice(pods.indexOf(pod), 1);
      return null;
    }),
  podman_pod_plan: (a) => later(300, () => podPlan(a.request as PodRequest)),
  podman_pod_create: (a) => {
    const send = sender<string>(a.onOutput);
    const request = a.request as PodRequest;
    const plan = podPlan(request);
    if (plan.problems.length) return Promise.reject(refusal("invalidInput", plan.problems.join(" ")));
    const steps = [
      `Creating the pod ${plan.name}…`,
      ...plan.members.flatMap((m) => [...(m.running ? [`Stopping ${m.name}…`] : []), `Kept the original as ${m.keptAs}`, `Copying ${m.name} into the pod…`]),
      ...(plan.start ? [`Starting the pod ${plan.name}…`] : []),
    ];
    if (failing) {
      return failAfter(
        a.jobId,
        350,
        lines(send, [...steps.slice(0, 3), "Putting the containers back as they were…"]),
        refusal("command", `Couldn't move ${plan.members[0]?.name ?? "the container"} into the pod ${plan.name}`, "Error: rootlessport listen tcp 0.0.0.0:8080: bind: address already in use"),
      );
    }
    return timeline(a.jobId, 350, lines(send, [...steps, `Made the pod ${plan.name} with ${plan.members.length} container${plan.members.length === 1 ? "" : "s"}`]), () => makePod(request));
  },
  podman_kube_plan: (a) => later(250, () => kubePlan(String(a.yaml ?? ""), !!a.replace)),
  podman_kube_play: (a) => {
    const send = sender<string>(a.onOutput);
    const request = a.request as PlayRequest;
    const plan = kubePlan(request.yaml, request.replace);
    if (plan.problems.length) return Promise.reject(refusal("invalidInput", plan.problems.join(" ")));
    const pulls = plan.pulls.flatMap((image) => [`Trying to pull ${image}...`, "Getting image source signatures", `Copying blob sha256:${hex(`blob:${image}`)}`, "Copying config sha256:" + hex(`config:${image}`), "Writing manifest to image destination"]);
    if (failing) {
      const image = plan.pulls[0] ?? plan.pods[0]?.containers[0]?.image ?? "the image";
      return failAfter(
        a.jobId,
        300,
        lines(send, [`Trying to pull ${image}...`]),
        refusal("command", "Podman couldn't play the YAML", `Error: initializing source docker://${image}: reading manifest in ${image.split("/")[0]}: denied: requested access to the resource is denied`),
      );
    }
    const made = plan.pods.flatMap((p) => ["Pod:", podId(p.name), "Containers:", ...p.containers.map((c) => containerId(c.name))]);
    return timeline(a.jobId, 220, lines(send, [...pulls, ...plan.volumes.filter((v) => !v.exists).map((v) => `Volume ${v.name} created`), ...made]), () => play(request));
  },
  podman_kube_generate: (a) => later(200, () => kubeYaml(a.request as GenerateRequest)),
  podman_kube_save: (a) => later(200, () => new TextEncoder().encode(kubeYaml(a.request as GenerateRequest)).length),
  podman_kube_read: (a) =>
    later(100, () => {
      if (String(a.path) !== STOREFRONT_FILE) throw refusal("invalidInput", `${a.path} isn't there anymore.`);
      return STOREFRONT_YAML;
    }),
  podman_secrets: () => later(120, () => [...secrets].sort((x, y) => x.name.localeCompare(y.name))),
  podman_secret_create: (a) =>
    later(300, () => {
      const name = String(a.name ?? "").trim();
      if (failing || secrets.some((s) => s.name === name)) throw refusal("command", `Error: ${name}: secret name in use`);
      const id = hex(`secret:${name}`, 25);
      secrets.push({ id, name, driver: "file", createdAt: Math.floor(Date.now() / 1000), updatedAt: Math.floor(Date.now() / 1000), labels: {} });
      return id;
    }),
  podman_secret_remove: (a) =>
    later(250, () => {
      const at = secrets.findIndex((s) => s.name === a.name);
      if (at < 0) throw refusal("command", `Error: no secret with name or id "${a.name}": no such secret`);
      secrets.splice(at, 1);
      return null;
    }),
  podman_quadlet_status: () => later(150, () => status),
  podman_quadlet_units: () => later(150, (): QuadletList => ({ dir: status.dir ?? "", units })),
  podman_quadlet_preview: (a) => later(250, () => preview(String(a.container), !!a.atLogin)),
  podman_quadlet_install: (a) => {
    const send = sender<string>(a.onOutput);
    const request = a.request as InstallRequest;
    const unitPreview = preview(request.container, request.atLogin);
    const scope = status.scope === "user" ? "--user " : "";
    const steps = [
      `Writing ${status.dir}/${unitPreview.file}…`,
      `systemctl ${scope}daemon-reload`,
      ...(request.replace ? [`Stopping ${unitPreview.container}…`, `Kept the original as ${unitPreview.container}-before-quadlet`, `systemctl ${scope}start ${unitPreview.service}`] : []),
    ];
    if (failing) {
      return failAfter(
        a.jobId,
        350,
        lines(send, steps),
        refusal(
          "command",
          `${unitPreview.service} didn't start.`,
          `Error: crun: write to /sys/fs/cgroup/cgroup.subtree_control: Device or resource busy\n${unitPreview.service}: Main process exited, code=exited, status=126/n/a\n${unitPreview.service}: Failed with result 'exit-code'.`,
        ),
      );
    }
    return timeline(a.jobId, 350, lines(send, [...steps, request.replace ? `${unitPreview.service} is running` : `Wrote ${unitPreview.file}`]), () => {
      const c = containerList().find((x) => x.id === request.container || x.name === request.container);
      const existing = units.findIndex((u) => u.file === unitPreview.file);
      const made = unit(unitPreview.file, "container", unitPreview.text, {
        description: unitPreview.container,
        image: c?.image ?? null,
        container: unitPreview.container,
        ports: (c?.ports ?? []).filter((p) => p.hostPort != null).map((p) => `${p.hostPort}:${p.containerPort}`),
        state: request.replace ? { load: "loaded", active: "active", sub: "running", result: "success", since: systemdTime(0) } : { load: "loaded", active: "inactive", sub: "dead", result: "success", since: null },
      });
      if (existing >= 0) units.splice(existing, 1, made);
      else units.push(made);
      // As with a pod: the record stays with the service's container, and the kept original joins the list.
      const original = c ? defOf(c.id) : undefined;
      if (request.replace && c && original) {
        addContainer({ ...original, name: `${c.name}-before-quadlet`, state: "exited", upFor: 0, project: null, service: null });
        setState(c.id, "running");
      }
      return { ...unitPreview, exists: true };
    });
  },
  podman_quadlet_action: (a) =>
    later(400, () => {
      const u = units.find((x) => x.file === a.file);
      if (!u) throw refusal("command", `Unit ${a.file} not found.`);
      const action = a.action as UnitAction;
      if (failing && action !== "stop") throw refusal("command", `${u.service} didn't start.`, `Job for ${u.service} failed because the control process exited with error code.`);
      u.state = action === "stop" ? { load: "loaded", active: "inactive", sub: "dead", result: "success", since: null } : { load: "loaded", active: "active", sub: "running", result: "success", since: systemdTime(0) };
      return null;
    }),
  podman_quadlet_remove: (a) =>
    later(400, () => {
      const at = units.findIndex((x) => x.file === a.file);
      if (at < 0) throw refusal("command", `Unit ${a.file} not found.`);
      const [gone] = units.splice(at, 1);
      if (gone.container) removeContainers([gone.container]);
      return null;
    }),
  podman_checkpoint: (a) => {
    const send = sender<string>(a.onOutput);
    const request = a.request as CheckpointRequest;
    const c = containerList().find((x) => x.id === a.id);
    if (!rootful) return Promise.reject(refusal("unsupported", onLinux ? CHECKPOINT_ROOTLESS : CHECKPOINT_MACHINE));
    return timeline(a.jobId, 400, lines(send, [`Checkpointing ${c?.name} with CRIU…`, ...(request.export ? [`Writing ${request.export}…`] : []), `${a.id}`]), () => {
      if (c && !request.leaveRunning) setState(c.id, "exited");
      return null;
    });
  },
  podman_restore: (a) => {
    const send = sender<string>(a.onOutput);
    const request = a.request as RestoreRequest;
    const c = containerList().find((x) => x.id === a.id);
    if (!rootful) return Promise.reject(refusal("unsupported", onLinux ? CHECKPOINT_ROOTLESS : CHECKPOINT_MACHINE));
    return timeline(a.jobId, 400, lines(send, [request.import ? `Restoring ${request.name} from ${request.import}…` : `Restoring ${c?.name}…`]), () => {
      if (request.import && request.name) {
        const original = c ? defOf(c.id) : undefined;
        if (original) addContainer({ ...original, name: request.name, state: "running", upFor: 0, createdAgo: 0 });
        return containerId(request.name);
      }
      if (c) setState(c.id, "running");
      return c?.id ?? "";
    });
  },
  endpoints_inside: (a) => later(200, (): Inside[] => ((a.containers as string[]) ?? []).map((id) => ({ id, listening: listening(id) }))),
};
