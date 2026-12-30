import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Channel } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import { CircleX, LoaderCircle, TriangleExclamationPoint } from "lucide-react";
import { useSyncExternalStore } from "react";
import { useNavigate } from "react-router";
import type { LampSpec } from "../components/status";
import { useActivity } from "./activity";
import { call, type AppModel, type EngineErrorPayload, type EngineKind, type TerminalEvent } from "./api";
import { appLamp } from "./apps";
import { useWithContainersPoll } from "./containersPoll";
import { useActiveKind } from "./engine";
import { t } from "./i18n";
import { useUi } from "./ui";

/**
 * Dev Containers as apps (docs/specs/w2-devcontainers.md): the third app provider, beside Compose
 * and Kubernetes. The backend is src-tauri/src/devcontainers.
 */

export interface DevSetting {
  name: string;
  value: string;
}

export interface DevFeature {
  /** `ghcr.io/devcontainers/features/node:1` */
  id: string;
  options: DevSetting[];
}

export interface DevForwardPort {
  port: number;
  /** Another service's name, for `"db:5432"`. */
  host: string | null;
  label: string | null;
  protocol: string | null;
}

export interface DevLifecycle {
  /** `postCreateCommand` */
  hook: string;
  /** `initializeCommand` runs on this computer; the rest run in the container. */
  onHost: boolean;
  commands: { name: string | null; command: string }[];
}

export type DevSource =
  | { kind: "image"; image: string }
  | { kind: "dockerfile"; dockerfile: string; context: string; target: string | null; args: string[] }
  | { kind: "compose"; files: string[]; service: string | null; runServices: string[] }
  | { kind: "none" };

export interface DevConfig {
  name: string | null;
  source: DevSource;
  features: DevFeature[];
  forwardPorts: DevForwardPort[];
  appPorts: string[];
  lifecycle: DevLifecycle[];
  remoteUser: string | null;
  containerUser: string | null;
  workspaceFolder: string | null;
  extensions: string[];
  shutdownAction: string | null;
  runArgs: string[];
  mounts: string[];
  /** Variable names only: their values can be secrets, so the backend never sends them. */
  env: string[];
  hostRequirements: DevSetting[];
}

/** Where a devcontainer.json stops being valid JSONC. */
export interface ConfigProblem {
  message: string;
  line: number;
  column: number;
  excerpt: { number: number; text: string }[];
}

export interface DevContainerInfo {
  key: string;
  folder: string;
  configFile: string;
  config: DevConfig | null;
  problem: ConfigProblem | null;
  configMissing: boolean;
  unreadable: string | null;
  /** `python` for `.devcontainer/python/devcontainer.json`. */
  variant: string | null;
  composeProject: string | null;
  service: string | null;
  workspaceFolder: string;
  /** The change timeline's name for it. */
  timelineApp: string;
  /** `vscode-remote://dev-container+…` */
  uri: string;
  openedMs: number | null;
  /** Found from its container's labels, rather than only from a folder opened in Quayside. */
  labeled: boolean;
}

export type DevContainerApp = AppModel & { provider: "devcontainer"; devcontainer: DevContainerInfo };

export interface Found {
  path: string;
  version: string | null;
}

export interface DevTools {
  cli: Found | null;
  node: Found | null;
  code: Found | null;
  /** How Rebuild reaches the engine. */
  via: string | null;
  /** Why Rebuild can't reach the engine. */
  blocked: string | null;
  install: string;
}

export interface OpenPlan {
  uri: string;
  program: string | null;
  args: string[];
  command: string;
}

export type DevAction = "start" | "stop" | "remove" | "rebuild";
export type StepStatus = "running" | "done" | "failed" | "skipped";

export type JobEvent =
  | { kind: "steps"; steps: { id: string; title: string }[] }
  | { kind: "step"; id: string; status: StepStatus; summary: string | null; elapsedMs: number | null }
  | { kind: "log"; lines: string[] };

