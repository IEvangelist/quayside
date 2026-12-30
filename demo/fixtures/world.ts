/**
 * The running world: engines, the `shop` Compose app, a standalone Aspire dashboard, a stopped
 * scratch container, volumes and networks. Everything the lists, details and graphs show.
 */
import type {
  AppContainer,
  AppModel,
  ComposeProject,
  Container,
  ContainerState,
  ContainerStats,
  EngineInfo,
  EngineKind,
  Health,
  MountSource,
  Network,
  NetworkMember,
  PortBinding,
  Volume,
  VolumeUser,
  WatchSpec,
} from "../../src/lib/api";
import { findImage, imageUse } from "./images";
import { demoEngine, demoOs, problem, scenario } from "./params";
import { DAY, HOUR, MIN, NOW, ago, hex, isoAgo, upFor } from "./util";

export { scenario };
/** ?os=mac shows the app as it runs on a Mac with Apple silicon, with Apple's containers in use. */
export const onMac = demoOs === "mac";
/** ?os=linux shows the app on a Linux desktop, with Docker Engine and Podman installed natively. */
export const onLinux = demoOs === "linux";

const capabilities = (kind: EngineKind): EngineInfo["capabilities"] => [
  kind === "wslc"
    ? { feature: "containers.pause", support: "unsupported", reason: "WSL Containers can't pause containers yet." }
    : kind === "apple"
      ? { feature: "containers.pause", support: "unsupported", reason: "Apple's containers can't pause containers." }
      : { feature: "containers.pause", support: "available" },
  { feature: "images.history", support: "available" },
  kind === "podman" ? { feature: "containers.update", support: "available" } : { feature: "containers.update", support: kind === "docker" ? "available" : "unsupported", reason: "Changes apply by recreating the container." } as EngineInfo["capabilities"][number],
  kind === "podman"
    ? { feature: "builds.secrets", support: "unsupported", reason: "Podman on Windows can't pass build secrets yet; its client fails on any --secret (podman-container-tools/podman#29223). Use Docker Engine or WSL Containers for builds that need one." }
    : { feature: "builds.secrets", support: "available" },
  kind === "wslc"
    ? { feature: "builds.platforms", support: "unsupported", reason: "WSL Containers builds for this PC's platform only; its build has no --platform." }
    : { feature: "builds.platforms", support: "available" },
  kind === "podman"
    ? { feature: "builds.cache", support: "unsupported", reason: "Podman builds with Buildah, which keeps cached steps as images. Removing unused images clears them." }
    : kind === "apple"
      ? { feature: "builds.cache", support: "unsupported", reason: "Apple's builder keeps its cache inside its own VM, which Quayside can't read yet." }
      : { feature: "builds.cache", support: "available" },
];

export const engines: EngineInfo[] = onLinux
  ? [
      { kind: "docker", displayName: "Docker Engine", state: { kind: "ready", version: "28.5.1" }, executable: "/usr/bin/docker", capabilities: capabilities("docker") },
      { kind: "podman", displayName: "Podman", state: { kind: "ready", version: "5.6.2" }, executable: "/usr/bin/podman", capabilities: capabilities("podman") },
    ]
  : onMac
  ? [
      { kind: "apple", displayName: "Apple Containers", state: { kind: "ready", version: "1.8.0" }, executable: "/usr/local/bin/container", capabilities: capabilities("apple") },
      { kind: "docker", displayName: "Docker Engine", state: { kind: "ready", version: "28.5.1" }, executable: "/opt/homebrew/bin/docker", capabilities: capabilities("docker") },
      { kind: "podman", displayName: "Podman", state: { kind: "stopped", version: "5.6.2", machine: "podman-machine-default" }, executable: "/opt/homebrew/bin/podman", capabilities: capabilities("podman") },
    ]
  : [
  // ?scenario=blocked shows WSL Containers stopped by a WSL plug-in that fails on the PC's name.
  scenario === "blocked"
    ? {
        kind: "wslc",
        displayName: "WSL Containers",
        state: {
          kind: "unreachable",
          version: "3.1.0",
          reason:
            "Microsoft Defender for Endpoint plug-in for WSL can't start WSL Containers on this PC because its name, Contoso\u2014PC, has characters outside ASCII. Rename the PC to Contoso-PC and restart Windows.",
        },
        executable: "C:\\Program Files\\WSL\\wslc.exe",
        capabilities: capabilities("wslc"),
        blocker: { kind: "hostName", plugin: "Microsoft Defender for Endpoint plug-in for WSL", hostname: "Contoso\u2014PC", suggested: "Contoso-PC", pending: null },
      }
    : { kind: "wslc", displayName: "WSL Containers", state: { kind: "ready", version: "3.1.0" }, executable: "C:\\Program Files\\WSL\\wslc.exe", capabilities: capabilities("wslc") },
  { kind: "docker", displayName: "Docker Engine", state: { kind: "ready", version: "28.5.1" }, executable: "\\\\wsl.localhost\\Ubuntu-24.04\\usr\\bin\\docker", capabilities: capabilities("docker") },
  { kind: "podman", displayName: "Podman", state: { kind: "stopped", version: "5.6.2", machine: "podman-machine-default" }, executable: "C:\\Program Files\\RedHat\\Podman\\podman.exe", capabilities: capabilities("podman") },
];

/**
 * ?scenario=long gives every name, path and version an unusually long value, so the accessibility
 * audit catches layouts that only hold up for short strings (About's engine line, #93).
 */
const LONG = scenario === "long";

// ?engine=<kind> starts the demo on that engine, so it's installed and ready. Windows containers
// come from their feature's fixture (features/w3-windows-containers.ts), which makes them ready.
if (demoEngine && demoEngine !== "windows") {
  const engine = engines.find((e) => e.kind === demoEngine);
  if (!engine) problem(`?engine=${demoEngine} isn't an engine the demo has ${onMac ? "on a Mac" : onLinux ? "on Linux" : "on Windows"}.`);
  else if (engine.state.kind !== "ready") engine.state = { kind: "ready", version: "version" in engine.state && engine.state.version ? engine.state.version : "5.6.2" };
}
export const LONG_NAME = "customer-orders-reconciliation-service-with-a-really-long-compose-project-name";
if (LONG) {
  for (const e of engines) {
    if ("version" in e.state && e.state.version) e.state = { ...e.state, version: `${e.state.version} (Docker Engine - Community, build 4f6e2a1-dirty) in colima-integration-tests-profile` };
  }
}

// ───────────── Networks ─────────────

