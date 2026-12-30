import { Channel, invoke } from "@tauri-apps/api/core";
import { newSpan, recordIpc, traceparent, type Call, type DashboardStatus, type HealthCheck, type OtelSettings, type OtelStatus } from "./diagnostics";
import type { NetFinding, NetOverview, NetScope, TraceReport, TraceRequest } from "./netdiag";
import type { CloudLink, CloudNetworks, ConnectOutcome, LinkDraft, MemberResult } from "./cloudnet";
import type { FeedSpec } from "./logquery";
import type { AppModelInfo } from "./models";
import type { Checkout, Stack } from "./stacks";

export type EngineKind = "wslc" | "docker" | "podman" | "apple" | "windows";

// i18n-ignore: each engine's product name, the same in every language
export const engineNames: Record<EngineKind, string> = { wslc: "WSL Containers", docker: "Docker Engine", podman: "Podman", apple: "Apple Containers", windows: "Windows Containers" };

/** The engine's own CLI, for hints like `"docker run`". Apple's containers answer the docker CLI through Quayside, and Windows containers are Docker's Windows engine. */
export const engineCli: Record<EngineKind, string> = { wslc: "wslc", docker: "docker", podman: "podman", apple: "docker", windows: "docker" };

export type EngineState =
  | { kind: "missing"; installUrl: string }
  | { kind: "outdated"; version: string; minimum: string }
  | { kind: "setupRequired"; version: string; reason: string }
  | { kind: "stopped"; version: string; machine: string }
  | { kind: "ready"; version: string }
  | { kind: "unreachable"; version: string | null; reason: string };

export type Capability =
  | { feature: string; support: "available" }
  | { feature: string; support: "unsupported"; reason: string };

export interface EngineInfo {
  kind: EngineKind;
  displayName: string;
  state: EngineState;
  executable: string | null;
  capabilities: Capability[];
  /** What on this PC stops a failed engine, and its fix (`src-tauri/src/host.rs`). */
  blocker?: Blocker;
}

/** Something on this PC, outside the engine, that stops it from starting. */
export type Blocker =
  | { kind: "hostName"; plugin: string; hostname: string; suggested: string | null; pending: string | null }
  | { kind: "plugin"; plugin: string; product: { code: string; name: string; version: string | null; msi: boolean } | null };

export interface ActiveEngine {
  kind: EngineKind;
  generation: number;
  /** The remote engine in use, when the engine runs on another computer (src/lib/remoteEngines.ts). */
  remote?: { id: string; name: string; host: string };
}

export type ContainerState = "created" | "running" | "paused" | "restarting" | "removing" | "exited" | "dead" | "unknown";
export type Health = "starting" | "healthy" | "unhealthy";

export interface PortBinding {
  hostIp: string | null;
  hostPort: number | null;
  containerPort: number;
  protocol: string;
}

export interface Container {
  id: string;
  name: string;
  image: string;
  command: string | null;
  state: ContainerState;
  health: Health | null;
  status: string;
  createdAt: number | null;
  ports: PortBinding[];
  composeProject: string | null;
  composeService: string | null;
  /** Networks the container is attached to. */
  networks: string[];
}

export interface Image {
  id: string;
  repository: string | null;
  tag: string | null;
  sizeBytes: number | null;
  createdAt: number | null;
  containers: number | null;
  /** Who pinned its repository. Quayside won't delete a pinned image. */
  pin?: PinOwner;
  /** Set on the version an update replaced, which Quayside keeps until `untilMs` so the update can be rolled back. */
  held?: { reference: string; untilMs: number };
}

/** `user` for a pin from the Images page, `app` for an image Quayside runs itself, `rollback` for the version an update replaced. */
export type PinOwner = "user" | "app" | "rollback";

export interface Volume {
  name: string;
  driver: string;
  mountpoint: string | null;
  createdAt: number | null;
  /** The Compose app that made it, from its labels, or its name where the engine kept none. */
  app?: string;
  /** Part of Quayside's Kubernetes cluster in containers. */
  cluster?: boolean;
}

export interface Network {
  id: string;
  name: string;
  driver: string;
  internal: boolean;
  ipv6: boolean;
  builtin: boolean;
  createdAt: number | null;
  /** The Compose app that made it, from its labels, or its name where the engine kept none. */
  app?: string;
  /** Part of Quayside's Kubernetes cluster in containers. */
  cluster?: boolean;
}

export interface ContainerStats {
  id: string;
  name: string;
  /** `null` when the engine had no reading, as Docker shows `--` for a container that's starting. */
  cpuPercent: number | null;
  memoryUsedBytes: number;
  memoryLimitBytes: number;
  netRxBytes: number;
  netTxBytes: number;
  blockReadBytes: number;
  blockWriteBytes: number;
  pids: number;
}

export interface EngineEvent {
  engine: EngineKind;
  generation: number;
  objectType: string;
  action: string;
  id: string;
  name: string | null;
  time: number | null;
}

export interface ConnectionChange {
  engine: EngineKind;
  generation: number;
  connected: boolean;
  reason: string | null;
  /** The error's code, such as "sessionStuck", so the UI can offer the fix that works. */
  code: string | null;
}

export type LayerPhase = "queued" | "downloading" | "verifying" | "extracting" | "done";

export interface PullProgress {
  layers: { id: string; phase: LayerPhase; currentBytes: number | null; totalBytes: number | null }[];
  message: string | null;
}

export type LogLevel = "fatal" | "error" | "warn" | "info" | "debug" | "trace";
export type LogFormat = "json" | "logfmt" | "syslog" | "text";

/** ANSI styling over `text[s, e)` (UTF-16 offsets). Colors are a palette index (0–255) or "#rrggbb". */
export interface LogStyle {
  s: number;
  e: number;
  fg?: number | string;
  bg?: number | string;
  /** Bits: 1 bold, 2 dim, 4 italic, 8 underline, 16 inverse, 32 strikethrough. */
  a?: number;
}

/** One line of container output, as read by Quayside. Optional parts are left out when a line doesn't have them. */
export interface LogLine {
  stream: "stdout" | "stderr";
  timestamp: string | null;
  /** The line as written, without ANSI codes: what search matches and copy copies. */
  text: string;
  level?: LogLevel;
  /** Missing means plain text. */
  format?: LogFormat;
  /** The library or convention that wrote it: "Serilog", "pino", ".NET". */
  flavor?: string;
  /** The human message, when it isn't simply `text`. */
  message?: string;
  fields?: [string, string][];
  fieldsTruncated?: boolean;
  styles?: LogStyle[];
  /** Continues the previous entry on the same stream (a stack frame, an indented body line). */
  cont?: boolean;
  /** Its place in the Logs tab's view in the backend, which the view's query results name. */
  seq?: number;
  /** While the view has a query: whether the entry this line starts or continues matches it. */
  q?: boolean;
  /** Not a line: the follow skipped this many lines here to keep up with a flood, keeping the newest. */
  skipped?: number;
}

export type ObjectType = "container" | "image" | "volume" | "network";

export interface RunSpec {
  image: string;
  name?: string;
  ports: { hostPort: number | null; containerPort: number; protocol: "tcp" | "udp" }[];
  env: { key: string; value: string }[];
  volumes: { source: string; target: string; readOnly: boolean }[];
  command?: string;
  restart?: "no" | "on-failure" | "always" | "unless-stopped";
  cpus?: number | null;
  memoryBytes?: number | null;
  labels?: { key: string; value: string }[];
  network?: string | null;
  user?: string | null;
  workdir?: string | null;
  /** The OCI runtime, such as runsc for gVisor. Unset uses the engine's default. */
  runtime?: string | null;
  /** No GPU (null), every GPU ("all"), a number of them, or the ones named (`src/lib/gpus.ts`). */
  gpus?: null | "all" | number | string[];
  /** How the GPUs reach the container; null is the engine's usual way. */
  gpuDriver?: "nvidia" | "cdi" | "directx" | "dri" | null;
  /** Devices from this computer, as `--device` takes them: `/dev/ttyUSB0`, or `/dev/ttyUSB0:/dev/ttyACM0` (`src/lib/usbDevices.ts`). */
  devices?: string[];
  /** Podman: the pod it joins, whose network and ports it shares. */
  pod?: string | null;
  /** Podman: the secrets it gets, by name, as files or environment variables (`src/lib/podman.ts`). */
  secrets?: { name: string; env: boolean; target: string | null }[];
  /** Windows containers: process isolation shares this PC's kernel, Hyper-V gives the container a small VM. Unset is the engine's default, process. */
  isolation?: "process" | "hyperv" | null;
}
export type ContainerAction = "start" | "stop" | "restart" | "kill" | "pause" | "unpause";
export type PruneTarget = "containers" | "danglingImages" | "unusedImages" | "volumes" | "networks" | "buildCache";

/** Why a cleanup leaves something alone (src-tauri/src/engine/cleanup.rs). */
export type CleanupKeep =
  | { reason: "pinned" }
  /** The version an update replaced, kept so the update to `reference` can be rolled back. */
  | { reason: "rollBack"; reference: string }
  /** `by` names the containers; `count` says how many when the engine counted more than it named. */
  | { reason: "inUse"; by: string[]; count: number }
  | { reason: "cluster" }
  | { reason: "named" }
  /** A Podman pod's infra container, which goes with its pod. */
  | { reason: "pod"; pod: string };

/** One thing a cleanup takes, or leaves with `keep`. */
export interface CleanupItem {
  /** What `prune` takes back: a container's or an image's ID, a volume's or a network's name. */
  id: string;
  /** A container's name, an image's tags, the ID of an untagged image, a volume's or a network's name. */
  name: string;
  /** An untagged image's repository, when it has one. */
  repository?: string;
  sizeBytes?: number;
  keep?: CleanupKeep;
}

/** What a cleanup takes, largest first, then what it leaves. */
export interface CleanupPlan {
  items: CleanupItem[];
}

export interface CleanupResult {
  /** What went, by name. */
  removed: string[];
  failed: { name: string; message: string }[];
  /** Listed to go, but a fresh look keeps them: pinned or put to use since. */
  kept: CleanupItem[];
  /** What the removed items' sizes add up to when every one was measured, or the build cache's own report. */
  freedBytes?: number;
}

export interface EngineErrorPayload {
  /** `blocked`: an organization's policy refuses it (a registry it leaves out, or a signature it can't verify). `unreachable`: kubectl couldn't reach a cluster, and `reach` says why. */
  code: "noEngine" | "notReady" | "engineChanged" | "unsupported" | "command" | "timeout" | "cancelled" | "invalidInput" | "io" | "blocked" | "unreachable";
  message: string;
  detail: string | null;
  reach?: KubeReach;
}

/** Why kubectl couldn't reach a cluster (src-tauri/src/kube/reach.rs). */
export type KubeReachKind = "refused" | "timeout" | "noRoute" | "certificate" | "credentials" | "dns" | "closed";

