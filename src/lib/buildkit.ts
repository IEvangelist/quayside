/**
 * Bake, builders and BuildKit's history (src-tauri/src/buildkit, docs/specs/w2-builds-bake.md):
 * reading Bake definitions and running them, making and managing builders, and the builds
 * BuildKit recorded. Runs are kept here while they go, so the Bake page shows one it didn't start.
 */
import { Channel } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useSyncExternalStore } from "react";
import { useActivity } from "./activity";
import { call, type Builder, type BuildProgress, type BuildRecord, type BuildStatus, type EngineErrorPayload, type EngineInfo, type EngineKind, supportOf } from "./api";
import { depthColumns } from "./graph";
import { t } from "./i18n";
import { formatList } from "./lists";
import type { StepStatus, TraceVerdict } from "./netdiag";

// ───────────── Bake ─────────────

export type BakeFileKind = "hcl" | "json" | "compose";

export interface FoundFile {
  path: string;
  name: string;
  kind: BakeFileKind;
}

export interface BakeFolder {
  folder: string;
  files: FoundFile[];
}

/** A folder, and the definition files in it to read; Bake's own files there when none. */
export interface BakeSource {
  folder: string;
  files: string[];
}

export interface BakeTarget {
  name: string;
  description: string | null;
  context: string;
  contextPath: string | null;
  dockerfile: string | null;
  dockerfilePath: string | null;
  dockerfileInline: string | null;
  tags: string[];
  args: { key: string; value: string | null }[];
  /** The Dockerfile stage it builds. */
  stage: string | null;
  platforms: string[];
  contexts: { name: string; source: string; target: string | null }[];
  dependsOn: string[];
  cacheFrom: string[];
  cacheTo: string[];
  outputs: string[];
  secrets: string[];
  network: string | null;
  noCache: boolean;
  pull: boolean;
  groups: string[];
}

export interface BakeGroup {
  name: string;
  description: string | null;
  members: string[];
  targets: string[];
}

export interface BakeDefinition {
  folder: string;
  files: string[];
  targets: BakeTarget[];
  groups: BakeGroup[];
  variables: { name: string; value: string | null; description: string | null }[];
  defaultTargets: string[];
  notes: string[];
  tookMs: number;
}

export interface RunOptions {
  builder?: string | null;
  noCache: boolean;
  pull: boolean;
}

export interface BakeRequest {
  source: BakeSource;
  /** Targets or groups; none builds the default group. */
  targets: string[];
  options: RunOptions;
}

export interface TargetRun {
  name: string;
  /** Its record in the build history. */
  build: string;
  status: BuildStatus;
  progress: BuildProgress;
}

export interface RunReport {
  run: string;
  targets: TargetRun[];
  error: string | null;
  finished: boolean;
}

// ───────────── Builders ─────────────

export interface RemoteTls {
  caCert: string;
  cert?: string | null;
  key?: string | null;
  serverName?: string | null;
}

export type NewDriver =
  | { kind: "dockerContainer"; image?: string | null }
  | { kind: "remote"; endpoint: string; tls?: RemoteTls | null }
  | { kind: "kubernetes"; namespace?: string | null; replicas?: number | null };

export interface NewBuilder {
  name: string;
  driver: NewDriver;
  platforms: string[];
  /** Loads what it builds into the engine. */
  load: boolean;
  makeDefault: boolean;
}

/** A command making a builder runs, shown before it does. */
export interface Planned {
  command: string;
  does: string;
}

export interface SetupStep {
  id: string;
  title: string;
  status: StepStatus;
  summary: string;
  explanation: string | null;
  evidence: { command: string; output: string }[];
  elapsedMs: number | null;
}

export interface SetupReport {
  name: string;
  steps: SetupStep[];
  verdict: TraceVerdict | null;
  /** Whether the builder exists now. */
  created: boolean;
  builder: Builder | null;
}

// ───────────── BuildKit history ─────────────

export interface HistoryAbility {
  list: boolean;
  inspect: boolean;
  export: boolean;
  remove: boolean;
  import: boolean;
  reason: string | null;
  importReason: string | null;
}

export interface HistoryRecord {
  /** `builder/node/id`. */
  reference: string;
  id: string;
  name: string | null;
  /** completed, running, error or canceled. */
  status: string;
  createdMs: number | null;
  completedMs: number | null;
  totalSteps: number;
  completedSteps: number;
  cachedSteps: number;
}

