import { Channel } from "@tauri-apps/api/core";
import { keepPreviousData, useQuery } from "@tanstack/react-query";
import { Circle, CircleDashed, CircleX, LoaderCircle, Pause, TriangleExclamationPoint } from "lucide-react";
import { useMemo } from "react";
import type { LampSpec } from "../components/status";
import { call, supportOf, type Container, type ContainerState, type EngineInfo, type EngineKind, type PortBinding } from "./api";
import { useActiveKind, useEngine } from "./engine";
import type { Endpoint, Probe } from "./endpoints";
import { t } from "./i18n";
import { MAIN_LIST } from "./queryDefaults";

/**
 * Pods, Kubernetes YAML, Quadlet units, secrets, and checkpoint and restore for Podman
 * (docs/specs/w2-podman-extras.md): the backend calls (src-tauri/src/podman), what the Pods page,
 * a container's page, the Run dialog and the Ports page share, and the words for each state.
 */

// ───────────── Shapes ─────────────

export type PodStatus = "created" | "running" | "degraded" | "paused" | "stopped" | "exited" | "dead" | "error" | "unknown";

export interface PodMember {
  id: string;
  name: string;
  state: ContainerState;
  /** The infra container, which holds the pod's namespaces and published ports and runs nothing of yours. */
  infra: boolean;
}

export interface Pod {
  id: string;
  name: string;
  status: PodStatus;
  createdAt: number | null;
  infraId: string | null;
  /** Yours first, the infra container last. */
  members: PodMember[];
  networks: string[];
  labels: Record<string, string>;
}

export interface PodDetail extends Pod {
  ports: PortBinding[];
  /** `net`, `ipc`, `uts` and the like. */
  shared: string[];
  exitPolicy: string | null;
  restartPolicy: string | null;
  hostname: string | null;
  cgroup: string | null;
  createCommand: string | null;
  dns: string[];
  hosts: string[];
}

export type PodAction = "start" | "stop" | "restart" | "pause" | "unpause" | "kill";

export interface PodRequest {
  name: string;
  /** By ID or name. */
  containers: string[];
}

export interface PlannedPodPort {
  hostIp: string | null;
  hostPort: number | null;
  containerPort: number;
  protocol: string;
  /** The container that published it. */
  from: string;
}

export interface PlannedMember {
  id: string;
  name: string;
  image: string;
  running: boolean;
  /** What the original is renamed to while it's kept. */
  keptAs: string;
}

export interface PodPlan {
  name: string;
  members: PlannedMember[];
  ports: PlannedPodPort[];
  networks: string[];
  hostname: string | null;
  dns: string[];
  dnsSearch: string[];
  dnsOptions: string[];
  hosts: string[];
  /** Why it can't be made as asked. Nothing runs while there's one. */
  problems: string[];
  notes: string[];
  start: boolean;
}

export interface KubeContainer {
  /** `<pod>-<name>`, as Podman names it. */
  name: string;
  image: string;
  init: boolean;
}

export interface KubePort {
  hostIp: string | null;
  hostPort: number;
  containerPort: number;
  protocol: string;
  /** The container already publishing that host port. */
  takenBy: string | null;
}

export interface KubePod {
  name: string;
  /** Pod, Deployment, DaemonSet or Job. */
  kind: string;
  source: string;
  exists: boolean;
  containers: KubeContainer[];
  ports: KubePort[];
}

export interface KubeObject {
  name: string;
  exists: boolean;
}

export interface KubePlan {
  documents: number;
  pods: KubePod[];
  volumes: KubeObject[];
  secrets: KubeObject[];
  configMaps: string[];
  pulls: string[];
  skipped: string[];
  problems: string[];
  warnings: string[];
  /** Settings that reach past the containers into the computer Podman runs on, one sentence each. Agents can't play YAML with any. */
  host: string[];
  replace: boolean;
}

export interface PlayRequest {
  yaml: string;
  replace: boolean;
  start: boolean;
}