interface NetDef {
  name: string;
  driver: string;
  builtin: boolean;
  internal: boolean;
  subnet: string | null;
  gateway: string | null;
  createdAgo: number;
  project?: string;
  key?: string;
}

const NETS: NetDef[] = [
  { name: "bridge", driver: "bridge", builtin: true, internal: false, subnet: "172.17.0.0/16", gateway: "172.17.0.1", createdAgo: 41 * DAY },
  { name: "host", driver: "host", builtin: true, internal: false, subnet: null, gateway: null, createdAgo: 41 * DAY },
  { name: "none", driver: "null", builtin: true, internal: false, subnet: null, gateway: null, createdAgo: 41 * DAY },
  { name: "shop_frontend", driver: "bridge", builtin: false, internal: false, subnet: "172.20.0.0/16", gateway: "172.20.0.1", createdAgo: 6 * DAY, project: "shop", key: "frontend" },
  { name: "shop_backend", driver: "bridge", builtin: false, internal: false, subnet: "172.21.0.0/16", gateway: "172.21.0.1", createdAgo: 6 * DAY, project: "shop", key: "backend" },
];

if (LONG) NETS.push({ name: `${LONG_NAME}_internal-message-bus-network`, driver: "bridge", builtin: false, internal: true, subnet: "172.30.0.0/16", gateway: "172.30.0.1", createdAgo: 2 * DAY, project: LONG_NAME, key: "internal-message-bus-network" });

export const networks: Network[] = NETS.map((n) => ({
  id: hex(`net:${n.name}`),
  name: n.name,
  driver: n.driver,
  internal: n.internal,
  ipv6: false,
  builtin: n.builtin,
  createdAt: ago(n.createdAgo),
  // What the engine side reads from Compose's labels (`engine::origin`).
  ...(n.project ? { app: n.project } : {}),
}));

// ───────────── Containers ─────────────

interface ContainerDef {
  name: string;
  image: string;
  command: string;
  state: ContainerState;
  health: Health | null;
  upFor: number;
  createdAgo: number;
  exitCode?: number;
  ports: PortBinding[];
  project: string | null;
  service: string | null;
  networks: string[];
  ips: Record<string, string>;
  env: string[];
  mounts: { type: "volume" | "bind"; name?: string; source: string; target: string; rw: boolean }[];
  restart: string;
  cpus?: number;
  memory?: number;
  healthcheck?: string[];
  user?: string;
  workdir?: string;
  /** The image ships without a shell, as distroless and hardened images do. */
  noShell?: boolean;
  /** Typical load, for stats. */
  cpu: number;
  mem: number;
  limit: number;
  pids: number;
  /** GPUs it was given (w1-gpu's scenarios): every GPU, or the ones in `ids`; `driver` null is WSL Containers' --gpus. */
  gpus?: { driver: "nvidia" | "cdi" | "directx" | "dri" | null; ids?: string[] };
  /** Devices it was given, as `--device` takes them (w3-usb-devices' scenarios): `/dev/ttyUSB0` or `/dev/ttyUSB0:/dev/ttyACM0`. */
  devices?: string[];
  /** What a stopped container wrote, as `ps --size` reports it: what Remove Stopped frees. */
  writable?: number;
}

export type { ContainerDef };

const port = (hostPort: number | null, containerPort: number, hostIp: string | null = hostPort ? "0.0.0.0" : null): PortBinding => ({ hostIp, hostPort, containerPort, protocol: "tcp" });

export const SHOP_DIR = "C:\\Users\\dev\\src\\shop";
export const SHOP_FILE = `${SHOP_DIR}\\compose.yaml`;