export interface KubeReach {
  kind: KubeReachKind;
  /** `127.0.0.1:6443`, when kubectl named the address it tried. */
  address: string | null;
  /** The name that didn't resolve. */
  host: string | null;
}

/** Normalizes anything thrown by `invoke` into the backend's error shape. */
export function toEngineError(error: unknown): EngineErrorPayload {
  if (error && typeof error === "object" && "code" in error && "message" in error) {
    return error as EngineErrorPayload;
  }
  return { code: "io", message: error instanceof Error ? error.message : String(error), detail: null };
}

/** What a call waits for before it goes, if anything: Resource saver holds an engine's reads while it rests, and wakes it before an action (src/lib/resourceSaver.ts). */
type CallGate = (command: string, args?: Record<string, unknown>) => Promise<void> | undefined;
let gate: CallGate | null = null;

export function setCallGate(next: CallGate | null) {
  gate = next;
}

/** Every backend call goes through here, so Diagnostics records it. Each call is a span of its own:
 * its W3C `traceparent` goes along, so what the backend does for it records as its children. */
export async function call<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  const waitFor = gate?.(command, args);
  if (waitFor) await waitFor;
  const at = Date.now();
  const started = performance.now();
  const span = newSpan();
  try {
    const result = await invoke<T>(command, args, { headers: { traceparent: traceparent(span) } });
    recordIpc(command, at, performance.now() - started, null, span);
    return result;
  } catch (error) {
    const engineError = toEngineError(error);
    recordIpc(command, at, performance.now() - started, engineError, span);
    throw engineError;
  }
}