export interface GenerateRequest {
  names: string[];
  service: boolean;
  kind?: "pod" | "deployment" | null;
}

export interface Secret {
  id: string;
  name: string;
  driver: string;
  createdAt: number | null;
  updatedAt: number | null;
  labels: Record<string, string>;
}

/** A secret a new container gets, as a file in /run/secrets or an environment variable. */
export interface SecretMount {
  name: string;
  env: boolean;
  /** The file's path or name, or the variable's name. Empty uses the secret's name. */
  target: string | null;
}

export type QuadletHost = { kind: "local"; system: boolean } | { kind: "machine"; name: string; system: boolean };

export type QuadletStatus = ({ support: "available" } | { support: "unsupported"; reason: string }) & {
  host: QuadletHost | null;
  /** `user` or `system`. */
  scope: string;
  dir: string | null;
  generator: string | null;
};

export interface UnitState {
  /** `loaded`, or `not-found` when the generator made no service: the file has an error. */
  load: string;
  active: string;
  sub: string;
  result: string;
  since: string | null;
}

export interface QuadletUnit {
  file: string;
  /** `container`, `pod`, `kube`, `volume`, `network`, `image` or `build`. */
  kind: string;
  service: string;
  description: string | null;
  image: string | null;
  container: string | null;
  pod: string | null;
  ports: string[];
  atLogin: boolean;
  byQuayside: boolean;
  state: UnitState;
  text: string;
}

export interface QuadletList {
  dir: string;
  units: QuadletUnit[];
}

export interface UnitPreview {
  file: string;
  service: string;
  dir: string;
  text: string;
  container: string;
  containerId: string;
  running: boolean;
  exists: boolean;
  leftOut: string[];
  problems: string[];
}

export interface InstallRequest {
  container: string;
  /** Stop the container, keep it as `<name>-before-quadlet`, and start the service in its place. */
  replace: boolean;
  atLogin: boolean;
}

export type UnitAction = "start" | "stop" | "restart";

export interface CheckpointRequest {
  leaveRunning: boolean;
  /** Also write the checkpoint to this `.tar.gz`, to restore elsewhere. */
  export: string | null;
}

export interface RestoreRequest {
  /** An exported archive to restore as a new container, instead of the container's own checkpoint. */
  import: string | null;
  name: string | null;
}

export interface Inside {
  id: string;
  /** TCP ports something inside listens on; null when the tables couldn't be read. */
  listening: number[] | null;
}

// ───────────── Calls ─────────────

const lines = (onOutput: (line: string) => void) => {
  const channel = new Channel<string>();
  channel.onmessage = onOutput;
  return channel;
};

