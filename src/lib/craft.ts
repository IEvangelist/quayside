import { call, type DropTarget, type EngineKind } from "./api";
import type { DiffLine } from "./ai";
import { t } from "./i18n";
import { isRecord, readJson, writeJson } from "./storage";

/**
 * Image craft (src-tauri/src/craft): Dockerfile checks and fixes for the Builds page's workbench,
 * base image advice, and publish readiness for the Readiness tab on image detail.
 */

export type FindingSeverity = "problem" | "warning" | "note";
export type FindingCategory = "correctness" | "security" | "cache" | "size";

export interface DockerfileFinding {
  /** `<rule>:<line>`, what fixes are asked for by. */
  id: string;
  rule: string;
  category: FindingCategory;
  severity: FindingSeverity;
  line: number;
  endLine: number;
  title: string;
  detail: string;
  fix: string;
  snippet: string | null;
  /** The Docker build check it mirrors, which `# check=skip=` also turns off. */
  dockerCheck: string | null;
  fixable: boolean;
}

export interface DockerfileStage {
  index: number;
  name: string | null;
  base: string;
  line: number;
  fromStage: number | null;
  copiesFrom: number[];
  /** The registry image it starts from, when it isn't a stage, scratch or a variable. */
  image: string | null;
  isFinal: boolean;
}

export interface DockerfileCheck {
  path: string;
  context: string;
  text: string;
  fingerprint: string;
  ignoreFile: string;
  ignoreExists: boolean;
  findings: DockerfileFinding[];
  instructions: { keyword: string; line: number; endLine: number; stage: number | null }[];
  stages: DockerfileStage[];
  info: DropTarget["info"];
  contextTruncated: boolean;
}

export interface FixPreview {
  files: { path: string; created: boolean; diff: DiffLine[] }[];
  applied: string[];
  skipped: string[];
}

export interface BaseCandidate {
  reference: string;
  variant: string;
  tradeoffs: string[];
  /** Whether changing the FROM line is enough. */
  swap: boolean;
  /** Compressed download size for this computer's platform. */
  size: number | null;
}

export interface BaseAdvice {
  image: string;
  size: number | null;
  platform: string | null;
  candidates: BaseCandidate[];
  note: string | null;
}

export type ReadinessStatus = "pass" | "warn" | "fail" | "info" | "unknown";
export type ReadinessAction = { kind: "readLayers" } | { kind: "scan" } | { kind: "listPackages" } | { kind: "openTab"; tab: string };

export interface ReadinessItem {
  id: string;
  status: ReadinessStatus;
  title: string;
  detail: string;
  fix: string | null;
  snippet: string | null;
  evidence: string[];
  action: ReadinessAction | null;
}

export interface Readiness {
  image: string;
  imageId: string;
  ready: boolean;
  failures: number;
  warnings: number;
  unknown: number;
  groups: { id: string; title: string; items: ReadinessItem[] }[];
  layersRead: boolean;
  base: string | null;
}

export const craftApi = {
  check: (path: string, context?: string | null) => call<DockerfileCheck>("craft_dockerfile_check", { path, context: context || null }),
  fixPreview: (path: string, context: string | null, fingerprint: string, fixes: string[]) =>
    call<FixPreview>("craft_dockerfile_fix_preview", { path, context: context || null, fingerprint, fixes }),
  fixApply: (path: string, context: string | null, fingerprint: string, fixes: string[]) =>
    call<DockerfileCheck>("craft_dockerfile_fix_apply", { path, context: context || null, fingerprint, fixes }),
  baseAdvice: (image: string) => call<BaseAdvice>("craft_base_advice", { image }),
  readiness: (engine: EngineKind, image: string, readLayers: boolean, jobId?: string) => call<Readiness>("craft_image_readiness", { engine, image, readLayers, jobId: jobId ?? null }),
};

/** The fix id that swaps the image on a FROM line. */
export const baseFixId = (line: number, image: string) => `base:${line}:${image}`;

/** Findings counted by severity. */
export function findingCounts(findings: readonly DockerfileFinding[]) {
  return {
    problems: findings.filter((f) => f.severity === "problem").length,
    warnings: findings.filter((f) => f.severity === "warning").length,
    notes: findings.filter((f) => f.severity === "note").length,
  };
}

/** Where the workbench for a Dockerfile lives. */
export function workbenchHref(path: string, context?: string | null) {
  const params = new URLSearchParams({ path });
  if (context) params.set("context", context);
  return `/builds/dockerfile?${params}`;
}

