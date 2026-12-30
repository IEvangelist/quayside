/**
 * Every backend command the UI can invoke, answered from the fixtures. Streaming commands push
 * messages over their Channel on a timer and stay pending until they finish or `job_cancel` stops them.
 * `src/test/demo.test.ts` checks that each command in src/lib/api.ts has an entry here.
 */
import type {
  ActiveEngine,
  AppModel,
  AppNote,
  AppOp,
  BuildProgress,
  BuildSpec,
  CompareEvent,
  ComposeProject,
  DataDisk,
  DataPlace,
  DockerApiStatus,
  EngineErrorPayload,
  EngineInfo,
  EngineKind,
  FileSource,
  ImageLayers,
  LayersProgress,
  LogLine,
  McpPolicy,
  McpFileEditView,
  MountScope,
  ObjectType,
  PullProgress,
  RecreatePhase,
  TerminalEvent,
} from "../../src/lib/api";
import type { NetScope, TraceReport, TraceRequest } from "../../src/lib/netdiag";
import type { LinkDraft, LinkStatus, LinkView } from "../../src/lib/cloudnet";
import type { AssistEvent, VoiceEvent } from "../../src/lib/ai";
import type { DashboardStatus, OtelSettings, OtelStatus } from "../../src/lib/diagnostics";
import { containerFs, fileBytes, listDir, volumeFs } from "./fs";
import { compareFile, compareImages, findImage, imageHistory, imageInspect, imageLayers, imageList, layerEfficiency, layerFile, layerTree, remoteLayers, setPin } from "./images";
import { logSource } from "./logs";
import { feedLogView } from "./features/w2-log-queries";
import { registryBlob, registryManifest, registryReferrers, registryTagDetails } from "./registry";
import {
  APP_VERSION,
  aspireInfo,
  buildDockerfile,
  buildLog,
  builds,
  calls,
  diskUsage,
  engineResources,
  ghcr,
  healthChecks,
  hubTags,
  netOverview,
  preflight,
  registries,
  registryCatalog,
  repositoryInfo,
  scanReport,
  dockerfileAt,
  scanReports,
  scanners,
  search,
  traceSteps,
  updateInfo,
  watchProposal,
  watchStatus,
} from "./more";
import { openTerminal, terminals } from "./terminal";
import { kubeApps, kubeCanI, kubeDescribe, kubeForwardStart, kubeForwardStop, kubeKinds, kubeLogLines, kubeNamespaces, kubeObjects, kubeObjectYaml, kubeRunning, kubeSelect, kubeStatus } from "./kube";
import { catalog as extensionCatalog, frame as extensionFrame, icons as extensionIcons, installed as demoExtensions, listing as extensionListing, prepared as preparedExtension } from "./extensions";
import { comparePackages, listPackages, packageReport, sbomTool } from "./packages";
import { explorerScreen, explorers, layerFileHistory } from "./explore";
import { demoInsights } from "./insights";
import { withPipeHolders } from "./features/sec-dockerapi-pipe";
import { demoBaseAdvice, demoCheck, demoFixApply, demoFixPreview, demoReadiness, DEMO_DOCKERFILE_PATH } from "./craft";
import { hex } from "./util";
import { sandboxHandlers } from "./sandboxes";
import {
  BLOG_FILE,
  blogApp,
  blogProject,
  containerInspect,
  containerList,
  containerStats,
  createVolume,
  defOf,
  engines,
  mountsFor,
  networkInspect,
  networkMembers,
  networks,
  scenario,
  onMac,
  onLinux,
  setState,
  shopApp,
  shopProject,
  volumeInspect,
  volumeSize,
  volumeUsers,
  volumes,
} from "./world";
import { internals, job, jobs, saveAnswers, sender, timeline, type Args, type FeatureApp, type Handler } from "./plumbing";
import { BUILT_IN_SCENARIOS, demoEngine, pace } from "./params";
import { dashboardPortability } from "./features/w2-portability";

/** Apps the feature fixtures add (their `apps`), filled in with the rest of their exports below. */
const featureApps: FeatureApp[] = [];
export type { Args, Handler };

let generation = 1;
let installedExtensions = demoExtensions;
const stagedExtensions = new Map<string, (typeof demoExtensions)[number]>();
let activeKind: EngineKind | null =
  scenario === "welcome"
    ? null
    : (demoEngine ??
      (scenario === "blocked" ||
      scenario === "sandboxes" ||
      scenario === "long" ||
      scenario === "w1-debug-shell-toolbox" ||
      scenario === "w1-debug-shell-readonly" ||
      scenario.startsWith("w2-kube-everywhere-") ||
      (scenario.startsWith("w2-builds-bake") && scenario !== "w2-builds-bake-wslc") ||
      (scenario.startsWith("w2-resource-saver") && !onMac) ||
      (scenario.startsWith("w3-sandboxes-v2") && scenario !== "w3-sandboxes-v2-apple")
        ? "docker"
        : onMac
          ? "apple"
          : onLinux
            ? "docker"
            : "wslc"));

const GB = 1024 ** 3;
// Off Windows, as the real app reports there: each engine keeps its own data, which Quayside moves on Windows only.
const hostKept = (engine: EngineKind, name: string): DataPlace => ({ engine, label: name, detail: "Kept by its host", path: null, sizeBytes: null, support: "unsupported", reason: `Quayside moves engine data on Windows only for now. Move ${name}'s storage with its own settings.`, custom: false });
const quaysidePlace = (path: string): DataPlace => ({ engine: null, label: "Quayside", detail: "Build history, scanners, the AI runtime, downloads, the image layer cache and SBOMs", path, sizeBytes: 2.4 * GB, support: "available", custom: false });
const dataPlaces: DataPlace[] = onLinux
  ? [quaysidePlace("/home/you/.quayside"), hostKept("docker", "Docker Engine"), hostKept("podman", "Podman")]
  : onMac
  ? [
      quaysidePlace("/Users/you/.quayside"),
      hostKept("apple", "Apple Containers"),
      hostKept("docker", "Docker Engine"),
      hostKept("podman", "Podman"),
    ]
  : [
  { engine: null, label: "Quayside", detail: "Build history, scanners, the AI runtime, downloads, the image layer cache and SBOMs", path: "C:\\Users\\you\\.quayside", sizeBytes: 2.4 * GB, support: "available", custom: false },
  { engine: "wslc", label: "WSL Containers", detail: "Session disks with its images, containers and volumes", path: "C:\\Users\\you\\AppData\\Local\\wslc\\sessions", sizeBytes: 18.6 * GB, support: "available", custom: false },
  { engine: "docker", label: "Docker Engine", detail: "WSL distro Ubuntu-24.04", path: "C:\\Users\\you\\AppData\\Local\\wsl\\{ba83c1}", sizeBytes: 9.1 * GB, support: "available", custom: false },
  { engine: "podman", label: "Podman", detail: "Machine podman-machine-default", path: "C:\\Users\\you\\.local\\share\\containers\\podman\\machine\\wsl\\wsldist\\podman-machine-default", sizeBytes: 4.3 * GB, support: "available", custom: false },
];
// Docker Engine's data on its own disk, near its limit; the cluster's still on its system disk.
const dataDisks: DataDisk[] =
  onLinux || onMac
    ? []
    : [
        { owner: "docker", label: "Docker Engine", distro: "Ubuntu-24.04", separate: true, path: "C:\\Users\\you\\AppData\\Local\\wsl\\{ba83c1}\\quayside-data.vhdx", fileBytes: 29.4 * GB, usedBytes: 28.7 * GB, freeBytes: 3.3 * GB, limitBytes: 32 * GB, running: true, support: "available" },
        { owner: "kubernetes", label: "Kubernetes", distro: "quayside-k3s", separate: false, path: null, fileBytes: null, usedBytes: 1.2 * GB, freeBytes: 950 * GB, limitBytes: 1007 * GB, running: true, support: "available" },
      ];

function emit(event: string, payload: unknown) {
  void internals().invoke("plugin:event|emit", { event, payload });
}

function changed(objectType: string, action: string, id: string, name: string | null) {
  if (!activeKind) return;
  emit("engine://event", { engine: activeKind, generation, objectType, action, id, name, time: Math.floor(Date.now() / 1000) });
}

const lines = (send: (line: string) => void, text: string[]) => text.map((l) => () => send(l));

// ───────────── Streams ─────────────

function pullLike(args: Args) {
  const send = sender<PullProgress>(args.onProgress);
  const image = findImage(args.reference);
  const sizes = (image?.layers.map((l) => Math.round(l.size * 0.4)) ?? [3_640_000, 1_850_000, 628, 955, 404, 1_210, 1_402, 15_230_000]).slice(0, 8);
  const ids = sizes.map((_, i) => hex(`${args.reference}:${i}`, 12));
  let tick = 0;
  const total = 22;
  return job<void>(args.jobId, (resolve) => {
    const timer = window.setInterval(() => {
      tick++;
      send({
        layers: ids.map((id, i) => {
          const start = i * 1.2;
          const p = Math.max(0, Math.min(1, (tick - start) / (8 + (sizes[i] / 4_000_000) * 3)));
          const phase = tick < start ? "queued" : p < 1 ? "downloading" : tick < start + 14 ? "extracting" : "done";
          return { id, phase, currentBytes: phase === "downloading" ? Math.round(sizes[i] * p) : phase === "queued" ? null : sizes[i], totalBytes: sizes[i] };
        }),
        message: tick >= total ? `Digest: sha256:${hex(`digest:${args.reference}`)}` : null,
      });
      if (tick >= total + 2) resolve();
    }, 380);
    return () => window.clearInterval(timer);
  });
}

function followLogs(args: Args) {
  const out = sender<LogLine[]>(args.onLines);
  // Through the Logs tab's view, numbered and marked as the backend's are (features/w2-log-queries.ts).
  const send = (batch: LogLine[]) => out(feedLogView(args.view, batch));
  const source = logSource(args.id);
  return job<void>(args.jobId, (resolve) => {
    const timers: number[] = [];
    if (!source) {
      // A container with no scripted output, such as a copy made with Duplicate, stays attached while it runs.
      if (containerList().some((c) => (c.id === args.id || c.name === args.id) && c.state === "running")) return () => undefined;
      timers.push(window.setTimeout(resolve, 100));
      return () => timers.forEach((t) => window.clearTimeout(t));
    }
    timers.push(
      window.setTimeout(() => {
        const history = source.history(Number(args.tail ?? 1000));
        if (history.length) send(history);
        if (!source.live || defOf(args.id)?.state !== "running") return void timers.push(window.setTimeout(resolve, 50));
        const loop = () => {
          send(source.live!());
          timers.push(window.setTimeout(loop, source.every * (0.5 + Math.random())));
        };
        timers.push(window.setTimeout(loop, source.every));
      }, 60),
    );
    return () => timers.forEach((t) => window.clearTimeout(t));
  });
}

/** Saved app notes by `engine/app` (or a Kubernetes app's id), newest first. */
const appNotes = new Map<string, AppNote[]>([
  ["wslc/shop", [{ id: "n2", text: "api needs the VPN for the payments sandbox.", agent: "Visual Studio Code", createdMs: Date.now() - 3 * 86_400_000 }, { id: "n1", text: "db takes about 40 s to start on this PC; wait for it before blaming api.", createdMs: Date.now() - 9 * 86_400_000 }]],
]);
const notesOf = (args: Args) => {
  const key = String(args.app).startsWith("k8s/") ? String(args.app) : `${args.engine}/${args.app}`;
  if (!appNotes.has(key)) appNotes.set(key, []);
  return appNotes.get(key)!;
};