/** The backend's dev container commands; here rather than in api.ts so they load with the Apps page. */
export const devcontainersApi = {
  list: (engine: EngineKind) => call<DevContainerApp[]>("devcontainers_list", { engine }),
  openFolder: (path: string) => call<string[]>("devcontainer_open_folder", { path }),
  forget: (key: string) => call<boolean>("devcontainer_forget", { key }),
  tools: (engine: EngineKind) => call<DevTools>("devcontainer_tools", { engine }),
  openVsCode: (folder: string, config: string, workspace: string) => call<OpenPlan>("devcontainer_open_vscode", { folder, config, workspace }),
  configText: (path: string) => call<string>("devcontainer_config_text", { path }),
  /** Runs as job `jobId` (job_cancel stops it), reporting steps and output. */
  job: (engine: EngineKind, op: { action: DevAction; key: string; noCache?: boolean }, jobId: string, onEvent: (event: JobEvent) => void) => {
    const channel = new Channel<JobEvent>();
    channel.onmessage = onEvent;
    return call<void>("devcontainer_job", { engine, op, jobId, onEvent: channel });
  },
  terminalOpen: (engine: EngineKind, id: string, sessionId: string, cols: number, rows: number, onEvent: (event: TerminalEvent) => void) => {
    const channel = new Channel<TerminalEvent>();
    channel.onmessage = onEvent;
    return call<void>("devcontainer_terminal_open", { engine, id, sessionId, cols, rows, onEvent: channel });
  },
};

/** Under the Apps list's key, so the engine's container events refresh it with the apps. */
export const devListKey = (engine: EngineKind) => [engine, "apps", "devcontainers"] as const;

/** How often the dev containers are read besides when container events refresh them: a net for what the engine doesn't report, such as an edited devcontainer.json. */
const DEV_EVERY = 60_000;

/** Every dev container, read with the containers poll (`useWithContainersPoll`) once a minute and whenever container events refresh the apps. */
export function useDevContainers() {
  const engine = useActiveKind();
  useWithContainersPoll(devListKey(engine), DEV_EVERY);
  return useQuery({ queryKey: devListKey(engine), queryFn: () => devcontainersApi.list(engine), refetchInterval: DEV_EVERY * 2, staleTime: 5_000 });
}

/** The CLI, Node.js and VS Code, which change rarely, so this is read on demand. */
export function useDevTools(enabled = true) {
  const engine = useActiveKind();
  return useQuery({ queryKey: ["devcontainers", "tools", engine], queryFn: () => devcontainersApi.tools(engine), staleTime: 5 * 60_000, enabled });
}

export const devHref = (dev: Pick<DevContainerApp, "devcontainer">) => `/apps/devcontainer/${encodeURIComponent(dev.devcontainer.key)}`;

export const isDevContainer = (app: AppModel): app is DevContainerApp => app.provider === "devcontainer" && !!(app as Partial<DevContainerApp>).devcontainer;

// ───────────── Reading it ─────────────

/** `ghcr.io/devcontainers/features/node:1` -> `node`. */
export function featureName(id: string): string {
  const last = id.split("/").pop() ?? id;
  return last.replace(/[:@].*$/, "") || id;
}

/** A path inside the dev container's folder, from it: `.devcontainer\Dockerfile`. Others stay whole. */
export function relativeTo(folder: string, path: string): string {
  const windows = /^[a-z]:|^\\\\/i.test(folder);
  const tidy = (p: string) => p.replace(/[\\/]+$/, "");
  const base = tidy(folder);
  const same = (a: string, b: string) => (windows ? a.toLowerCase() === b.toLowerCase() : a === b);
  if (path.length > base.length && same(path.slice(0, base.length), base) && /[\\/]/.test(path[base.length])) return path.slice(base.length + 1);
  return path;
}

/** An image reference without the registry it's well known from: `mcr.microsoft.com/devcontainers/python:3` -> `devcontainers/python:3`. */
export function shortImage(image: string): string {
  return image.replace(/@sha256:[0-9a-f]{12,}$/i, "").replace(/^(docker\.io\/(library\/)?|mcr\.microsoft\.com\/)/, "");
}