export interface HistoryList {
  ability: HistoryAbility;
  records: HistoryRecord[];
  more: boolean;
}

export interface HistoryDetail {
  id: string;
  name: string | null;
  context: string | null;
  dockerfile: string | null;
  target: string | null;
  platforms: string[];
  namedContexts: { key: string; value: string }[];
  buildArgs: { key: string; value: string }[];
  labels: { key: string; value: string }[];
  status: string;
  startedMs: number | null;
  completedMs: number | null;
  durationMs: number | null;
  totalSteps: number;
  completedSteps: number;
  cachedSteps: number;
  imageResolveMode: string | null;
  vcsRepository: string | null;
  vcsRevision: string | null;
  materials: { uri: string; digests: string[] }[];
  attachments: { digest: string; platform: string | null; kind: string }[];
  error: { message: string; step: string | null; logs: string[]; source: string | null } | null;
}

function channel<T>(on: (value: T) => void) {
  const c = new Channel<T>();
  c.onmessage = on;
  return c;
}

export const buildkitApi = {
  bakeFiles: (path: string) => call<BakeFolder>("bake_files", { path }),
  bakeRead: (engine: EngineKind, source: BakeSource) => call<BakeDefinition>("bake_read", { engine, source }),
  bakeRun: (engine: EngineKind, request: BakeRequest, jobId: string, onProgress: (r: RunReport) => void) =>
    call<RunReport>("bake_run", { engine, request, jobId, onProgress: channel(onProgress) }),
  builderPlan: (engine: EngineKind, spec: NewBuilder) => call<Planned[]>("builder_plan", { engine, spec }),
  builderCreate: (engine: EngineKind, spec: NewBuilder, jobId: string, onReport: (r: SetupReport) => void) =>
    call<SetupReport>("builder_create", { engine, spec, jobId, onReport: channel(onReport) }),
  builderStart: (engine: EngineKind, name: string, jobId: string, onOutput: (line: string) => void) =>
    call<void>("builder_start", { engine, name, jobId, onOutput: channel(onOutput) }),
  builderStop: (engine: EngineKind, name: string) => call<void>("builder_stop", { engine, name }),
  builderUse: (engine: EngineKind, name: string) => call<void>("builder_use", { engine, name }),
  builderRemove: (engine: EngineKind, name: string) => call<void>("builder_remove", { engine, name }),
  history: (engine: EngineKind, builder: string | null) => call<HistoryList>("buildkit_history", { engine, builder }),
  historyInspect: (engine: EngineKind, builder: string | null, id: string) => call<HistoryDetail>("buildkit_history_inspect", { engine, builder, id }),
  historyExport: (engine: EngineKind, builder: string | null, ids: string[], path: string) => call<void>("buildkit_history_export", { engine, builder, ids, path }),
  historyImport: (engine: EngineKind, path: string) => call<string | null>("buildkit_history_import", { engine, path }),
  historyRemove: (engine: EngineKind, builder: string | null, id: string) => call<void>("buildkit_history_remove", { engine, builder, id }),
};

/** Why a feature isn't here, or null when it is. */
export function unsupportedReason(info: EngineInfo | undefined, feature: string): string | null {
  const s = supportOf(info, feature);
  return s?.support === "unsupported" ? s.reason : null;
}

// ───────────── Bake runs, kept while they go ─────────────

export interface BakeRunState {
  jobId: string;
  engine: EngineKind;
  key: string;
  /** What was asked for, for the page to say. */
  asked: string[];
  report: RunReport | null;
  status: "running" | "succeeded" | "failed" | "cancelled";
  error: EngineErrorPayload | null;
  startedMs: number;
}

/** A source's key: its folder and the files read, so one page follows one definition's runs. */
export const sourceKey = (s: BakeSource) => [s.folder, ...s.files].join("\u0000").toLowerCase();

const runs = new Map<string, BakeRunState>();
const listeners = new Set<() => void>();
let version = 0;
const emit = () => {
  version++;
  for (const l of listeners) l();
};