export const api = {
  /** The engines and the one in use. With `detecting`, only the engines that answered so far are listed; `enginesFound` has every one once the rest have. */
  bootstrap: () => call<{ engines: EngineInfo[]; active: ActiveEngine | null; detecting?: boolean }>("engines_bootstrap"),
  enginesFound: () => call<EngineInfo[]>("engines_found"),
  detect: () => call<EngineInfo[]>("engines_detect"),
  select: (kind: EngineKind) => call<ActiveEngine>("engine_select", { kind }),
  prepare: (kind: EngineKind, jobId: string, onOutput: (line: string) => void) => {
    const channel = new Channel<string>();
    channel.onmessage = onOutput;
    return call<EngineInfo>("engine_prepare", { kind, jobId, onOutput: channel });
  },
  engineVersions: (refresh = false) => call<EngineVersions[]>("engines_versions", { refresh }),
  movePlan: (engine: EngineKind, remote: string | null = null) => call<MovePlan>("move_plan", { engine, remote }),
  moveRun: (request: MoveRequest, jobId: string, onProgress: (progress: MoveProgress) => void) => {
    const channel = new Channel<MoveProgress>();
    channel.onmessage = onProgress;
    return call<MoveProgress>("move_run", { request, jobId, onProgress: channel });
  },
  storageOverview: () => call<StorageOverview>("storage_overview"),
  hostRename: (name: string) => call<void>("host_rename", { name }),
  hostRestart: () => call<void>("host_restart"),
  wslPluginRepair: (code: string, jobId: string, onOutput: (line: string) => void) => {
    const channel = new Channel<string>();
    channel.onmessage = onOutput;
    return call<void>("wsl_plugin_repair", { code, jobId, onOutput: channel });
  },
  storageMove: (engine: EngineKind | null, to: string | null, jobId: string, onOutput: (line: string) => void) => {
    const channel = new Channel<string>();
    channel.onmessage = onOutput;
    return call<void>("storage_move", { engine, to, jobId, onOutput: channel });
  },
  dataDisks: () => call<DataDisk[]>("data_disks"),
  dataDiskSeparate: (owner: DataDiskOwner, jobId: string, onOutput: (line: string) => void) => {
    const channel = new Channel<string>();
    channel.onmessage = onOutput;
    return call<void>("data_disk_separate", { owner, jobId, onOutput: channel });
  },
  dataDiskRaise: (owner: DataDiskOwner, limitBytes: number, jobId: string, onOutput: (line: string) => void) => {
    const channel = new Channel<string>();
    channel.onmessage = onOutput;
    return call<void>("data_disk_raise", { owner, limitBytes, jobId, onOutput: channel });
  },
  engineInstall: (kind: EngineKind, action: InstallAction, version: string | null, jobId: string, onOutput: (line: string) => void) => {
    const channel = new Channel<string>();
    channel.onmessage = onOutput;
    return call<EngineInfo>("engine_install", { kind, action, version, jobId, onOutput: channel });
  },
  containers: (engine: EngineKind) => call<Container[]>("containers_list", { engine }),
  images: (engine: EngineKind) => call<Image[]>("images_list", { engine }),
  volumes: (engine: EngineKind) => call<Volume[]>("volumes_list", { engine }),
  networks: (engine: EngineKind) => call<Network[]>("networks_list", { engine }),
  stats: (engine: EngineKind) => call<ContainerStats[]>("containers_stats", { engine }),
  inspect: (engine: EngineKind, object: ObjectType, id: string) => call<unknown>("object_inspect", { engine, object, id }),
  containerAction: (engine: EngineKind, id: string, action: ContainerAction) => call<void>("container_action", { engine, id, action }),
  runContainer: (engine: EngineKind, spec: RunSpec) => call<string>("container_run", { engine, spec }),
  updateRestart: (engine: EngineKind, id: string, restart: NonNullable<RunSpec["restart"]>) => call<void>("container_update_restart", { engine, id, restart }),
  recreateContainer: (engine: EngineKind, id: string, next: RunSpec, previous: RunSpec, start: boolean, onProgress: (phase: RecreatePhase) => void) => {
    const channel = new Channel<RecreatePhase>();
    channel.onmessage = onProgress;
    return call<string>("container_recreate", { engine, id, next, previous, start, onProgress: channel });
  },
  remove: (engine: EngineKind, object: ObjectType, id: string, force = false) => call<void>("object_remove", { engine, object, id, force }),
  createVolume: (engine: EngineKind, name: string) => call<string>("volume_create", { engine, name }),
  /** Pins or unpins the repository `reference` names, on every engine. */
  pinImage: (reference: string, pinned: boolean) => call<void>(pinned ? "image_pin" : "image_unpin", { reference }),
  pull: (engine: EngineKind, reference: string, jobId: string, onProgress: (p: PullProgress) => void) => {
    const channel = new Channel<PullProgress>();
    channel.onmessage = onProgress;
    return call<void>("image_pull", { engine, reference, jobId, onProgress: channel });
  },
  push: (engine: EngineKind, reference: string, jobId: string, onProgress: (p: PullProgress) => void) => {
    const channel = new Channel<PullProgress>();
    channel.onmessage = onProgress;
    return call<void>("image_push", { engine, reference, jobId, onProgress: channel });
  },
  build: (engine: EngineKind, spec: BuildSpec, jobId: string, onProgress: (p: BuildProgress) => void) => {
    const channel = new Channel<BuildProgress>();
    channel.onmessage = onProgress;
    return call<void>("image_build", { engine, spec, jobId, onProgress: channel });
  },
  apps: (engine: EngineKind) => call<AppModel[]>("apps_list", { engine }),
  appPreflight: (engine: EngineKind, file: string) => call<Preflight>("app_preflight", { engine, file }),
  mounts: (engine: EngineKind, scope: MountScope) => call<{ sources: MountSource[] }>("mounts_view", { engine, scope }),
  volumeSize: (engine: EngineKind, name: string) => call<number>("volume_size", { engine, name }),
  appOpen: (engine: EngineKind, path: string) => call<ComposeProject>("app_open", { engine, path }),
  appLoad: (path: string) => call<ComposeProject>("app_load", { path }),
  appProfilesSet: (path: string, profiles: string[]) => call<ComposeProject>("app_profiles_set", { path, profiles }),
  appForget: (engine: EngineKind, name: string) => call<void>("app_forget", { engine, name }),
  appNotes: (engine: EngineKind, app: string) => call<AppNote[]>("app_notes", { engine, app }),
  appNoteAdd: (engine: EngineKind, app: string, text: string) => call<AppNote>("app_note_add", { engine, app, text }),
  appNoteDelete: (engine: EngineKind, app: string, id: string) => call<void>("app_note_delete", { engine, app, id }),
  watchList: (engine: EngineKind) => call<WatchStatus[]>("watch_list", { engine }),
  watchStart: (engine: EngineKind, name: string, file: string) => call<WatchStatus>("watch_start", { engine, name, file }),
  watchStop: (engine: EngineKind, name: string) => call<void>("watch_stop", { engine, name }),
  watchProposal: (file: string) => call<WatchProposal>("watch_proposal", { file }),
  watchApply: (file: string, hash: string) => call<void>("watch_apply", { file, hash }),
  appJob: (engine: EngineKind, op: AppOp, jobId: string, onOutput: (line: string) => void) => {
    const channel = new Channel<string>();
    channel.onmessage = onOutput;
    return call<void>("app_job", { engine, op, jobId, onOutput: channel });
  },
  builds: (engine: EngineKind) => call<BuildRecord[]>("builds_list", { engine }),
  buildGet: (id: string) => call<BuildRecord>("build_get", { id }),
  buildLog: (id: string, from = 0) => call<{ text: string; next: number }>("build_log", { id, from }),
  /** Streams a running build's log from byte `from`: what's there first (even if empty), then lines as they're written. Resolves when the build ends. */
  followBuildLog: (id: string, from: number, jobId: string, onChunk: (chunk: { text: string; next: number }) => void) => {
    const channel = new Channel<{ text: string; next: number }>();
    channel.onmessage = onChunk;
    return call<void>("build_log_follow", { id, from, jobId, onChunk: channel });
  },
  buildResolveDrop: (path: string) => call<DropTarget>("build_resolve_drop", { path }),
  buildDockerfile: (id: string) => call<{ path: string; text: string; inline?: boolean }>("build_dockerfile", { id }),
  buildDelete: (id: string) => call<void>("build_delete", { id }),
  buildsClear: (engine: EngineKind) => call<number>("builds_clear", { engine }),
  tagImage: (engine: EngineKind, source: string, target: string) => call<void>("image_tag", { engine, source, target }),
  imageFileJob: (engine: EngineKind, op: ImageFileOp, jobId: string, onOutput: (line: string) => void) => {
    const channel = new Channel<string>();
    channel.onmessage = onOutput;
    return call<void>("image_file_job", { engine, op, jobId, onOutput: channel });
  },
  followLogs: (engine: EngineKind, id: string, tail: number, jobId: string, onLines: (lines: LogLine[]) => void, view?: FeedSpec) => {
    const channel = new Channel<LogLine[]>();
    channel.onmessage = onLines;
    return call<void>("logs_follow", { engine, id, tail, jobId, onLines: channel, view: view ?? null });
  },
  cancelJob: (jobId: string) => call<boolean>("job_cancel", { jobId }),
  imageSearch: (source: SearchSource, query: string) => call<SearchHit[]>("image_search", { source, query }),
  imageTags: (repository: string) => call<HubTag[]>("image_tags", { repository }),
  securityScanners: () => call<Scanner[]>("security_scanners"),
  securityInstall: (jobId: string, onOutput: (line: string) => void, scanner: ScannerKind = "trivy") => {
    const channel = new Channel<string>();
    channel.onmessage = onOutput;
    return call<void>("security_install", { scanner, jobId, onOutput: channel });
  },
  securityUninstall: (scanner: ScannerKind) => call<void>("security_uninstall", { scanner }),
  securityScan: (engine: EngineKind, image: string, imageId: string | null, jobId: string, onOutput: (line: string) => void, scanner: ScannerKind | null = null) => {
    const channel = new Channel<string>();
    channel.onmessage = onOutput;
    return call<ScanReport>("security_scan", { engine, image, imageId, scanner, jobId, onOutput: channel });
  },
  securityReport: (engine: EngineKind, image: string) => call<ScanReport | null>("security_report", { engine, image }),
  securityReports: (engine: EngineKind) => call<ScanReport[]>("security_reports", { engine }),
  sbomTool: () => call<SbomTool | null>("sbom_tool"),
  sbomInstall: (jobId: string, onOutput: (line: string) => void) => {
    const channel = new Channel<string>();
    channel.onmessage = onOutput;
    return call<void>("sbom_install", { jobId, onOutput: channel });
  },
  sbomUninstall: () => call<void>("sbom_uninstall"),
  imagePackages: (engine: EngineKind, imageId: string) => call<PackageReport | null>("image_packages", { engine, imageId }),
  imagePackagesCompare: (engine: EngineKind, a: string | null, b: string | null, remoteA: string | null, remoteB: string | null) =>
    call<PackageComparison>("image_packages_compare", { engine, a, b, remoteA, remoteB }),
  imagePackagesGenerate: (engine: EngineKind, image: string, imageId: string, jobId: string, onOutput: (line: string) => void) => {
    const channel = new Channel<string>();
    channel.onmessage = onOutput;
    return call<PackageReport>("image_packages_generate", { engine, image, imageId, jobId, onOutput: channel });
  },
  sbomExport: (engine: EngineKind, imageId: string, format: SbomFormat, path: string) => call<void>("sbom_export", { engine, imageId, format, path }),
  aspireInfo: () => call<{ path: string | null; version: string | null }>("aspire_info"),
  aspirePublish: (apphost: string, jobId: string, onOutput: (line: string) => void) => {
    const channel = new Channel<string>();
    channel.onmessage = onOutput;
    return call<{ output: string; compose: string | null }>("aspire_publish", { apphost, jobId, onOutput: channel });
  },
  exportSave: (path: string, contents: Uint8Array) => call<void>("export_save", { path, contents: Array.from(contents) }),
  cloudNetworks: (engine: EngineKind) => call<CloudNetworks>("cloudnet_list", { engine }),
  cloudLinkSave: (engine: EngineKind, draft: LinkDraft) => call<CloudLink>("cloudnet_save", { engine, draft }),
  cloudLinkConnect: (engine: EngineKind, id: string) => call<ConnectOutcome>("cloudnet_connect", { engine, id }),
  cloudLinkDisconnect: (engine: EngineKind, id: string) => call<void>("cloudnet_disconnect", { engine, id }),
  cloudLinkApply: (engine: EngineKind, id: string) => call<MemberResult[]>("cloudnet_apply", { engine, id }),
  cloudLinkDelete: (engine: EngineKind, id: string) => call<void>("cloudnet_delete", { engine, id }),
  /** `manual` says someone asked; the command doesn't read it, and the demo finds an update only then. */
  updateCheck: (channel: UpdateChannel, manual = false) => call<UpdateInfo | null>("update_check", { channel, manual }),
  updateDownload: (jobId: string, onProgress: (p: { downloaded: number; total: number | null }) => void) => {
    const channel = new Channel<{ downloaded: number; total: number | null }>();
    channel.onmessage = onProgress;
    return call<void>("update_download", { jobId, onProgress: channel });
  },
  updateInstall: () => call<void>("update_install"),
  updateSource: () => call<UpdateSource>("update_source"),
  repositoryInfo: (repository: string) => call<RepoInfo>("repository_info", { repository }),
  ghcrBrowse: (owner: string) => call<GhcrListing>("ghcr_browse", { owner }),
  registryCatalog: (server: string) => call<string[]>("registry_catalog", { server }),
  engineResources: (engine: EngineKind) => call<EngineResources>("engine_resources", { engine }),
  engineSetResources: (engine: EngineKind, values: ResourceValues) => call<void>("engine_set_resources", { engine, values }),
  engineRestart: (engine: EngineKind) => call<void>("engine_restart", { engine }),
  engineResetPreview: (engine: EngineKind) => call<ResetPreview>("engine_reset_preview", { engine }),
  engineReset: (engine: EngineKind, level: ResetLevel, jobId: string, onOutput: (line: string) => void) => {
    const channel = new Channel<string>();
    channel.onmessage = onOutput;
    return call<void>("engine_reset", { engine, level, jobId, onOutput: channel });
  },
  buildxBuilders: (engine: EngineKind) => call<Builder[]>("buildx_builders", { engine }),
  diagnosticsCalls: (since: number) => call<Call[]>("diagnostics_calls", { since }),
  diagnosticsHealth: (engine: EngineKind | null) => call<HealthCheck[]>("diagnostics_health", { engine }),
  diagnosticsOpenLogs: () => call<void>("diagnostics_open_logs"),
  diagnosticsExport: (path: string, engine: EngineKind | null, client: unknown) => call<string>("diagnostics_export", { path, engine, client }),
  diagnosticsClearLogs: () => call<void>("diagnostics_clear_logs"),
  resetQuayside: () => call<void>("quayside_reset"),
  otelStatus: () => call<OtelStatus>("otel_status"),
  otelSave: (settings: OtelSettings) => call<OtelStatus>("otel_save", { settings }),
  otelHeadersSave: (headers: string) => call<OtelStatus>("otel_headers_save", { headers }),
  otelTest: () => call<string>("otel_test"),
  otelOpen: (traceId: string | null, spanId: string | null) => call<void>("otel_open", { traceId, spanId }),
  dashboardStatus: (engine: EngineKind) => call<DashboardStatus>("otel_dashboard_status", { engine }),
  dashboardStart: (engine: EngineKind) => call<DashboardStatus>("otel_dashboard_start", { engine }),
  dashboardStop: (engine: EngineKind) => call<DashboardStatus>("otel_dashboard_stop", { engine }),
  diskUsage: (engine: EngineKind) => call<DiskUsage>("disk_usage", { engine }),
  registries: (engine: EngineKind) => call<Registry[]>("registries_list", { engine }),
  registryLogin: (engine: EngineKind, server: string, username: string, secret: string) => call<string>("registry_login", { engine, server, username, secret }),
  registryLoginWithCli: (engine: EngineKind, server: string) => call<string>("registry_login_with_cli", { engine, server }),
  registryLoginGithub: (engine: EngineKind, jobId: string, onStep: (step: GithubStep) => void) => {
    const channel = new Channel<GithubStep>();
    channel.onmessage = onStep;
    return call<string>("registry_login_github", { engine, jobId, onStep: channel });
  },
  registryLogout: (engine: EngineKind, server: string) => call<void>("registry_logout", { engine, server }),
  imageHistory: (engine: EngineKind, reference: string) => call<HistoryEntry[]>("image_history", { engine, reference }),
  networkMembers: (engine: EngineKind, name: string) => call<NetworkMember[]>("network_members", { engine, name }),
  networkConnect: (engine: EngineKind, name: string, container: string, alias?: string) => call<void>("network_connect", { engine, name, container, alias }),
  networkDisconnect: (engine: EngineKind, name: string, container: string) => call<void>("network_disconnect", { engine, name, container }),
  netdiagOverview: (engine: EngineKind, scope: NetScope) => call<NetOverview>("netdiag_overview", { engine, scope }),
  netdiagTrace: (engine: EngineKind, request: TraceRequest, jobId: string, onProgress: (report: TraceReport) => void) => {
    const channel = new Channel<TraceReport>();
    channel.onmessage = onProgress;
    return call<TraceReport>("netdiag_trace", { engine, request, jobId, onProgress: channel });
  },
  volumeFiles: (engine: EngineKind, name: string, path: string) => call<FileEntry[]>("volume_files", { engine, name, path }),
  volumeCopyFrom: (engine: EngineKind, name: string, path: string, destination: string, isDir: boolean) =>
    call<void>("volume_copy_from", { engine, name, path, destination, isDir }),
  volumeCopyTo: (engine: EngineKind, name: string, source: string, directory: string) => call<void>("volume_copy_to", { engine, name, source, directory }),
  volumeDeleteFile: (engine: EngineKind, name: string, path: string) => call<void>("volume_file_delete", { engine, name, path }),
  volumeUsers: (engine: EngineKind, name: string) => call<VolumeUser[]>("volume_users", { engine, name }),
  volumeJob: (engine: EngineKind, op: VolumeOp, jobId: string, onOutput: (line: string) => void) => {
    const channel = new Channel<string>();
    channel.onmessage = onOutput;
    return call<void>("volume_job", { engine, op, jobId, onOutput: channel });
  },
  listFiles: (engine: EngineKind, id: string, path: string) => call<FileEntry[]>("container_files", { engine, id, path }),
  readFile: (engine: EngineKind, source: FileSource, path: string, limit: number) =>
    source.kind === "layer"
      ? call<ArrayBuffer>("layer_file_read", { diffId: source.diffId, path, limit })
      : call<ArrayBuffer>("file_read", { engine, source, path, limit }),
  openFileExternally: (engine: EngineKind, source: FileSource, path: string) =>
    source.kind === "layer" ? call<void>("layer_file_open", { diffId: source.diffId, path }) : call<void>("file_open_external", { engine, source, path }),
  layersCached: (imageId: string) => call<ImageLayers | null>("layers_cached", { imageId }),
  layersLocal: (engine: EngineKind, imageId: string, reference: string, layers: number, jobId: string, onProgress: (p: LayersProgress) => void) => {
    const channel = new Channel<LayersProgress>();
    channel.onmessage = onProgress;
    return call<ImageLayers>("layers_local", { engine, imageId, reference, layers, jobId, onProgress: channel });
  },
  layersRemote: (reference: string, platform: string | null) => call<ImageLayers>("layers_remote", { reference, platform }),
  layersFetch: (reference: string, layers: { blob: string; diffId: string; size: number }[], jobId: string, onProgress: (p: LayersProgress) => void) => {
    const channel = new Channel<LayersProgress>();
    channel.onmessage = onProgress;
    return call<void>("layers_fetch", { reference, layers, jobId, onProgress: channel });
  },
  layerTree: (chain: string[], layer: number, merged: boolean) => call<LayerTree>("layer_tree", { chain, layer, merged }),
  layerEfficiency: (chain: string[], instructions: string[]) => call<ImageEfficiency>("layer_efficiency", { chain, instructions }),
  registryManifest: (reference: string) => call<RegistryManifest>("registry_manifest", { reference }),
  registryBlob: (reference: string) => call<RegistryBlob>("registry_blob", { reference }),
  registryReferrers: (reference: string, index: string | null) => call<RegistryReferrers>("registry_referrers", { reference, index }),
  registryTagDetails: (reference: string) => call<TagDetails>("registry_tag_details", { reference }),
  layersCompare: (a: CompareSide, b: CompareSide, jobId: string, onEvent: (e: CompareEvent) => void) => {
    const channel = new Channel<CompareEvent>();
    channel.onmessage = onEvent;
    return call<void>("layers_compare", { a, b, jobId, onEvent: channel });
  },
  layersCompareFile: (a: string, b: string, path: string) => call<TextDiff>("layers_compare_file", { a, b, path }),
  /** The external diff tool a changed file opens in ("VS Code", "Beyond Compare"…), or null. */
  layersDiffTool: () => call<string | null>("layers_diff_tool"),
  layersDiffOpen: (a: string, b: string, path: string, names: [string, string]) => call<void>("layers_diff_open", { a, b, path, names }),
  layerFileSave: (diffId: string, path: string, destination: string) => call<void>("layer_file_save", { diffId, path, destination }),
  layerFileHistory: (chain: string[], path: string) => call<FileHistory>("layer_file_history", { chain, path }),
  explorers: (engine: EngineKind | null) => call<Explorer[]>("explorers_list", { engine }),
  explorerInstall: (explorer: ExplorerKind, jobId: string, onOutput: (line: string) => void) => {
    const channel = new Channel<string>();
    channel.onmessage = onOutput;
    return call<void>("explorer_install", { explorer, jobId, onOutput: channel });
  },
  explorerUninstall: (explorer: ExplorerKind) => call<void>("explorer_uninstall", { explorer }),
  explorerOpen: (engine: EngineKind, explorer: ExplorerKind, target: ExploreTarget, jobId: string, sessionId: string, cols: number, rows: number, onEvent: (event: TerminalEvent) => void) => {
    const channel = new Channel<TerminalEvent>();
    channel.onmessage = onEvent;
    return call<{ external: boolean }>("explorer_open", { engine, explorer, target, jobId, sessionId, cols, rows, onEvent: channel });
  },
  copyFrom: (engine: EngineKind, id: string, path: string, destination: string, isDir: boolean) =>
    call<void>("container_copy_from", { engine, id, path, destination, isDir }),
  copyTo: (engine: EngineKind, id: string, source: string, directory: string) => call<void>("container_copy_to", { engine, id, source, directory }),
  deleteFile: (engine: EngineKind, id: string, path: string) => call<void>("container_file_delete", { engine, id, path }),
  terminalOpen: (engine: EngineKind, id: string, sessionId: string, cols: number, rows: number, onEvent: (event: TerminalEvent) => void) => {
    const channel = new Channel<TerminalEvent>();
    channel.onmessage = onEvent;
    return call<void>("terminal_open", { engine, id, sessionId, cols, rows, onEvent: channel });
  },
  terminalWrite: (sessionId: string, data: string) => call<void>("terminal_write", { sessionId, data }),
  terminalResize: (sessionId: string, cols: number, rows: number) => call<void>("terminal_resize", { sessionId, cols, rows }),
  terminalClose: (sessionId: string) => call<void>("terminal_close", { sessionId }),
  mcpStatus: () => call<McpStatus>("mcp_status"),
  mcpSetEnabled: (enabled: boolean) => call<McpStatus>("mcp_set_enabled", { enabled }),
  mcpPrompts: () => call<McpPrompt[]>("mcp_prompts"),
  mcpRespond: (id: number, decision: McpDecision) => call<void>("mcp_respond", { id, decision }),
  mcpPolicies: () => call<McpPolicy[]>("mcp_policies"),
  mcpSetPolicy: (target: McpPolicyTarget, level: McpPolicyLevel) => call<McpPolicy[]>("mcp_set_policy", { target, level }),
  mcpAgentSetups: () => call<McpAgentSetup[]>("mcp_agent_setups"),
  mcpAddToAgent: (agent: "cli" | "claude") => call<McpAgentSetup>("mcp_add_to_agent", { agent }),
  mcpSkillSetups: () => call<McpSkillSetup[]>("mcp_skill_setups"),
  mcpAddSkill: (agent: McpSkillSetup["agent"], replace: boolean) => call<McpSkillSetup>("mcp_add_skill", { agent, replace }),
  mcpFileEdits: () => call<McpFileEditView[]>("mcp_file_edits"),
  mcpUndoFileEdit: (id: string) => call<McpFileEdit>("mcp_undo_file_edit", { id }),
  sandboxIsolation: (engine: EngineKind) => call<SandboxIsolation>("sandbox_isolation", { engine }),
  sandboxCheck: (engine: EngineKind, runtime: string | null) => call<SandboxIsolation>("sandbox_check", { engine, runtime }),
  sandboxes: (engine: EngineKind) => call<Sandbox[]>("sandboxes_list", { engine }),
  sandboxCreate: (engine: EngineKind, sandbox: NewSandbox) => call<Sandbox>("sandbox_create", { engine, sandbox }),
  sandboxStop: (engine: EngineKind, id: string) => call<Sandbox>("sandbox_stop", { engine, id }),
  sandboxRemove: (engine: EngineKind, id: string) => call<void>("sandbox_remove", { engine, id }),
  sandboxHandOff: (engine: EngineKind, id: string, agent: SandboxAgent) => call<{ key: string; sandbox: Sandbox }>("sandbox_hand_off", { engine, id, agent }),
  sandboxRevoke: (engine: EngineKind, id: string) => call<Sandbox>("sandbox_revoke", { engine, id }),
  dockerApiStatus: () => call<DockerApiStatus>("docker_api_status"),
  dockerApiSet: (enabled: boolean, claimDefault: boolean) => call<DockerApiStatus>("docker_api_set", { enabled, claimDefault }),
  dockerContextSet: (current: boolean | null) => call<DockerApiStatus>("docker_context_set", { current }),
  dockerToolsStatus: () => call<DockerToolsStatus>("docker_tools_status"),
  dockerToolsInstall: (jobId: string, onOutput: (line: string) => void) => {
    const channel = new Channel<string>();
    channel.onmessage = onOutput;
    return call<DockerToolsStatus>("docker_tools_install", { jobId, onOutput: channel });
  },
  dockerToolsUninstall: () => call<DockerToolsStatus>("docker_tools_uninstall"),
  dockerToolsPath: (add: boolean) => call<DockerToolsStatus>("docker_tools_path", { add }),
};