function buildProgress(args: Args) {
  const send = sender<BuildProgress>(args.onProgress);
  const spec = args.spec as BuildSpec;
  const record = builds.find((b) => b.spec.tags[0] === spec.tags[0]) ?? builds[0];
  const all = record.progress.steps;
  let shown = 0;
  return timeline(
    args.jobId,
    700,
    all.map(() => () => {
      shown++;
      send({ steps: all.slice(0, shown).map((s, i) => (i === shown - 1 ? { ...s, status: "running" as const, finishedMs: null } : s)), exporting: false, error: null });
    }),
    () => {
      send({ steps: all, exporting: true, error: null });
    },
  );
}

// ───────────── Handlers ─────────────

const noop = () => null;

let mcpEnabled = true;
let mcpPolicies: McpPolicy[] = [{ target: { kind: "sandbox", id: "1a2b3c4d" }, level: "allowChanges" }];
const mcpAgentsAdded = new Set<string>();
let mcpSkillAdded = false;
let mcpFileEdits: McpFileEditView[] = [
  {
    id: "demo-2",
    atMs: Date.now() - 6 * 60_000,
    client: "Visual Studio Code",
    engine: "wslc",
    owner: "storefront",
    path: "C:\\src\\storefront\\compose.yaml",
    shown: "compose.yaml",
    created: false,
    written: "0".repeat(64),
    location: "C:\\src\\storefront\\compose.yaml",
    state: "unchanged",
  },
  {
    id: "demo-1",
    atMs: Date.now() - 52 * 60_000,
    client: "Quayside AI",
    engine: "wslc",
    owner: "storefront",
    path: "C:\\src\\storefront\\api\\.dockerignore",
    shown: "api/.dockerignore",
    created: true,
    written: "1".repeat(64),
    location: "C:\\src\\storefront\\api\\.dockerignore",
    state: "changed",
  },
];

// Settings > Docker API: on, serving both pipes, with the docker CLI not yet installed.
let dockerApi = { enabled: true, claimDefault: true, contextExists: false, contextCurrent: false };

/** The OpenTelemetry exporter, sending to the Aspire dashboard Quayside runs. */
let otel: OtelStatus = {
  settings: {
    enabled: true,
    endpoint: "http://127.0.0.1:18890",
    traces: true,
    metrics: true,
    logs: true,
    sources: ["command", "stream", "http", "dockerApi", "mcp", "ipc", "ui"],
    details: true,
    viewer: "",
    dashboard: true,
  },
  active: true,
  canOpen: true,
  endpoint: "http://127.0.0.1:18890",
  fromEnvironment: false,
  hasHeaders: true,
  credentialStore: true,
  spans: 1_284,
  logs: 3,
  metricExports: 42,
  dropped: 0,
  failures: 0,
  lastError: null,
  lastSuccess: Date.now() - 1_500,
  history: [],
};
let dashboard: DashboardStatus = { state: "running", image: "mcr.microsoft.com/aspire/nightly/dashboard:latest", url: "http://localhost:18888" };

/** Half an hour of exporting: steady traffic, a burst while an app started, and two minutes the collector was away. */
function otelHistory() {
  const now = Date.now() - (Date.now() % 60_000);
  return Array.from({ length: 30 }, (_, i) => {
    const at = now - (29 - i) * 60_000;
    const away = i === 11 || i === 12;
    const sent = away ? 0 : i === 13 ? 212 : Math.round(24 + 18 * Math.sin(i / 3) + (i > 20 && i < 25 ? 70 : 0));
    return { at, sent, dropped: 0, failures: away ? 3 : 0 };
  });
}

function otelStatus(): OtelStatus {
  const active = otel.settings.enabled;
  return {
    ...otel,
    active,
    canOpen: otel.settings.dashboard || otel.settings.viewer !== "",
    endpoint: otel.settings.endpoint,
    lastSuccess: active ? Date.now() - 1_500 : otel.lastSuccess,
    history: active ? otelHistory() : [],
  };
}
let dockerTools = { installed: false, onPath: false };

/** One Azure link, connected, so the Deploy page shows a cloud network with its routed containers. */
const stoppedLink: LinkStatus = { state: "stopped", message: null, gatewayIp: null, handshakeSecsAgo: null, rxBytes: null, txBytes: null };
let cloudLinks: LinkView[] = [
  {
    id: "link18f0a1",
    name: "Azure dev",
    engine: "wslc",
    network: "shop_backend",
    provider: "azure",
    protocol: "ipsec",
    endpoint: "20.31.144.10",
    remoteCidrs: ["10.40.0.0/16"],
    dnsServers: ["10.40.0.4"],
    dnsDomains: ["privatelink.database.windows.net"],
    localId: "203.0.113.7",
    createdMs: Date.now() - 2 * 86_400_000,
    hasPresharedKey: false,
    status: { state: "connected", message: null, gatewayIp: "172.21.0.9", handshakeSecsAgo: null, rxBytes: 1_482_752, txBytes: 402_116 },
    members: [
      { name: "shop-api-1", routed: true, dns: true, note: null },
      { name: "shop-db-1", routed: true, dns: false, note: "It has no shell Quayside can use, so its DNS still goes to the engine. Recreate it with 172.21.0.9 as its DNS server to resolve private names." },
    ],
  },
];

function dockerApiStatus() {
  const endpoint = (address: string, state: string, reason: string | null) => ({ address, dockerHost: `npipe://${address.replace(/\\/g, "/")}`, state, reason });
  return withPipeHolders({
    enabled: dockerApi.enabled,
    claimDefault: dockerApi.claimDefault,
    endpoints: dockerApi.enabled
      ? [
          endpoint("\\\\.\\pipe\\quayside-docker", "listening", null),
          dockerApi.claimDefault ? endpoint("\\\\.\\pipe\\docker_engine", "listening", null) : endpoint("\\\\.\\pipe\\docker_engine", "skipped", "Turned off in Settings."),
        ]
      : [],
    engine: dockerApi.enabled ? "wslc" : null,
    route: dockerApi.enabled ? "wslc.exe system session run docker system dial-stdio" : null,
    connections: dockerApi.enabled ? 2 : 0,
    requests: 318,
    context: { name: "quayside", exists: dockerApi.contextExists, current: dockerApi.contextCurrent, configDir: "C:\\Users\\dev\\.docker" },
  } as DockerApiStatus);
}

function dockerToolsStatus() {
  const tool = (name: string, pinned: string) => ({ tool: name, installed: dockerTools.installed, pinned });
  return {
    tools: [tool("cli", "29.10.2"), tool("compose", "5.8.1"), tool("buildx", "0.39.1")],
    dir: "C:\\Users\\dev\\.quayside\\tools\\docker",
    pluginsLinked: dockerTools.installed,
    onPath: dockerTools.onPath,
    canEditPath: true,
    otherDocker: null,
  };
}

// AI assists (Settings > AI): GitHub Copilot, signed in, with the runtime installed.
let aiSettings = {
  version: 1,
  provider: "copilot",
  // ?scenario=ai-preview turns on "Show each request before sending", for the docs screenshot.
  preview: scenario === "ai-preview",
  copilotModel: "",
  githubAuth: "automatic",
  endpoint: "",
  endpointModel: "",
  wireApi: "responses",
  localPreset: "ollama",
  localEndpoint: "",
  localModel: "",
  dictation: "auto",
  backgroundDiagnosis: false,
};

let voiceModelInstalled = true;
const VOICE_DOWNLOAD = 507_698_921;
const voiceStatus = () => ({
  system: { kind: null, available: false, note: null },
  model: {
    installed: voiceModelInstalled,
    supported: true,
    name: "Nemotron 3.5 ASR",
    runtime: "sherpa-onnx 2.0.4",
    downloadBytes: VOICE_DOWNLOAD,
    diskBytes: voiceModelInstalled ? 682_143_744 : null,
    folder: voiceModelInstalled ? "C:\\Users\\you\\.quayside\\ai\\voice\\sherpa-onnx-nemotron-3.5-asr-streaming-0.6b-560ms-int8-2026-06-11-2.0.4" : null,
  },
});

/** AI setup's ready line, worded as the backend's plan words it: "Ollama on this PC · qwen3:8b". */
function aiReady(): string | null {
  if (aiSettings.provider === "off") return null;
  if (aiSettings.provider !== "local") return "GitHub Copilot · Auto";
  const model = aiSettings.localModel.trim();
  if (!model) return null;
  const product = aiSettings.localPreset === "ollama" ? "Ollama" : aiSettings.localPreset === "foundryLocal" ? "Foundry Local" : null;
  if (product) return `${product} on this PC · ${model}`;
  let host = "";
  try {
    host = new URL(aiSettings.localEndpoint).host;
  } catch {
    // An address that isn't a URL leaves the line without one, as the backend's does.
  }
  return `${host} · ${model}`;
}

function aiView() {
  return {
    settings: aiSettings,
    hasProviderKey: false,
    hasGithubToken: false,
    credentialStore: true,
    runtime: { installed: true, version: "0.9.2", sdkVersion: "0.9.2", source: "quayside", downloadBytes: null, supported: true },
    ready: aiReady(),
  };
}

type AssistInput = {
  assist: string;
  engine?: string;
  id?: string;
  build?: string;
  question?: string;
  context?: { page: string; route: string; subject: { kind: string; id: string; name: string } | null };
  trouble?: string;
  name?: string;
  image?: string;
  vulnerability?: { id: string; severity?: string; package: string; installed: string; fixed: string | null; title?: string | null };
};

/** The answer each prepared request will stream, keyed by its id. */
const assistAnswers = new Map<string, string>();
/** What a feature's assist adds to its final answer (Refine with AI's changes), keyed by request id. */
const assistResults = new Map<string, Record<string, unknown>>();

/**
 * An assist a feature file answers (its `assists` export, by assist kind): the request as previewed,
 * the steps and text it streams, and what the final answer adds. Null leaves it to the defaults.
 */
type FeatureAssist = (input: never) => { name: string; system: string; prompt: string; steps: DemoStep[]; text: string; answer?: Record<string, unknown> } | null;

/** About what a real answer of this length reports: the facts and tool results in, the answer out. */
const demoUsage = (text: string, calls: number) => ({ inputTokens: 1800 * calls, outputTokens: Math.round(text.length / 4), credits: null });

/** Written answers for the findings the demo's scans report; anything else gets a plain template. */
const vulnAnswers: Record<string, string> = {
  "CVE-2025-22871":
    "**CVE-2025-22871 is a request smuggling bug in Go's `net/http` server, and postgres:17-alpine only carries it inside `gosu`.**\n\n`net/http` accepted a bare line feed in chunked request bodies, which can let a crafted request slip a second one past a proxy. The postgres image includes Go's standard library because `gosu`, the small tool it uses to drop root at startup, is written in Go. `gosu` never runs an HTTP server, so nothing in this container reaches the vulnerable code.\n\n**What to do:** nothing urgent. The fix is in Go 1.24.2 and 1.23.8; pull `postgres:17-alpine` again once the image is rebuilt with it, then scan again.",
  "CVE-2025-7783":
    "**CVE-2025-7783 lets an attacker predict multipart boundaries in form-data 4.0.0.**\n\n`form-data` picks its boundary with `Math.random()`. If an attacker can see a few values from the same process, they can guess the next boundary and inject extra fields into a request the api sends to another service.\n\n**shop-api:latest is exposed** because it posts uploads to the payments service with `axios`, which uses `form-data`.\n\n**To fix it**, update the dependency and rebuild the image:\n\n```bash\nnpm install form-data@4.0.4\n```\n\nThen scan `shop-api` again; the finding should be gone.",
};