// ───────────── Recent Dockerfiles ─────────────

export const RECENT_DOCKERFILES_KEY = "quayside.dockerfiles.v1";
const MAX_RECENT = 8;

export interface RecentDockerfile {
  path: string;
  context: string;
  /** When it was last checked, in ms. */
  at: number;
  problems: number;
  warnings: number;
}

const isRecent = (v: unknown): v is RecentDockerfile =>
  isRecord(v) && typeof v.path === "string" && typeof v.context === "string" && typeof v.at === "number" && typeof v.problems === "number" && typeof v.warnings === "number";

/** Dockerfiles opened in the workbench, newest first. */
export function recentDockerfiles(): RecentDockerfile[] {
  const saved = readJson<unknown[]>(RECENT_DOCKERFILES_KEY, [], Array.isArray);
  return saved.filter(isRecent).slice(0, MAX_RECENT);
}

/** Remembers a check, so the Builds page lists the Dockerfile with its counts. */
export function rememberDockerfile(check: Pick<DockerfileCheck, "path" | "context" | "findings">, at = Date.now()) {
  const counts = findingCounts(check.findings);
  const entry: RecentDockerfile = { path: check.path, context: check.context, at, problems: counts.problems, warnings: counts.warnings };
  writeJson(RECENT_DOCKERFILES_KEY, [entry, ...recentDockerfiles().filter((r) => r.path !== check.path)].slice(0, MAX_RECENT));
}

export function forgetDockerfile(path: string) {
  writeJson(
    RECENT_DOCKERFILES_KEY,
    recentDockerfiles().filter((r) => r.path !== path),
  );
}

// ───────────── Helpers ─────────────

/** One line of a Dockerfile split into parts to color: comment, keyword, flag, string, variable. */
export type Token = { kind: "text" | "comment" | "keyword" | "flag" | "string" | "variable"; text: string };

export function tokenize(line: string, startsInstruction: boolean): Token[] {
  if (/^\s*#/.test(line)) return [{ kind: "comment", text: line }];
  const out: Token[] = [];
  let rest = line;
  if (startsInstruction) {
    const m = /^(\s*)([A-Za-z]+)/.exec(rest);
    if (m) {
      if (m[1]) out.push({ kind: "text", text: m[1] });
      out.push({ kind: "keyword", text: m[2] });
      rest = rest.slice(m[0].length);
    }
  }
  const re = /(--[a-z][a-z-]*(?:=[^\s]*)?)|("(?:[^"\\]|\\.)*"?|'[^']*'?)|(\$\{[^}]*\}?|\$[A-Za-z_][A-Za-z0-9_]*)/g;
  let at = 0;
  for (let m = re.exec(rest); m; m = re.exec(rest)) {
    if (m.index > at) out.push({ kind: "text", text: rest.slice(at, m.index) });
    out.push({ kind: m[1] ? "flag" : m[2] ? "string" : "variable", text: m[0] });
    at = m.index + m[0].length;
  }
  if (at < rest.length) out.push({ kind: "text", text: rest.slice(at) });
  return out;
}

/** A `vscode://file/` link that opens a file at a line. */
export function vscodeFileLink(path: string, line?: number) {
  const forward = path.replace(/\\/g, "/");
  return `vscode://file/${encodeURI(forward.startsWith("/") ? forward.slice(1) : forward)}${line ? `:${line}` : ""}`;
}

/** The verdict in a line: ready, or how much to fix first. */
export function verdictText(r: Pick<Readiness, "ready" | "failures" | "warnings" | "unknown">) {
  const parts: string[] = [];
  if (r.warnings) parts.push(t("craft.verdictText.warnings", { one: "{{count}} warning", other: "{{count}} warnings" }, { count: r.warnings }));
  if (r.unknown) parts.push(t("craft.verdictText.unknown", { one: "{{count}} not checked yet", other: "{{count}} not checked yet" }, { count: r.unknown }));
  const values = { count: r.failures, details: parts.join(", ") };
  if (r.ready) return parts.length ? t("craft.verdictText.readyWith", "Ready to publish ({{details}})", values) : t("craft.verdictText.ready", "Ready to publish");
  return parts.length
    ? t("craft.verdictText.fixWith", { one: "Fix {{count}} thing before publishing ({{details}})", other: "Fix {{count}} things before publishing ({{details}})" }, values)
    : t("craft.verdictText.fix", { one: "Fix {{count}} thing before publishing", other: "Fix {{count}} things before publishing" }, values);
}
