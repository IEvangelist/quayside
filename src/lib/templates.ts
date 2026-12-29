/**
 * Templates (src-tauri/src/templates, docs/specs/w1-templates.md): the catalog Quayside launches
 * from, the launches it remembers, and the in-flight launches the Templates page and its dialog follow.
 * The catalog comes from the backend when the page opens; it isn't part of any bundle.
 */
import { Channel } from "@tauri-apps/api/core";
import { useQuery } from "@tanstack/react-query";
import { useSyncExternalStore } from "react";
import { call, type Container, type EngineErrorPayload, type EngineKind, type PullProgress } from "./api";
import { useActiveKind } from "./engine";
import { t } from "./i18n";

export type TemplateIcon =
  | "database"
  | "server"
  | "leaf"
  | "zap"
  | "rabbit"
  | "logs"
  | "radio-tower"
  | "mail"
  | "archive"
  | "key"
  | "cloud"
  | "cloud-cog"
  | "dashboard"
  | "activity"
  | "chart"
  | "layers";

export interface TemplateValue {
  id: string;
  label: string;
  secret: boolean;
  /** Fixed text, made for each launch, or typed in by the person launching it. */
  kind: "fixed" | "generated" | "input";
  /** A fixed value that isn't secret. */
  value?: string;
  input?: { placeholder?: string; help: string; link?: string };
}

export interface TemplatePort {
  id: string;
  label: string;
  /** The port inside the container; `null` when it's the same as the one published. */
  container: number | null;
  preferred: number;
  protocol: string;
}

export interface License {
  name: string;
  url: string;
}

export type Template = {
  id: string;
  name: string;
  category: string;
  icon: TemplateIcon;
  summary: string;
  description: string;
  kind: "container" | "stack";
  /** The images it runs, as people read them. */
  images: string[];
  platforms: string[];
  /** "x64 and Arm". */
  platformsText: string;
  /** Bytes to download on this computer. */
  size: number | null;
  memory: string | null;
  /** False when clients need no credentials. */
  auth: boolean;
  values: TemplateValue[];
  ports: TemplatePort[];
  /** Volume ids for a container; the Compose file's volumes for a stack. */
  volumes: string[];
  web: boolean;
  /** Its licenses must be accepted before it launches. */
  accept: boolean;
  licenses: License[];
  docs: string;
} & ({ support: "available" } | { support: "unsupported"; reason: string });

export interface Catalog {
  /** This computer's architecture: amd64 or arm64. */
  arch: string;
  categories: { id: string; name: string }[];
  templates: Template[];
}

export interface PlannedPort {
  id: string;
  label: string;
  host: number;
  container: number;
  preferred: number;
  protocol: string;
}

export interface LaunchPlan {
  template: string;
  engine: EngineKind;
  /** A free name to start from. */
  name: string;
  ports: PlannedPort[];
  volumes: string[];
  /** Images it would download; empty when the engine has them all. */
  downloads: string[];
  acceptedMs: number | null;
  taken: string[];
  takenVolumes: string[];
}

export interface LaunchRequest {
  template: string;
  name: string;
  ports: Record<string, number>;
  keepData: boolean;
  expose: boolean;
  acceptLicenses: boolean;
  inputs: Record<string, string>;
}

export type StepStatus = "running" | "done" | "warn" | "failed" | "skipped";

export type LaunchEvent =
  | { kind: "steps"; steps: { id: string; title: string }[] }
  | { kind: "step"; id: string; status: StepStatus; summary: string | null; elapsedMs: number | null }
  | { kind: "pull"; step: string; progress: PullProgress }
  | { kind: "log"; line: string };

export interface Launch {
  id: string;
  template: string;
  templateName: string;
  icon: TemplateIcon;
  name: string;
  engine: EngineKind;
  kind: "container" | "app";
  containerId: string | null;
  /** 127.0.0.1, or 0.0.0.0 when it's reachable from other devices. */
  bind: string;
  ports: { id: string; label: string; host: number; container: number; protocol: string }[];
  volumes: string[];
  values: { id: string; label: string; value: string | null; secret: boolean }[];
  /** With their secrets masked. */
  connections: { label: string; value: string; secret: boolean }[];
  open: { url: string; secret: boolean } | null;
  auth: boolean;
  createdMs: number;
  /** For the launch that just finished: whether it said it was ready in time. */
  ready?: boolean;
}

export interface Revealed {
  values: { key: string; value: string }[];
  connections: { key: string; value: string }[];
  open: string | null;
}

export const templatesApi = {
  catalog: (engine: EngineKind) => call<Catalog>("templates_catalog", { engine }),
  plan: (engine: EngineKind, template: string) => call<LaunchPlan>("templates_plan", { engine, template }),
  /** Launches as job `jobId` (job_cancel stops it), reporting each step. */
  launch: (engine: EngineKind, request: LaunchRequest, jobId: string, onEvent: (event: LaunchEvent) => void) => {
    const channel = new Channel<LaunchEvent>();
    channel.onmessage = onEvent;
    return call<Launch>("templates_launch", { engine, request, jobId, onEvent: channel });
  },
  launches: (engine: EngineKind) => call<Launch[]>("templates_launches", { engine }),
  reveal: (engine: EngineKind, launch: string) => call<Revealed>("templates_reveal", { engine, launch }),
  remove: (engine: EngineKind, launch: string, deleteData: boolean) => call<void>("templates_remove", { engine, launch, deleteData }),
};