export type SearchSource = "hub" | "quay" | "mcr";

export interface SearchHit {
  name: string;
  description: string;
  stars: number | null;
  pulls: number | null;
  official: boolean;
}

export interface ResourceValues {
  /** null means the engine's default. */
  cpus: number | null;
  memoryBytes: number | null;
  diskBytes: number | null;
  idleSeconds: number | null;
  exposePorts: boolean | null;
  /** Podman: whether the machine runs containers as root. */
  rootful?: boolean | null;
}

export type ResourceField = "cpus" | "memory" | "disk" | "idle" | "exposePorts" | "rootful";

export type InstallAction = "install" | "update";

/** Quayside's own data (`engine: null`) or one engine's, on this PC (`src-tauri/src/storage.rs`). */
export type DataPlace = {
  engine: EngineKind | null;
  label: string;
  detail: string;
  path: string | null;
  sizeBytes: number | null;
  /** Moved away from where it started. */
  custom: boolean;
} & ({ support: "available" } | { support: "unsupported"; reason: string });

export interface StorageOverview {
  places: DataPlace[];
  drives: { root: string; freeBytes: number; totalBytes: number }[];
}

/** An engine's data disk, or the distro's system disk its data is on until it moves (`src-tauri/src/engine/datadisk.rs`). */
export type DataDiskOwner = "docker" | "kubernetes";

export type DataDisk = {
  owner: DataDiskOwner;
  label: string;
  distro: string;
  /** Its data is on a data disk of its own. */
  separate: boolean;
  path: string | null;
  fileBytes: number | null;
  /** Read from inside the distro, only while it runs. */
  usedBytes: number | null;
  freeBytes: number | null;
  limitBytes: number | null;
  running: boolean;
} & ({ support: "available" } | { support: "unsupported"; reason: string });

/** Something on an engine that can move to another one (`src-tauri/src/migrate.rs`). */
export interface MovePlan {
  source: EngineKind;
  apps: { name: string; file: string | null; services: string[]; running: boolean; volumes: string[]; images: string[]; skip: string | null }[];
  /** A container's report is for Move, which leaves some settings behind (`portability::container`). */
  containers: { name: string; image: string; running: boolean; volumes: string[]; skip: string | null; portability?: import("./portability").PortabilityReport }[];
  volumes: { name: string; usedBy: string[] }[];
  images: { reference: string; sizeBytes: number | null; usedBy: string[] }[];
}

export interface MoveRequest {
  source: EngineKind;
  target: EngineKind;
  /** The remote engine the move reads from, by id, when the source is on another computer. */
  sourceRemote?: string | null;
  /** The remote engine the move goes to, by id, when the target is on another computer. */
  targetRemote?: string | null;
  apps: string[];
  containers: string[];
  volumes: string[];
  images: string[];
}

export type MoveItemKind = "image" | "volume" | "app" | "container";
export type MoveItemStatus = "pending" | "running" | "done" | "skipped" | "failed";

export interface MoveProgress {
  items: { kind: MoveItemKind; name: string; status: MoveItemStatus; detail: string | null }[];
  line: string | null;
}
export type AdviceKind = "updateAvailable" | "majorAvailable" | "belowMinimum" | "clientServerSkew";

export interface EngineRelease {
  version: string;
  url: string;
  publishedAt: string | null;
}

export interface EngineVersions {
  kind: EngineKind;
  /** The CLI Quayside runs. */
  client: string | null;
  /** The engine the CLI talks to, when that's separate (Docker's daemon, Podman's machine). */
  server: string | null;
  minimum: string;
  latest: EngineRelease | null;
  /** The newest release in the installed major version. */
  latestInMajor: EngineRelease | null;
  advice: { kind: AdviceKind; from: string; to: string }[];
  actions: InstallAction[];
  notesUrl: string;
  checkedAt: number | null;
  checkError: string | null;
}