const containerAnswer =
  "**shop-worker-1 stopped because Postgres refused its connection.**\n\nThe worker started 4 seconds before `db` finished its first-run setup, tried `db:5432` once, got `connection refused` and exited with code 1. Its restart policy is `no`, so it stayed down.\n\n**To fix it**, make the worker wait for the database in `compose.yaml`:\n\n```yaml\nworker:\n  depends_on:\n    db:\n      condition: service_healthy\n```\n\n`db` already has a health check (`pg_isready`), so this is the only change needed.";

/** A demo step the assistant takes before answering: its tool, plain words while running and once done, and what it read. */
type DemoStep = { tool: string; doing: string; done: string; evidence: string };

/** Steps to show for each prepared request, by id. */
const assistSteps = new Map<string, DemoStep[]>();

const goals: Record<string, { name: string; steps: DemoStep[]; text: string; prompt: string }> = {
  dockerfile: {
    name: "Optimize Dockerfile",
    steps: [
      { tool: "read_app_file", doing: "Reading Dockerfile", done: "Read Dockerfile", evidence: "Dockerfile (Dockerfile, 18 lines):\nFROM node:22-alpine AS build\nWORKDIR /src\nCOPY package.json package-lock.json ./\nRUN npm ci\n…" },
      { tool: "get_image_history", doing: "Reading the layers of shop-api:latest", done: "Read the layers of shop-api:latest", evidence: "96 MB · RUN npm ci --omit=dev …\n41 MB · FROM node:22-alpine\n12 MB · COPY --from=build /src/dist ./dist" },
      { tool: "image_efficiency", doing: "Checking how efficiently shop-api:latest is built", done: "Checked how efficiently shop-api:latest is built", evidence: "Efficiency 99.9% (as Dive scores it), 61 KB wasted\nSuggestion: apk package cache left in the image (2.9 MB): /var/cache/apk/APKINDEX.6473a856.tar.gz, layer 2" },
    ],
    text: "**shop-api:latest is already a lean multi-stage build (162 MB); what's left is mostly production dependencies and rebuild time.**\n\n1. **Cache npm's downloads between builds:** `RUN --mount=type=cache,target=/root/.npm npm ci` in both stages. Expected: dependency steps drop from about 40 s to under 10 s when the lockfile changes.\n2. **Pin the base image** to `node:22.12-alpine` so a rebuild can't change Node underneath you.\n3. **Grow `.dockerignore`** (it only lists `node_modules`): add `.git`, `dist`, `coverage` and `.env*`, so the build context stops sending 40 MB to the engine.\n4. **Prune dev-only packages** that `npm ci --omit=dev` still installs because they're listed as dependencies: `typescript` and `@types/*`. Expected: about 30 MB smaller.\n\nIn Quayside I'd propose each file as a diff for you to approve, rebuild with the same settings, and report the size before and after.",
    prompt: "An image Quayside built, to make smaller and faster to rebuild.\nImage: shop-api:latest\nImage size: 162 MB\nLargest layers:\n96 MB · RUN npm ci --omit=dev …\n41 MB · FROM node:22-alpine",
  },  harden: {
    name: "Harden This App",
    steps: [
      { tool: "read_app_file", doing: "Reading compose.yaml", done: "Read compose.yaml", evidence: "compose.yaml (compose file, 34 lines, 2 values hidden as [redacted])" },
      { tool: "get_container_stats", doing: "Measuring CPU and memory of shop", done: "Measured CPU and memory of shop", evidence: "api 210 MB · web 48 MB · db 96 MB · worker 120 MB" },
    ],
    text: "**shop runs, but a crash or a slow start in one service takes the others down with it.** In order of impact:\n\n1. **`worker` and `api` start before `db` is ready.** Add `depends_on: db: condition: service_healthy`; `db` already has a `pg_isready` health check.\n2. **Nothing restarts on its own.** Add `restart: unless-stopped` to `api`, `web` and `worker`.\n3. **`api` has no health check.** Add one on `/health`, which it already serves.\n4. **No memory limits.** From what they use now: `api` 512 MB, `worker` 256 MB, `web` 128 MB.\n5. **`DATABASE_URL` is a plain environment value.** Move it to an `env_file`.\n\nIn Quayside I'd make these as one diff to `compose.yaml`, run the checks again, and offer Apply Changes.",
    prompt: "A Compose app to make sturdier.\nApp: shop\nContainers:\napi (main): running · shop-api:latest\nweb (main): running · nginx:1.29\ndb (main): running, healthy · postgres:17-alpine\nworker (main): exited 1",
  },
  kubeApp: {
    name: "Diagnose",
    steps: [
      { tool: "get_app", doing: "Reading k8s/payments/payments", done: "Read k8s/payments/payments", evidence: "worker (main): restarting, OOMKilled, restarted 6 times · python:3.12-slim\nworker-6c8d9e7f5-m4n5b: Running, 0 of 1 ready, 6 restarts, CrashLoopBackOff" },
      { tool: "get_logs", doing: "Reading logs from payments", done: "Read the last lines of worker in worker-6c8d9e7f5-m4n5b", evidence: "Loading the fraud model (1.2 GB)…\nMemoryError" },
    ],
    text: "**worker is crash-looping because it runs out of memory loading its model.** Each start loads a 1.2 GB fraud model, the kernel kills it at its 64 Mi limit (`OOMKilled`, exit 137), and Kubernetes has restarted it 6 times.\n\n**Likely fix:** raise the container's memory limit in its Deployment to fit the model, then roll it out:\n\n```yaml\nresources:\n  requests: { memory: 1536Mi }\n  limits: { memory: 2Gi }\n```\n\n```bash\nkubectl --context kind-quayside -n payments apply -f worker.yaml\n```\n\nIn Quayside I'd then restart the worker and check its pod stays ready.",
    prompt: "A Kubernetes app that isn't fully running.\nApp: payments\nApp id (for the tools): k8s/payments/payments\nkubectl context: kind-quayside\nNamespace: payments\nStatus: unhealthy\nQuayside's summary: worker ran out of memory (OOMKilled) and restarted 6 times.",
  },
  space: {
    name: "Free Up Space",
    steps: [{ tool: "get_disk_usage", doing: "Measuring disk use", done: "Measured disk use and what uses it", evidence: "Images: 14 (6 in use), 7.2 GB, 3.1 GB reclaimable\nBuild cache: 2.4 GB\nVolumes: 5 (3 in use)" }],
    text: "**You can free about 5.6 GB without touching anything that runs.**\n\n| What | Size | Why it's safe |\n|---|---|---|\n| Build cache | 2.4 GB | Only makes the next builds faster |\n| 4 unnamed images | 1.9 GB | Older builds of shop-api; nothing uses them |\n| `python:3.11` | 1.0 GB | No container or compose file uses it |\n| `old-worker` (stopped 3 weeks) | 210 MB | Replaced by shop's worker |\n| Volume `shop_cache` | 90 MB | No container mounts it |\n\nOffer: Remove these five one at a time, then measure again.",
    prompt: "Disk use on this engine, to find what's safe to delete.\nBy kind:\nImages: 14 (6 in use), 7.2 GB, 3.1 GB reclaimable\nBuild cache: 2.4 GB",
  },
  performance: {
    name: "Why Is It Slow?",
    steps: [
      { tool: "get_container_stats", doing: "Measuring CPU and memory of shop-api-1", done: "Measured CPU and memory of shop-api-1", evidence: "CPU 98% · memory 498 MB of 512 MB (97%) · 31 processes" },
      { tool: "get_logs", doing: "Reading logs from shop-api-1", done: "Read the last 100 lines of logs from shop-api-1", evidence: "<--- Last few GCs --->\nMark-Compact 492.1 (510.3) -> 489.7 (510.3) MB, 812 ms" },
    ],
    text: "**shop-api-1 is slow because it's out of memory: it uses 498 MB of its 512 MB limit, and Node spends most of its time collecting garbage** (812 ms pauses in its logs), which is also why CPU sits near 100%.\n\n**Recommended:** raise its limit to 1 GB in `compose.yaml` (`mem_limit: 1g`) and set `NODE_OPTIONS=--max-old-space-size=768` so Node uses it.\n\nOffer: Raise shop-api's memory limit to 1 GB and restart it.",
    prompt: "A container that seems slow, or uses more than it should.\nContainer: shop-api-1\nMemory limit: 512 MB\nCPU now: 98%\nMemory now: 498 MB of 512 MB (97%)",
  },
};

function askAnswer(question: string): { text: string; steps: DemoStep[] } {
  const q = question.toLowerCase();
  if (/space|gb|disk|delete|clean/.test(q)) return { text: goals.space.text, steps: goals.space.steps };
  if (/slow|memory|cpu/.test(q)) return { text: goals.performance.text, steps: goals.performance.steps };
  if (/reach|connect|network/.test(q))
    return {
      text: "**web can't reach db because they're on different networks:** web is only on `blog_default` and db is only on `shop_default`.\n\n**To fix it**, add `shop_default` to web's networks in its compose file, or connect it now with `docker network connect shop_default blog-web-1`. In Quayside I'd trace the request first to confirm, then propose the change.",
      steps: [{ tool: "get_network_findings", doing: "Checking the network", done: "Checked the network", evidence: "web and db share no network" }],
    };
  return {
    text: "**Two things need attention right now.** `shop-worker-1` exited with code 1 because Postgres wasn't ready when it started, and `shop-api` has a critical vulnerability fixed in `form-data` 4.0.4.\n\nI'd start with the worker: making it wait for `db` to be healthy fixes it for good.",
    steps: [{ tool: "list_containers", doing: "Listing containers", done: "Listed containers", evidence: "shop-worker-1 exited (1) · shop-api-1 running · shop-db-1 running (healthy)" }],
  };
}

let prepared = 0;