const DEFS: ContainerDef[] = [
  {
    name: "shop-web-1",
    image: "nginx:1.29-alpine",
    command: "/docker-entrypoint.sh nginx -g 'daemon off;'",
    state: "running",
    health: null,
    upFor: 3 * HOUR + 6 * MIN,
    createdAgo: 3 * HOUR + 8 * MIN,
    ports: [port(8080, 80)],
    project: "shop",
    service: "web",
    networks: ["shop_frontend"],
    ips: { shop_frontend: "172.20.0.4" },
    env: ["NGINX_ENTRYPOINT_QUIET_LOGS=1"],
    mounts: [{ type: "bind", source: `${SHOP_DIR}\\web\\nginx.conf`, target: "/etc/nginx/conf.d/default.conf", rw: false }, { type: "bind", source: `${SHOP_DIR}\\web\\public`, target: "/usr/share/nginx/html", rw: false }],
    restart: "unless-stopped",
    cpu: 0.4,
    mem: 9_800_000,
    limit: 8_250_000_000,
    pids: 9,
  },
  {
    name: "shop-api-1",
    image: "shop-api:latest",
    command: "/sbin/tini -- node dist/server.js",
    state: "running",
    health: "healthy",
    upFor: 3 * HOUR + 7 * MIN,
    createdAgo: 3 * HOUR + 8 * MIN,
    ports: [port(3000, 3000)],
    project: "shop",
    service: "api",
    networks: ["shop_backend", "shop_frontend"],
    ips: { shop_frontend: "172.20.0.3", shop_backend: "172.21.0.5" },
    env: ["DATABASE_URL=postgres://shop:shop@db:5432/shop", "REDIS_URL=redis://cache:6379/0", "JWT_SECRET=dev-only-change-me", "LOG_LEVEL=info", "PORT=3000"],
    mounts: [],
    restart: "unless-stopped",
    cpus: 1.5,
    memory: 536_870_912,
    healthcheck: ["CMD", "wget", "-qO-", "http://localhost:3000/health"],
    user: "node",
    workdir: "/app",
    cpu: 3.2,
    mem: 118_000_000,
    limit: 536_870_912,
    pids: 23,
  },
  {
    name: "shop-worker-1",
    image: "shop-worker:latest",
    command: "python -m worker",
    state: "running",
    health: null,
    upFor: 3 * HOUR + 6 * MIN,
    createdAgo: 3 * HOUR + 8 * MIN,
    ports: [],
    project: "shop",
    service: "worker",
    networks: ["shop_backend"],
    ips: { shop_backend: "172.21.0.4" },
    env: ["DATABASE_URL=postgres://shop:shop@db:5432/shop", "REDIS_URL=redis://cache:6379/1", "WORKER_CONCURRENCY=4"],
    mounts: [],
    restart: "unless-stopped",
    user: "worker",
    workdir: "/srv/worker",
    cpu: 6.5,
    mem: 86_000_000,
    limit: 8_250_000_000,
    pids: 6,
  },
  {
    name: "shop-db-1",
    image: "postgres:17-alpine",
    command: "docker-entrypoint.sh postgres",
    state: "running",
    health: "healthy",
    upFor: 3 * HOUR + 8 * MIN,
    createdAgo: 3 * HOUR + 8 * MIN,
    ports: [port(null, 5432)],
    project: "shop",
    service: "db",
    networks: ["shop_backend"],
    ips: { shop_backend: "172.21.0.2" },
    env: ["POSTGRES_USER=shop", "POSTGRES_PASSWORD=shop", "POSTGRES_DB=shop", "PGDATA=/var/lib/postgresql/data"],
    mounts: [{ type: "volume", name: "shop_pgdata", source: "/var/lib/docker/volumes/shop_pgdata/_data", target: "/var/lib/postgresql/data", rw: true }],
    restart: "unless-stopped",
    healthcheck: ["CMD-SHELL", "pg_isready -U shop -d shop"],
    cpu: 1.1,
    mem: 61_400_000,
    limit: 8_250_000_000,
    pids: 12,
  },
  {
    name: "shop-cache-1",
    image: "redis:8-alpine",
    command: "docker-entrypoint.sh redis-server --appendonly yes",
    state: "running",
    health: "healthy",
    upFor: 3 * HOUR + 8 * MIN,
    createdAgo: 3 * HOUR + 8 * MIN,
    ports: [port(null, 6379)],
    project: "shop",
    service: "cache",
    networks: ["shop_backend"],
    ips: { shop_backend: "172.21.0.3" },
    env: [],
    mounts: [{ type: "volume", name: "shop_redis-data", source: "/var/lib/docker/volumes/shop_redis-data/_data", target: "/data", rw: true }],
    restart: "unless-stopped",
    healthcheck: ["CMD", "redis-cli", "ping"],
    cpu: 0.3,
    mem: 14_600_000,
    limit: 8_250_000_000,
    pids: 6,
  },
  {
    name: "aspire-dashboard",
    image: "mcr.microsoft.com/aspire/nightly/dashboard:latest",
    command: "dotnet /app/Aspire.Dashboard.dll",
    state: "running",
    health: null,
    upFor: 2 * DAY + 4 * HOUR,
    createdAgo: 2 * DAY + 4 * HOUR,
    ports: [port(18888, 18888), port(4317, 18889)],
    project: null,
    service: null,
    networks: ["bridge"],
    ips: { bridge: "172.17.0.2" },
    env: ["DASHBOARD__FRONTEND__AUTHMODE=Unsecured", "DOTNET_DASHBOARD_UNSECURED_ALLOW_ANONYMOUS=true"],
    mounts: [{ type: "volume", name: "aspire-dashboard-keys", source: "/var/lib/docker/volumes/aspire-dashboard-keys/_data", target: "/home/app/.aspnet/DataProtection-Keys", rw: true }],
    restart: "always",
    user: "1654",
    workdir: "/app",
    cpu: 0.9,
    mem: 142_000_000,
    limit: 8_250_000_000,
    pids: 31,
  },
  {
    name: "scratchpad",
    image: "ubuntu:24.04",
    command: "bash",
    state: "exited",
    health: null,
    upFor: 0,
    createdAgo: 5 * DAY,
    exitCode: 0,
    ports: [],
    project: null,
    service: null,
    networks: ["bridge"],
    ips: {},
    env: [],
    mounts: [{ type: "volume", name: "scratch-home", source: "/var/lib/docker/volumes/scratch-home/_data", target: "/root", rw: true }],
    restart: "no",
    cpu: 0,
    mem: 0,
    limit: 0,
    pids: 0,
    writable: 41_000,
  },
];

if (LONG) {
  const net = `${LONG_NAME}_internal-message-bus-network`;
  DEFS.push({
    name: `${LONG_NAME}-reconciliation-worker-replica-1`,
    image: "registry.internal.contoso-enterprise-platform.example.com/finance/customer-orders-reconciliation-service:2026.12.24-rc.3-linux-amd64",
    command: "/usr/local/bin/reconcile --source=postgres://orders-primary.internal:5432/orders --target=s3://contoso-finance-ledger-exports/reconciliation --batch-size=5000 --verbose",
    state: "running",
    health: "healthy",
    upFor: 26 * HOUR,
    createdAgo: 26 * HOUR + 4 * MIN,
    ports: [port(48080, 8080), port(48443, 8443), port(49090, 9090)],
    project: LONG_NAME,
    service: "reconciliation-worker",
    networks: [net],
    ips: { [net]: "172.30.0.2" },
    env: ["RECONCILIATION_LEDGER_EXPORT_BUCKET_CONNECTION_STRING=DefaultEndpointsProtocol=https;AccountName=contosofinanceledgerexports;EndpointSuffix=core.windows.net"],
    mounts: [{ type: "volume", name: `${LONG_NAME}_reconciliation-scratch-data`, source: `/var/lib/docker/volumes/${LONG_NAME}_reconciliation-scratch-data/_data`, target: "/var/lib/reconciliation/scratch/intermediate-results", rw: true }],
    restart: "unless-stopped",
    user: "reconciliation-service-account",
    workdir: "/opt/contoso/finance/customer-orders-reconciliation-service",
    cpu: 12.4,
    mem: 412_000_000,
    limit: 2_147_483_648,
    pids: 48,
  });
}

export const containerId = (name: string) => hex(`container:${name}`);

/** ?scenario=w1-debug-shell…: a Go service on a distroless image, with no shell (docs/specs/w1-debug-shell.md). */
if (scenario.startsWith("w1-debug-shell")) {
  DEFS.push({
    name: "rates-api",
    image: "ghcr.io/contoso/rates-api:2.3",
    command: "/rates-api --listen :8080",
    state: "running",
    health: null,
    upFor: 26 * HOUR,
    createdAgo: 2 * DAY,
    ports: [port(8090, 8080)],
    project: null,
    service: null,
    networks: ["bridge"],
    ips: { bridge: "172.17.0.3" },
    env: ["RATES_SOURCE=https://rates.contoso.example/v2", "CACHE_TTL=5m"],
    mounts: [],
    restart: "unless-stopped",
    user: "65532",
    workdir: "/",
    noShell: true,
    cpu: 0.6,
    mem: 18_400_000,
    limit: 8_250_000_000,
    pids: 7,
  });
}