export interface EngineResources {
  editable: boolean;
  reason: string | null;
  fields: ResourceField[];
  values: ResourceValues;
  hostCpus: number;
  hostMemoryBytes: number | null;
  location: string | null;
  /** Where Docker API clients reach this engine (a DOCKER_HOST value), when it serves that API. */
  apiEndpoint?: string | null;
}

export type ScannerKind = "trivy" | "grype";

export interface Scanner {
  kind: ScannerKind;
  path: string;
  version: string | null;
  /** Installed by Quayside into its own data folder. */
  managed: boolean;
}

export type Severity = "critical" | "high" | "medium" | "low" | "unknown";

export interface Vulnerability {
  id: string;
  severity: Severity;
  package: string;
  installed: string;
  fixed: string | null;
  title: string | null;
  url: string | null;
  /** Each scanner that found it and its rating; `severity` is the most severe. Empty in reports from before scans joined scanners. */
  ratings?: Rating[];
}

export interface Rating {
  scanner: ScannerKind;
  severity: Severity;
}

/** One scanner's part in a scan; `error` says why it couldn't finish. */
export interface ScanRun {
  kind: ScannerKind;
  version: string | null;
  found: number;
  error?: string;
}

export interface SeveritySummary {
  critical: number;
  high: number;
  medium: number;
  low: number;
  unknown: number;
  fixable: number;
}

export interface ScanReport {
  image: string;
  imageId: string | null;
  engine: EngineKind;
  scanner: ScannerKind;
  scannerVersion: string | null;
  scannedMs: number;
  summary: SeveritySummary;
  /** Empty in fleet listings; full on a single image's report. */
  vulnerabilities: Vulnerability[];
  /** Every scanner the scan used, including any that failed. */
  scanners: ScanRun[];
}

/** Syft, which lists an image's packages and writes its SBOMs. */
export interface SbomTool {
  path: string;
  version: string | null;
  /** Downloaded by Quayside into its own data folder. */
  managed: boolean;
}

export type SbomFormat = "syft" | "cyclonedx" | "spdx";

/** The image's /etc/os-release, as Syft read it. */
export interface OsRelease {
  id: string;
  name: string | null;
  version: string | null;
  prettyName: string | null;
  codename: string | null;
  homeUrl: string | null;
}

export interface ImagePackage {
  name: string;
  version: string;
  /** Syft's package type: apk, deb, rpm, npm, python, dotnet, go-module, rust-crate, java-archive... */
  type: string;
  licenses: string[];
  /** The file it was found in. */
  path: string | null;
  /** The layer holding that file, counting from 1 at the bottom. */
  layer: number | null;
  purl: string | null;
}

export interface PackageReport {
  image: string;
  imageId: string;
  engine: EngineKind;
  syftVersion: string | null;
  generatedMs: number;
  os: OsRelease | null;
  layers: number;
  packages: ImagePackage[];
}

/** A package whose versions differ between two images, paired by type and name; null where an image doesn't have it. */
export interface PackageChange {
  type: string;
  name: string;
  /** Every version of it in each image, comma-separated. */
  a: string | null;
  b: string | null;
}

/** One image's package list, as the Compare page sums it up. */
export interface PackageListInfo {
  packages: number;
  generatedMs: number;
  /** Read from the SBOM the image's registry holds, not listed by Syft here. */
  fromRegistry: boolean;
}

/** Two images' package lists and, once both exist, how they differ. */
export interface PackageComparison {
  lists: [PackageListInfo | null, PackageListInfo | null];
  diff: { changes: PackageChange[]; unchanged: number } | null;
  /** Why a registry image has no list. */
  notes: [string | null, string | null];
}

/** What a registry says about a repository. */
export interface RepoInfo {
  name: string;
  registry: string;
  description: string;
  readme: string | null;
  stars: number | null;
  pulls: number | null;
  updated: string | null;
  publisher: string | null;
  official: boolean;
  url: string | null;
}

export interface GhcrListing {
  packages: SearchHit[];
  unavailable: string | null;
  fix: string | null;
}

export interface HubTag {
  name: string;
  updated: string | null;
  sizeBytes: number | null;
  platforms: string[];
  /** The Windows builds its Windows images are for, such as `10.0.20348.2655` (Docker Hub lists them). */
  osVersions?: string[];
}

export type UsageKind = "images" | "containers" | "volumes" | "buildCache";

export interface DiskUsage {
  categories: { kind: UsageKind; count: number; active: number; sizeBytes: number | null; reclaimableBytes: number | null }[];
  diskFile: { path: string; sizeBytes: number } | null;
}

/** A BuildKit builder, from `docker buildx ls`. */
export interface Builder {
  name: string;
  driver: string | null;
  current: boolean;
  status: string;
  buildkit: string | null;
  platforms: string[];
  nodes: number;
  error: string | null;
  /** When it last built, as Buildx records it. */
  lastActivity?: string | null;
  /** Each node in detail, for Inspect. */
  details?: BuilderNode[];
}

export interface Setting {
  key: string;
  value: string;
}

/** One node of a builder: where BuildKit runs and how it's set up. */
export interface BuilderNode {
  name: string;
  endpoint: string | null;
  status: string;
  buildkit: string | null;
  platforms: string[];
  driverOpts: Setting[];
  flags: string[];
  labels: Setting[];
  gc: { all: boolean; filters: string[]; keepSeconds: number | null; maxUsedBytes: number | null; reservedBytes: number | null; minFreeBytes: number | null }[];
  error: string | null;
}

export type ResetLevel = "system" | "everything";

/** What resetting an engine would do, counted when it's asked for. */
export interface ResetPreview {
  engine: EngineKind;
  /** What a system reset does here; null when Quayside can't do one, and `reason` says why. */
  restart: string | null;
  reason: string | null;
  usage: DiskUsage["categories"];
  networks: number;
}

export interface BuildSpec {
  context: string;
  dockerfile?: string;
  tags: string[];
  buildArgs: { key: string; value: string }[];
  target?: string;
  noCache: boolean;
  pull: boolean;
  /** Files the build reads as secrets; only their paths are kept. */
  secrets?: { id: string; file: string }[];
  /** The platform to build for, like linux/arm64. */
  platform?: string;
  /** The BuildKit builder to build with; the one `docker buildx` uses when empty. */
  builder?: string;
  /** Where to read cached steps from. */
  cacheFrom?: CacheOption[];
  /** Where to save the build's cache. */
  cacheTo?: CacheOption;
}

/** A build cache in a folder, a registry, or inside the image (saving only). */
export interface CacheOption {
  kind: "local" | "registry" | "inline";
  location: string;
  /** Saves every stage's steps (`mode=max`), not only the final image's. */
  allStages: boolean;
}

export interface BuildStep {
  /** The Dockerfile stage, in a multi-stage build. */
  stage?: string | null;
  index: number;
  total: number;
  instruction: string;
  status: "running" | "done" | "cached" | "failed" | "cancelled";
  output: string[];
  startedMs?: number | null;
  finishedMs?: number | null;
}

/** A dropped file or folder, resolved into a build's folder and Dockerfile, plus what that Dockerfile declares. */
export interface DropTarget {
  context: string;
  dockerfile: string | null;
  /** The Dockerfile itself, whether a file or its folder was dropped. */
  file: string;
  info: { stages: string[]; args: { key: string; value: string | null }[]; from_count: number };
}

export type AppRole = "main" | "init" | "sidecar";

export interface AppMount {
  kind: "bind" | "volume" | "tmpfs";
  /** The host path for binds, the volume key for named volumes, none for anonymous volumes. */
  source: string | null;
  /** The engine's volume name, for named volumes. */
  volume: string | null;
  target: string;
  readOnly: boolean;
}

/** One container of an app, with its role: main, init (runs once, first) or sidecar (shares a main's network). */
export interface AppContainer {
  name: string;
  role: AppRole;
  sidecarOf: string | null;
  containerId: string | null;
  containerName: string | null;
  image: string | null;
  build: boolean;
  state: ContainerState | null;
  health: Container["health"];
  healthcheck: boolean;
  exitCode: number | null;
  ports: PortBinding[];
  networks: string[];
  mounts: AppMount[];
  /** Kubernetes: why it's waiting or how it ended (CrashLoopBackOff, ImagePullBackOff, OOMKilled…). */
  reason?: string;
  /** Kubernetes: restarts across its pods. */
  restarts?: number;
}

/** A Kubernetes pod of a workload, as `kubectl get pods` would summarize it. */
export interface KubePod {
  name: string;
  phase: string;
  ready: number;
  containers: number;
  restarts: number;
  node: string | null;
  reason: string | null;
}

export interface AppWorkload {
  name: string;
  replicas: number;
  containers: AppContainer[];
  /** Kubernetes: Deployment, StatefulSet, DaemonSet, Job or Pod. */
  kind?: string;
  /** Kubernetes: replicas that are ready. */
  ready?: number;
  pods?: KubePod[];
}

export type AppPhase = "notStarted" | "starting" | "up" | "partial" | "stopped" | "unhealthy" | "failed" | "missing";

export interface AppEdge {
  from: string;
  to: string;
  kind: "dependsOn" | "sharesNetwork" | "network" | "volume";
  condition: string | null;
}

/** A short fact the user or an agent saved about an app; assists and agents' prompts include it. */
export interface AppNote {
  id: string;
  text: string;
  /** The agent that saved it; absent when the user did. */
  agent?: string;
  createdMs: number;
}

/** An app in the provider-neutral model (docs/app-model.md): a Compose app, a Kubernetes app with `kube` set, or a dev container (src/lib/devcontainers.ts). */
export interface AppModel {
  name: string;
  provider: "compose" | "kubernetes" | "devcontainer";
  file: string | null;
  dir: string | null;
  workloads: AppWorkload[];
  networks: { key: string; name: string; external: boolean; internal: boolean }[];
  volumes: { key: string; name: string; external: boolean }[];
  endpoints: { workload: string; hostIp: string | null; hostPort: number; containerPort: number; protocol: string }[];
  edges: AppEdge[];
  status: { phase: AppPhase; longRunning: number; longRunningUp: number; inits: number; initsDone: number; detail: string | null };
  running: number;
  openedMs: number | null;
  missing: boolean;
  /** What to watch while developing (Compose `develop.watch`); no workloads when the app declares none. */
  watch: WatchSpec;
  /** The models its compose file declares (Compose `models:`), and who serves them; absent when it declares none. */
  models?: AppModelInfo[];
  /** Where a Kubernetes app lives, and its Services, claims, events and port-forwards. */
  kube?: KubeInfo;
  /** The git checkout its compose file is in. */
  git?: Checkout;
  /** The stack it runs as, when its compose file is in a linked git worktree (`src/lib/stacks.ts`). */
  stack?: Stack;
}

export interface KubeServicePort {
  name: string | null;
  port: number;
  targetPort: number | null;
  nodePort: number | null;
  protocol: string;
}

export interface KubeService {
  name: string;
  kind: string;
  clusterIp: string | null;
  ports: KubeServicePort[];
  workloads: string[];
  external: string[];
}