export const podmanApi = {
  pods: (engine: EngineKind) => call<Pod[]>("podman_pods", { engine }),
  pod: (engine: EngineKind, name: string) => call<PodDetail>("podman_pod", { engine, name }),
  podAction: (engine: EngineKind, name: string, action: PodAction) => call<void>("podman_pod_action", { engine, name, action }),
  podRemove: (engine: EngineKind, name: string, force: boolean) => call<void>("podman_pod_remove", { engine, name, force }),
  podPlan: (engine: EngineKind, request: PodRequest) => call<PodPlan>("podman_pod_plan", { engine, request }),
  podCreate: (engine: EngineKind, request: PodRequest, jobId: string, onOutput: (line: string) => void) =>
    call<string>("podman_pod_create", { engine, request, jobId, onOutput: lines(onOutput) }),
  kubePlan: (engine: EngineKind, yaml: string, replace: boolean) => call<KubePlan>("podman_kube_plan", { engine, yaml, replace }),
  kubePlay: (engine: EngineKind, request: PlayRequest, jobId: string, onOutput: (line: string) => void) =>
    call<string[]>("podman_kube_play", { engine, request, jobId, onOutput: lines(onOutput) }),
  kubeGenerate: (engine: EngineKind, request: GenerateRequest) => call<string>("podman_kube_generate", { engine, request }),
  kubeSave: (engine: EngineKind, request: GenerateRequest, path: string) => call<number>("podman_kube_save", { engine, request, path }),
  kubeRead: (path: string) => call<string>("podman_kube_read", { path }),
  secrets: (engine: EngineKind) => call<Secret[]>("podman_secrets", { engine }),
  /** The value goes to Podman once, on stdin; Quayside keeps no copy and the call log never sees it. */
  secretCreate: (engine: EngineKind, name: string, value: string) => call<string>("podman_secret_create", { engine, name, value }),
  secretRemove: (engine: EngineKind, name: string) => call<void>("podman_secret_remove", { engine, name }),
  quadletStatus: (engine: EngineKind, fresh = false) => call<QuadletStatus>("podman_quadlet_status", { engine, fresh }),
  quadletUnits: (engine: EngineKind) => call<QuadletList>("podman_quadlet_units", { engine }),
  quadletPreview: (engine: EngineKind, container: string, atLogin: boolean) => call<UnitPreview>("podman_quadlet_preview", { engine, container, atLogin }),
  quadletInstall: (engine: EngineKind, request: InstallRequest, jobId: string, onOutput: (line: string) => void) =>
    call<UnitPreview>("podman_quadlet_install", { engine, request, jobId, onOutput: lines(onOutput) }),
  quadletAction: (engine: EngineKind, file: string, action: UnitAction) => call<void>("podman_quadlet_action", { engine, file, action }),
  quadletRemove: (engine: EngineKind, file: string) => call<void>("podman_quadlet_remove", { engine, file }),
  checkpoint: (engine: EngineKind, id: string, request: CheckpointRequest, jobId: string, onOutput: (line: string) => void) =>
    call<void>("podman_checkpoint", { engine, id, request, jobId, onOutput: lines(onOutput) }),
  restore: (engine: EngineKind, id: string, request: RestoreRequest, jobId: string, onOutput: (line: string) => void) =>
    call<string>("podman_restore", { engine, id, request, jobId, onOutput: lines(onOutput) }),
  inside: (engine: EngineKind, containers: string[]) => call<Inside[]>("endpoints_inside", { engine, containers }),
};

// ───────────── What the engine can do ─────────────

export const PODMAN_FEATURES = {
  pods: "pods",
  kubePlay: "kube.play",
  kubeGenerate: "kube.generate",
  quadlet: "quadlet",
  secrets: "secrets",
  checkpoint: "containers.checkpoint",
} as const;
export type PodmanFeature = keyof typeof PODMAN_FEATURES;

/** Whether the active engine can do one of these, and why not. An engine that doesn't list the feature can't. */
export function podmanSupport(info: EngineInfo | undefined, feature: PodmanFeature): { ok: true } | { ok: false; reason: string } {
  const support = supportOf(info, PODMAN_FEATURES[feature]);
  if (support?.support === "available") return { ok: true };
  if (support?.support === "unsupported") return { ok: false, reason: support.reason };
  const engine = info?.displayName;
  return { ok: false, reason: engine != null ? t("podman.support.engineCant", "{{engine}} can't do this. Podman can.", { engine }) : t("podman.support.thisEngineCant", "This engine can't do this. Podman can.") };
}