/** Names given with Rename, by the name each container was defined with. Its ID stays, as an engine's does. */
const renamed = new Map<string, string>();
/** What a container is called now. */
export const nameOf = (def: ContainerDef) => renamed.get(def.name) ?? def.name;

export function renameContainer(id: string, name: string) {
  const def = defOf(id);
  if (def) renamed.set(def.name, name);
}

/** Live state, so start/stop in the demo sticks. */
const live = new Map<string, { state: ContainerState; health: Health | null; since: number }>();
for (const c of DEFS) live.set(c.name, { state: c.state, health: c.health, since: ago(c.upFor) });

/** Sets a container's state, as of `at` (Unix seconds) when given, else now. */
export function setState(id: string, state: ContainerState, at?: number) {
  const def = DEFS.find((c) => containerId(c.name) === id || nameOf(c) === id);
  if (!def) return;
  live.set(def.name, { state, health: state === "running" ? def.health : null, since: at ?? Math.floor(Date.now() / 1000) });
}

export function defOf(id: string) {
  return DEFS.find((c) => containerId(c.name) === id || nameOf(c) === id || containerId(c.name).startsWith(id));
}

function statusOf(def: ContainerDef) {
  const s = live.get(def.name)!;
  const age = Math.floor(Date.now() / 1000) - s.since;
  if (s.state === "running") return `Up ${upFor(age)}${s.health ? ` (${s.health})` : ""}`;
  if (s.state === "exited") return `Exited (${def.exitCode ?? 0}) ${upFor(def.state === "exited" ? 2 * DAY : age)} ago`;
  return s.state;
}

export function containerList(): Container[] {
  return DEFS.map((def) => {
    const s = live.get(def.name)!;
    return {
      id: containerId(def.name),
      name: nameOf(def),
      image: def.image,
      command: def.command,
      state: s.state,
      health: s.health,
      status: statusOf(def),
      createdAt: ago(def.createdAgo),
      ports: def.ports,
      composeProject: def.project,
      composeService: def.service,
      networks: def.networks,
    };
  });
}

for (const def of DEFS) {
  const image = findImage(def.image);
  if (image) imageUse.set(image.id, (imageUse.get(image.id) ?? 0) + 1);
}

export function runningDefs() {
  return DEFS.filter((d) => live.get(d.name)?.state === "running");
}

export const allDefs = () => DEFS;

/** Adds a container to the world for a feature's scenario, such as w1-gpu's GPU containers. */
export function addContainer(def: ContainerDef) {
  DEFS.push(def);
  live.set(def.name, { state: def.state, health: def.health, since: ago(def.upFor) });
  const image = findImage(def.image);
  if (image) imageUse.set(image.id, (imageUse.get(image.id) ?? 0) + 1);
}

/** Takes a container out of the world, as `rm` does: lists and its image's count of users forget it. */
export function removeContainer(id: string): boolean {
  const def = DEFS.find((c) => containerId(c.name) === id);
  if (!def) return false;
  DEFS.splice(DEFS.indexOf(def), 1);
  live.delete(def.name);
  const image = findImage(def.image);
  if (image) imageUse.set(image.id, Math.max(0, (imageUse.get(image.id) ?? 1) - 1));
  return true;
}

/** What a stopped container wrote, for Remove Stopped and Storage. */
export const writableOf = (def: ContainerDef) => def.writable ?? 0;

/** How inspect shows a container's GPUs: device requests for NVIDIA's toolkit, devices otherwise, nothing on WSL Containers. */
function gpuConfig(def: ContainerDef) {
  const g = def.gpus;
  const device = (path: string) => ({ PathOnHost: path, PathInContainer: path, CgroupPermissions: "rwm" });
  // Devices someone gave it, beside any a GPU brings.
  const added = (def.devices ?? []).map((d) => {
    const [host, inside = host, permissions = "rwm"] = d.split(":");
    return { PathOnHost: host, PathInContainer: inside, CgroupPermissions: permissions };
  });
  if (!g || g.driver === null) return added.length ? { Devices: added } : {};
  if (g.driver === "nvidia") return { DeviceRequests: [{ Driver: "", Count: g.ids ? 0 : -1, DeviceIDs: g.ids ?? null, Capabilities: [["gpu"]], Options: {} }], ...(added.length ? { Devices: added } : {}) };
  if (g.driver === "cdi") return { Devices: [...(g.ids ?? ["nvidia.com/gpu=all"]).map(device), ...added] };
  return { Devices: [device(g.driver === "directx" ? "/dev/dxg" : "/dev/dri"), ...added] };
}

const mac = (seed: string) => `02:42:${hex(seed, 8).match(/../g)!.join(":")}`;