export interface KubeClaim {
  name: string;
  phase: string | null;
  capacity: string | null;
  storageClass: string | null;
  accessModes: string[];
}

export interface KubeEvent {
  objectKind: string;
  objectName: string;
  reason: string;
  message: string;
  count: number;
  lastSeen: string | null;
  warning: boolean;
}

export interface KubeForward {
  id: string;
  context: string;
  namespace: string;
  /** `service/web` or `pod/web-7d9f8c6b5-x2k4q`. */
  target: string;
  remotePort: number;
  localPort: number | null;
  state: "starting" | "running";
}

export interface KubeInfo {
  /** `k8s/<namespace>/<name>`. */
  id: string;
  context: string;
  namespace: string;
  /** The label that grouped its workloads, Helm's release annotation, or "namespace". */
  groupedBy: string;
  services: KubeService[];
  claims: KubeClaim[];
  events: KubeEvent[];
  forwards: KubeForward[];
}

export interface KubeContext {
  name: string;
  cluster: string | null;
  server: string | null;
  namespace: string | null;
}

export interface KubeStatus {
  kubectl: string | null;
  version: string | null;
  contexts: KubeContext[];
  current: string | null;
  /** The context the Apps page shows, once picked. */
  context: string | null;
  /** One namespace, or every namespace when null. */
  namespace: string | null;
  /** Why Kubernetes isn't set up. */
  problem: string | null;
}

export type KubeClusterState = "notInstalled" | "stopped" | "starting" | "running" | "failed";

/** One way Quayside's cluster could run here: in a WSL distro, or in containers on the active engine. */
export type KubeClusterRuntime = ({ support: "available" } | { support: "unsupported"; reason: string }) & {
  kind: "wsl" | "k3d";
  engine: EngineKind | null;
};

/** A kind the API server serves, as the cluster browser lists it. */
export interface KubeResourceKind {
  /** What kubectl takes: `deployments.apps`, or `pods`. */
  resource: string;
  kind: string;
  apiVersion: string;
  namespaced: boolean;
  shortNames: string[];
  category: string;
  canDelete: boolean;
  canUpdate: boolean;
}

export interface KubeObjectRow {
  name: string;
  namespace: string | null;
  created: string | null;
  status: string | null;
  healthy: boolean | null;
  detail: string | null;
}

export interface KubeObjectList {
  rows: KubeObjectRow[];
  warnings: string[];
}

export interface HelmRelease {
  name: string;
  namespace: string;
  revision: number;
  status: string;
  chart: string | null;
  chartVersion: string | null;
  appVersion: string | null;
  updated: string | null;
}

/** Quayside's own cluster: k3s in its own WSL distro, or in containers on Docker Engine or Podman. */
export type KubeClusterStatus = ({ support: "available" } | { support: "unsupported"; reason: string }) & {
  state: KubeClusterState;
  /** How it runs, once it's set up. */
  kind: "wsl" | "k3d" | null;
  /** The ways it could run here, for setting it up. */
  runtimes: KubeClusterRuntime[];
  /** The k3s release it runs, or would run. */
  version: string;
  versionStatus: "supported" | "endsSoon" | "endOfLife";
  /** Releases it can upgrade to, newest first. */
  upgrades: string[];
  metrics: boolean;
  /** k3d: the engine its containers run on, its agents and the ports its load balancer publishes. */
  engine: EngineKind | null;
  agents: number;
  ports: { host: number; cluster: number }[];
  location: string | null;
  /** Where setting up puts the disk when no folder is chosen. */
  defaultLocation: string;
  diskBytes: number | null;
  port: number;
  context: string;
  inKubeconfig: boolean;
  addContext: boolean;
  startWithQuayside: boolean;
  /** Start it when the Kubernetes page opens on its context and finds it stopped. */
  startOnOpen: boolean;
  kubectl: string | null;
  kubectlDownloaded: boolean;
  kubectlVersion: string;
  error: string | null;
  /** What's gone of it, when something outside Quayside removed a part of it. */
  damage: ClusterDamage | null;
};

/** A part of Quayside's cluster that something outside Quayside took away, so it can't start as it is. */
export type ClusterDamage =
  /** The network k3d made: Start makes it again, and what the cluster stores stays. */
  | { kind: "network"; network: string }
  /** Containers or volumes: Reset makes the cluster again, empty. */
  | { kind: "parts"; containers: string[]; volumes: string[] }
  /** Its WSL distro, unregistered with its disk: Set Up makes a new one. */
  | { kind: "unregistered"; distro: string };

export interface KubeApps {
  context: string;
  namespace: string | null;
  apps: AppModel[];
  /** What the account isn't allowed to list, as the API server said it. */
  warnings: string[];
}

export interface KubeTarget {
  kind: string;
  name: string;
}

export type KubeOp =
  | { action: "restart"; namespace: string; workloads: KubeTarget[] }
  | { action: "scale"; namespace: string; workload: KubeTarget; replicas: number }
  | { action: "delete"; namespace: string; objects: KubeTarget[] }
  | { action: "apply"; path: string; namespace: string | null };

export interface CanI {
  verb: string;
  resource: string;
}

export interface CanIAnswer extends CanI {
  allowed: boolean;
  reason: string | null;
}

export type WatchAction = "sync" | "rebuild" | "restart" | "sync+restart" | "sync+exec";

export interface WatchRule {
  action: WatchAction;
  /** An absolute path on this PC. */
  path: string;
  target: string | null;
  ignore: string[];
  include: string[];
  initialSync: boolean;
  exec: { command: string[]; user: string | null; workingDir: string | null } | null;
}

export interface WatchSpec {
  workloads: { name: string; context: string | null; rules: WatchRule[] }[];
  /** Rules that were left out, each with why. */
  issues: string[];
}

export type WatchEventKind = "started" | "stopped" | "synced" | "restarted" | "ran" | "rebuilding" | "rebuilt" | "cancelled" | "failed" | "waiting" | "resumed";

export interface WatchEvent {
  id: number;
  atMs: number;
  kind: WatchEventKind;
  service: string | null;
  message: string;
  detail: string | null;
  files: string[];
  moreFiles: number;
  /** The rebuild's job, and its id in the build history. */
  jobId: string | null;
  tookMs: number | null;
}

export type WatchState = "watching" | "working" | "waiting" | "stopped";

export interface WatchStatus {
  engine: EngineKind;
  app: string;
  file: string;
  state: WatchState;
  activity: string | null;
  services: string[];
  startedMs: number;
  stoppedReason: string | null;
  /** Watching resumes when the app is started from Quayside. */
  remembered: boolean;
  /** Newest first. */
  events: WatchEvent[];
}

/** What `watch://event` carries. */
export interface WatchNotice {
  engine: EngineKind;
  app: string;
  state: WatchState;
  activity: string | null;
  event: WatchEvent | null;
}

/** Progress of a rebuild a watch started, on `watch://build`. */
export interface WatchBuildNotice {
  jobId: string;
  title: string;
  engine: EngineKind;
  progress: BuildProgress;
}

export interface ProposedWatchRule {
  action: WatchAction;
  /** As written in the compose file, relative to its folder. */
  path: string;
  target: string | null;
  ignore: string[];
  why: string;
}

export interface WatchProposal {
  file: string;
  services: { name: string; rules: ProposedWatchRule[]; snippet: string; afterLine: number | null }[];
  canApply: boolean;
  blocked: string | null;
  hash: string;
}

export interface Preflight {
  findings: NetFinding[];
  checkedMs: number;
}

export type MountScope = { kind: "container"; id: string } | { kind: "app"; name: string; file: string | null };

export interface MountUser {
  containerId: string | null;
  container: string | null;
  project: string | null;
  service: string | null;
  running: boolean;
  target: string;
  readOnly: boolean;
  inScope: boolean;
}

export interface MountSource {
  key: string;
  kind: "bind" | "volume" | "anonymous" | "tmpfs";
  source: string | null;
  host: { exists: boolean; isDir: boolean; empty: boolean } | null;
  users: MountUser[];
}

export type AppAction = "up" | "down" | "stop" | "start" | "restart" | "pull" | "build";

export interface AppOp {
  action: AppAction;
  name: string;
  file?: string | null;
  removeVolumes?: boolean;
}

export interface ComposeService {
  name: string;
  image: string | null;
  build: { context: string; dockerfile: string | null; args: [string, string][]; target: string | null } | null;
  ports: { hostIp: string | null; host: number | null; container: number; protocol: string }[];
  mounts: { kind: "bind" | "volume" | "tmpfs"; source: string | null; target: string; readOnly: boolean }[];
  networks: { key: string; aliases: string[] }[];
  dependsOn: { service: string; condition: string }[];
  environment: [string, string][];
  healthcheck: { disable: boolean; test: string | null } | null;
  networkMode: string | null;
}

export interface ComposeProject {
  name: string;
  dir: string;
  file: string;
  services: ComposeService[];
  networks: { key: string; name: string; external: boolean }[];
  volumes: { key: string; name: string; external: boolean }[];
  skipped: string[];
  /** Every profile a service names, and the ones turned on. */
  profiles: string[];
  activeProfiles: string[];
  /** The compose file, then the files merged onto it. */
  files: string[];
  warnings: string[];
  source: string;
  /** Set when the file runs as a stack of its own (`src/lib/stacks.ts`). */
  stack?: Stack;
}

export type BuildStatus = "running" | "succeeded" | "failed" | "cancelled" | "interrupted";

/** A build Quayside ran, kept in its history with the settings to run it again. */
export interface BuildRecord {
  id: string;
  engine: EngineKind;
  spec: BuildSpec;
  status: BuildStatus;
  startedMs: number;
  finishedMs: number | null;
  progress: BuildProgress;
  error: string | null;
  logBytes: number;
  /** The image a successful build made, as the engine lists it. Older records don't have it. */
  imageId?: string | null;
  /** Set when the build was one target of a Bake run. */
  bake?: BakeOrigin | null;
  /** BuildKit's own record of the build (`builder/node/id`). */
  buildkitRef?: string | null;
}

/** Where a Bake target's build came from, to run it again the same way. */
export interface BakeOrigin {
  folder: string;
  files: string[];
  target: string;
  /** What the run was asked to build; none for the default group. */
  asked: string[];
  /** The run it was part of; every target of one run shares it. */
  run: string;
  dockerfileInline?: string | null;
  platforms?: string[];
  builder?: string | null;
}

export interface BuildProgress {
  steps: BuildStep[];
  exporting: boolean;
  error: string | null;
}

export interface NetworkMember {
  id: string;
  name: string;
  running: boolean;
  ip: string | null;
  mac: string | null;
  aliases: string[];
}

export interface VolumeUser {
  id: string;
  name: string;
  running: boolean;
  destination: string;
  readOnly: boolean;
}

export type VolumeOp =
  | { op: "export"; volume: string; path: string }
  | { op: "import"; volume: string; path: string }
  | { op: "clone"; volume: string; target: string };