export const bakeRuns = {
  get: (key: string) => runs.get(key) ?? null,
  set(key: string, state: BakeRunState) {
    runs.set(key, state);
    emit();
  },
  patch(key: string, jobId: string, patch: Partial<BakeRunState>) {
    const current = runs.get(key);
    if (!current || current.jobId !== jobId) return;
    runs.set(key, { ...current, ...patch });
    emit();
  },
  subscribe(listener: () => void) {
    listeners.add(listener);
    return () => listeners.delete(listener);
  },
};

/** The latest run of a definition, as it goes. */
export function useBakeRun(key: string): BakeRunState | null {
  useSyncExternalStore(bakeRuns.subscribe, () => version);
  return bakeRuns.get(key);
}

/** A line for Activity when a target's state changes: "web: step 2 of 4, RUN npm ci". */
export function runLine(previous: RunReport | null, next: RunReport): string[] {
  const lines: string[] = [];
  for (const target of next.targets) {
    const before = previous?.targets.find((p) => p.name === target.name);
    const step = target.progress.steps.findLast((s) => s.status === "running");
    const was = before?.progress.steps.findLast((s) => s.status === "running");
    if (target.status !== before?.status && target.status !== "running")
      lines.push(
        t(
          "buildkit.runLine.status",
          { running: "{{name}}: building", succeeded: "{{name}}: built", failed: "{{name}}: failed", cancelled: "{{name}}: stopped", other: "{{name}}: cut short" },
          { select: target.status, name: target.name },
        ),
      );
    else if (step && (step.index !== was?.index || step.stage !== was?.stage))
      lines.push(t("buildkit.runLine.step", "{{name}}: step {{index}} of {{total}}, {{instruction}}", { name: target.name, index: step.index, total: step.total, instruction: step.instruction }));
  }
  return lines;
}

// ───────────── Recent Bake files ─────────────

/** A definition opened before, for the Builds page to offer again. */
export interface RecentBake {
  folder: string;
  files: string[];
  targets: number;
  groups: number;
  openedMs: number;
}

const RECENT_KEY = "quayside.bake.recent";
const RECENT_MAX = 6;

export function recentBakes(): RecentBake[] {
  try {
    const parsed: unknown = JSON.parse(localStorage.getItem(RECENT_KEY) ?? "[]");
    if (!Array.isArray(parsed)) return [];
    return parsed
      .filter((r): r is RecentBake => !!r && typeof r === "object" && typeof r.folder === "string" && Array.isArray(r.files) && r.files.every((f: unknown) => typeof f === "string"))
      .map((r) => ({ folder: r.folder, files: r.files, targets: Number(r.targets) || 0, groups: Number(r.groups) || 0, openedMs: Number(r.openedMs) || 0 }))
      .slice(0, RECENT_MAX);
  } catch {
    return [];
  }
}

export function rememberBake(def: BakeDefinition, files: string[]) {
  const key = sourceKey({ folder: def.folder, files });
  const entry: RecentBake = { folder: def.folder, files, targets: def.targets.length, groups: def.groups.length, openedMs: Date.now() };
  const rest = recentBakes().filter((r) => sourceKey(r) !== key);
  localStorage.setItem(RECENT_KEY, JSON.stringify([entry, ...rest].slice(0, RECENT_MAX)));
}

export function forgetBake(r: Pick<RecentBake, "folder" | "files">) {
  const key = sourceKey(r);
  localStorage.setItem(RECENT_KEY, JSON.stringify(recentBakes().filter((x) => sourceKey(x) !== key)));
}

// ───────────── Pure helpers ─────────────

const BAKE_NAMES = /^(docker-bake(\.override)?\.(hcl|json)|(docker-)?compose\.ya?ml)$/i;

/** Whether a dropped or chosen file is one Bake reads by name. */
export const isBakeFile = (path: string) => BAKE_NAMES.test(path.split(/[\\/]/).pop() ?? "");

export const folderOf = (path: string) => path.replace(/[\\/][^\\/]*$/, "");
export const baseName = (path: string) => path.split(/[\\/]/).filter(Boolean).pop() ?? path;

/** The Bake page for a definition, with targets already chosen. */
export function bakeHref(source: BakeSource, targets: string[] = []) {
  const p = new URLSearchParams({ folder: source.folder });
  for (const f of source.files) p.append("file", f);
  if (targets.length) p.set("targets", targets.join(","));
  return `/builds/bake?${p.toString()}`;
}