export function containerInspect(id: string) {
  const def = defOf(id);
  if (!def) return null;
  const s = live.get(def.name)!;
  const image = findImage(def.image);
  const running = s.state === "running";
  const labels: Record<string, string> = def.project
    ? {
        "com.docker.compose.project": def.project,
        "com.docker.compose.service": def.service ?? "",
        "com.docker.compose.container-number": "1",
        "com.docker.compose.oneoff": "False",
        "com.docker.compose.project.working_dir": SHOP_DIR,
        "com.docker.compose.project.config_files": SHOP_FILE,
        "com.docker.compose.version": "2.40.3",
        "com.docker.compose.depends_on": def.service === "api" ? "cache:service_healthy:false,db:service_healthy:false" : def.service === "web" ? "api:service_started:false" : "",
      }
    : {};
  return {
    Id: containerId(def.name),
    Created: isoAgo(def.createdAgo),
    Path: def.command.split(" ")[0],
    Args: def.command.split(" ").slice(1),
    State: {
      Status: s.state,
      Running: running,
      Paused: false,
      Restarting: false,
      OOMKilled: false,
      Dead: false,
      Pid: running ? 1000 + (parseInt(containerId(def.name).slice(0, 4), 16) % 9000) : 0,
      ExitCode: running ? 0 : (def.exitCode ?? 0),
      Error: "",
      StartedAt: running ? new Date(s.since * 1000).toISOString() : isoAgo(def.createdAgo),
      FinishedAt: running ? "0001-01-01T00:00:00Z" : isoAgo(2 * DAY),
      Health: def.healthcheck
        ? { Status: s.health ?? "healthy", FailingStreak: 0, Log: [0, 1, 2].map((n) => ({ Start: isoAgo(30 * (3 - n)), End: isoAgo(30 * (3 - n) - 0.04), ExitCode: 0, Output: def.service === "db" ? "/var/run/postgresql:5432 - accepting connections\n" : def.service === "cache" ? "PONG\n" : '{"status":"ok"}' })) }
        : undefined,
    },
    Image: image?.id ?? "",
    ResolvConfPath: `/var/lib/docker/containers/${containerId(def.name)}/resolv.conf`,
    HostnamePath: `/var/lib/docker/containers/${containerId(def.name)}/hostname`,
    LogPath: `/var/lib/docker/containers/${containerId(def.name)}/${containerId(def.name)}-json.log`,
    Name: `/${nameOf(def)}`,
    RestartCount: 0,
    Driver: "overlayfs",
    Platform: "linux",
    HostConfig: {
      Binds: def.mounts.filter((m) => m.type === "bind").map((m) => `${m.source}:${m.target}${m.rw ? "" : ":ro"}`),
      NetworkMode: def.networks[0] === "bridge" ? "bridge" : def.networks[0],
      PortBindings: Object.fromEntries(def.ports.filter((p) => p.hostPort).map((p) => [`${p.containerPort}/tcp`, [{ HostIp: "", HostPort: String(p.hostPort) }]])),
      RestartPolicy: { Name: def.restart, MaximumRetryCount: 0 },
      AutoRemove: false,
      NanoCpus: def.cpus ? def.cpus * 1e9 : 0,
      Memory: def.memory ?? 0,
      CpuPeriod: 0,
      CpuQuota: 0,
      LogConfig: { Type: "json-file", Config: {} },
      ...gpuConfig(def),
    },
    Mounts: def.mounts.map((m) => ({ Type: m.type, Name: m.name, Source: m.source, Destination: m.target, Driver: m.type === "volume" ? "local" : undefined, Mode: m.rw ? "" : "ro", RW: m.rw, Propagation: m.type === "bind" ? "rprivate" : "" })),
    Config: {
      Hostname: containerId(def.name).slice(0, 12),
      Domainname: "",
      User: def.user ?? "",
      Tty: def.name === "scratchpad",
      OpenStdin: def.name === "scratchpad",
      Env: [...(image?.def.config.env ?? []), ...def.env],
      Cmd: image?.def.config.cmd ?? null,
      Healthcheck: def.healthcheck ? { Test: def.healthcheck, Interval: 10_000_000_000, Timeout: 3_000_000_000, Retries: 5 } : undefined,
      Image: def.image,
      WorkingDir: def.workdir ?? image?.def.config.workdir ?? "/",
      Entrypoint: image?.def.config.entrypoint ?? null,
      ExposedPorts: Object.fromEntries(def.ports.map((p) => [`${p.containerPort}/tcp`, {}])),
      Labels: { ...(image?.def.config.labels ?? {}), ...labels },
      StopSignal: def.image.startsWith("nginx") ? "SIGQUIT" : undefined,
    },
    NetworkSettings: {
      SandboxKey: running ? `/var/run/docker/netns/${hex(`ns:${def.name}`, 12)}` : "",
      Ports: Object.fromEntries(def.ports.map((p) => [`${p.containerPort}/tcp`, p.hostPort ? [{ HostIp: "0.0.0.0", HostPort: String(p.hostPort) }, { HostIp: "::", HostPort: String(p.hostPort) }] : null])),
      Networks: Object.fromEntries(
        def.networks.map((n) => {
          const net = NETS.find((x) => x.name === n)!;
          return [
            n,
            {
              IPAMConfig: null,
              Links: null,
              Aliases: def.service ? [def.name, def.service] : null,
              MacAddress: running ? mac(`${def.name}:${n}`) : "",
              NetworkID: hex(`net:${n}`),
              EndpointID: running ? hex(`ep:${def.name}:${n}`) : "",
              Gateway: running ? (net.gateway ?? "") : "",
              IPAddress: running ? (def.ips[n] ?? "") : "",
              IPPrefixLen: running ? 16 : 0,
              DNSNames: def.service ? [def.name, def.service, containerId(def.name).slice(0, 12)] : null,
            },
          ];
        }),
      ),
    },
  };
}

// ───────────── Stats ─────────────

const started = Date.now();
export function containerStats(): ContainerStats[] {
  const t = (Date.now() - started) / 1000;
  return runningDefs().map((def, i) => {
    const wave = Math.sin(t / 7 + i * 1.7) * 0.5 + Math.sin(t / 2.3 + i) * 0.3 + Math.random() * 0.35;
    const burst = def.service === "worker" && Math.floor(t / 9) % 3 === 0 ? 2.4 : 1;
    const cpu = Math.max(0.05, def.cpu * (1 + wave * 0.8) * burst);
    const mem = def.mem * (1 + Math.sin(t / 19 + i) * 0.04 + (def.service === "api" ? (t % 60) / 600 : 0));
    const rate = def.service === "web" || def.service === "api" ? 52_000 : def.service === "db" ? 31_000 : 6_000;
    return {
      id: containerId(def.name),
      name: nameOf(def),
      cpuPercent: Number(cpu.toFixed(2)),
      memoryUsedBytes: Math.round(mem),
      memoryLimitBytes: def.limit,
      netRxBytes: Math.round(rate * (11_000 + t) * (1 + i * 0.1) + rate * Math.random() * 2),
      netTxBytes: Math.round(rate * 1.6 * (11_000 + t) + rate * Math.random() * 3),
      blockReadBytes: Math.round(def.mem * 0.4),
      blockWriteBytes: Math.round(def.mem * (def.service === "db" ? 3.1 : 0.05)),
      pids: def.pids,
    };
  });
}

// ───────────── Volumes ─────────────

interface VolumeDef {
  name: string;
  createdAgo: number;
  size: number;
  labels: Record<string, string>;
}

const VOLS: VolumeDef[] = [
  { name: "shop_pgdata", createdAgo: 6 * DAY, size: 61_300_000, labels: { "com.docker.compose.project": "shop", "com.docker.compose.volume": "pgdata", "com.docker.compose.version": "2.40.3" } },
  { name: "shop_redis-data", createdAgo: 6 * DAY, size: 2_480_000, labels: { "com.docker.compose.project": "shop", "com.docker.compose.volume": "redis-data", "com.docker.compose.version": "2.40.3" } },
  { name: "aspire-dashboard-keys", createdAgo: 9 * DAY, size: 5_400, labels: {} },
  { name: "scratch-home", createdAgo: 5 * DAY, size: 1_920_000, labels: {} },
  { name: "9f3c1e2d7a5b48d0b6e4c2a1f8d7e6c5b4a39281706f5e4d3c2b1a0f9e8d7c6b", createdAgo: 21 * DAY, size: 44_000_000, labels: { "com.docker.volume.anonymous": "" } },
];