function assistPreview(input: AssistInput) {
  const id = `assist-${++prepared}`;
  const made = featureAssists[input.assist]?.(input as never);
  if (made) {
    assistAnswers.set(id, made.text);
    assistSteps.set(id, made.steps);
    if (made.answer) assistResults.set(id, made.answer);
    return { id, assist: input.assist, name: made.name, provider: "GitHub Copilot", model: "Auto", system: made.system, prompt: made.prompt, redactions: 0, confirm: aiSettings.preview };
  }
  const goal = goals[input.assist];
  if (goal || input.assist === "ask") {
    const asked = input.assist === "ask" ? askAnswer(input.question ?? "") : null;
    assistAnswers.set(id, asked?.text ?? goal.text);
    assistSteps.set(id, asked?.steps ?? goal.steps);
    const where = input.context?.subject ? `${input.context.page} ${input.context.subject.name}` : input.context?.page;
    return {
      id,
      assist: input.assist,
      name: goal?.name ?? "Ask Quayside",
      provider: "GitHub Copilot",
      model: "Auto",
      system: "You're the assistant inside Quayside. Investigate with Quayside's tools, propose concrete changes, make them only through tools the user approves, and check that they worked.",
      prompt: goal?.prompt ?? `A question asked in Quayside's Ask panel.\nAsked on the page: ${where ?? "Quayside"}\nThe question: ${input.question ?? ""}`,
      redactions: 0,
      confirm: aiSettings.preview,
    };
  }  const v = input.vulnerability;
  if (input.assist === "vulnerability" && v) {
    const image = input.image ?? "shop-api:latest";
    assistAnswers.set(
      id,
      vulnAnswers[v.id] ??
        `**${v.id} affects ${v.package} ${v.installed} in ${image}.**\n\n${v.title ?? "The scanner reports a known vulnerability in this package."}\n\n**To fix it**, ${v.fixed ? `move ${v.package} to ${v.fixed} or later and rebuild the image` : "watch for a fixed version; none is published yet"}, then scan ${image} again.`,
    );
    return {
      id,
      assist: "vulnerability",
      name: "Explain",
      provider: "GitHub Copilot",
      model: "Auto",
      system: "You explain container vulnerabilities to a developer using Quayside on Windows. Use only the facts given. Say how exposed this image really is, then what to do.",
      prompt: `Explain ${v.id} in ${image}.\n\nFacts:\n- severity: ${v.severity ?? "critical"}\n- package: ${v.package} ${v.installed}\n- fixed in: ${v.fixed ?? "no fix yet"}\n- found by: Trivy 0.67.2, scanned 2 hours ago\n- image: ${image}, used by 1 running container\n- registry credentials: [redacted]\n- scan cache path: [redacted]`,
      redactions: 2,
      confirm: aiSettings.preview,
    };
  }
  assistAnswers.set(id, containerAnswer);
  return {
    id,
    assist: input.trouble === "unhealthy" ? "containerUnhealthy" : "containerStopped",
    name: "Diagnose",
    provider: "GitHub Copilot",
    model: "Auto",
    system: "You explain container problems to a developer using Quayside on Windows. Use only the facts given. Lead with the cause in one sentence, then the fix.",
    prompt: `Explain why ${input.id ?? "shop-worker-1"} stopped.\n\nFacts:\n- engine: WSL Containers 3.1.0\n- state: exited (1) 2 minutes ago, restart policy no\n- last log lines:\n  {"level":50,"msg":"connect ECONNREFUSED 172.21.0.4:5432"}\n  worker exiting\n- DATABASE_URL: [redacted]\n- depends_on: db (started)`,
    redactions: 1,
    confirm: aiSettings.preview,
  };
}
function mcpAgentSetups() {
  const paths = { vscode: "C:\\Users\\dev\\AppData\\Roaming\\Code\\User\\mcp.json", cli: "C:\\Users\\dev\\.copilot\\mcp-config.json", claude: "C:\\Users\\dev\\AppData\\Roaming\\Claude\\claude_desktop_config.json" };
  return (["vscode", "cli", "claude"] as const).map((agent) => ({
    agent,
    installed: agent !== "claude",
    insiders: false,
    path: paths[agent],
    added: agent === "vscode" || mcpAgentsAdded.has(agent) ? "yes" : "no",
  }));
}
function mcpSkillSetups() {
  return (["vscode", "cli"] as const).map((agent) => ({ agent, path: "C:\\Users\\dev\\.copilot\\skills\\quayside\\SKILL.md", installed: mcpSkillAdded ? "yes" : "no" }));
}
function mcpStatus() {
  const tool = (name: string, title: string, effect: "read" | "change" | "destroy") => ({ name, title, effect });
  return {
    enabled: mcpEnabled,
    listening: mcpEnabled,
    error: null,
    clients: mcpEnabled
      ? [
          { id: 1, name: "Visual Studio Code", connectedMs: Date.now() - 42 * 60_000 },
          { id: 2, name: "GitHub Copilot CLI", connectedMs: Date.now() - 9 * 60_000 },
          { id: 3, name: "GitHub Copilot CLI", connectedMs: Date.now() - 2 * 60_000 },
          { id: 4, name: "", connectedMs: Date.now() - 2_000 },
        ]
      : [],
    command: "C:\\Users\\dev\\AppData\\Local\\Quayside\\quayside.exe",
    address: mcpEnabled ? "\\\\.\\pipe\\quayside-mcp" : null,
    tools: [
      tool("list_containers", "List Containers", "read"),
      tool("list_images", "List Images", "read"),
      tool("get_logs", "Get Logs", "read"),
      tool("list_apps", "List Apps", "read"),
      tool("get_preflight", "Check App", "read"),
      tool("get_scan_report", "Get Scan Report", "read"),
      tool("get_disk_usage", "Get Disk Usage", "read"),
      tool("get_image_history", "Get Image Layers", "read"),
      tool("image_efficiency", "Get Image Efficiency", "read"),
      tool("check_dockerfile", "Check Dockerfile", "read"),
      tool("get_image_readiness", "Get Image Readiness", "read"),
      tool("get_registry_manifest", "Get Registry Manifest", "read"),
      tool("compare_images", "Compare Images", "read"),
      tool("start_container", "Start Container", "change"),
      tool("stop_container", "Stop Container", "change"),
      tool("restart_container", "Restart Container", "change"),
      tool("pull_image", "Pull Image", "change"),
      tool("remove_container", "Remove Container", "destroy"),
      tool("remove_image", "Remove Image", "destroy"),
    ],
  };
}