export const catalogKey = (engine: EngineKind) => [engine, "templates-catalog"];
export const launchesKey = (engine: EngineKind) => [engine, "templates-launches"];

/** The catalog never changes while Quayside runs, so it's read once per engine. */
export function useTemplateCatalog() {
  const engine = useActiveKind();
  return useQuery({ queryKey: catalogKey(engine), queryFn: () => templatesApi.catalog(engine), staleTime: Infinity });
}

/** Launches change only when someone launches or removes one, which refreshes them; nothing polls. */
export function useLaunches() {
  const engine = useActiveKind();
  return useQuery({ queryKey: launchesKey(engine), queryFn: () => templatesApi.launches(engine), staleTime: 30_000 });
}

// ───────────── Names and volumes ─────────────

/** Why `name` can't name a launch, matching `plan::name_problem` in the backend. */
export function nameProblem(name: string): string | null {
  const ok = name.length >= 1 && name.length <= 40 && /^[a-z0-9]/.test(name) && !name.endsWith("-") && /^[a-z0-9-]+$/.test(name);
  return ok ? null : t("templates.nameProblem.format", "Use up to 40 lowercase letters, digits and hyphens, starting with a letter or digit.");
}

/** The volumes a launch named `name` keeps its data in, as the backend names them. */
export function volumeNames(t: Pick<Template, "kind" | "volumes">, name: string): string[] {
  return t.volumes.map((v) => (t.kind === "stack" ? `${name}_${v}` : `${name}-${v}`));
}

/** Why `name` is taken for `template`, as the dialog says it while someone types. */
export function takenProblem(template: Pick<Template, "kind" | "volumes">, plan: Pick<LaunchPlan, "taken" | "takenVolumes">, name: string): string | null {
  const format = nameProblem(name);
  if (format) return format;
  if (plan.taken.includes(name)) return t("templates.takenProblem.name", "{{name}} is already a container or app here. Choose another name.", { name });
  const volume = volumeNames(template, name).find((v) => plan.takenVolumes.includes(v));
  return volume ? t("templates.takenProblem.volume", "A volume named {{volume}} is already here, from an earlier launch. Choose another name, or remove that volume.", { volume }) : null;
}

/** Why a typed port won't do, if it won't. Empty means Quayside picks a free one. */
export function portProblem(text: string, others: number[]): string | null {
  if (!text.trim()) return null;
  if (!/^\d{1,5}$/.test(text.trim())) return t("templates.portProblem.notNumber", "Enter a port number, or leave it empty for any free port.");
  const port = Number(text);
  if (port < 1024 || port > 65535) return t("templates.portProblem.range", "Use a port from 1024 to 65535.");
  if (others.includes(port)) return t("templates.portProblem.twice", "Port {{port}} is used twice.", { port: String(port) });
  return null;
}

// ───────────── The catalog as the page lists it ─────────────

export interface CategoryGroup {
  id: string;
  name: string;
  templates: Template[];
}

/** The catalog by category, in the catalog's order, keeping templates that match `query`. */
export function groupTemplates(catalog: Catalog, query: string): CategoryGroup[] {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  const categoryName = (id: string) => catalog.categories.find((c) => c.id === id)?.name ?? id;
  const matches = (t: Template) => {
    const text = [t.name, t.summary, t.description, categoryName(t.category), t.id, ...t.images].join(" ").toLowerCase();
    return words.every((w) => text.includes(w));
  };
  return catalog.categories
    .map((c) => ({ id: c.id, name: c.name, templates: catalog.templates.filter((t) => t.category === c.id && matches(t)) }))
    .filter((g) => g.templates.length > 0);
}

/** Whether a template's images run on this computer. */
export function runsHere(t: Template, arch: string): boolean {
  return t.platforms.includes(`linux/${arch}`);
}

// ───────────── A launch's state ─────────────

export type LaunchState = "running" | "healthy" | "starting" | "unhealthy" | "partial" | "stopped" | "gone";

/** A launch's state from the containers the engine lists: no polling of its own. */
export function launchState(launch: Pick<Launch, "kind" | "name" | "containerId">, containers: Container[]): LaunchState {
  const mine =
    launch.kind === "app"
      ? containers.filter((c) => c.composeProject === launch.name)
      : containers.filter((c) => (launch.containerId && (c.id.startsWith(launch.containerId) || launch.containerId.startsWith(c.id))) || c.name === launch.name);
  if (mine.length === 0) return "gone";
  const running = mine.filter((c) => c.state === "running");
  if (running.length === 0) return "stopped";
  if (running.length < mine.length) return "partial";
  if (running.some((c) => c.health === "unhealthy")) return "unhealthy";
  if (running.some((c) => c.health === "starting")) return "starting";
  return running.every((c) => c.health === "healthy") ? "healthy" : "running";
}

