/**
 * Every backend command the UI can invoke, answered from the fixtures. Streaming commands push
 * messages over their Channel on a timer and stay pending until they finish or `job_cancel` stops them.
 * `src/test/demo.test.ts` checks that each command in src/lib/api.ts has an entry here.
 */
import type {
  ActiveEngine,
  AppOp,
  BuildProgress,
  BuildSpec,
  EngineErrorPayload,
  EngineInfo,
  EngineKind,
  FileSource,
  ImageLayers,
  LayersProgress,
  LogLine,
  MountScope,
  ObjectType,
  PullProgress,
  RecreatePhase,
  TerminalEvent,
} from "../../src/lib/api";
import type { NetScope, TraceReport, TraceRequest } from "../../src/lib/netdiag";
import { containerFs, fileBytes, listDir, volumeFs } from "./fs";
import { findImage, imageHistory, imageInspect, imageLayers, imageList, layerFile, layerTree, remoteLayers } from "./images";
import { logSource } from "./logs";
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
  repositoryInfo,
  scanReport,
  scanReports,
  scanners,
  search,
  traceSteps,
  updateInfo,
  watchProposal,
  watchStatus,
} from "./more";
import { openTerminal } from "./terminal";
import { hex } from "./util";
import {
  BLOG_FILE,
  blogApp,
  blogProject,
  containerInspect,
  containerList,
  containerStats,
  defOf,
  engines,
  mountsFor,
  networkInspect,
  networkMembers,
  networks,
  scenario,
  setState,
  shopApp,
  shopProject,
  volumeInspect,
  volumeSize,
  volumeUsers,
  volumes,
} from "./world";

type Args = Record<string, any>; // eslint-disable-line @typescript-eslint/no-explicit-any
export type Handler = (args: Args) => unknown;

// ───────────── Plumbing ─────────────

interface Internals {
  runCallback: (id: number, data: unknown) => void;
  invoke: (cmd: string, args?: unknown) => Promise<unknown>;
}
const internals = () => (window as unknown as { __TAURI_INTERNALS__: Internals }).__TAURI_INTERNALS__;

const sent = new WeakMap<object, number>();
/** Sends one message over a Channel the UI passed in, in order. */
function sender<T>(channel: unknown) {
  return (message: T) => {
    const ch = channel as { id: number };
    if (!ch || typeof ch.id !== "number") return;
    const index = sent.get(ch) ?? 0;
    sent.set(ch, index + 1);
    internals().runCallback(ch.id, { index, message });
  };
}

const cancelled: EngineErrorPayload = { code: "cancelled", message: "Cancelled", detail: null };
const jobs = new Map<string, () => void>();

/** A cancellable job: `body` starts work and returns its cleanup. */
function job<T>(jobId: string | undefined, body: (resolve: (value: T) => void, reject: (error: EngineErrorPayload) => void) => () => void): Promise<T> {
  return new Promise<T>((resolve, reject) => {
    let cleanup: () => void = () => undefined;
    let over = false;
    const finish = () => {
      over = true;
      if (jobId) jobs.delete(jobId);
      cleanup();
    };
    if (jobId) jobs.set(jobId, () => !over && (finish(), reject(cancelled)));
    cleanup = body(
      (v) => !over && (finish(), resolve(v)),
      (e) => !over && (finish(), reject(e)),
    );
  });
}

/** Runs `steps` one after another, `gap` ms apart, then resolves with `result()`. */
function timeline<T>(jobId: string | undefined, gap: number, steps: (() => void)[], result: () => T): Promise<T> {
  return job<T>(jobId, (resolve) => {
    let i = 0;
    const timer = window.setInterval(() => {
      if (i < steps.length) steps[i++]();
      else {
        window.clearInterval(timer);
        resolve(result());
      }
    }, gap);
    return () => window.clearInterval(timer);
  });
}