/** Opens a Bake file, or a folder with one, on the Bake page. */
export async function chooseBake(directory: boolean, navigate: (to: string) => void) {
  const picked = await open(
    directory
      ? { directory: true, title: t("buildkit.bakePicker.folder", "Choose a folder with a Bake file") }
      : { directory: false, title: t("buildkit.bakePicker.file", "Choose a Bake file"), filters: [{ name: t("buildkit.bakePicker.filter", "Bake files"), extensions: ["hcl", "json", "yml", "yaml"] }] },
  );
  if (typeof picked !== "string") return;
  navigate(bakeHref(directory ? { folder: picked, files: [] } : { folder: folderOf(picked), files: [picked] }));
}

/** A Bake target's build, run again on its own, the way its run built it. */
export function rebakeRequest(r: Pick<BuildRecord, "bake" | "spec">): BakeRequest {
  const o = r.bake!;
  return { source: { folder: o.folder, files: o.files }, targets: [o.target], options: { builder: o.builder ?? null, noCache: r.spec.noCache, pull: r.spec.pull } };
}

/** Every target a run of `chosen` builds, groups expanded and what they build on first, as Bake does. */
export function runTargets(def: BakeDefinition, chosen: string[]): string[] {
  const wanted = chosen.length === 0 ? def.defaultTargets : chosen.flatMap((n) => def.groups.find((g) => g.name === n)?.targets ?? [n]);
  const out: string[] = [];
  const seen = new Set<string>();
  const visit = (name: string) => {
    if (seen.has(name)) return;
    seen.add(name);
    const t = def.targets.find((x) => x.name === name);
    if (!t) return;
    t.dependsOn.forEach(visit);
    out.push(name);
  };
  wanted.forEach(visit);
  return out;
}

export interface BakeNode {
  name: string;
  x: number;
  y: number;
  w: number;
  h: number;
}

export const NODE_W = 248;
export const NODE_H = 120;
const GAP_X = 96;
const GAP_Y = 28;
const PAD = 24;

/**
 * Targets in columns by what they build on: a target sits one column right of the deepest target
 * its `target:` contexts name, and the rows in a column follow the order of what feeds them, so
 * edges cross as little as they can.
 */
export function layoutBake(def: BakeDefinition): { nodes: BakeNode[]; edges: { from: string; to: string }[]; width: number; height: number } {
  const depth = depthColumns(def.targets.map((t) => ({ id: t.name, deps: t.dependsOn })));
  const columns: string[][] = [];
  for (const t of def.targets) (columns[depth.get(t.name) ?? 0] ??= []).push(t.name);
  const row = new Map<string, number>();
  columns.forEach((names, c) => {
    if (c > 0) {
      const score = (n: string) => {
        const deps = def.targets.find((t) => t.name === n)?.dependsOn.filter((d) => row.has(d)) ?? [];
        return deps.length ? deps.reduce((s, d) => s + row.get(d)!, 0) / deps.length : Number.MAX_SAFE_INTEGER;
      };
      names.sort((a, b) => score(a) - score(b) || a.localeCompare(b));
    }
    names.forEach((n, i) => row.set(n, i));
  });
  const tallest = Math.max(1, ...columns.map((c) => c?.length ?? 0));
  const nodes: BakeNode[] = [];
  columns.forEach((names, c) =>
    (names ?? []).forEach((name, i) => {
      // Shorter columns sit centered against the tallest.
      const offset = ((tallest - names.length) * (NODE_H + GAP_Y)) / 2;
      nodes.push({ name, x: PAD + c * (NODE_W + GAP_X), y: PAD + offset + i * (NODE_H + GAP_Y), w: NODE_W, h: NODE_H });
    }),
  );
  const edges = def.targets.flatMap((t) => t.dependsOn.filter((d) => depth.has(d)).map((d) => ({ from: d, to: t.name })));
  const width = PAD * 2 + Math.max(1, columns.length) * NODE_W + Math.max(0, columns.length - 1) * GAP_X;
  const height = PAD * 2 + tallest * NODE_H + (tallest - 1) * GAP_Y;
  return { nodes, edges, width, height };
}

const NAME = /^[A-Za-z0-9][A-Za-z0-9_.-]{0,62}$/;