if (LONG) VOLS.push({ name: `${LONG_NAME}_reconciliation-scratch-data`, createdAgo: 2 * DAY, size: 3_400_000_000, labels: { "com.docker.compose.project": LONG_NAME, "com.docker.compose.volume": "reconciliation-scratch-data" } });

export const volumes: Volume[] = VOLS.map((v) => ({
  name: v.name,
  driver: "local",
  mountpoint: `/var/lib/docker/volumes/${v.name}/_data`,
  createdAt: ago(v.createdAgo),
  // What the engine side reads from Compose's labels (`engine::origin`).
  ...(v.labels["com.docker.compose.project"] ? { app: v.labels["com.docker.compose.project"] } : {}),
}));

export const volumeSize = (name: string) => VOLS.find((v) => v.name === name)?.size ?? 0;

/** `volume_create`: adds an empty volume, made now, or leaves one by that name as it is, as the engines do. */
export function createVolume(name: string): string {
  if (!VOLS.some((v) => v.name === name)) {
    const def: VolumeDef = { name, createdAgo: (NOW - Date.now()) / 1000, size: 0, labels: {} };
    VOLS.push(def);
    volumes.push({ name, driver: "local", mountpoint: `/var/lib/docker/volumes/${name}/_data`, createdAt: ago(def.createdAgo) });
  }
  return name;
}

/** Takes a volume or a network out of the world, as `volume rm` and `network rm` do. */
export function removeVolume(name: string): boolean {
  const at = volumes.findIndex((v) => v.name === name);
  if (at >= 0) volumes.splice(at, 1);
  return at >= 0;
}

export function removeNetwork(name: string): boolean {
  const at = networks.findIndex((n) => n.name === name && !n.builtin);
  if (at >= 0) networks.splice(at, 1);
  return at >= 0;
}

export function volumeInspect(name: string) {
  const v = VOLS.find((x) => x.name === name);
  if (!v) return null;
  return { CreatedAt: isoAgo(v.createdAgo), Driver: "local", Labels: v.labels, Mountpoint: `/var/lib/docker/volumes/${v.name}/_data`, Name: v.name, Options: null, Scope: "local", UsageData: { RefCount: volumeUsers(name).length, Size: v.size } };
}

export function volumeUsers(name: string): VolumeUser[] {
  return DEFS.flatMap((def) =>
    def.mounts
      .filter((m) => m.type === "volume" && m.name === name)
      .map((m) => ({ id: containerId(def.name), name: nameOf(def), running: live.get(def.name)?.state === "running", destination: m.target, readOnly: !m.rw })),
  );
}

// ───────────── Networks, detail ─────────────

export function networkInspect(name: string) {
  const n = NETS.find((x) => x.name === name || hex(`net:${x.name}`) === name);
  if (!n) return null;
  return {
    Name: n.name,
    Id: hex(`net:${n.name}`),
    Created: isoAgo(n.createdAgo),
    Scope: "local",
    Driver: n.driver,
    EnableIPv4: true,
    EnableIPv6: false,
    IPAM: { Driver: "default", Options: null, Config: n.subnet ? [{ Subnet: n.subnet, Gateway: n.gateway }] : [] },
    Internal: n.internal,
    Attachable: false,
    Ingress: false,
    ConfigFrom: { Network: "" },
    ConfigOnly: false,
    Containers: Object.fromEntries(networkMembers(n.name).filter((m) => m.running).map((m) => [m.id, { Name: m.name, EndpointID: hex(`ep:${m.name}:${n.name}`), MacAddress: m.mac, IPv4Address: `${m.ip}/16`, IPv6Address: "" }])),
    Options: n.builtin && n.name === "bridge" ? { "com.docker.network.bridge.default_bridge": "true", "com.docker.network.bridge.enable_icc": "true", "com.docker.network.bridge.enable_ip_masquerade": "true", "com.docker.network.bridge.host_binding_ipv4": "0.0.0.0", "com.docker.network.bridge.name": "docker0", "com.docker.network.driver.mtu": "1500" } : {},
    Labels: n.project ? { "com.docker.compose.network": n.key, "com.docker.compose.project": n.project, "com.docker.compose.version": "2.40.3" } : {},
  };
}

export function networkMembers(name: string): NetworkMember[] {
  return DEFS.filter((d) => d.networks.includes(name)).map((d) => {
    const running = live.get(d.name)?.state === "running";
    return { id: containerId(d.name), name: nameOf(d), running, ip: running ? (d.ips[name] ?? null) : null, mac: running ? mac(`${d.name}:${name}`) : null, aliases: d.service ? [d.service, d.name] : [] };
  });
}

export const netDefs = () => NETS;

// ───────────── Apps ─────────────

const SERVICES: { name: string; build: boolean; deps: [string, string][]; nets: string[]; mounts: AppContainer["mounts"] }[] = [
  { name: "web", build: false, deps: [["api", "service_started"]], nets: ["frontend"], mounts: [{ kind: "bind", source: `${SHOP_DIR}\\web\\nginx.conf`, volume: null, target: "/etc/nginx/conf.d/default.conf", readOnly: true }, { kind: "bind", source: `${SHOP_DIR}\\web\\public`, volume: null, target: "/usr/share/nginx/html", readOnly: true }] },
  { name: "api", build: true, deps: [["db", "service_healthy"], ["cache", "service_healthy"]], nets: ["frontend", "backend"], mounts: [] },
  { name: "worker", build: true, deps: [["db", "service_healthy"], ["cache", "service_healthy"]], nets: ["backend"], mounts: [] },
  { name: "db", build: false, deps: [], nets: ["backend"], mounts: [{ kind: "volume", source: "pgdata", volume: "shop_pgdata", target: "/var/lib/postgresql/data", readOnly: false }] },
  { name: "cache", build: false, deps: [], nets: ["backend"], mounts: [{ kind: "volume", source: "redis-data", volume: "shop_redis-data", target: "/data", readOnly: false }] },
];