/** Where its image comes from, in a few words. */
export function sourceSummary(dev: Pick<DevContainerApp, "devcontainer">): string {
  const info = dev.devcontainer;
  const source = info.config?.source;
  const features = info.config?.features.length ?? 0;
  const plus = (from: string) => (features ? t("devcontainers.sourceSummary.features", { one: "{{source}} + {{count}} feature", other: "{{source}} + {{count}} features" }, { source: from, count: features }) : from);
  switch (source?.kind) {
    case "image":
      return plus(shortImage(source.image));
    case "dockerfile":
      return plus(relativeTo(info.folder, source.dockerfile));
    case "compose":
      // i18n-ignore: a product name, alone or before the service's name
      return source.service ? `Compose · ${source.service}` : "Compose";
    default:
      return info.problem
        ? t("devcontainers.sourceSummary.configError", "devcontainer.json has an error")
        : info.configMissing
          ? t("devcontainers.sourceSummary.configMissing", "devcontainer.json is missing")
          : "";
  }
}

/** Its lamp: the app's, except a dev container that can't be built says so. */
export function devLamp(dev: DevContainerApp): LampSpec {
  const created = dev.workloads.some((w) => w.containers.some((c) => c.containerId));
  if (!created && dev.devcontainer.problem) return { tone: "danger", label: t("devcontainers.devLamp.configError", "Config error"), icon: CircleX };
  if (!created && dev.devcontainer.unreadable) return { tone: "warn", label: t("devcontainers.devLamp.unreadable", "Can't read config"), icon: TriangleExclamationPoint };
  return appLamp(dev);
}

/** What to type to open it from a terminal. */
export const vsCodeCommand = (dev: Pick<DevContainerApp, "devcontainer">) => `code --folder-uri "${dev.devcontainer.uri}"`;

// ───────────── A job in flight ─────────────

export interface RunStep {
  id: string;
  title: string;
  status: StepStatus | "waiting";
  summary: string | null;
  elapsedMs: number | null;
}

/** A Rebuild (or Start, Stop, Remove) as it happens, for the dev container's page. */
export interface DevRun {
  key: string;
  name: string;
  action: DevAction;
  engine: EngineKind;
  jobId: string | null;
  steps: RunStep[];
  log: string[];
  status: "running" | "succeeded" | "failed" | "cancelled";
  error: EngineErrorPayload | null;
  startedAt: number;
}

const MAX_LOG = 400;
let runs: DevRun[] = [];
const listeners = new Set<() => void>();

function publish(next: DevRun[]) {
  runs = next;
  for (const listener of listeners) listener();
}

/** A job event applied to its run. */
export function applyEvent(run: DevRun, event: JobEvent): Partial<DevRun> {
  switch (event.kind) {
    case "steps":
      return { steps: event.steps.map((s) => ({ ...s, status: "waiting", summary: null, elapsedMs: null })) };
    case "step":
      return { steps: run.steps.map((s) => (s.id === event.id ? { ...s, status: event.status, summary: event.summary ?? (event.status === "running" ? s.summary : null), elapsedMs: event.elapsedMs } : s)) };
    case "log":
      return { log: [...run.log, ...event.lines].slice(-MAX_LOG) };
  }
}

/** How a step reads once its run has ended: one still running was cut short, and one waiting never ran. */
export function shownStatus(step: Pick<RunStep, "status">, run: Pick<DevRun, "status">): RunStep["status"] | "cancelled" {
  if (run.status === "running" || run.status === "succeeded") return step.status;
  if (step.status === "running") return run.status === "cancelled" ? "cancelled" : "failed";
  return step.status === "waiting" ? "skipped" : step.status;
}

export const runStore = {
  list: () => runs,
  subscribe(listener: () => void) {
    listeners.add(listener);
    return () => void listeners.delete(listener);
  },
  start(run: Pick<DevRun, "key" | "name" | "action" | "engine">) {
    publish([{ ...run, jobId: null, steps: [], log: [], status: "running", error: null, startedAt: Date.now() }, ...runs.filter((r) => r.key !== run.key)]);
  },
  patch(key: string, change: (r: DevRun) => Partial<DevRun>) {
    publish(runs.map((r) => (r.key === key ? { ...r, ...change(r) } : r)));
  },
  event(key: string, event: JobEvent) {
    runStore.patch(key, (r) => applyEvent(r, event));
  },
  dismiss(key: string) {
    publish(runs.filter((r) => r.key !== key || r.status === "running"));
  },
};