export const handlers: Record<string, Handler> = {
  // Engines
  engines_bootstrap: () => ({ engines: allEngines(), active: activeKind ? ({ kind: activeKind, generation } satisfies ActiveEngine) : null }),
  engines_detect: () => allEngines(),
  engines_versions: () =>
    allEngines().map((e) => {
      const installed = "version" in e.state && e.state.version ? e.state.version : null;
      const release = (version: string) => ({ version, url: `https://github.com/releases/${version}`, publishedAt: "2026-12-01T00:00:00Z" });
      const latest = { wslc: "3.1.0", docker: "29.1.0", podman: "5.6.2", apple: "1.8.0", windows: "29.10.2" }[e.kind];
      return {
        kind: e.kind,
        client: installed,
        server: installed,
        minimum: { wslc: "2.9.3", docker: "24.0.0", podman: "5.0.0", apple: "1.8.0", windows: "25.0.0" }[e.kind],
        latest: release(latest),
        latestInMajor: release(e.kind === "docker" ? "28.5.2" : latest),
        advice: e.kind === "docker" && installed ? [{ kind: "updateAvailable", from: installed, to: "28.5.2" }, { kind: "majorAvailable", from: installed, to: latest }] : [],
        // Windows containers update by setting them up again, from their own page.
        actions: e.kind === "windows" ? [] : ["update"],
        notesUrl: "https://docs.docker.com/engine/release-notes/",
        checkedAt: Math.floor(Date.now() / 1000),
        checkError: null,
      };
    }),
  engine_install: (a) => {
    const send = sender<string>(a.onOutput);
    const info = engines.find((e) => e.kind === a.kind)!;
    return timeline(a.jobId, 450, lines(send, ["Updating Docker Engine in Ubuntu-24.04…", "Setting up docker-ce (5:28.5.2-1~ubuntu.24.04~noble) ...", "Docker Engine 28.5.2 is running"]), () => info);
  },
  move_plan: (a) => ({
    source: a.engine,
    apps: [
      { name: "storefront", file: "C:\\src\\storefront\\compose.yaml", services: ["api", "cache", "db", "web", "worker"], running: true, volumes: ["storefront_db-data"], images: ["postgres:17-alpine", "redis:8-alpine"], skip: null },
    ],
    containers: [{ name: "aspire-dashboard", image: "mcr.microsoft.com/aspire/nightly/dashboard:latest", running: true, volumes: [], skip: null, portability: dashboardPortability() }],
    volumes: [
      { name: "storefront_db-data", usedBy: ["storefront-db-1"] },
      { name: "scratch", usedBy: [] },
    ],
    images: [
      { reference: "mcr.microsoft.com/aspire/nightly/dashboard:latest", sizeBytes: 215_000_000, usedBy: ["aspire-dashboard"] },
      { reference: "postgres:17-alpine", sizeBytes: 278_000_000, usedBy: ["storefront-db-1"] },
      { reference: "redis:8-alpine", sizeBytes: 61_000_000, usedBy: ["storefront-cache-1"] },
    ],
  }),
  move_run: (a) => {
    const send = sender<unknown>(a.onProgress);
    const r = a.request as { apps: string[]; containers: string[]; volumes: string[]; images: string[] };
    const items = [
      ...r.images.map((name) => ({ kind: "image", name })),
      ...r.volumes.map((name) => ({ kind: "volume", name })),
      ...r.apps.map((name) => ({ kind: "app", name })),
      ...r.containers.map((name) => ({ kind: "container", name })),
    ].map((i) => ({ ...i, status: "done", detail: null }));
    return timeline(a.jobId, 600, [() => send({ items, line: null })], () => ({ items, line: null }));
  },
  host_rename: () => null,
  host_restart: () => null,
  wsl_plugin_repair: (a) => {
    const send = sender<string>(a.onOutput);
    return timeline(a.jobId, 500, lines(send, ["Repairing the plug-in. Windows may ask for permission."]), () => null);
  },
  storage_overview: () => ({ places: dataPlaces, drives: onMac || onLinux ? [{ root: "/", freeBytes: 212 * GB, totalBytes: 994 * GB }] : [{ root: "C:\\", freeBytes: 38 * GB, totalBytes: 476 * GB }, { root: "D:\\", freeBytes: 812 * GB, totalBytes: 931 * GB }] }),
  storage_move: (a) => {
    const send = sender<string>(a.onOutput);
    const place = dataPlaces.find((p) => p.engine === a.engine)!;
    const to = a.to as string | null;
    return timeline(a.jobId, 500, lines(send, [`Moving ${place.label}'s data to ${to ?? "its default folders"}…`, "Copied 256 MB", "Done"]), () => {
      Object.assign(place, { path: to ?? "C:\\Users\\you\\.quayside", custom: to != null });
      return null;
    });
  },
  data_disks: () => dataDisks,
  data_disk_separate: (a) => {
    const send = sender<string>(a.onOutput);
    const disk = dataDisks.find((d) => d.owner === a.owner)!;
    const steps = [`Creating a data disk that can grow to 32 GiB…`, "Formatting it…", `Stopping ${disk.label}…`, "Copying 1.2 GiB of data…", `Starting ${disk.label} from the data disk…`];
    return timeline(a.jobId, 500, lines(send, steps), () => {
      Object.assign(disk, { separate: true, path: "C:\\Users\\you\\Quayside\\k3s\\quayside-data.vhdx", fileBytes: 1.3 * GB, freeBytes: 30.8 * GB, limitBytes: 32 * GB });
      return null;
    });
  },
  data_disk_raise: (a) => {
    const send = sender<string>(a.onOutput);
    const disk = dataDisks.find((d) => d.owner === a.owner)!;
    const limit = a.limitBytes as number;
    return timeline(a.jobId, 500, lines(send, [`Stopping ${disk.label}…`, "Raising the limit…", "Growing its file system…", `Starting ${disk.label}…`]), () => {
      Object.assign(disk, { freeBytes: (disk.freeBytes ?? 0) + limit - (disk.limitBytes ?? 0), limitBytes: limit });
      return null;
    });
  },
  engine_select: (a) => {
    activeKind = a.kind;
    generation++;
    return { kind: a.kind, generation } satisfies ActiveEngine;
  },
  engine_prepare: (a) => {
    const send = sender<string>(a.onOutput);
    const info = engines.find((e) => e.kind === a.kind)!;
    return timeline(
      a.jobId,
      450,
      lines(send, ["Starting machine \"podman-machine-default\"", "API forwarding listening on: npipe:////./pipe/podman-machine-default", "Another process was listening on the default Docker API socket address.", "You can still connect Docker API clients by setting DOCKER_HOST using the following PowerShell command:", "", "\t$Env:DOCKER_HOST = 'npipe:////./pipe/podman-machine-default'", "", 'Machine "podman-machine-default" started successfully']),
      () => {
        const next: EngineInfo = { ...info, state: { kind: "ready", version: "version" in info.state && info.state.version ? info.state.version : "5.6.2" } };
        Object.assign(info, next);
        return next;
      },
    );
  },
  engine_resources: (a) => engineResources(a.engine),
  engine_set_resources: noop,
  engine_restart: () => new Promise((r) => setTimeout(() => r(null), 1500)),
  engine_reset_preview: (a) => ({
    engine: a.engine,
    restart:
      a.engine === "wslc"
        ? "WSL Containers' session stops and starts again."
        : a.engine === "podman"
          ? "The Podman machine stops and starts again."
          : "The Ubuntu-24.04 WSL distro stops and starts again with Docker Engine. Anything else running in Ubuntu-24.04 stops too.",
    reason: null,
    usage: diskUsage().categories,
    networks: networks.filter((n) => !["bridge", "host", "none", "podman"].includes(n.name)).length,
  }),
  engine_reset: (a) => {
    const send = sender<string>(a.onOutput);
    const steps =
      a.level === "everything"
        ? ["Removing 9 containers…", "Deleting images, networks and the build cache…", "Total reclaimed space: 4.6GB", "Deleting volumes…", "Clearing what's left of the build cache…", "Restarting the engine…", "The engine is running"]
        : ["Restarting the engine…", "The engine is running"];
    return timeline(a.jobId, 500, lines(send, steps), () => null);
  },

  // Lists
  containers_list: () => containerList(),
  images_list: () => imageList(),
  volumes_list: () => volumes,
  networks_list: () => networks,
  containers_stats: () => containerStats(),
  disk_usage: () => diskUsage(),

  // Objects
  object_inspect: (a) => {
    const object = a.object as ObjectType;
    const found =
      object === "container" ? containerInspect(a.id) : object === "image" ? (findImage(a.id) ? imageInspect(findImage(a.id)!) : null) : object === "volume" ? volumeInspect(a.id) : networkInspect(a.id);
    if (!found) throw { code: "command", message: `Error: No such ${object}: ${a.id}`, detail: null } satisfies EngineErrorPayload;
    return found;
  },
  container_action: (a) => {
    const next = a.action === "stop" || a.action === "kill" ? "exited" : a.action === "pause" ? "paused" : "running";
    return new Promise((resolve) =>
      setTimeout(() => {
        setState(a.id, next);
        changed("container", a.action, a.id, defOf(a.id)?.name ?? null);
        resolve(null);
      }, 500),
    );
  },
  container_run: (a) => {
    const id = hex(`run:${a.spec?.image}:${Date.now()}`);
    changed("container", "create", id, a.spec?.name ?? null);
    return id;
  },
  container_update_restart: noop,
  container_recreate: (a) => {
    const send = sender<RecreatePhase>(a.onProgress);
    return timeline(undefined, 350, (["stopping", "removing", "creating", "starting"] as RecreatePhase[]).map((p) => () => send(p)), () => a.id);
  },
  object_remove: (a) => {
    changed(a.object, a.object === "container" ? "destroy" : "remove", a.id, null);
    return null;
  },
  image_pin: (a) => {
    setPin(a.reference, true);
    return null;
  },
  image_unpin: (a) => {
    setPin(a.reference, false);
    return null;
  },
  volume_create: (a) => {
    const name = createVolume(String(a.name));
    changed("volume", "create", name, name);
    return name;
  },
  image_tag: noop,
  image_history: (a) => {
    const image = findImage(a.reference);
    return image ? imageHistory(image) : [];
  },

  // Transfers and builds
  image_pull: pullLike,
  image_push: pullLike,
  image_build: buildProgress,
  image_file_job: (a) => {
    const send = sender<string>(a.onOutput);
    return timeline(a.jobId, 400, lines(send, ["Exporting layers…", "Writing manifest", "Done"]), () => null);
  },
  builds_list: () => builds,
  build_get: (a) => builds.find((b) => b.id === a.id) ?? builds[0],
  build_log: (a) => {
    const text = buildLog(a.id);
    const from = Number(a.from ?? 0);
    return { text: text.slice(from), next: text.length };
  },
  build_log_follow: (a) => {
    const send = sender<{ text: string; next: number }>(a.onChunk);
    const text = buildLog(a.id);
    const from = Number(a.from ?? 0);
    return job<void>(a.jobId, (resolve) => {
      const timer = window.setTimeout(() => {
        send({ text: text.slice(from), next: text.length });
        resolve();
      }, 60);
      return () => window.clearTimeout(timer);
    });
  },
  build_dockerfile: (a) => buildDockerfile(a.id),
  build_resolve_drop: (a) => ({
    context: String(a.path).replace(/\\Dockerfile$/i, ""),
    dockerfile: `${String(a.path).replace(/\\Dockerfile$/i, "")}\\Dockerfile`,
    file: `${String(a.path).replace(/\\Dockerfile$/i, "")}\\Dockerfile`,
    info: { stages: ["build", "runtime"], args: [{ key: "NODE_ENV", value: "production" }], from_count: 2 },
  }),
  craft_dockerfile_check: (a) => demoCheck(String(a.path ?? DEMO_DOCKERFILE_PATH), dockerfileAt(String(a.path))),
  craft_dockerfile_fix_preview: (a) => demoFixPreview(a.fixes as string[]),
  craft_dockerfile_fix_apply: (a) => demoFixApply(a.fixes as string[]),
  craft_base_advice: (a) => demoBaseAdvice(String(a.image)),
  craft_image_readiness: (a) => {
    const image = String(a.image);
    const found = findImage(image);
    const scan = scanReport(a.engine as EngineKind, image);
    const result = () => demoReadiness(found?.reference ?? image, found?.id ?? image, !!a.readLayers, scan ? scan.summary : null);
    return a.readLayers ? timeline((a.jobId as string | null) ?? undefined, 900, [], result) : result();
  },
  build_delete: noop,
  builds_clear: () => 0,

  // Logs, jobs, terminal
  logs_follow: followLogs,
  job_cancel: (a) => {
    const stop = jobs.get(a.jobId);
    stop?.();
    return !!stop;
  },
  terminal_open: (a) => {
    const send = sender<TerminalEvent>(a.onEvent);
    terminals.get(a.sessionId)?.close();
    terminals.set(a.sessionId, openTerminal(a.id, send));
    return null;
  },
  terminal_write: (a) => {
    terminals.get(a.sessionId)?.write(a.data);
    return null;
  },
  terminal_resize: noop,
  terminal_close: (a) => {
    terminals.get(a.sessionId)?.close();
    terminals.delete(a.sessionId);
    return null;
  },

  // MCP server (Settings > AI): on, with one agent connected and nothing waiting for approval.
  mcp_status: () => mcpStatus(),
  docker_api_status: () => dockerApiStatus(),
  docker_api_set: (a) => {
    dockerApi = { ...dockerApi, enabled: Boolean(a.enabled), claimDefault: Boolean(a.claimDefault) };
    return dockerApiStatus();
  },
  docker_context_set: (a) => {
    dockerApi = { ...dockerApi, contextExists: true, contextCurrent: a.current === null ? dockerApi.contextCurrent : Boolean(a.current) };
    return dockerApiStatus();
  },
  docker_tools_status: () => dockerToolsStatus(),
  docker_tools_install: (a) => {
    const send = sender<string>(a.onOutput);
    return timeline(
      a.jobId,
      300,
      lines(send, ["Downloading the docker CLI 29.10.2…", "the docker CLI 29.10.2 verified and installed", "Downloading Docker Compose 5.8.1…", "Docker Compose 5.8.1 verified and installed", "Downloading Docker Buildx 0.39.1…", "Docker Buildx 0.39.1 verified and installed"]),
      () => {
        dockerTools = { ...dockerTools, installed: true };
        return dockerToolsStatus();
      },
    );
  },
  docker_tools_uninstall: () => {
    dockerTools = { installed: false, onPath: false };
    return dockerToolsStatus();
  },
  docker_tools_path: (a) => {
    dockerTools = { ...dockerTools, onPath: Boolean(a.add) };
    return dockerToolsStatus();
  },
  mcp_set_enabled: (a) => {
    mcpEnabled = Boolean(a.enabled);
    return mcpStatus();
  },
  // ?scenario=mcp-confirm shows an agent waiting for approval, for the docs screenshot.
  mcp_prompts: () =>
    scenario === "mcp-confirm"
      ? [{ id: 7, client: "Visual Studio Code", tool: "restart_container", title: "Restart shop-api-1", detail: "Stops and starts the container shop-api-1 (shop / api) on WSL Containers. Its logs and data are kept.", destructive: false, engine: "wslc", expiresMs: Date.now() + 10 * 60_000 }]
      : [],
  mcp_respond: noop,
  ...sandboxHandlers,
  sandbox_hand_off: (a) => {
    const target = { kind: "sandbox" as const, id: String(a.id) };
    if (!mcpPolicies.some((p) => JSON.stringify(p.target) === JSON.stringify(target))) mcpPolicies = [...mcpPolicies, { target, level: "allowChanges" }];
    return sandboxHandlers.sandbox_hand_off(a);
  },
  mcp_policies: () => mcpPolicies,
  mcp_set_policy: (a) => {
    const { target, level } = a as McpPolicy;
    const same = (p: McpPolicy) => JSON.stringify(p.target) === JSON.stringify(target);
    mcpPolicies = [...mcpPolicies.filter((p) => !same(p)), ...(level === "ask" ? [] : [{ target, level }])];
    return mcpPolicies;
  },
  mcp_agent_setups: () => mcpAgentSetups(),
  mcp_add_to_agent: (a) => {
    mcpAgentsAdded.add(String(a.agent));
    return mcpAgentSetups().find((s) => s.agent === a.agent);
  },
  mcp_skill_setups: () => mcpSkillSetups(),
  mcp_add_skill: (a) => {
    mcpSkillAdded = true;
    return mcpSkillSetups().find((s) => s.agent === a.agent);
  },
  mcp_file_edits: () => mcpFileEdits,
  mcp_undo_file_edit: (a) => {
    const edit = mcpFileEdits.find((e) => e.id === a.id);
    if (!edit) throw { code: "invalidInput", message: "Quayside no longer has that change, so it can't undo it.", detail: null } satisfies EngineErrorPayload;
    if (edit.state !== "unchanged")
      throw { code: "invalidInput", message: `${edit.shown} has changed since ${edit.client} edited it, so Quayside left it as it is.`, detail: null } satisfies EngineErrorPayload;
    mcpFileEdits = mcpFileEdits.filter((e) => e.id !== edit.id);
    return edit;
  },

  ai_settings: () => aiView(),
  ai_settings_save: (a) => {
    aiSettings = { ...aiSettings, ...(a.settings as typeof aiSettings) };
    return aiView();
  },
  ai_secret_save: () => aiView(),
  ai_secret_forget: () => aiView(),
  ai_runtime_install: () => aiView(),
  ai_runtime_remove: () => aiView(),
  ai_copilot_status: () => ({ signedIn: true, login: "octocat", source: "GitHub CLI", message: null }),
  ai_models: () => [
    { id: "", name: "Auto" },
    { id: "gpt-5", name: "GPT-5" },
    { id: "claude-sonnet-4.5", name: "Claude Sonnet 4.5" },
  ],
  ai_test: () => ({ ok: true, message: "Connected to GitHub Copilot.", models: ["gpt-5", "claude-sonnet-4.5"] }),
  ai_local_detect: () => null,
  ai_voice_status: () => voiceStatus(),
  ai_voice_model_install: (a) => {
    const send = sender<string>(a.onOutput);
    const mb = VOICE_DOWNLOAD >> 20;
    const steps = Array.from({ length: 20 }, (_, i) => () => send(`Downloaded ${Math.round((mb * (i + 1)) / 21)} of ${mb} MB`));
    return timeline(a.jobId as string, 250, steps, () => {
      voiceModelInstalled = true;
      return voiceStatus();
    });
  },
  ai_voice_model_remove: () => {
    voiceModelInstalled = false;
    return voiceStatus();
  },
  ai_voice_stream: (a) => {
    const send = sender<VoiceEvent>(a.onEvent);
    const words = "Why is shop-api restarting every few minutes?".split(" ");
    send({ kind: "started" });
    send({ kind: "ready" });
    return job<null>(a.jobId as string, () => {
      let i = 0;
      const timer = window.setInterval(() => {
        i++;
        const text = words.slice(0, i).join(" ");
        if (i < words.length) send({ kind: "partial", text });
        else {
          send({ kind: "final", text });
          window.clearInterval(timer);
        }
      }, 300);
      return () => window.clearInterval(timer);
    });
  },
  ai_voice_feed: noop,
  ai_voice_listen: noop,
  insights_detect: (a) => demoInsights(a.engine as EngineKind, a.observed as Parameters<typeof demoInsights>[1]),
  ai_assist_prepare: (a) => assistPreview(a.input as AssistInput),
  ai_assist_run: (a) => {
    const send = sender<AssistEvent>(a.onEvent);
    const text = assistAnswers.get(a.id as string) ?? containerAnswer;
    const chunks = text.match(/[\s\S]{1,48}(\s|$)/g) ?? [text];
    const planned = assistSteps.get(a.id as string) ?? [{ tool: "get_logs", doing: "Reading logs from shop-api-1", done: "Read the last 100 lines of logs from shop-api-1", evidence: "2026-12-18T10:00:01Z stderr: Killed" }];
    const steps = [
      () => send({ kind: "status", text: "Asking GitHub Copilot…" }),
      ...planned.flatMap((s, n) => {
        const step = { id: n + 1, tool: s.tool, title: s.doing, status: "running" as const, effect: "read" as const, evidence: null };
        return [() => send({ kind: "step", step }), () => send({ kind: "step", step: { ...step, title: s.done, status: "done", evidence: s.evidence } })];
      }),
      ...chunks.map((c) => () => send({ kind: "delta", text: c })),
    ];
    // ?scenario=approval stops at an approval card with a diff, for the accessibility audit.
    if (scenario === "approval") {
      const step = { id: planned.length + 1, tool: "edit_compose_file", title: "Changing compose.yaml", status: "running" as const, effect: "change" as const, evidence: null };
      const diff = [
        { kind: "context" as const, old: 11, new: 11, text: "  api:" },
        { kind: "context" as const, old: 12, new: 12, text: "    image: shop-api:latest" },
        { kind: "remove" as const, old: 13, new: null, text: "    mem_limit: 512m" },
        { kind: "add" as const, old: null, new: 13, text: "    mem_limit: 1g" },
      ];
      const prompt = { id: 9, client: "Quayside", tool: step.tool, title: "Change compose.yaml?", detail: "Raises api's memory limit from 512 MB to 1 GB in C:\\src\\shop\\compose.yaml.", destructive: true, engine: "wslc" as const, expiresMs: Date.now() + 120_000, diff };
      return timeline(a.jobId as string, 45, [...steps.slice(0, -chunks.length || undefined), () => send({ kind: "step", step }), () => send({ kind: "approval", step: step.id, prompt })], () => new Promise<never>(() => {}));
    }
    return timeline(a.jobId as string, 45, steps, () => ({ text, fix: null, conversation: "demo", steps: planned.length, hidden: 0, usage: demoUsage(text, planned.length + 1), ...assistResults.get(a.id as string) }));
  },
  ai_assist_follow_up: (a) => {
    const send = sender<AssistEvent>(a.onEvent);
    const question = String(a.question ?? "").split("\n\n(Asked from")[0];
    // Do It on an offer: the change runs as a step, then the answer reports it.
    if (question.startsWith("Yes, go ahead")) {
      const step = { id: 1, tool: "prune_build_cache", title: "Clearing the build cache", status: "running" as const, effect: "change" as const, evidence: null };
      const text = "Cleared the build cache, freeing 2.4 GB. The unnamed images, `python:3.11`, `old-worker` and `shop_cache` are next; each asks you first.";
      const chunks = text.match(/[\s\S]{1,48}(\s|$)/g) ?? [text];
      return timeline(
        a.jobId as string,
        45,
        [() => send({ kind: "step", step }), () => send({ kind: "step", step: { ...step, title: "Cleared the build cache", status: "done", evidence: "Freed 2.4 GB (412 cache entries)" } }), ...chunks.map((c) => () => send({ kind: "delta", text: c }))],
        () => ({ text, fix: null, conversation: "demo", steps: 1, hidden: 0, usage: demoUsage(text, 2) }),
      );
    }
    const text = /space|slow|memory|reach|attention|gb/i.test(question)
      ? askAnswer(question).text
      : "In the demo the assistant can't look further, but in Quayside it would read what it needs with its tools and answer here.";
    const chunks = text.match(/[\s\S]{1,48}(\s|$)/g) ?? [text];
    return timeline(a.jobId as string, 45, chunks.map((c) => () => send({ kind: "delta", text: c })), () => ({ text, fix: null, conversation: "demo", steps: 0, hidden: 0, usage: demoUsage(text, 1) }));
  },
  ai_agent_decide: noop,
  ai_assist_end: noop,
  ai_fix_apply: noop,

  // Files
  container_files: (a) => {
    const list = listDir(containerFs(a.id), a.path);
    if (!list) throw { code: "command", message: `ls: ${a.path}: No such file or directory`, detail: null } satisfies EngineErrorPayload;
    return list;
  },
  volume_files: (a) => listDir(volumeFs(a.name), a.path) ?? [],
  file_read: (a) => {
    const source = a.source as FileSource;
    const fs = source.kind === "container" ? containerFs(source.id) : source.kind === "volume" ? volumeFs(source.name) : null;
    const node = fs?.get(a.path);
    const path = source.kind === "volume" && source.name === "shop_pgdata" ? `/var/lib/postgresql/data${a.path}` : a.path;
    return fileBytes(path, node?.size ?? 0, Number(a.limit ?? 1 << 20));
  },
  layer_file_read: (a) => fileBytes(a.path, layerFile(a.diffId, a.path)?.size ?? 0, Number(a.limit ?? 1 << 20)),
  file_open_external: noop,
  layer_file_open: noop,
  layer_file_save: noop,
  container_copy_from: noop,
  container_copy_to: noop,
  container_file_delete: noop,
  volume_copy_from: noop,
  volume_copy_to: noop,
  volume_file_delete: noop,
  export_save: noop,

  // Layers
  layers_cached: (a) => {
    const image = findImage(a.imageId);
    return image ? imageLayers(image) : null;
  },
  layers_local: (a) => {
    const send = sender<LayersProgress>(a.onProgress);
    const image = findImage(a.imageId) ?? findImage(a.reference);
    const result = image ? imageLayers(image) : (null as unknown as ImageLayers);
    const n = result?.layers.length ?? 1;
    return timeline(a.jobId, 120, Array.from({ length: n }, (_, i) => () => send({ phase: "reading", done: i, total: n, bytes: 0, size: null, ready: result.layers.slice(0, i).map((l) => l.diffId) })), () => result);
  },
  layers_remote: (a) => remoteLayers(a.reference, a.platform ?? null),
  layers_fetch: (a) => {
    const send = sender<LayersProgress>(a.onProgress);
    const layers = a.layers as { diffId: string; size: number }[];
    return timeline(a.jobId, 200, layers.map((l, i) => () => send({ phase: "downloading", done: i + 1, total: layers.length, bytes: l.size, size: l.size, ready: layers.slice(0, i + 1).map((x) => x.diffId) })), () => null);
  },
  layer_tree: (a) => layerTree(a.chain, a.layer, a.merged),
  layer_efficiency: (a) => layerEfficiency(a.chain, a.instructions ?? []),
  layers_compare: (a) => {
    const send = sender<CompareEvent>(a.onEvent);
    const chain = (side: { summary: ImageLayers }) => side.summary.layers.map((l) => l.diffId);
    const events = compareImages(chain(a.a), chain(a.b));
    return timeline(a.jobId, 150, events.map((e) => () => send(e)), () => null);
  },
  layers_compare_file: (a) => compareFile(a.path),
  layers_diff_tool: () => "VS Code",
  layers_diff_open: noop,

  layer_file_history: (a) => layerFileHistory(a.chain, a.path),
  explorers_list: () => explorers,
  explorer_install: (a) => {
    const send = sender<string>(a.onOutput);
    return timeline(a.jobId, 300, lines(send, [`Downloading ${a.explorer === "dive" ? "Dive 0.13.1" : "Dredge 8.0.0"}…`, "Checksum verified", "Ready"]), () => null);
  },
  explorer_uninstall: noop,
  explorer_open: (a) => {
    const send = sender<TerminalEvent>(a.onEvent);
    const target = a.target as { reference: string };
    return timeline(a.jobId, a.explorer === "dive" ? 700 : 200, [() => send({ kind: "data", data: explorerScreen(a.explorer, target.reference) })], () => ({ external: false }));
  },

  // Kubernetes (Apps page): kind with two apps, one of them crash-looping.
  kube_status: () => kubeStatus(),
  kube_kinds: () => kubeKinds(),
  kube_objects: (a) => kubeObjects(a.resource, a.namespace ?? null),
  kube_object_yaml: (a) => kubeObjectYaml(a.resource, a.namespace ?? null, a.name),
  kube_object_describe: (a) => kubeDescribe(a.name, a.namespace ?? null),
  kube_object_events: () => [],
  kube_object_preview: () => [
    { kind: "context", old: 8, new: 8, text: "spec:" },
    { kind: "remove", old: 9, new: null, text: "  replicas: 2" },
    { kind: "add", old: null, new: 9, text: "  replicas: 3" },
    { kind: "context", old: 10, new: 10, text: "  selector:" },
  ],
  kube_object_replace: (a) => `${String(a.yaml).match(/kind: (\w+)/)?.[1]?.toLowerCase() ?? "object"}/${String(a.yaml).match(/name: ([\w.-]+)/)?.[1] ?? ""} replaced`,
  kube_object_delete: (a) => `${a.resource} "${a.name}" deleted`,
  kube_select: (a) => (kubeSelect(a.context ?? null, a.namespace ?? null), null),
  extensions_list: () => installedExtensions,
  extensions_catalog: () => extensionCatalog,
  extension_listing: (a) => extensionListing(a.image),
  extension_prepare: (a) => {
    const send = sender<string>(a.onOutput);
    return timeline(a.jobId, 250, lines(send, [`Pulling ${a.image}…`, "Reading metadata.json…", "Copying its UI…"]), () => {
      const p = preparedExtension(a.image);
      stagedExtensions.set(p.extension.id, p.extension);
      return p;
    });
  },
  extension_install: (a) => {
    const send = sender<string>(a.onOutput);
    return timeline(a.jobId, 250, lines(send, ["Starting its backend…"]), () => {
      const ext = stagedExtensions.get(a.id)!;
      installedExtensions = [...installedExtensions.filter((e) => e.id !== ext.id), ext].sort((x, y) => x.title.localeCompare(y.title));
      return ext;
    });
  },
  extension_discard: () => null,
  extension_remove: (a) => {
    const send = sender<string>(a.onOutput);
    return timeline(a.jobId, 250, lines(send, ["Removing its files…"]), () => {
      installedExtensions = installedExtensions.filter((e) => e.id !== a.id);
      return null;
    });
  },
  extension_restart: (a) => {
    const send = sender<string>(a.onOutput);
    return timeline(a.jobId, 250, lines(send, ["Container quayside-ext-portainer-portainer-1 Started"]), () => null);
  },
  extension_ui: (a) => {
    const ext = installedExtensions.find((e) => e.id === a.id);
    return ext?.ui ? (ext.ui.external ? ext.ui.src : extensionFrame()) : null;
  },
  extension_icon_url: (a) => extensionIcons[a.id] ?? null,
  extension_window: () => null,
  extension_exec: () => ({ stdout: "", stderr: "", code: 0 }),
  extension_exec_stream: (a) => (sender<unknown>(a.onEvent)({ event: "close", data: 0 }), null),
  extension_list: () => [],
  extension_service: () => ({}),
  kube_namespaces: () => kubeNamespaces(),
  kube_apps: (a) => kubeApps(a.context, a.namespace ?? null),
  kube_can_i: (a) => kubeCanI(a.checks),
  kube_job: (a) => {
    const send = sender<string>(a.onOutput);
    const op = a.op as { action: string; workloads?: { kind: string; name: string }[]; workload?: { kind: string; name: string }; replicas?: number; objects?: { kind: string; name: string }[]; path?: string };
    const out =
      op.action === "restart"
        ? (op.workloads ?? []).map((w) => `${w.kind.toLowerCase()}.apps/${w.name} restarted`)
        : op.action === "scale"
          ? [`${op.workload!.kind.toLowerCase()}.apps/${op.workload!.name} scaled`]
          : op.action === "delete"
            ? (op.objects ?? []).map((o) => `${o.kind.toLowerCase()} "${o.name}" deleted`)
            : ["deployment.apps/web configured", "service/web unchanged"];
    return timeline(a.jobId, 400, lines(send, out), () => null);
  },
  kube_logs_follow: (a) => {
    const out = sender<LogLine[]>(a.onLines);
    const send = (batch: LogLine[]) => out(feedLogView(a.view, batch));
    const container = String(a.container);
    return job<void>(a.jobId, (resolve) => {
      const first = 40 - Math.min(40, Number(a.tail ?? 40));
      const timers: number[] = [window.setTimeout(() => send(kubeLogLines(container, first, 40 - first)), 60)];
      let i = 40;
      if (!kubeRunning(container)) timers.push(window.setTimeout(resolve, 120));
      else {
        const loop = () => {
          send(kubeLogLines(container, i++, 1));
          timers.push(window.setTimeout(loop, 1800 + Math.random() * 2400));
        };
        timers.push(window.setTimeout(loop, 1500));
      }
      return () => timers.forEach((t) => window.clearTimeout(t));
    });
  },
  kube_terminal_open: (a) => {
    const send = sender<TerminalEvent>(a.onEvent);
    terminals.get(a.sessionId)?.close();
    terminals.set(a.sessionId, openTerminal(String(a.pod), send));
    return null;
  },
  kube_forward_start: (a) => kubeForwardStart(a.context, a.namespace, a.target, a.remotePort),
  kube_forward_stop: (a) => kubeForwardStop(a.id),
  // Apps and watch. Features add apps (`apps`), change the list (`appList`) and answer for compose files of their own (`projects`).
  apps_list: () => (activeKind ? appHooks.reduce((list, hook) => hook(list), [shopApp(), blogApp(), ...featureApps.flatMap((f) => f.app() ?? [])]) : []),
  app_preflight: (a) => preflight(a.file),
  app_open: (a) => featureProject(String(a.path)) ?? featureApps.find((f) => f.file === a.path)?.project() ?? (String(a.path).toLowerCase().includes("blog") ? blogProject() : shopProject()),
  app_load: (a) => featureProject(String(a.path)) ?? featureApps.find((f) => f.file === a.path)?.project() ?? (a.path === BLOG_FILE ? blogProject() : shopProject()),
  app_profiles_set: (a) => ({ ...(featureProject(String(a.path)) ?? (a.path === BLOG_FILE ? blogProject() : shopProject())), activeProfiles: a.profiles as string[] }),
  app_forget: noop,
  app_job: (a) => {
    const send = sender<string>(a.onOutput);
    const op = a.op as AppOp;
    const verb = op.action === "stop" ? "Stopped" : op.action === "down" ? "Removed" : op.action === "restart" ? "Restarted" : "Started";
    const services = op.name === "blog" ? ["mysql", "ghost"] : ["cache", "db", "api", "worker", "web"];
    return timeline(a.jobId, 380 * pace, lines(send, [...services.map((s) => ` Container ${op.name}-${s}-1  ${op.action === "stop" ? "Stopping" : "Starting"}`), ...services.map((s) => ` Container ${op.name}-${s}-1  ${verb}`)]), () => null);
  },
  mounts_view: (a) => mountsFor(a.scope as MountScope),
  app_notes: (a) => notesOf(a),
  app_note_add: (a) => {
    const note: AppNote = { id: `n${Date.now()}`, text: String(a.text).trim(), createdMs: Date.now() };
    notesOf(a).unshift(note);
    return note;
  },
  app_note_delete: (a) => {
    const list = notesOf(a);
    list.splice(
      list.findIndex((n) => n.id === a.id),
      1,
    );
    return null;
  },
  volume_size: (a) => volumeSize(a.name),
  watch_list: (a) => (activeKind ? watchStatus(a.engine) : []),
  watch_start: (a) => watchStatus(a.engine)[0],
  watch_stop: noop,
  watch_proposal: (a) => watchProposal(a.file),
  watch_apply: noop,

  // Volumes and networks
  volume_users: (a) => volumeUsers(a.name),
  volume_job: (a) => {
    const send = sender<string>(a.onOutput);
    return timeline(a.jobId, 400, lines(send, ["Starting a helper container", "Copying files", "Done"]), () => null);
  },
  network_members: (a) => networkMembers(a.name),
  network_connect: noop,
  network_disconnect: noop,
  netdiag_overview: (a) => netOverview(a.scope as NetScope),
  netdiag_trace: (a) => {
    const send = sender<TraceReport>(a.onProgress);
    const final = traceSteps(a.request as TraceRequest);
    const partial = (n: number): TraceReport => ({ ...final, verdict: null, steps: final.steps.map((s, i) => (i < n ? s : i === n ? { ...s, status: "running", summary: "", evidence: [], elapsedMs: null } : { ...s, status: "pending", summary: "", evidence: [], elapsedMs: null })) });
    return timeline(a.jobId, 260, final.steps.map((_, i) => () => send(partial(i + 1))), () => final);
  },

  // Security
  security_scanners: () => scanners,
  security_install: (a) => {
    const send = sender<string>(a.onOutput);
    return timeline(a.jobId, 300, lines(send, ["Downloading trivy 0.67.2", "Verifying checksum", "Installed"]), () => null);
  },
  security_uninstall: noop,
  security_scan: (a) => {
    const send = sender<string>(a.onOutput);
    return timeline(a.jobId, 400, lines(send, ["Updating the vulnerability database", `Exporting ${a.image}…`, "Scanning with Trivy…", "Scanning with Grype…"]), () => scanReport(a.engine, a.image) ?? scanReport(a.engine, "redis:8-alpine"));
  },
  security_report: (a) => scanReport(a.engine, a.image),
  security_reports: (a) => scanReports(a.engine),
  sbom_tool: () => sbomTool,
  sbom_install: (a) => {
    const send = sender<string>(a.onOutput);
    return timeline(a.jobId, 300, lines(send, ["Downloading Syft 1.58.0…", "Checksum verified", "Syft 1.58.0 is ready"]), () => null);
  },
  sbom_uninstall: noop,
  image_packages: (a) => packageReport(a.engine, a.imageId),
  image_packages_compare: (a) => comparePackages(a.engine, a.a ?? null, a.b ?? null),
  image_packages_generate: (a) => {
    const send = sender<string>(a.onOutput);
    return timeline(a.jobId, 400, lines(send, [`Exporting ${a.image}…`, "Listing packages with Syft…"]), () => listPackages(a.engine, a.imageId));
  },
  sbom_export: noop,

  // Registries and Explore
  registries_list: (a) => registries(a.engine),
  registry_login: (a) => a.username,
  registry_login_with_cli: (a) => a.server,
  registry_login_github: (a) => {
    const send = sender<{ step: string; code?: string; url?: string }>(a.onStep);
    const wait = Array.from({ length: 20 }, () => () => {});
    return timeline(a.jobId, 1000, [() => send({ step: "code", code: "5C46-AE4D", url: "https://github.com/login/device" }), ...wait, () => send({ step: "approved" })], () => "ghcr.io");
  },
  registry_logout: noop,
  image_search: (a) => new Promise((r) => setTimeout(() => r(search(a.source, a.query)), 120)),
  image_tags: (a) => hubTags(a.repository),
  repository_info: (a) => repositoryInfo(a.repository),
  ghcr_browse: (a) => ghcr(a.owner),
  registry_catalog: (a) => registryCatalog(a.server),
  registry_manifest: (a) => registryManifest(a.reference),
  registry_blob: (a) => registryBlob(a.reference),
  registry_referrers: (a) => registryReferrers(a.reference, a.index ?? null),
  registry_tag_details: (a) => registryTagDetails(a.reference),

  // Deploy
  aspire_info: () => aspireInfo(),
  aspire_publish: (a) => {
    const send = sender<string>(a.onOutput);
    return timeline(a.jobId, 350, lines(send, ["🛠  Generating artifacts...", "✅  Generating artifacts completed.", "👀  Successfully published artifacts to: C:\\Users\\dev\\src\\shop\\aspire-output"]), () => ({ output: "C:\\Users\\dev\\src\\shop\\aspire-output", compose: "C:\\Users\\dev\\src\\shop\\aspire-output\\docker-compose.yaml" }));
  },
  cloudnet_list: (a) => ({ support: a.engine === "apple" ? "unsupported" : "available", reason: a.engine === "apple" ? "Each Apple container is its own small VM and can't share another container's network, so Quayside can't route containers through a gateway. Use Docker Engine or Podman on this Mac for cloud networks." : undefined, links: cloudLinks }),
  cloudnet_save: (a) => {
    const { presharedKey: _k, psk: _p, ...draft } = a.draft as LinkDraft;
    const existing = cloudLinks.find((l) => l.id === draft.id);
    const saved: LinkView = {
      ...(existing ?? { status: stoppedLink, hasPresharedKey: false, members: [], createdMs: Date.now(), engine: String(a.engine) }),
      ...draft,
      id: draft.id ?? `link${Date.now().toString(16)}`,
      publicKey: draft.protocol === "wireguard" ? "C6cij6gNH1aABY+I7yhtkZLk263AR8yDCUCFiSlqgA0=" : undefined,
    } as LinkView;
    cloudLinks = existing ? cloudLinks.map((l) => (l.id === saved.id ? saved : l)) : [...cloudLinks, saved];
    return saved;
  },
  cloudnet_connect: (a) =>
    new Promise((resolve) =>
      setTimeout(() => {
        const members = [
          { name: "shop-api-1", routed: true, dns: true, note: null },
          { name: "shop-worker-1", routed: true, dns: true, note: null },
        ];
        const status = { state: "connected", message: null, gatewayIp: "172.21.0.9", handshakeSecsAgo: 3, rxBytes: 18_432, txBytes: 9_216 } as const;
        cloudLinks = cloudLinks.map((l) => (l.id === a.id ? { ...l, status, members } : l));
        resolve({ status, members });
      }, 1200),
    ),
  cloudnet_disconnect: (a) => {
    cloudLinks = cloudLinks.map((l) => (l.id === a.id ? { ...l, status: stoppedLink, members: [] } : l));
  },
  cloudnet_apply: (a) => cloudLinks.find((l) => l.id === a.id)?.members ?? [],
  cloudnet_delete: (a) => {
    cloudLinks = cloudLinks.filter((l) => l.id !== a.id);
  },

  // Diagnostics
  diagnostics_calls: (a) => calls(Number(a.since ?? 0)),
  diagnostics_health: (a) => new Promise((r) => setTimeout(() => r(healthChecks(a.engine ?? null)), 250)),
  diagnostics_open_logs: noop,
  diagnostics_export: (a) => a.path,
  diagnostics_clear_logs: noop,
  diagnostics_set_retention: noop,
  sandbox_flight_set_limit: noop,
  diagnostics_ui_calls: noop,
  otel_status: () => otelStatus(),
  otel_save: (a) => {
    otel = { ...otel, settings: { ...(a.settings as OtelSettings) } };
    return otelStatus();
  },
  otel_headers_save: (a) => {
    otel = { ...otel, hasHeaders: String(a.headers ?? "").trim() !== "" };
    return otelStatus();
  },
  otel_open: noop,
  otel_dashboard_status: () => dashboard,
  otel_dashboard_start: () =>
    new Promise((r) =>
      setTimeout(() => {
        dashboard = { ...dashboard, state: "running" };
        otel = { ...otel, settings: { ...otel.settings, enabled: true, dashboard: true, endpoint: "http://127.0.0.1:18890" } };
        r(dashboard);
      }, 900),
    ),
  otel_dashboard_stop: () => {
    dashboard = { ...dashboard, state: "stopped" };
    otel = { ...otel, settings: { ...otel.settings, enabled: false } };
    return dashboard;
  },
  otel_test: () => new Promise((r) => setTimeout(() => r('The collector at http://localhost:18890 accepted a test span named "Quayside connection test" from service quayside.'), 300)),
  quayside_reset: noop,

  // Updates
  update_check: (a) => {
    // Only a check someone asked for finds an update, so a background check never interrupts a flow
    // or a screenshot. The app says which it is; the real command doesn't read it.
    const asked = a.manual === true || scenario === "update";
    return new Promise((r) => setTimeout(() => r(asked ? updateInfo() : null), 300));
  },
  update_download: (a) => {
    const send = sender<{ downloaded: number; total: number | null }>(a.onProgress);
    const total = 14_820_000;
    return timeline(a.jobId, 200, Array.from({ length: 10 }, (_, i) => () => send({ downloaded: Math.round((total * (i + 1)) / 10), total })), () => null);
  },
  update_install: noop,

  // Window chrome and tray
  window_snap_layouts: noop,
  window_color_scheme: noop,
  tray_set_close_to_tray: noop,
  tray_set_status: noop,
  launched_minimized: () => false,
  link_take: () => null,

  // Tauri plugins
  "plugin:app|version": () => APP_VERSION,
  "plugin:app|name": () => "Quayside",
  "plugin:app|tauri_version": () => "2.9.4",
  "plugin:app|identifier": () => "dev.quayside.app",
  "plugin:window|is_maximized": () => false,
  "plugin:window|is_focused": () => true,
  "plugin:window|is_visible": () => true,
  "plugin:window|is_minimized": () => false,
  "plugin:window|is_fullscreen": () => false,
  "plugin:window|scale_factor": () => window.devicePixelRatio,
  "plugin:window|inner_size": () => ({ width: window.innerWidth, height: window.innerHeight }),
  "plugin:window|outer_size": () => ({ width: window.innerWidth, height: window.innerHeight }),
  "plugin:autostart|is_enabled": () => false,
  "plugin:autostart|enable": noop,
  "plugin:autostart|disable": noop,
  "plugin:notification|is_permission_granted": () => false,
  "plugin:notification|request_permission": () => "denied",
  "plugin:notification|notify": noop,
  "plugin:dialog|open": (a) => dialogAnswers[(a.options as { title?: string } | undefined)?.title ?? ""]?.() ?? null,
  "plugin:dialog|save": (a) => saveAnswers.map((answer) => answer(a.options ?? {})).find((path) => !!path) ?? null,
  "plugin:dialog|message": noop,
  "plugin:dialog|ask": () => false,
  "plugin:dialog|confirm": () => false,
  "plugin:opener|open_url": noop,
  "plugin:opener|open_path": noop,
  "plugin:opener|reveal_item_in_dir": noop,
  "plugin:event|listen": noop,
  "plugin:event|unlisten": noop,
  "plugin:event|emit": noop,
  "plugin:event|emit_to": noop,
};