/** What's wrong with a new builder's name, in the backend's words, or null. */
export function builderNameProblem(name: string, existing: string[]): string | null {
  const n = name.trim();
  if (!n) return t("buildkit.builderName.missing", "Name the builder.");
  if (!NAME.test(n)) return t("buildkit.builderName.invalid", "“{{name}}” isn't a builder name. Use letters, digits, dots, dashes and underscores, starting with a letter or digit.", { name: n });
  if (existing.includes(n)) return t("buildkit.builderName.taken", "There's already a builder called {{name}}. Choose another name.", { name: n });
  return null;
}

/** What's wrong with a remote builder's endpoint, or null. Mirrors `parse_endpoint`. */
export function endpointProblem(text: string): string | null {
  const value = text.trim();
  if (!value) return t("buildkit.endpoint.missing", "Enter where BuildKit answers.");
  const m = /^(tcp|ssh):\/\/(.*)$/.exec(value);
  if (!m) return t("buildkit.endpoint.scheme", "Use tcp://host:port for a BuildKit daemon that listens on TCP, or ssh://user@host for one Quayside reaches over SSH.");
  const rest = m[2].replace(/\/$/, "");
  const host = (h: string) => /^\[[0-9a-fA-F:]+\]$/.test(h) || (!/^[-.]/.test(h) && h.length > 0 && h.split(".").every((l) => /^[A-Za-z0-9-]{1,63}$/.test(l)));
  const port = (p: string) => /^\d{1,5}$/.test(p) && +p > 0 && +p < 65536;
  if (m[1] === "tcp") {
    const at = rest.lastIndexOf(":");
    if (at < 0 || rest.endsWith("]")) return t("buildkit.endpoint.noPort", "Add the port BuildKit listens on, as in tcp://buildkit.example.com:1234.");
    if (!host(rest.slice(0, at))) return t("buildkit.endpoint.badHost", "“{{host}}” isn't a host name or address.", { host: rest.slice(0, at) });
    return port(rest.slice(at + 1)) ? null : t("buildkit.endpoint.badPort", "“{{port}}” isn't a port. Use a number from 1 to 65535.", { port: rest.slice(at + 1) });
  }
  const authority = rest.split("/")[0];
  const at = authority.lastIndexOf("@");
  const user = at >= 0 ? authority.slice(0, at) : null;
  if (user !== null && !/^[A-Za-z0-9._][A-Za-z0-9._-]*$/.test(user)) return t("buildkit.endpoint.badUser", "“{{user}}” isn't a user name for SSH.", { user });
  const hostPort = at >= 0 ? authority.slice(at + 1) : authority;
  const colon = hostPort.startsWith("[") ? hostPort.indexOf("]:") + 1 : hostPort.lastIndexOf(":");
  const h = colon > 0 ? hostPort.slice(0, colon) : hostPort;
  if (!host(h)) return t("buildkit.endpoint.badHost", "“{{host}}” isn't a host name or address.", { host: h });
  if (colon > 0 && !port(hostPort.slice(colon + 1))) return t("buildkit.endpoint.badPort", "“{{port}}” isn't a port. Use a number from 1 to 65535.", { port: hostPort.slice(colon + 1) });
  return null;
}