let generation = 1;
let activeKind: EngineKind | null = scenario === "welcome" ? null : "wslc";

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
  const send = sender<LogLine[]>(args.onLines);
  const source = logSource(args.id);
  return job<void>(args.jobId, (resolve) => {
    const timers: number[] = [];
    if (!source) {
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

const terminals = new Map<string, ReturnType<typeof openTerminal>>();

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

// AI assists (Settings > AI): GitHub Copilot, signed in, with the runtime installed.
let aiSettings = {
  provider: "copilot",
  preview: true,
  copilotModel: "",
  githubAuth: "automatic",
  endpoint: "",
  endpointModel: "",
  wireApi: "responses",
  localPreset: "ollama",
  localEndpoint: "",
  localModel: "",
};

function aiView() {
  return {
    settings: aiSettings,
    hasProviderKey: false,
    hasGithubToken: false,
    credentialStore: true,
    runtime: { installed: true, version: "0.9.2", sdkVersion: "0.9.2", source: "quayside", downloadBytes: null, supported: true },
    ready: aiSettings.provider === "off" ? null : "GitHub Copilot · Auto",
  };
}

type AssistInput = {
  assist: string;
  engine?: string;
  id?: string;
  trouble?: string;
  name?: string;
  image?: string;
  vulnerability?: { id: string; severity?: string; package: string; installed: string; fixed: string | null; title?: string | null };
};

/** The answer each prepared request will stream, keyed by its id. */
const assistAnswers = new Map<string, string>();

/** Written answers for the findings the demo's scans report; anything else gets a plain template. */
const vulnAnswers: Record<string, string> = {
  "CVE-2025-22871":
    "**CVE-2025-22871 is a request smuggling bug in Go's `net/http` server, and postgres:17-alpine only carries it inside `gosu`.**\n\n`net/http` accepted a bare line feed in chunked request bodies, which can let a crafted request slip a second one past a proxy. The postgres image includes Go's standard library because `gosu`, the small tool it uses to drop root at startup, is written in Go. `gosu` never runs an HTTP server, so nothing in this container reaches the vulnerable code.\n\n**What to do:** nothing urgent. The fix is in Go 1.24.2 and 1.23.8; pull `postgres:17-alpine` again once the image is rebuilt with it, then scan again.",
  "CVE-2025-7783":
    "**CVE-2025-7783 lets an attacker predict multipart boundaries in form-data 4.0.0.**\n\n`form-data` picks its boundary with `Math.random()`. If an attacker can see a few values from the same process, they can guess the next boundary and inject extra fields into a request the api sends to another service.\n\n**shop-api:latest is exposed** because it posts uploads to the payments service with `axios`, which uses `form-data`.\n\n**To fix it**, update the dependency and rebuild the image:\n\n```bash\nnpm install form-data@4.0.4\n```\n\nThen scan `shop-api` again; the finding should be gone.",
};

const containerAnswer =
  "**shop-worker-1 stopped because Postgres refused its connection.**\n\nThe worker started 4 seconds before `db` finished its first-run setup, tried `db:5432` once, got `connection refused` and exited with code 1. Its restart policy is `no`, so it stayed down.\n\n**To fix it**, make the worker wait for the database in `compose.yaml`:\n\n```yaml\nworker:\n  depends_on:\n    db:\n      condition: service_healthy\n```\n\n`db` already has a health check (`pg_isready`), so this is the only change needed.";

let prepared = 0;

function assistPreview(input: AssistInput) {
  const id = `assist-${++prepared}`;
  const v = input.vulnerability;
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
      name: "Explain This Vulnerability",
      provider: "GitHub Copilot",
      model: "Auto",
      system: "You explain container vulnerabilities to a developer using Quayside on Windows. Use only the facts given. Say how exposed this image really is, then what to do.",
      prompt: `Explain ${v.id} in ${image}.\n\nFacts:\n- severity: ${v.severity ?? "critical"}\n- package: ${v.package} ${v.installed}\n- fixed in: ${v.fixed ?? "no fix yet"}\n- found by: Trivy 0.67.2, scanned 2 hours ago\n- image: ${image}, used by 1 running container\n- registry credentials: [redacted]\n- scan cache path: [redacted]`,
      redactions: 2,
      confirm: true,
    };
  }
  assistAnswers.set(id, containerAnswer);
  return {
    id,
    assist: input.trouble === "unhealthy" ? "containerUnhealthy" : "containerStopped",
    name: "Explain Why It Stopped",
    provider: "GitHub Copilot",
    model: "Auto",
    system: "You explain container problems to a developer using Quayside on Windows. Use only the facts given. Lead with the cause in one sentence, then the fix.",
    prompt: `Explain why ${input.id ?? "shop-worker-1"} stopped.\n\nFacts:\n- engine: WSL Containers 3.1.0\n- state: exited (1) 2 minutes ago, restart policy no\n- last log lines:\n  {"level":50,"msg":"connect ECONNREFUSED 172.21.0.4:5432"}\n  worker exiting\n- DATABASE_URL: [redacted]\n- depends_on: db (started)`,
    redactions: 1,
    confirm: true,
  };
}
function mcpStatus() {
  const tool = (name: string, title: string, effect: "read" | "change" | "destroy") => ({ name, title, effect });
  return {
    enabled: mcpEnabled,
    listening: mcpEnabled,
    error: null,
    clients: mcpEnabled ? [{ id: 1, name: "Visual Studio Code", connectedMs: Date.now() - 42 * 60_000 }] : [],
    command: "C:\\Users\\dev\\AppData\\Local\\Quayside\\quayside.exe",
    address: mcpEnabled ? "\\\\.\\pipe\\quayside-mcp" : null,
    tools: [
      tool("list_containers", "List Containers", "read"),
      tool("list_images", "List Images", "read"),
      tool("get_logs", "Get Logs", "read"),
      tool("list_apps", "List Apps", "read"),
      tool("get_preflight", "Check App", "read"),
      tool("get_scan_report", "Get Scan Report", "read"),
      tool("start_container", "Start Container", "change"),
      tool("stop_container", "Stop Container", "change"),
      tool("restart_container", "Restart Container", "change"),
      tool("pull_image", "Pull Image", "change"),
      tool("remove_container", "Remove Container", "destroy"),
    ],
  };
}

export const handlers: Record<string, Handler> = {
  // Engines
  engines_bootstrap: () => ({ engines, active: activeKind ? ({ kind: activeKind, generation } satisfies ActiveEngine) : null }),
  engines_detect: () => engines,
  engines_versions: () =>
    engines.map((e) => {
      const installed = "version" in e.state && e.state.version ? e.state.version : null;
      const release = (version: string) => ({ version, url: `https://github.com/releases/${version}`, publishedAt: "2026-12-01T00:00:00Z" });
      const latest = { wslc: "3.1.0", docker: "29.1.0", podman: "5.6.2" }[e.kind];
      return {
        kind: e.kind,
        client: installed,
        server: installed,
        minimum: { wslc: "2.9.3", docker: "24.0.0", podman: "5.0.0" }[e.kind],
        latest: release(latest),
        latestInMajor: release(e.kind === "docker" ? "28.5.2" : latest),
        advice: e.kind === "docker" && installed ? [{ kind: "updateAvailable", from: installed, to: "28.5.2" }, { kind: "majorAvailable", from: installed, to: latest }] : [],
        actions: ["update"],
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
  volume_create: (a) => a.name,
  network_create: (a) => hex(`net:${a.name}`),
  prune: (a) => (a.target === "buildCache" ? "Total reclaimed space: 1.131GB" : "Total reclaimed space: 0B"),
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
  build_dockerfile: (a) => buildDockerfile(a.id),
  build_resolve_drop: (a) => ({ context: String(a.path).replace(/\\Dockerfile$/i, ""), dockerfile: `${String(a.path).replace(/\\Dockerfile$/i, "")}\\Dockerfile`, info: { stages: ["build", "runtime"], args: [{ key: "NODE_ENV", value: "production" }], from_count: 2 } }),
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
  ai_assist_prepare: (a) => assistPreview(a.input as AssistInput),
  ai_assist_run: (a) => {
    const send = sender<{ kind: "status" | "delta"; text: string }>(a.onEvent);
    const text = assistAnswers.get(a.id as string) ?? containerAnswer;
    const chunks = text.match(/[\s\S]{1,48}(\s|$)/g) ?? [text];
    const steps = [() => send({ kind: "status", text: "Asking GitHub Copilot…" }), ...chunks.map((c) => () => send({ kind: "delta", text: c }))];
    return timeline(a.jobId as string, 45, steps, () => ({ text, fix: null }));
  },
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

  // Apps and watch
  apps_list: () => (activeKind ? [shopApp(), blogApp()] : []),
  app_preflight: (a) => preflight(a.file),
  app_open: (a) => (String(a.path).toLowerCase().includes("blog") ? blogProject() : shopProject()),
  app_load: (a) => (a.path === BLOG_FILE ? blogProject() : shopProject()),
  app_forget: noop,
  app_job: (a) => {
    const send = sender<string>(a.onOutput);
    const op = a.op as AppOp;
    const verb = op.action === "stop" ? "Stopped" : op.action === "down" ? "Removed" : op.action === "restart" ? "Restarted" : "Started";
    const services = op.name === "blog" ? ["mysql", "ghost"] : ["cache", "db", "api", "worker", "web"];
    return timeline(a.jobId, 380, lines(send, [...services.map((s) => ` Container ${op.name}-${s}-1  ${op.action === "stop" ? "Stopping" : "Starting"}`), ...services.map((s) => ` Container ${op.name}-${s}-1  ${verb}`)]), () => null);
  },
  mounts_view: (a) => mountsFor(a.scope as MountScope),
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
    return timeline(a.jobId, 400, lines(send, ["Updating the vulnerability database", `Scanning ${a.image}`, "Detecting OS packages", "Detecting language-specific packages"]), () => scanReport(a.engine, a.image) ?? scanReport(a.engine, "redis:8-alpine"));
  },
  security_report: (a) => scanReport(a.engine, a.image),
  security_reports: (a) => scanReports(a.engine),

  // Registries and Explore
  registries_list: (a) => registries(a.engine),
  registry_login: (a) => a.username,
  registry_logout: noop,
  image_search: (a) => new Promise((r) => setTimeout(() => r(search(a.source, a.query)), 120)),
  image_tags: (a) => hubTags(a.repository),
  repository_info: (a) => repositoryInfo(a.repository),
  ghcr_browse: (a) => ghcr(a.owner),

  // Deploy
  aspire_info: () => aspireInfo(),
  aspire_publish: (a) => {
    const send = sender<string>(a.onOutput);
    return timeline(a.jobId, 350, lines(send, ["🛠  Generating artifacts...", "✅  Generating artifacts completed.", "👀  Successfully published artifacts to: C:\\Users\\dev\\src\\shop\\aspire-output"]), () => ({ output: "C:\\Users\\dev\\src\\shop\\aspire-output", compose: "C:\\Users\\dev\\src\\shop\\aspire-output\\docker-compose.yaml" }));
  },

  // Diagnostics
  diagnostics_calls: (a) => calls(Number(a.since ?? 0)),
  diagnostics_health: (a) => new Promise((r) => setTimeout(() => r(healthChecks(a.engine ?? null)), 250)),
  diagnostics_open_logs: noop,
  diagnostics_export: (a) => a.path,
  diagnostics_clear_logs: noop,
  diagnostics_set_retention: noop,
  quayside_reset: noop,

  // Updates
  update_check: () => {
    // Only a check someone asked for finds an update, so background checks never interrupt a screenshot.
    const asked = (navigator as Navigator & { userActivation?: { isActive: boolean } }).userActivation?.isActive || scenario === "update";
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
  tray_set_close_to_tray: noop,
  tray_set_status: noop,
  launched_minimized: () => false,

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
  "plugin:dialog|open": noop,
  "plugin:dialog|save": noop,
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
  const handler = handlers[cmd] ?? families.find(([prefix]) => cmd.startsWith(prefix))?.[1];
  if (handler) return handler(args ?? {});
  if (!warned.has(cmd)) {
    warned.add(cmd);
    console.warn(`[demo] No fixture for "${cmd}"; answering null.`, args);
  }
  return null;
}