export const SHOP_WATCH: WatchSpec = {
  workloads: [
    {
      name: "api",
      context: `${SHOP_DIR}\\api`,
      rules: [
        { action: "sync+restart", path: `${SHOP_DIR}\\api\\src`, target: "/app/src", ignore: ["**/*.test.ts"], include: [], initialSync: false, exec: null },
        { action: "rebuild", path: `${SHOP_DIR}\\api\\package.json`, target: null, ignore: [], include: [], initialSync: false, exec: null },
      ],
    },
    {
      name: "web",
      context: null,
      rules: [{ action: "sync", path: `${SHOP_DIR}\\web\\public`, target: "/usr/share/nginx/html", ignore: [".DS_Store"], include: [], initialSync: true, exec: null }],
    },
    {
      name: "worker",
      context: `${SHOP_DIR}\\worker`,
      rules: [
        { action: "sync+exec", path: `${SHOP_DIR}\\worker\\worker`, target: "/srv/worker/worker", ignore: ["__pycache__/"], include: [], initialSync: false, exec: { command: ["kill", "-HUP", "1"], user: null, workingDir: null } },
        { action: "rebuild", path: `${SHOP_DIR}\\worker\\requirements.txt`, target: null, ignore: [], include: [], initialSync: false, exec: null },
      ],
    },
  ],
  issues: [],
};

export function shopApp(): AppModel {
  const workloads = SERVICES.map((s) => {
    const def = DEFS.find((d) => d.service === s.name)!;
    const state = live.get(def.name)!;
    const c: AppContainer = {
      name: s.name,
      role: "main",
      sidecarOf: null,
      containerId: containerId(def.name),
      containerName: nameOf(def),
      image: def.image,
      build: s.build,
      state: state.state,
      health: state.health,
      healthcheck: !!def.healthcheck,
      exitCode: state.state === "running" ? null : 0,
      ports: def.ports,
      networks: s.nets,
      mounts: s.mounts,
    };
    return { name: s.name, replicas: 1, containers: [c] };
  });
  const up = workloads.filter((w) => w.containers[0].state === "running").length;
  return {
    name: "shop",
    provider: "compose",
    file: SHOP_FILE,
    dir: SHOP_DIR,
    workloads,
    networks: [
      { key: "frontend", name: "shop_frontend", external: false, internal: false },
      { key: "backend", name: "shop_backend", external: false, internal: false },
    ],
    volumes: [
      { key: "pgdata", name: "shop_pgdata", external: false },
      { key: "redis-data", name: "shop_redis-data", external: false },
    ],
    endpoints: [
      { workload: "web", hostIp: "0.0.0.0", hostPort: 8080, containerPort: 80, protocol: "tcp" },
      { workload: "api", hostIp: "0.0.0.0", hostPort: 3000, containerPort: 3000, protocol: "tcp" },
    ],
    edges: [
      ...SERVICES.flatMap((s) => s.deps.map(([dep, condition]) => ({ from: dep, to: s.name, kind: "dependsOn" as const, condition }))),
      { from: "web", to: "api", kind: "network", condition: null },
      { from: "api", to: "db", kind: "network", condition: null },
      { from: "db", to: "pgdata", kind: "volume", condition: null },
    ],
    status: { phase: up === workloads.length ? "up" : up === 0 ? "stopped" : "partial", longRunning: workloads.length, longRunningUp: up, inits: 0, initsDone: 0, detail: null },
    running: up,
    openedMs: Date.now() - 6 * DAY * 1000,
    missing: false,
    watch: SHOP_WATCH,
  };
}

export const BLOG_DIR = "C:\\Users\\dev\\src\\blog";
export const BLOG_FILE = `${BLOG_DIR}\\docker-compose.yml`;

export function blogApp(): AppModel {
  const container = (name: string, image: string, ports: PortBinding[], nets: string[], mounts: AppContainer["mounts"]): AppContainer => ({
    name,
    role: "main",
    sidecarOf: null,
    containerId: null,
    containerName: null,
    image,
    build: false,
    state: null,
    health: null,
    healthcheck: name === "mysql",
    exitCode: null,
    ports,
    networks: nets,
    mounts,
  });
  return {
    name: "blog",
    provider: "compose",
    file: BLOG_FILE,
    dir: BLOG_DIR,
    workloads: [
      { name: "ghost", replicas: 1, containers: [container("ghost", "ghost:6-alpine", [port(2368, 2368)], ["default"], [{ kind: "volume", source: "content", volume: "blog_content", target: "/var/lib/ghost/content", readOnly: false }])] },
      { name: "mysql", replicas: 1, containers: [container("mysql", "mysql:8.4", [], ["default"], [{ kind: "volume", source: "db", volume: "blog_db", target: "/var/lib/mysql", readOnly: false }])] },
    ],
    networks: [{ key: "default", name: "blog_default", external: false, internal: false }],
    volumes: [
      { key: "content", name: "blog_content", external: false },
      { key: "db", name: "blog_db", external: false },
    ],
    endpoints: [{ workload: "ghost", hostIp: null, hostPort: 2368, containerPort: 2368, protocol: "tcp" }],
    edges: [{ from: "mysql", to: "ghost", kind: "dependsOn", condition: "service_healthy" }],
    status: { phase: "notStarted", longRunning: 2, longRunningUp: 0, inits: 0, initsDone: 0, detail: null },
    running: 0,
    openedMs: Date.now() - 12 * DAY * 1000,
    missing: false,
    watch: { workloads: [], issues: [] },
  };
}

export const SHOP_COMPOSE = `name: shop

services:
  web:
    image: nginx:1.29-alpine
    ports:
      - "8080:80"
    volumes:
      - ./web/nginx.conf:/etc/nginx/conf.d/default.conf:ro
      - ./web/public:/usr/share/nginx/html:ro
    networks: [frontend]
    depends_on:
      - api
    restart: unless-stopped
    develop:
      watch:
        - action: sync
          path: ./web/public
          target: /usr/share/nginx/html
          initial_sync: true

  api:
    build: ./api
    image: shop-api:latest
    ports:
      - "3000:3000"
    environment:
      DATABASE_URL: postgres://shop:shop@db:5432/shop
      REDIS_URL: redis://cache:6379/0
      JWT_SECRET: \${JWT_SECRET:-dev-only-change-me}
      LOG_LEVEL: info
    networks: [frontend, backend]
    depends_on:
      db:
        condition: service_healthy
      cache:
        condition: service_healthy
    deploy:
      resources:
        limits:
          cpus: "1.5"
          memory: 512M
    healthcheck:
      test: ["CMD", "wget", "-qO-", "http://localhost:3000/health"]
      interval: 10s
      timeout: 3s
      retries: 5
    restart: unless-stopped
    develop:
      watch:
        - action: sync+restart
          path: ./api/src
          target: /app/src
          ignore: ["**/*.test.ts"]
        - action: rebuild
          path: ./api/package.json

  worker:
    build: ./worker
    image: shop-worker:latest
    environment:
      DATABASE_URL: postgres://shop:shop@db:5432/shop
      REDIS_URL: redis://cache:6379/1
      WORKER_CONCURRENCY: 4
    networks: [backend]
    depends_on:
      db:
        condition: service_healthy
      cache:
        condition: service_healthy
    restart: unless-stopped
    develop:
      watch:
        - action: sync+exec
          path: ./worker/worker
          target: /srv/worker/worker
          exec:
            command: ["kill", "-HUP", "1"]
        - action: rebuild
          path: ./worker/requirements.txt

  db:
    image: postgres:17-alpine
    environment:
      POSTGRES_USER: shop
      POSTGRES_PASSWORD: shop
      POSTGRES_DB: shop
    volumes:
      - pgdata:/var/lib/postgresql/data
    networks: [backend]
    healthcheck:
      test: ["CMD-SHELL", "pg_isready -U shop -d shop"]
      interval: 5s
      retries: 10
    restart: unless-stopped

  cache:
    image: redis:8-alpine
    command: redis-server --appendonly yes
    volumes:
      - redis-data:/data
    networks: [backend]
    healthcheck:
      test: ["CMD", "redis-cli", "ping"]
      interval: 5s
    restart: unless-stopped

networks:
  frontend:
  backend:

volumes:
  pgdata:
  redis-data:
`;