/** A few words for a menu item's hint, from the reason a feature is missing. */
export function shortReason(info: EngineInfo | undefined, reason: string): string {
  if (info?.kind !== "podman") {
    const engine = info?.displayName;
    return engine != null ? t("podman.shortReason.notOnEngine", "Not on {{engine}}", { engine }) : t("podman.shortReason.notOnThisEngine", "Not on this engine");
  }
  if (/only (for|with) Podman on this computer/i.test(reason)) return t("podman.shortReason.remote", "Not on a remote engine");
  if (/runs as root here/i.test(reason)) return t("podman.shortReason.needsRoot", "Needs Quayside as root");
  if (/rootless/i.test(reason)) return t("podman.shortReason.needsRootful", "Needs rootful Podman");
  if (/CRIU, which isn't installed/i.test(reason)) return t("podman.shortReason.needsCriu", "Needs CRIU");
  if (/machine/i.test(reason) && /CRIU/i.test(reason)) return t("podman.shortReason.linuxOnly", "Linux only");
  if (/systemd/i.test(reason)) return t("podman.shortReason.needsSystemd", "Needs systemd");
  return t("podman.shortReason.notOnThisPodman", "Not on this Podman");
}

// ───────────── Words ─────────────

export function podLamp(status: PodStatus): LampSpec {
  switch (status) {
    case "running":
      return { tone: "ok", label: t("podman.podLamp.running", "Running"), icon: Circle, filled: true };
    case "degraded":
      return { tone: "warn", label: t("podman.podLamp.degraded", "Degraded"), icon: TriangleExclamationPoint };
    case "paused":
      return { tone: "warn", label: t("podman.podLamp.paused", "Paused"), icon: Pause };
    case "created":
      return { tone: "idle", label: t("podman.podLamp.created", "Created"), icon: CircleDashed };
    case "stopped":
    case "exited":
      return { tone: "idle", label: t("podman.podLamp.stopped", "Stopped"), icon: Circle };
    case "dead":
    case "error":
      return { tone: "danger", label: t("podman.podLamp.failed", "Failed"), icon: CircleX };
    default:
      return { tone: "idle", label: t("podman.podLamp.unknown", "Unknown"), icon: CircleDashed };
  }
}

export function unitLamp(state: UnitState): LampSpec {
  if (state.load && state.load !== "loaded") return { tone: "danger", label: t("podman.unitLamp.notLoaded", "Not loaded"), icon: CircleX };
  switch (state.active) {
    case "active":
      return { tone: "ok", label: t("podman.unitLamp.active", "Active"), icon: Circle, filled: true };
    case "activating":
    case "reloading":
      return { tone: "warn", label: t("podman.unitLamp.starting", "Starting"), icon: LoaderCircle, spin: true };
    case "deactivating":
      return { tone: "warn", label: t("podman.unitLamp.stopping", "Stopping"), icon: LoaderCircle, spin: true };
    case "failed":
      return { tone: "danger", label: t("podman.unitLamp.failed", "Failed"), icon: CircleX };
    default:
      return { tone: "idle", label: t("podman.unitLamp.inactive", "Inactive"), icon: Circle };
  }
}

/** The line under a unit's lamp: why it failed or isn't loaded, or how long it's been up. */
export function unitDetail(state: UnitState): string | null {
  if (state.load === "not-found") return t("podman.unitDetail.notFound", "Quadlet made no service from it: the file has a mistake");
  if (state.load && state.load !== "loaded") return t("podman.unitDetail.systemdSays", "systemd says {{load}}", { load: state.load });
  if (state.active === "failed")
    return state.result && state.result !== "success" ? t("podman.unitDetail.lastRunEnded", "Last run ended with {{result}}", { result: state.result }) : t("podman.unitDetail.lastRunFailed", "Its last run failed");
  if (state.active === "active" && state.since) return t("podman.unitDetail.since", "Since {{since}}", { since: state.since });
  return null;
}

/** Which units these are and where they live. */
export function quadletWhere(status: Pick<QuadletStatus, "host" | "dir">): string {
  const host = status.host;
  const dir = status.dir ?? "";
  if (!host) return dir;
  const select = host.system ? "system" : "user";
  if (host.kind === "machine")
    return t("podman.quadletWhere.machine", { system: "System units in the Podman machine {{machine}}, in {{dir}}", other: "Your units in the Podman machine {{machine}}, in {{dir}}" }, { select, machine: host.name, dir });
  return t("podman.quadletWhere.local", { system: "System units, in {{dir}}", other: "Your user's units, in {{dir}}" }, { select, dir });
}

/** When a unit set to start on its own starts: at login for a user's units, at boot for the system's, or when a Podman machine starts. */
export type StartsWhen = "login" | "boot" | "machine";

export function startsWhen(status: Pick<QuadletStatus, "host"> | undefined): StartsWhen {
  const host = status?.host;
  if (host?.kind === "machine") return "machine";
  return host?.system ? "boot" : "login";
}

/** A container's own members, without the infra container. */
export function yours(pod: Pick<Pod, "members">): PodMember[] {
  return pod.members.filter((m) => !m.infra);
}

/** `2 of 3 running`, or that there are none yet. */
export function memberSummary(pod: Pick<Pod, "members">): string {
  const own = yours(pod);
  if (own.length === 0) return t("podman.memberSummary.none", "No containers yet");
  const running = own.filter((m) => m.state === "running").length;
  return running === own.length
    ? t("podman.memberSummary.allRunning", { one: "{{count}} container running", other: "{{count}} containers running" }, { count: own.length })
    : t("podman.memberSummary.someRunning", "{{running}} of {{total}} running", { running, total: own.length });
}

/** Whether two IDs name the same container: one can be the other's short form. */
export function sameId(a: string, b: string): boolean {
  if (!a || !b) return false;
  return a.length >= b.length ? a.startsWith(b) : b.startsWith(a);
}

/** The pod a container belongs to. */
export function podOf(pods: Pod[] | undefined, container: Pick<Container, "id">): Pod | undefined {
  return pods?.find((p) => p.members.some((m) => sameId(m.id, container.id)));
}

/** What a pod publishes: its infra container's ports, which every member shares. */
export function podPorts(pod: Pod, containers: Container[] | undefined): PortBinding[] {
  const list = containers ?? [];
  const infra = pod.infraId ? list.find((c) => sameId(c.id, pod.infraId!)) : undefined;
  if (infra?.ports.length) return infra.ports;
  const seen = new Set<string>();
  const out: PortBinding[] = [];
  for (const m of pod.members) {
    for (const p of list.find((c) => sameId(c.id, m.id))?.ports ?? []) {
      const key = `${p.hostIp ?? ""}:${p.hostPort ?? ""}:${p.containerPort}/${p.protocol}`;
      if (!seen.has(key)) {
        seen.add(key);
        out.push(p);
      }
    }
  }
  return out;
}

/** The containers a pod was made from, kept and stopped under `<name>-before-pod` until you remove them. */
export function keptOriginals(pod: Pick<Pod, "members">, containers: Container[] | undefined): Container[] {
  const names = new Set(yours(pod).map((m) => `${m.name}-before-pod`));
  return (containers ?? []).filter((c) => names.has(c.name) && c.state !== "running");
}

/** Whether a container is a pod's infra container, by the name Podman gives it. */
export function looksInfra(c: Pick<Container, "name">): boolean {
  return /^[0-9a-f]{12}-infra$/.test(c.name);
}

/** How a secret reaches a container, in a few words. */
export function secretMountText(m: SecretMount): string {
  const target = m.target?.trim();
  if (m.env) return `$${target || m.name}`;
  if (!target) return `/run/secrets/${m.name}`;
  return target.startsWith("/") ? target : `/run/secrets/${target}`;
}

const NAME = /^[a-zA-Z0-9][a-zA-Z0-9_.-]*$/;

/** What's wrong with a name for a pod, a secret or a container, as the backend checks it, or null. */
export function nameProblem(value: string, what: "pod" | "secret" | "container", taken: readonly string[] = []): string | null {
  const name = value.trim();
  if (!name) return t("podman.nameProblem.empty", { pod: "Enter a name for the pod.", secret: "Enter a name for the secret.", other: "Enter a name for the container." }, { select: what });
  if (!NAME.test(name)) return t("podman.nameProblem.format", "Start with a letter or number, then use letters, numbers, _ . and - only.");
  if (name.length > 128) return t("podman.nameProblem.tooLong", "Use 128 characters or fewer.");
  if (taken.includes(name))
    return t("podman.nameProblem.taken", { pod: "A pod named {{name}} already exists.", secret: "A secret named {{name}} already exists.", other: "A container named {{name}} already exists." }, { select: what, name });
  return null;
}

/** An environment variable's name. */
export function envNameProblem(value: string): string | null {
  return /^[A-Za-z_][A-Za-z0-9_]*$/.test(value.trim()) ? null : t("podman.envNameProblem.format", "Use letters, numbers and _, not starting with a number.");
}

/** What's wrong with a secret the Run dialog gives a container, or null. `names` are the secrets there are, once read. */
export function secretMountProblem(m: SecretMount, names: readonly string[] | undefined): string | null {
  const name = m.name.trim();
  if (!name) return t("podman.secretMountProblem.choose", "Choose a secret.");
  if (names && !names.includes(name)) return t("podman.secretMountProblem.missing", "There's no secret named {{name}}. Make it on the Pods page's Secrets tab first.", { name });
  const target = m.target?.trim() ?? "";
  if (m.env)
    return envNameProblem(target || name)
      ? target
        ? envNameProblem(target)
        : t("podman.secretMountProblem.notVariable", "{{name}} can't be a variable's name. Enter one, like {{example}}.", { name, example: name.replace(/[^A-Za-z0-9_]/g, "_").toUpperCase() })
      : null;
  if (target.includes("..")) return t("podman.secretMountProblem.dotDot", "Use a path without ..");
  return null;
}

/** The most a secret's value can be, as Podman takes it. */
export const SECRET_MAX = 512_000;
/** The most Kubernetes YAML Quayside plays at once. */
export const YAML_MAX = 1_048_576;

/** What a plan makes, counted, for its summary line. */
export function planCounts(plan: KubePlan) {
  const containers = plan.pods.reduce((n, p) => n + p.containers.length, 0);
  const ports = plan.pods.reduce((n, p) => n + p.ports.length, 0);
  return { pods: plan.pods.length, containers, ports, pulls: plan.pulls.length, volumes: plan.volumes.filter((v) => !v.exists).length };
}

// i18n-ignore-start: a Kubernetes YAML sample, which is code
export const EXAMPLE_YAML = `apiVersion: v1
kind: Pod
metadata:
  name: hello
spec:
  containers:
    - name: web
      image: docker.io/library/nginx:1.29-alpine
      ports:
        - containerPort: 80
          hostPort: 8088
          hostIP: 127.0.0.1
`;
// i18n-ignore-end

// ───────────── Queries ─────────────

/** How often an open pods list or pod reads again; engine events refresh it sooner. */
export const POD_POLL = 30_000;

/** The pods, on Podman. `poll` reads them again while the window shows; elsewhere events keep them fresh. */
export function usePods({ poll = false, enabled = true }: { poll?: boolean; enabled?: boolean } = {}) {
  const engine = useActiveKind();
  const { activeInfo } = useEngine();
  const on = podmanSupport(activeInfo, "pods").ok;
  // Polled, it's the Pods page's own list.
  return useQuery({ queryKey: [engine, "pods"], queryFn: () => podmanApi.pods(engine), enabled: on && enabled, staleTime: 5_000, refetchInterval: poll ? POD_POLL : false, ...(poll ? MAIN_LIST : {}) });
}

export function usePod(name: string) {
  const engine = useActiveKind();
  const { activeInfo } = useEngine();
  const on = podmanSupport(activeInfo, "pods").ok;
  return useQuery({ queryKey: [engine, "pods", "detail", name], queryFn: () => podmanApi.pod(engine, name), enabled: on && !!name, staleTime: 5_000, refetchInterval: POD_POLL, retry: false });
}

export function useSecrets(enabled = true) {
  const engine = useActiveKind();
  const { activeInfo } = useEngine();
  const on = podmanSupport(activeInfo, "secrets").ok;
  return useQuery({ queryKey: [engine, "secrets"], queryFn: () => podmanApi.secrets(engine), enabled: on && enabled, staleTime: 5_000 });
}

/** Whether Quadlet works here: systemd, and where units go. Read once a minute at most. */
export function useQuadletStatus(enabled = true) {
  const engine = useActiveKind();
  const { activeInfo } = useEngine();
  const on = podmanSupport(activeInfo, "quadlet").ok;
  return useQuery({ queryKey: [engine, "quadlet", "status"], queryFn: () => podmanApi.quadletStatus(engine), enabled: on && enabled, staleTime: 60_000 });
}

/** The units, read again every 30 seconds while they show: systemd changes them without engine events. */
export function useQuadletUnits(enabled: boolean) {
  const engine = useActiveKind();
  return useQuery({ queryKey: [engine, "quadlet", "units"], queryFn: () => podmanApi.quadletUnits(engine), enabled, staleTime: 5_000, refetchInterval: POD_POLL });
}

/** The container to ask about an endpoint: a pod's infra container runs no `cat`, so one of the pod's own running containers, which share its network. */
export function askFor(id: string, pods: Pod[] | undefined): string {
  const pod = pods?.find((p) => p.infraId && sameId(p.infraId, id));
  if (!pod) return id;
  return yours(pod).find((m) => m.state === "running")?.id ?? id;
}

/** The pod whose port an endpoint is: Quayside keeps a pod's ports on its infra container (src-tauri/src/endpoints). */
export function podOfEndpoint(e: Endpoint, pods: Pod[] | undefined): Pod | undefined {
  const t = e.target;
  if (t.kind !== "container" || !looksInfra(t)) return undefined;
  return pods?.find((p) => p.infraId && sameId(p.infraId, t.id));
}

/**
 * Rootless Podman's port forwarder accepts a connection to a published port itself, so a port with
 * nothing listening inside can read as a quiet TCP service. For those, on Podman only, Quayside reads
 * the container's own TCP tables, once a minute while the Ports page shows. Returns the endpoints
 * with nothing listening inside, by ID.
 */
export function useNothingInside(endpoints: Endpoint[] | undefined, byCheck: Map<string, Probe>, containers: Container[] | undefined, pods: Pod[] | undefined): Set<string> {
  const engine = useActiveKind();
  const quiet = useMemo(() => {
    const out: { endpoint: string; container: string; infra: boolean; port: number }[] = [];
    if (engine !== "podman") return out;
    for (const e of endpoints ?? []) {
      if (e.engine !== "podman" || e.phase !== "live" || e.protocol !== "tcp" || !e.check) continue;
      const answer = byCheck.get(e.check)?.answer;
      if (answer?.kind !== "tcp" || answer.banner) continue;
      const id = e.target.kind === "container" ? e.target.id : e.target.kind === "service" ? e.target.containerId : null;
      if (!id) continue;
      const infra = (containers ?? []).some((c) => sameId(c.id, id) && looksInfra(c));
      out.push({ endpoint: e.id, container: id, infra, port: e.target.port });
    }
    return out;
  }, [engine, endpoints, byCheck, containers]);
  const asks = useMemo(() => new Map(quiet.map((q) => [q.endpoint, { id: q.infra ? askFor(q.container, pods) : q.container, port: q.port }])), [quiet, pods]);
  const ids = useMemo(() => [...new Set([...asks.values()].map((a) => a.id))].sort().slice(0, 32), [asks]);
  const inside = useQuery({
    queryKey: [engine, "endpoints", "inside", ids],
    queryFn: () => podmanApi.inside(engine, ids),
    enabled: engine === "podman" && ids.length > 0,
    placeholderData: keepPreviousData,
    refetchInterval: 60_000,
    staleTime: 55_000,
  });
  return useMemo(() => {
    const out = new Set<string>();
    for (const [endpoint, ask] of asks) {
      const listening = inside.data?.find((i) => i.id === ask.id)?.listening;
      if (listening && !listening.includes(ask.port)) out.add(endpoint);
    }
    return out;
  }, [asks, inside.data]);
}