/** What's wrong with a cache's location, or null. Saving allows a folder that doesn't exist yet. */
export function cacheProblem(cache: { kind: "local" | "registry" | "inline"; location: string }): string | null {
  const l = cache.location.trim();
  if (cache.kind === "inline") return null;
  if (!l) return cache.kind === "local" ? t("buildkit.cache.noFolder", "Choose a folder for the cache.") : t("buildkit.cache.noReference", "Enter the image reference the cache lives at.");
  if (cache.kind === "local") return /^([A-Za-z]:[\\/]|\\\\|\/)/.test(l) && !/[,"]/.test(l) ? null : t("buildkit.cache.notFullPath", "Choose a cache folder by its full path, without commas or quotes.");
  return /^[A-Za-z0-9][A-Za-z0-9._:/@-]*$/.test(l) && l.length <= 255
    ? null
    : t("buildkit.cache.badReference", "“{{reference}}” isn't an image reference. Use the form registry.example.com/team/app-cache:latest.", { reference: l });
}

/** "3 of 5 steps cached", "No steps cached". */
export function cachedWords(total: number, cached: number) {
  return total === 0
    ? t("buildkit.cachedSteps.noSteps", "No steps")
    : cached === 0
      ? t("buildkit.cachedSteps.noneCached", "No steps cached of {{total}}", { total })
      : t("buildkit.cachedSteps.someCached", "{{cached}} of {{total}} steps cached", { cached, total });
}

/** Build-scale durations: "4.2 s", "38 s", "2m 05s". */
export function buildDuration(ms: number) {
  if (ms < 10_000) return t("buildkit.duration.seconds", "{{seconds}} s", { seconds: (ms / 1000).toFixed(1) });
  if (ms < 60_000) return t("buildkit.duration.seconds", "{{seconds}} s", { seconds: String(Math.round(ms / 1000)) });
  const m = Math.floor(ms / 60_000);
  return t("buildkit.duration.minutes", "{{minutes}}m {{seconds}}s", { minutes: String(m), seconds: String(Math.round((ms % 60_000) / 1000)).padStart(2, "0") });
}

/** Docker Desktop builder names, such as desktop-linux: what Import needs. */
export const isDesktopBuilder = (b: Pick<Builder, "name" | "driver">) => b.name.startsWith("desktop-") && (b.driver === "docker" || b.driver == null);

// ───────────── Queries ─────────────

/** The Bake page shows a run's end itself, so its toast stays quiet there. */
const onBakePage = () => location.hash.startsWith("#/builds/bake");

/**
 * Starts a Bake run as an Activity job, keeping its progress for the Bake page and refreshing
 * the build history as its targets join it. Returns the run's job id.
 */
export function useStartBake() {
  const { runTask } = useActivity();
  const queryClient = useQueryClient();
  return (engine: EngineKind, request: BakeRequest): string => {
    const key = sourceKey(request.source);
    // No targets asks for Bake's default group.
    const named = { select: request.targets.length ? "targets" : "default", targets: formatList(request.targets), folder: baseName(request.source.folder) };
    let previous: RunReport | null = null;
    let listed = false;
    let started = "";
    runTask(
      engine,
      t("buildkit.bakeTask.title", { default: "Bake the default group in {{folder}}", other: "Bake {{targets}} in {{folder}}" }, named),
      (jobId, onOutput) => {
        started = jobId;
        bakeRuns.set(key, { jobId, engine, key, asked: request.targets, report: null, status: "running", error: null, startedMs: Date.now() });
        return buildkitApi
          .bakeRun(engine, request, jobId, (r) => {
            for (const line of runLine(previous, r)) onOutput(line);
            previous = r;
            bakeRuns.patch(key, jobId, { report: r });
            // The records exist once the run reports; show them in the history.
            if (!listed) (listed = true), void queryClient.invalidateQueries({ queryKey: ["builds"] });
          })
          .then(
            (final) => bakeRuns.patch(key, jobId, { report: final, status: "succeeded" }),
            (e: EngineErrorPayload) => {
              bakeRuns.patch(key, jobId, { status: e.code === "cancelled" ? "cancelled" : "failed", error: e });
              throw e;
            },
          )
          .finally(() => void queryClient.invalidateQueries({ queryKey: ["builds"] }));
      },
      {
        title: t("buildkit.bakeTask.done", { default: "Baked the default group", other: "Baked {{targets}}" }, named),
        action: { label: t("buildkit.bakeTask.view", "View Bake"), href: bakeHref(request.source) },
        invalidate: ["images"],
        quiet: onBakePage,
        quietFailure: onBakePage,
      },
    );
    return started;
  };
}

export function useBakeDefinition(engine: EngineKind, source: BakeSource | null, enabled: boolean) {
  return useQuery({
    queryKey: ["bake", engine, source ? sourceKey(source) : null],
    queryFn: () => buildkitApi.bakeRead(engine, source!),
    enabled: enabled && !!source,
    staleTime: 60_000,
    retry: false,
  });
}

export function useBuildkitHistory(engine: EngineKind, builder: string | null, enabled: boolean) {
  return useQuery({
    queryKey: [engine, "buildkit-history", builder],
    queryFn: () => buildkitApi.history(engine, builder),
    enabled,
    staleTime: 30_000,
    retry: false,
  });
}