export function useDevRuns(): DevRun[] {
  return useSyncExternalStore(runStore.subscribe, runStore.list, runStore.list);
}

export function useDevRun(key: string | null): DevRun | undefined {
  const all = useDevRuns();
  return key ? all.find((r) => r.key === key) : undefined;
}

/** One Activity line for a step that finished. */
export function stepLine(step: RunStep): string | null {
  const seconds = step.elapsedMs != null && step.elapsedMs >= 100 ? (step.elapsedMs / 1000).toFixed(1) : null;
  if (step.status === "done") return seconds ? t("devcontainers.stepLine.doneTime", "{{step}} ({{seconds}} s)", { step: step.title, seconds }) : step.title;
  if (step.status === "failed")
    return step.summary
      ? t("devcontainers.stepLine.failedWhy", "{{step}} failed: {{summary}}", { step: step.title, summary: step.summary })
      : t("devcontainers.stepLine.failed", "{{step}} failed", { step: step.title });
  return null;
}

// ───────────── Acting on it ─────────────

/** Start, Stop, Remove and Rebuild as Activity jobs; Open in VS Code; opening and forgetting folders. */
export function useDevActions() {
  const engine = useActiveKind();
  const navigate = useNavigate();
  const queryClient = useQueryClient();
  const { runTask, notify } = useActivity();
  const { confirm } = useUi();
  const refresh = () => void queryClient.invalidateQueries({ queryKey: devListKey(engine) });

  const run = (dev: DevContainerApp, action: DevAction, opts: { noCache?: boolean; quiet?: () => boolean; after?: () => void } = {}) => {
    const key = dev.devcontainer.key;
    runStore.start({ key, name: dev.name, action, engine });
    runTask(
      engine,
      t("devcontainers.run.task", { start: "Start {{name}}", stop: "Stop {{name}}", remove: "Remove {{name}}", other: "Rebuild {{name}}" }, { select: action, name: dev.name }),
      (jobId, onOutput) => {
        runStore.patch(key, () => ({ jobId }));
        return devcontainersApi
          .job(engine, { action, key, noCache: !!opts.noCache }, jobId, (event) => {
            runStore.event(key, event);
            if (event.kind === "log") event.lines.forEach(onOutput);
            if (event.kind === "step") {
              const step = runStore.list().find((r) => r.key === key)?.steps.find((s) => s.id === event.id);
              const line = step && stepLine(step);
              if (line) onOutput(line);
            }
          })
          .then(
            () => runStore.patch(key, () => ({ status: "succeeded" })),
            (error: EngineErrorPayload) => {
              runStore.patch(key, () => ({ status: error.code === "cancelled" ? "cancelled" : "failed", error }));
              throw error;
            },
          );
      },
      {
        title: t("devcontainers.run.done", { start: "Started {{name}}", stop: "Stopped {{name}}", remove: "Removed {{name}}", other: "Rebuilt {{name}}" }, { select: action, name: dev.name }),
        action: action === "remove" ? undefined : { label: t("devcontainers.run.view", "View Dev Container"), href: devHref(dev) },
        invalidate: ["apps", "containers"],
        quiet: opts.quiet,
        quietFailure: opts.quiet,
        after: opts.after,
      },
    );
  };

  /** Its container (Compose: its containers) goes; the folder and its devcontainer.json stay. */
  const remove = async (dev: DevContainerApp, after?: () => void) => {
    const info = dev.devcontainer;
    const compose = !!info.composeProject;
    const again =
      info.openedMs != null
        ? t("devcontainers.remove.againListed", "It stays listed here, and Rebuild creates it again.")
        : t("devcontainers.remove.againOpen", "Open it in VS Code, or open its folder here, to create it again.");
    const ok = await confirm({
      title: compose ? t("devcontainers.remove.titleContainers", "Remove {{name}}'s containers?", { name: dev.name }) : t("devcontainers.remove.titleContainer", "Remove {{name}}'s container?", { name: dev.name }),
      body: compose
        ? t("devcontainers.remove.bodyContainers", "Its containers and network are deleted. Volumes keep their data, and your folder and its devcontainer.json stay. {{again}}", { again })
        : t("devcontainers.remove.bodyContainer", "Its container is deleted, with anything changed inside it outside {{folder}}. Your folder and its devcontainer.json stay. {{again}}", { folder: info.workspaceFolder, again }),
      confirmLabel: compose ? t("devcontainers.remove.confirmContainers", "Remove Containers") : t("devcontainers.remove.confirmContainer", "Remove Container"),
    });
    if (ok) run(dev, "remove", { after });
  };

  const openInVsCode = async (dev: DevContainerApp) => {
    const info = dev.devcontainer;
    try {
      await devcontainersApi.openVsCode(info.folder, info.configFile, info.workspaceFolder);
      notify(
        {
          tone: "ok",
          title: t("devcontainers.openVsCode.opening", "Opening {{name}} in VS Code", { name: dev.name }),
          description: dev.workloads.some((w) => w.containers.some((c) => c.containerId))
            ? t("devcontainers.openVsCode.newWindow", "It opens in a new window.")
            : t("devcontainers.openVsCode.buildsFirst", "VS Code builds the container first, then opens it in a new window."),
        },
        "info",
      );
    } catch (e) {
      notify(
        {
          tone: "danger",
          title: t("devcontainers.openVsCode.failed", "Couldn't open {{name}} in VS Code", { name: dev.name }),
          description: (e as EngineErrorPayload).message,
          action: { label: t("devcontainers.openVsCode.copyCommand", "Copy Command"), run: () => copyCommand(dev) },
        },
        "failure",
      );
    }
  };

  /** Opens a folder's dev containers and goes to the first. Returns whether it had any. */
  const openFolder = async (path?: string, quiet = false): Promise<boolean> => {
    const picked = path ?? (await open({ directory: true, multiple: false, title: t("devcontainers.openFolder.title", "Open a Folder with a Dev Container") }).then((p) => (typeof p === "string" ? p : null)));
    if (!picked) return false;
    try {
      const keys = await devcontainersApi.openFolder(picked);
      refresh();
      if (keys[0]) navigate(`/apps/devcontainer/${encodeURIComponent(keys[0])}`);
      return true;
    } catch (e) {
      if (!quiet) notify({ tone: "danger", title: t("devcontainers.openFolder.failed", "Quayside can't open that as a dev container"), description: (e as EngineErrorPayload).message }, "failure");
      return false;
    }
  };

  const forget = async (dev: DevContainerApp) => {
    try {
      await devcontainersApi.forget(dev.devcontainer.key);
      refresh();
    } catch (e) {
      notify({ tone: "danger", title: t("devcontainers.forget.failed", "Couldn't forget {{name}}", { name: dev.name }), description: (e as EngineErrorPayload).message }, "failure");
    }
  };

  const copyCommand = (dev: DevContainerApp) =>
    void navigator.clipboard.writeText(vsCodeCommand(dev)).then(() => notify({ tone: "ok", title: t("devcontainers.copyCommand.copied", "Copied the VS Code command"), description: t("devcontainers.copyCommand.paste", "Paste it in a terminal to open the dev container.") }, "info"));

  return { run, remove, openInVsCode, openFolder, forget, copyCommand };
}

/** The lamp while an action runs on it: the step it's on, for a Rebuild. */
export function busyLamp(run: DevRun | undefined): LampSpec | null {
  if (!run || run.status !== "running") return null;
  const step = run.steps.find((s) => s.status === "running");
  const label = step
    ? t("devcontainers.busyLamp.step", "{{step}}…", { step: step.title })
    : t("devcontainers.busyLamp.action", { start: "Starting…", stop: "Stopping…", remove: "Removing…", other: "Rebuilding…" }, { select: run.action });
  return { tone: "info", label, icon: LoaderCircle, spin: true };
}