/**
 * Fixtures for one feature each, in ./features/<id>.ts, each exporting `handlers` and, when it adds
 * any, `scenarios` (`?scenario=` id → what it shows). Keeping them out of this file lets features
 * land without editing it. A command or scenario claimed twice keeps the first claim and is listed
 * in `featureConflicts`, which `src/test/demo.test.ts` requires to be empty. A feature can also
 * answer a folder or file picker by its title (`dialogs`), and an assist by its kind (`assists`).
 * `wraps` changes what another fixture answers, such as a managed policy's locks over a page's own
 * state: each wrapper gets the handler in place and returns the one to use.
 */
const featureModules = import.meta.glob<{
  handlers?: Record<string, Handler>;
  scenarios?: Record<string, string>;
  dialogs?: Record<string, () => unknown>;
  assists?: Record<string, FeatureAssist>;
  wraps?: Record<string, (base: Handler) => Handler>;
  apps?: FeatureApp[];
  /** Changes the app list `apps_list` answers: adds apps, or adds to the ones it has. */
  appList?: (list: AppModel[]) => AppModel[];
  /** The project for a compose file the shared fixtures don't know; undefined for theirs. */
  projects?: (path: string) => ComposeProject | undefined;
  /** Engines a feature adds while it's on, after the shared ones (Windows containers). */
  engines?: () => EngineInfo[];
  /** Commands a feature answers for an engine of its own, by that engine's kind. */
  worlds?: Record<string, Record<string, Handler>>;
}>("./features/*.ts", { eager: true });
export const featureConflicts: string[] = [];
/** Every engine the demo lists now: the shared ones, then any a feature adds while it's on. */
function allEngines(): EngineInfo[] {
  return [...engines, ...Object.values(featureModules).flatMap((m) => m.engines?.() ?? [])];
}
/** A feature's own engine answers the commands that name it: by `engine`, or `kind` for an engine command. */
const worlds: Record<string, Record<string, Handler>> = {};
/** Every scenario the demo knows, built in or from a feature, with what it shows. Flows check theirs against it. */
export const scenarios: Record<string, string> = { ...BUILT_IN_SCENARIOS };
/** Ids of feature files that declare no `scenarios`: any `?scenario=<id>-…` is taken to be one of theirs. */
export const undeclaredScenarioPrefixes: string[] = [];
/** What the open dialog returns, by its title; a picker no feature answers is cancelled. */
const dialogAnswers: Record<string, () => unknown> = {};
const featureAssists: Record<string, FeatureAssist> = {};
const appHooks: ((list: AppModel[]) => AppModel[])[] = [];
const projectHooks: ((path: string) => ComposeProject | undefined)[] = [];
/** A feature's project for a compose file, when one answers for it. */
function featureProject(path: string): ComposeProject | undefined {
  for (const hook of projectHooks) {
    const project = hook(path);
    if (project) return project;
  }
  return undefined;
}
for (const [path, mod] of Object.entries(featureModules).sort(([a], [b]) => a.localeCompare(b))) {
  if (mod.appList) appHooks.push(mod.appList);
  if (mod.projects) projectHooks.push(mod.projects);
  for (const [cmd, handler] of Object.entries(mod.handlers ?? {})) {
    if (cmd in handlers) featureConflicts.push(`${path}: ${cmd}`);
    else handlers[cmd] = handler;
  }
  if (!mod.scenarios) undeclaredScenarioPrefixes.push(path.replace(/^\.\/features\/|\.ts$/g, ""));
  for (const [id, description] of Object.entries(mod.scenarios ?? {})) {
    if (id in scenarios) featureConflicts.push(`${path}: ?scenario=${id}`);
    else scenarios[id] = description;
  }
  for (const [title, answer] of Object.entries(mod.dialogs ?? {})) {
    if (title in dialogAnswers) featureConflicts.push(`${path}: dialog "${title}"`);
    else dialogAnswers[title] = answer;
  }
  for (const [kind, assist] of Object.entries(mod.assists ?? {})) {
    if (kind in featureAssists || kind in goals) featureConflicts.push(`${path}: assist ${kind}`);
    else featureAssists[kind] = assist;
  }
  for (const [engine, world] of Object.entries(mod.worlds ?? {})) {
    if (engine in worlds) featureConflicts.push(`${path}: the ${engine} engine's world`);
    else worlds[engine] = world;
  }
  featureApps.push(...(mod.apps ?? []));
}
// Wrappers go on once every feature's handlers are in, so one can wrap another feature's command.
for (const [path, mod] of Object.entries(featureModules).sort(([a], [b]) => a.localeCompare(b))) {
  for (const [cmd, wrap] of Object.entries(mod.wraps ?? {})) {
    if (cmd in handlers) handlers[cmd] = wrap(handlers[cmd]);
    else featureConflicts.push(`${path}: wraps ${cmd}, which nothing answers`);
  }
}
/** Plugin commands answered by family, for window and webview calls the app makes but doesn't read. */
const families: [string, Handler][] = [
  ["plugin:window|", noop],
  ["plugin:webview|", noop],
  ["plugin:dialog|", noop],
  ["plugin:opener|", noop],
  ["plugin:notification|", noop],
  ["plugin:autostart|", noop],
];

const warned = new Set<string>();

export function dispatch(cmd: string, args: Args = {}) {
  const a = args ?? {};
  const named = typeof a.engine === "string" ? a.engine : cmd.startsWith("engine_") && typeof a.kind === "string" ? a.kind : null;
  const handler = (named ? worlds[named]?.[cmd] : undefined) ?? handlers[cmd] ?? families.find(([prefix]) => cmd.startsWith(prefix))?.[1];
  if (handler) return handler(a);
  if (!warned.has(cmd)) {
    warned.add(cmd);
    console.warn(`[demo] No fixture for "${cmd}"; answering null.`, args);
  }
  return null;
}