export type ImageFileOp =
  | { op: "save"; references: string[]; path: string }
  | { op: "load"; path: string }
  | { op: "import"; path: string; reference?: string };

/** A step of the GitHub sign-in (GithubStep in registry.rs). */
export type GithubStep = { step: "code"; code: string; url: string } | { step: "approved" };

export interface Registry {
  engine: EngineKind;
  server: string;
  username: string;
  /** A typed token, Docker's own config, or the provider CLI that supplied the token. */
  source: "quayside" | "docker-config" | "gh" | "az" | "aws" | "gcloud";
}

export type RecreatePhase = "stopping" | "removing" | "starting" | "creating" | "restoring";

export interface HistoryEntry {
  createdBy: string;
  sizeBytes: number | null;
  createdAt: string | null;
  comment: string;
}

export interface FileEntry {
  name: string;
  kind: "file" | "directory" | "link" | "other";
  isDir: boolean;
  /** For folders: whether there's anything inside, known before opening one. */
  contents: "some" | "empty" | "unreadable";
  size: number;
  modified: number | null;
  mode: string;
}

/** Where a file lives: inside a container, a volume, or an image layer (by its diff_id). */
export type FileSource = { kind: "container"; id: string } | { kind: "volume"; name: string } | { kind: "layer"; diffId: string };

export interface LayerInfo {
  diffId: string;
  /** Uncompressed size for local images; the compressed download for remote ones. */
  size: number;
  blob: string | null;
  mediaType: string | null;
  /** Its files can be browsed now. */
  ready: boolean;
}

export interface LayerStep {
  instruction: string;
  created: string | null;
  /** The layer this step made, or null for config-only steps like ENV or CMD. */
  layer: number | null;
}

export interface ImageLayers {
  reference: string;
  digest: string | null;
  platform: string | null;
  platforms: string[];
  layers: LayerInfo[];
  steps: LayerStep[];
  remote: boolean;
}

export interface LayersProgress {
  phase: "exporting" | "downloading" | "reading";
  done: number;
  total: number;
  bytes: number;
  size: number | null;
  ready: string[];
}

/** `[name, parent, kind, change, size, mode, uid, gid, mtime, link, layer]`; see layers/tree.rs. */
export type LayerNode = [string, number, number, number, number, number, number, number, number, string, number];

export interface LayerTree {
  nodes: LayerNode[];
  /** False when earlier layers aren't read, so added and modified can't be told apart yet. */
  baseline: boolean;
  totals: { added: number; modified: number; removed: number; addedBytes: number; modifiedBytes: number; removedBytes: number; files: number; bytes: number };
}

/** What a media type names; see layers/oci.rs. */
export type OciKind = "index" | "manifest" | "legacy" | "config" | "layer" | "empty" | "blob";

/** A descriptor in an index or manifest. */
export interface OciEntry {
  mediaType: string;
  kind: OciKind;
  digest: string;
  size: number;
  platform: string | null;
  /** A Windows image's build, such as `10.0.20348.2655`. */
  osVersion?: string;
  artifactType: string | null;
  annotations: Record<string, string>;
  /** For a BuildKit attestation in an index: the image manifest it describes. */
  describes: string | null;
}

/** An index or manifest read straight from a registry, checked against its digest. */
export interface RegistryManifest {
  registry: string;
  repository: string;
  tag: string | null;
  digest: string;
  size: number;
  verified: boolean;
  /** The document exactly as the registry sent it. */
  text: string;
  mediaType: string;
  kind: OciKind;
  artifactType: string | null;
  manifests: OciEntry[];
  config: OciEntry | null;
  layers: OciEntry[];
  subject: OciEntry | null;
  annotations: Record<string, string>;
  layersSize: number;
}

export interface RegistryBlob {
  digest: string;
  size: number;
  verified: boolean;
  /** Null for binary blobs. */
  text: string | null;
}

export type ReferrerCategory = "signature" | "sbom" | "attestation" | "other";
export type ReferrerFound = "api" | "tagSchema" | "cosignTag" | "index";

export interface Referrer extends OciEntry {
  category: ReferrerCategory;
  created: string | null;
  found: ReferrerFound;
  tag: string | null;
}

export interface RegistryReferrers {
  /** How the registry's own list was read; null when it has neither the API nor the fallback tag. */
  source: "api" | "tagSchema" | null;
  items: Referrer[];
}

/** A tag's size and date, read from the registry when its own API doesn't say. */
export interface TagDetails {
  digest: string;
  platform: string | null;
  platformDigest: string;
  size: number | null;
  created: string | null;
  /** The config's date is the Unix epoch on purpose: a reproducible build. */
  reproducible: boolean;
  platforms: string[];
  /** The Windows builds its Windows images are for, such as `10.0.20348.2655`. */
  osVersions?: string[];
}

/** A terminal's output, its end, or (before a debug shell starts) what Quayside is doing to get it ready. */
export type TerminalEvent = { kind: "data"; data: string } | { kind: "exit"; code: number | null } | { kind: "status"; text: string };

/** One image in a comparison: its layers, every one read, and the engine a local one is on. */
export interface CompareSide {
  summary: ImageLayers;
  engine: EngineKind | null;
}

/** A value on each side of a comparison, null where that image doesn't have it. */
export interface ComparePair {
  key: string;
  a: string | null;
  b: string | null;
}

export interface CompareOs {
  id: string;
  name: string;
  version: string;
  pretty: string;
}

/** What two images are and run with; see layers/compare.rs. Every list pairs both values by key. */
export interface CompareSemantic {
  os: [CompareOs | null, CompareOs | null];
  platform: [string | null, string | null];
  /** Every layer's uncompressed size, added up. */
  bytes: [number, number];
  layers: [number, number];
  /** Whether each image's run settings are known. */
  config: [boolean, boolean];
  settings: ComparePair[];
  env: ComparePair[];
  labels: ComparePair[];
  ports: ComparePair[];
  volumes: ComparePair[];
}

export interface CompareLayerRef {
  index: number;
  diffId: string;
  size: number;
  files: number;
  instruction: string;
}

export interface CompareLayers {
  pairs: { status: "shared" | "changed" | "added" | "removed"; a: CompareLayerRef | null; b: CompareLayerRef | null }[];
  totals: { shared: number; sharedBytes: number; changed: number; added: number; removed: number; onlyBytes: [number, number] };
}

/** `[path, change, kind, sizeA, sizeB, modeA, modeB, layerA, layerB, what, linkA, linkB]`; see layers/compare.rs. */
export type CompareRow = [string, number, number, number, number, number, number, number, number, number, string, string];

export interface CompareTotals {
  added: number;
  addedBytes: number;
  removed: number;
  removedBytes: number;
  changed: number;
  changedBytes: [number, number];
  unchanged: number;
  files: [number, number];
  bytes: [number, number];
}

export type CompareEvent =
  | { kind: "summary"; semantic: CompareSemantic; layers: CompareLayers }
  | { kind: "files"; rows: CompareRow[] }
  | { kind: "done"; totals: CompareTotals };

/** A line diff of two versions of a file; `binary` when either isn't text. */
export interface TextDiff {
  binary: boolean;
  truncated: boolean;
  lines: { kind: "context" | "add" | "remove" | "gap"; old: number | null; new: number | null; text: string }[];
}

/** One layer that touched a path; see layers/history.rs. Layers count from 0, base first. */
export interface FileSighting {
  layer: number;
  change: "added" | "modified" | "unchanged" | "removed";
  /** What was written, or for a removal what was removed (KIND in lib/layers). */
  kind: number;
  size: number;
  mode: number;
  uid: number;
  gid: number;
  mtime: number;
  link: string;
  cause: "whiteout" | "folderWhiteout" | "opaque" | "replaced" | null;
  /** The whited-out or emptied folder, or the file that took a folder's place. */
  via: string | null;
}

export interface FileHistory {
  path: string;
  sightings: FileSighting[];
  /** Whether the path is in the image's final filesystem. */
  present: boolean;
}

export type ExplorerKind = "dive" | "dredge";

export interface Explorer {
  kind: ExplorerKind;
  /** Where it's installed, or null when it isn't. */
  path: string | null;
  version: string | null;
  managed: boolean;
  /** The release Quayside downloads, when it can download one for this PC. */
  pinned: string | null;
  /** Whether it can open the engine's own images (Dive always can; Dredge only on Docker Engine). */
  opensLocal: boolean;
}

/** A local image (with its ID) or a registry one (with a platform). */
export interface ExploreTarget {
  reference: string;
  imageId: string | null;
  platform: string | null;
}

/** One time a path shows up in a layer: written, or deleted. Layers count from 0, base first. */
export interface EfficiencySighting {
  layer: number;
  size: number;
  removed: boolean;
}

export interface EfficiencyFile {
  path: string;
  size: number;
  /** The layer that added it. */
  layer: number;
  /** The layer that deleted it, when a later step did. */
  removedIn: number | null;
  folder: boolean;
}

export interface EfficiencySuggestion {
  kind: "cache" | "buildTools" | "context";
  id: string;
  title: string;
  detail: string;
  bytes: number;
  files: EfficiencyFile[];
  /** Files not listed. */
  more: number;
  /** `.dockerignore` lines, for build-context findings. */
  ignore: string[];
}

/** How efficiently an image is built; see layers/efficiency.rs. `score` and `wastedBytes` are Dive's. */
export interface ImageEfficiency {
  score: number;
  wastedBytes: number;
  totalBytes: number;
  userBytes: number;
  wastedFiles: number;
  wasted: { path: string; bytes: number; sightings: EfficiencySighting[] }[];
  /** Files inside folders a later layer deleted or emptied, which Dive doesn't count. */
  hiddenBytes: number;
  hidden: { path: string; bytes: number; files: number; layers: number[]; removedIn: number; opaque: boolean }[];
  files: number;
  bytes: number;
  largestFiles: { path: string; size: number; layer: number }[];
  largestFolders: { path: string; size: number; files: number }[];
  layers: { layer: number; bytes: number; files: number; wasted: number; instruction: string }[];
  suggestions: EfficiencySuggestion[];
}

export function supportOf(engine: EngineInfo | undefined, feature: string): Capability | undefined {
  return engine?.capabilities.find((c) => c.feature === feature);
}

export type UpdateChannel = "stable" | "preview";

/** A newer signed build on the chosen channel. */
export interface UpdateInfo {
  version: string;
  currentVersion: string;
  dateMs: number | null;
  notes: string | null;
  downloaded: boolean;
}

/** How this copy of Quayside was installed, which decides what updates it. */
export type InstallKind = "installer" | "flatpak-bundle" | "flatpak" | "scoop" | "store";