export function shopProject(): ComposeProject {
  return {
    name: "shop",
    dir: SHOP_DIR,
    file: SHOP_FILE,
    services: SERVICES.map((s) => {
      const def = DEFS.find((d) => d.service === s.name)!;
      return {
        name: s.name,
        image: def.image,
        build: s.build ? { context: `${SHOP_DIR}\\${s.name}`, dockerfile: null, args: [], target: null } : null,
        ports: def.ports.filter((p) => p.hostPort).map((p) => ({ hostIp: null, host: p.hostPort, container: p.containerPort, protocol: "tcp" })),
        mounts: s.mounts.map((m) => ({ kind: m.kind, source: m.source, target: m.target, readOnly: m.readOnly })),
        networks: s.nets.map((key) => ({ key, aliases: [] })),
        dependsOn: s.deps.map(([service, condition]) => ({ service, condition })),
        environment: def.env.map((e) => e.split("=") as [string, string]),
        healthcheck: def.healthcheck ? { disable: false, test: def.healthcheck.join(" ") } : null,
        networkMode: null,
      };
    }),
    networks: [
      { key: "frontend", name: "shop_frontend", external: false },
      { key: "backend", name: "shop_backend", external: false },
    ],
    volumes: [
      { key: "pgdata", name: "shop_pgdata", external: false },
      { key: "redis-data", name: "shop_redis-data", external: false },
    ],
    skipped: [],
    profiles: [],
    activeProfiles: [],
    files: [SHOP_FILE],
    warnings: [],
    source: SHOP_COMPOSE,
  };
}

export const BLOG_COMPOSE = `services:
  ghost:
    image: ghost:6-alpine
    ports:
      - "2368:2368"
    environment:
      database__client: mysql
      database__connection__host: mysql
      database__connection__user: ghost
      database__connection__password: ghost
      database__connection__database: ghost
      url: http://localhost:2368
    volumes:
      - content:/var/lib/ghost/content
    depends_on:
      mysql:
        condition: service_healthy

  mysql:
    image: mysql:8.4
    environment:
      MYSQL_ROOT_PASSWORD: example
      MYSQL_DATABASE: ghost
      MYSQL_USER: ghost
      MYSQL_PASSWORD: ghost
    volumes:
      - db:/var/lib/mysql
    healthcheck:
      test: ["CMD", "mysqladmin", "ping", "-h", "localhost"]

volumes:
  content:
  db:
`;

export function blogProject(): ComposeProject {
  return {
    name: "blog",
    dir: BLOG_DIR,
    file: BLOG_FILE,
    services: [
      { name: "ghost", image: "ghost:6-alpine", build: null, ports: [{ hostIp: null, host: 2368, container: 2368, protocol: "tcp" }], mounts: [{ kind: "volume", source: "content", target: "/var/lib/ghost/content", readOnly: false }], networks: [{ key: "default", aliases: [] }], dependsOn: [{ service: "mysql", condition: "service_healthy" }], environment: [["url", "http://localhost:2368"]], healthcheck: null, networkMode: null },
      { name: "mysql", image: "mysql:8.4", build: null, ports: [], mounts: [{ kind: "volume", source: "db", target: "/var/lib/mysql", readOnly: false }], networks: [{ key: "default", aliases: [] }], dependsOn: [], environment: [["MYSQL_DATABASE", "ghost"]], healthcheck: { disable: false, test: "CMD mysqladmin ping -h localhost" }, networkMode: null },
    ],
    networks: [{ key: "default", name: "blog_default", external: false }],
    volumes: [
      { key: "content", name: "blog_content", external: false },
      { key: "db", name: "blog_db", external: false },
    ],
    skipped: [],
    profiles: [],
    activeProfiles: [],
    files: [BLOG_FILE],
    warnings: [],
    source: BLOG_COMPOSE,
  };
}

// ───────────── Mounts ─────────────

export function mountsFor(scope: { kind: "container"; id: string } | { kind: "app"; name: string; file: string | null }): { sources: MountSource[] } {
  const inScope = (d: ContainerDef) => (scope.kind === "container" ? containerId(d.name) === scope.id || nameOf(d) === scope.id : d.project === scope.name);
  const scoped = DEFS.filter(inScope);
  const keys = new Map<string, MountSource>();
  for (const d of scoped) {
    for (const m of d.mounts) {
      const key = m.type === "volume" ? m.name! : m.source;
      if (keys.has(key)) continue;
      const users = DEFS.flatMap((u) =>
        u.mounts
          .filter((x) => (x.type === "volume" ? x.name === m.name : x.source === m.source))
          .map((x) => ({ containerId: containerId(u.name), container: u.name, project: u.project, service: u.service, running: live.get(u.name)?.state === "running", target: x.target, readOnly: !x.rw, inScope: inScope(u) })),
      );
      keys.set(key, { key, kind: m.type === "volume" ? "volume" : "bind", source: m.type === "volume" ? m.name! : m.source, host: m.type === "bind" ? { exists: true, isDir: !m.source.endsWith(".conf"), empty: false } : null, users });
    }
  }
  return { sources: [...keys.values()] };
}