// ───────────── Launches in flight ─────────────

export interface Step {
  id: string;
  title: string;
  status: StepStatus | "waiting";
  summary: string | null;
  elapsedMs: number | null;
  /** The latest output line while it runs, such as Compose starting a service. */
  last?: string;
}

export interface Flight {
  key: string;
  /** The Activity job, once it has started. */
  jobId: string | null;
  engine: EngineKind;
  template: string;
  name: string;
  steps: Step[];
  pulls: Record<string, PullProgress>;
  log: string[];
  status: "running" | "succeeded" | "failed" | "cancelled";
  error: EngineErrorPayload | null;
  launch: Launch | null;
  startedAt: number;
  /** A dialog on screen shows it, so finishing needs no toast. */
  watched: number;
}

const MAX_LOG = 200;
let flights: Flight[] = [];
const listeners = new Set<() => void>();

function publish(next: Flight[]) {
  flights = next;
  for (const listener of listeners) listener();
}

function patch(key: string, change: (f: Flight) => Partial<Flight>) {
  publish(flights.map((f) => (f.key === key ? { ...f, ...change(f) } : f)));
}

/** A launch event applied to its flight. */
export function applyEvent(f: Flight, event: LaunchEvent): Partial<Flight> {
  switch (event.kind) {
    case "steps":
      return { steps: event.steps.map((s) => ({ id: s.id, title: s.title, status: "waiting", summary: null, elapsedMs: null })) };
    case "step":
      return { steps: f.steps.map((s) => (s.id === event.id ? { ...s, status: event.status, summary: event.summary, elapsedMs: event.elapsedMs } : s)) };
    case "pull":
      return { pulls: { ...f.pulls, [event.step]: event.progress } };
    case "log":
      return { log: [...f.log, event.line].slice(-MAX_LOG), steps: f.steps.map((s) => (s.status === "running" ? { ...s, last: event.line.trim() } : s)) };
  }
}

/** How a step reads once its launch has ended: one still running was cut short, and one waiting never ran. */
export function shownStatus(step: Pick<Step, "status">, flight: Pick<Flight, "status">): Step["status"] | "cancelled" {
  if (flight.status === "running" || flight.status === "succeeded") return step.status;
  if (step.status === "running") return flight.status === "cancelled" ? "cancelled" : "failed";
  return step.status === "waiting" ? "skipped" : step.status;
}

/** One Activity line for a step that finished. */
export function stepLine(step: Step): string | null {
  const seconds = step.elapsedMs != null ? (step.elapsedMs / 1000).toFixed(1) : null;
  switch (step.status) {
    case "done":
      return seconds ? t("templates.stepLine.doneTime", "{{step}} ({{seconds}} s)", { step: step.title, seconds }) : step.title;
    case "warn":
      return seconds
        ? t("templates.stepLine.warnTime", "{{step}} ({{seconds}} s): {{summary}}", { step: step.title, seconds, summary: step.summary ?? "" })
        : t("templates.stepLine.summary", "{{step}}: {{summary}}", { step: step.title, summary: step.summary ?? "" });
    case "skipped":
      return step.summary != null ? t("templates.stepLine.summary", "{{step}}: {{summary}}", { step: step.title, summary: step.summary }) : t("templates.stepLine.skipped", "{{step}}: skipped", { step: step.title });
    case "failed":
      return seconds ? t("templates.stepLine.failedTime", "{{step}} failed ({{seconds}} s)", { step: step.title, seconds }) : t("templates.stepLine.failed", "{{step}} failed", { step: step.title });
    default:
      return null;
  }
}

export const flightStore = {
  list: () => flights,
  subscribe(listener: () => void) {
    listeners.add(listener);
    return () => void listeners.delete(listener);
  },
  start(f: Omit<Flight, "steps" | "pulls" | "log" | "status" | "error" | "launch" | "watched" | "jobId" | "startedAt">): Flight {
    const flight: Flight = { ...f, jobId: null, steps: [], pulls: {}, log: [], status: "running", error: null, launch: null, startedAt: Date.now(), watched: 0 };
    publish([flight, ...flights.filter((x) => x.status === "running" || x.key !== f.key)]);
    return flight;
  },
  patch,
  event(key: string, event: LaunchEvent) {
    patch(key, (f) => applyEvent(f, event));
  },
  watch(key: string, on: boolean) {
    patch(key, (f) => ({ watched: Math.max(0, f.watched + (on ? 1 : -1)) }));
  },
  /** Drops finished flights, keeping those still running. */
  clearFinished() {
    publish(flights.filter((f) => f.status === "running"));
  },
  /** Forgets one finished flight. */
  dismiss(key: string) {
    publish(flights.filter((f) => f.key !== key || f.status === "running"));
  },
  get: (key: string) => flights.find((f) => f.key === key),
};

export function useFlights(): Flight[] {
  return useSyncExternalStore(flightStore.subscribe, flightStore.list, flightStore.list);
}

export function useFlight(key: string | null): Flight | undefined {
  const all = useFlights();
  return key ? all.find((f) => f.key === key) : undefined;
}