export interface UpdateSource {
  kind: InstallKind;
  /** Whether Quayside downloads and installs its own updates. */
  selfUpdates: boolean;
  /** The Flatpak's ID, for `flatpak update`. */
  appId: string | null;
  /** The Flatpak's architecture as release files name it, to pick the bundle to download. */
  arch: string | null;
}

/** Quayside's MCP server, as Settings shows it. */
export type DockerEndpointState = "off" | "listening" | "taken" | "skipped" | "failed";

/**
 * Who holds a Docker pipe Quayside couldn't open, as Windows describes it (src-tauri/src/dockerapi/holder.rs).
 * `account` and `sandboxed` are the ones Docker clients shouldn't reach.
 */
export type PipeHolder =
  | { kind: "quayside" }
  | { kind: "yours"; program: string | null }
  | { kind: "system"; program: string | null }
  | { kind: "sandboxed"; program: string | null }
  | { kind: "account"; name: string | null }
  | { kind: "closed" }
  | { kind: "unknown" };

/** One pipe or socket Docker clients can use. */
export interface DockerEndpoint {
  address: string;
  /** The `DOCKER_HOST` value for it. */
  dockerHost: string;
  state: DockerEndpointState;
  reason: string | null;
  /** Who holds the default pipe while it's taken, or Quayside's own pipe's name while Quayside serves on a fallback. */
  holder?: PipeHolder | null;
  /** What Settings warns when that holder is another account or a sandboxed program. */
  warning?: string | null;
}

/** Quayside's Docker Engine API endpoint (Settings › Docker API). */
export interface DockerApiStatus {
  enabled: boolean;
  /** Serve Windows' default `docker_engine` pipe when nothing else does. */
  claimDefault: boolean;
  /** Quayside's own pipe first, then the default pipe on Windows. */
  endpoints: DockerEndpoint[];
  engine: EngineKind | null;
  /** How connections reach the engine's daemon. */
  route: string | null;
  connections: number;
  requests: number;
  context: { name: string; exists: boolean; current: boolean; configDir: string | null };
}

export type DockerTool = "cli" | "compose" | "buildx";

/** The docker CLI, Compose and Buildx Quayside can install. */
export interface DockerToolsStatus {
  tools: { tool: DockerTool; installed: boolean; pinned: string | null }[];
  dir: string;
  pluginsLinked: boolean;
  onPath: boolean;
  canEditPath: boolean;
  /** A docker CLI that isn't Quayside's, already on PATH. */
  otherDocker: string | null;
}

export interface McpStatus {
  enabled: boolean;
  listening: boolean;
  error: string | null;
  clients: { id: number; name: string; connectedMs: number }[];
  /** The program agents run with `mcp` as its argument. */
  command: string | null;
  address: string | null;
  /** read answers at once; change asks first; destroy always asks. */
  tools: { name: string; title: string; effect: "read" | "change" | "destroy" }[];
  /** Where an organization's managed settings turn the server on or off, which then can't be changed here. */
  managed?: string | null;
}

export type McpDecision = "allow" | "allowSession" | "deny";

/** How agents' actions on an engine or Kubernetes context are answered: ask first, allow changes, or refuse them. Deleting always asks. */
export type McpPolicyLevel = "ask" | "allowChanges" | "readOnly";

export type McpPolicyTarget = { kind: "engine"; engine: EngineKind } | { kind: "kube"; context: string } | { kind: "sandbox"; id: string };

/** A saved policy; engines and contexts without one ask first. */
export interface McpPolicy {
  target: McpPolicyTarget;
  level: McpPolicyLevel;
}

/** Whether an agent looks installed and whether Quayside is in its configuration. */
export interface McpAgentSetup {
  agent: "vscode" | "cli" | "claude";
  /** Its settings folder exists. Nothing is run to check. */
  installed: boolean;
  /** For VS Code: VS Code Insiders' settings folder exists too. */
  insiders: boolean;
  path: string | null;
  /** yes runs this copy of Quayside; outdated runs another path, or not `mcp --gateway` while the gateway is on; unreadable isn't valid JSON. */
  added: "no" | "yes" | "outdated" | "unreadable";
  /** The entry should run `mcp --gateway`: the MCP gateway is on. Absent before the gateway shipped. */
  gateway?: boolean;
}

/** Where Quayside's agent skill goes for an agent that reads skills from a folder, and whether it's there. */
export interface McpSkillSetup {
  agent: "vscode" | "cli";
  path: string | null;
  /** outdated is an older copy Quayside wrote; modified is one changed since, or one Quayside didn't write. */
  installed: "no" | "yes" | "outdated" | "modified";
}

/** A file edit_app_file changed for an agent or Quayside's assistant, kept so it can be undone. */
export interface McpFileEdit {
  id: string;
  atMs: number;
  client: string;
  engine: EngineKind;
  /** The app's name, or the build's image. */
  owner: string;
  /** The build's id, for a build's file. */
  build?: string;
  path: string;
  /** The path relative to the app's or build's folder. */
  shown: string;
  /** The edit created the file, so undoing it deletes the file. */
  created: boolean;
  /** sha256 of what Quayside wrote. */
  written: string;
}

export interface McpFileEditView extends McpFileEdit {
  /** The full path, for display. */
  location: string;
  /** unchanged can be undone; changed or missing can't. */
  state: "unchanged" | "changed" | "missing";
}

/** An agent's request waiting for the user's OK. */
export interface McpPrompt {
  id: number;
  client: string;
  tool: string;
  title: string;
  detail: string;
  destructive: boolean;
  engine: EngineKind;
  expiresMs: number;
  /** For a file edit, the change exactly as it will be written (secrets hidden). */
  diff?: import("./ai").DiffLine[] | null;
  /** For a change that writes several files, each one as it will be written. */
  files?: { path: string; created: boolean; diff: import("./ai").DiffLine[] }[];
  /**
   * Each setting that reaches this computer past the containers (privileged, host network, a bind
   * mount outside the project, a command run here). Such a request is asked every time.
   */
  host?: string[];
  /** For a tool of an MCP server in the gateway: the server, and the arguments it will be sent (secrets masked). */
  server?: McpPromptServer | null;
}

export interface McpPromptServer {
  /** Its toolset name. */
  name: string;
  title: string;
  publisher: string;
  arguments: string;
  /** It runs on this computer in a sandbox, rather than elsewhere. */
  local: boolean;
}

/** An agent's action in the Activity panel. */
export type McpJobEvent =
  | { phase: "started"; jobId: string; engine: EngineKind; kind: "task" | "pull"; title: string; client: string }
  | { phase: "output"; jobId: string; line: string }
  | { phase: "progress"; jobId: string; progress: PullProgress }
  | { phase: "finished"; jobId: string; engine: EngineKind; status: "succeeded" | "failed" | "cancelled"; title: string; client: string; error: EngineErrorPayload | null };

/** `plain` is only an MCP server's sandbox, on the engine's own kernel when nothing isolating passed its check. */
export type IsolationKind = "gvisor" | "kata" | "krun" | "appleVm" | "microVm" | "plain";

export interface IsolationCheck {
  ok: boolean;
  /** `uname -r` in the isolated container, and in an ordinary one. */
  kernel: string | null;
  engineKernel: string | null;
  message: string;
  atMs: number;
}

/** What gives containers their own kernel on an engine (`src-tauri/src/sandbox/isolation.rs`). */
export interface SandboxIsolation {
  engine: EngineKind;
  runtimes: { name: string | null; kind: IsolationKind; check: IsolationCheck | null }[];
  /** Why the engine offers no isolation, when it doesn't. */
  reason: string | null;
}

export type SandboxNetwork = { mode: "off" } | { mode: "allow"; hosts: string[] };

export interface SandboxShare {
  host: string;
  target: string;
  writable: boolean;
}

export interface NewSandbox {
  name: string;
  image: string;
  runtime: string | null;
  network: SandboxNetwork;
  shares: SandboxShare[];
  /** The agent preset it starts from (`src/lib/sandboxes.ts`). */
  preset?: string | null;
  /** Keys it gets from the credential store, by name. */
  keys?: string[];
  env?: { key: string; value: string }[];
  install?: string | null;
  workdir?: string | null;
  ports?: { port: number; hostPort?: number | null }[];
  limits?: SandboxLimits;
  devcontainer?: { file: string } | null;
  /** Run it in a microVM Quayside starts itself, instead of on the engine (`src/lib/microvm.ts`). */
  microvm?: { diskGb?: number | null } | null;
}

export type SandboxAgent = "vscode" | "cli" | "claude";

/** What a sandbox may use; unset is the engine's default. Swap is on top of memory, 0 for none. */
export interface SandboxLimits {
  cpus?: number;
  memoryMb?: number;
  swapMb?: number;
  pids?: number;
}

export interface SandboxSnapshot {
  id: string;
  image: string;
  note: string;
  createdMs: number;
  sizeBytes: number | null;
}

export interface Sandbox {
  id: string;
  name: string;
  engine: EngineKind;
  image: string;
  runtime: string | null;
  isolation: IsolationKind;
  network: SandboxNetwork;
  shares: SandboxShare[];
  createdMs: number;
  container: string;
  status: "running" | "stopped" | "notCreated" | "otherEngine";
  needsReview: boolean;
  /** Identifies the policy the review shows; approving sends it back. */
  fingerprint: string;
  /** What it can reach and change, in sentences. */
  reach: string[];
  agent: { agent: SandboxAgent; sinceMs: number } | null;
  preset: string | null;
  /** The command that runs its agent, from its preset. */
  command: string | null;
  keys: { name: string; saved: boolean }[];
  env: { key: string; value: string }[];
  install: string | null;
  installed: boolean;
  workdir: string | null;
  ports: { port: number; hostPort: number; open: boolean }[];
  limits: SandboxLimits;
  /** Its running container couldn't take its limits, so it gets them before it next starts. */
  limitsPending: boolean;
  devcontainer: { file: string; dockerfile?: string; context?: string; sha256?: string; features?: string[] } | null;
  snapshots: SandboxSnapshot[];
  restored: string | null;
  /** Its flight recorder is following it now. */
  recording: boolean;
  /** What this engine can't do for it, with the reason. */
  unsupported: { ports: string | null; snapshots: string | null; keys: string | null };
  /** Its microVM, for a sandbox that runs in one rather than on an engine. */
  vm: SandboxVm | null;
  /** The MCP server it runs for the gateway, by the gateway's id; the gateway starts and stops it. */
  server?: string | null;
}

/** A microVM sandbox's machine (`src-tauri/src/sandbox/microvm`). */
export interface SandboxVm {
  processors: number;
  memoryMb: number;
  diskGb: number;
  /** What its disk file takes on this computer. */
  diskBytes: number | null;
  /** How long its last boot took, to its guest agent answering. */
  bootMs: number | null;
  startedMs: number | null;
  kernel: string;
  userland: string;
  runtime: string;
}

export interface SandboxStarted {
  sandbox: Sandbox;
  /** Why its install command didn't finish, when it ran and didn't. */
  installError: string | null;
}