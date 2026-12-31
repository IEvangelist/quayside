/**
 * What the Dockerfile editor shows from outside the file (docs/specs/dockerfile-editor.md,
 * "Validate, optimize, secure"): how long each step took in the file's last build, on its lines and
 * in the Optimize panel; BuildKit's own checks for the Validate panel; and when base images stop
 * getting security fixes, for the Security panel. Nothing here polls: the build history is read
 * once when the editor opens and again when a build finishes.
 */
import { useQuery } from "@tanstack/react-query";
import { useDeferredValue, useMemo } from "react";
import { call, type BuildRecord, type BuildStep, type EngineKind } from "./api";
import type { DockerfileFinding } from "./craft";
import { formatRelative } from "./format";
import { t, useT } from "./i18n";

export interface LineNote {
  line: number;
  /** A few words at the end of the line: "12.4 s", "cached". */
  text: string;
  tone: "neutral" | "good" | "warn";
  /** The longer form, for the tooltip and screen readers. */
  title: string;
}

/** One warning from BuildKit's checks (src-tauri/src/craft/validate.rs). */
export interface BuildCheck {
  /** BuildKit's name for the check: `JSONArgsRecommended`. */
  rule: string;
  description: string;
  detail: string;
  url: string | null;
  line: number | null;
  endLine: number | null;
}

export interface Validation {
  warnings: BuildCheck[];
  /** What stops the build: a Dockerfile BuildKit can't read. */
  error: { message: string; line: number | null; endLine: number | null } | null;
  tookMs: number;
}

/** One part of a base image (its runtime, or the distribution its tag names) and when its fixes end. */
export interface Lifecycle {
  /** "Node.js 22", "Debian 12 (bookworm)". */
  release: string;
  /** The last day of security fixes, `2027-04-30`; null until one is announced. */
  until: string | null;
  ended: boolean;
  /** Debian's regular security support, when it ends before Debian LTS does. */
  regularUntil: string | null;
  /** Whether it's the distribution the image is built on. */
  underneath: boolean;
}

export interface BaseLifecycle {
  image: string;
  parts: Lifecycle[];
  /** The day the table was taken from endoflife.date. */
  taken: string;
}

export const insightsApi = {
  validate: (engine: EngineKind, text: string, path: string, context: string | null, jobId: string) =>
    call<Validation>("craft_dockerfile_validate", { engine, text, path, context, jobId }),
  lifecycle: (image: string) => call<BaseLifecycle>("craft_base_lifecycle", { image }),
  /** Every engine's builds: a Dockerfile's last build is whichever engine ran it. */
  builds: () => call<BuildRecord[]>("builds_list", { engine: null }),
};

/** The query every build-history reader here shares. `["builds"]` is invalidated when a build starts and ends. */
export const BUILDS_KEY = ["builds", "all"] as const;

// ───────────── The last build ─────────────

const slashes = (p: string) => p.replace(/\\/g, "/").replace(/\/+$/, "");
const samePath = (a: string, b: string) => slashes(a).toLowerCase() === slashes(b).toLowerCase();
const absolute = (p: string) => /^([A-Za-z]:[\\/]|\/|\\\\)/.test(p);

/** The Dockerfile a build used: the one it named, or `Dockerfile` in its folder. */
export function dockerfileOf(record: Pick<BuildRecord, "spec">): string {
  const { context, dockerfile } = record.spec;
  if (!dockerfile) return `${slashes(context)}/Dockerfile`;
  return absolute(dockerfile) ? dockerfile : `${slashes(context)}/${dockerfile}`;
}

/** The newest finished build of the Dockerfile at `path`, from any engine. */
export function lastBuildOf(records: readonly BuildRecord[], path: string): BuildRecord | null {
  let best: BuildRecord | null = null;
  for (const r of records) {
    if (r.status === "running" || !samePath(dockerfileOf(r), path)) continue;
    if (!best || r.startedMs > best.startedMs) best = r;
  }
  return best;
}

/** The last build of the Dockerfile at `path`: read once, and again when a build finishes. */
export function useLastBuild(path: string | null) {
  const builds = useQuery({ queryKey: BUILDS_KEY, queryFn: insightsApi.builds, enabled: !!path, staleTime: Infinity, refetchOnWindowFocus: false });
  const build = useMemo(() => (path && builds.data ? lastBuildOf(builds.data, path) : null), [builds.data, path]);
  return { build, isPending: !!path && builds.isPending, error: builds.error };
}

// ───────────── Steps on lines ─────────────

interface Instruction {
  line: number;
  keyword: string;
  /** Keyword and arguments, continuations joined and runs of spaces collapsed. */
  text: string;
  /** The stage it's in, from 0. */
  stage: number;
  /** The stage's name, when FROM gives one. */
  stageName: string | null;
}

const squash = (s: string) => s.trim().replace(/\s+/g, " ");

/**
 * The instructions in a Dockerfile's text, each with its first line: the parser directives, comments,
 * continuations (with the file's escape character) and heredoc bodies the Rust parser reads, done
 * lightly enough to run on every pause in typing.
 */
export function instructionsOf(text: string): Instruction[] {
  const lines = text.replace(/\r/g, "").split("\n");
  let escape = "\\";
  let i = 0;
  for (; i < lines.length; i++) {
    const m = /^\s*#\s*([A-Za-z_]+)\s*=\s*(\S*)\s*$/.exec(lines[i]);
    if (!m) break;
    if (m[1].toLowerCase() === "escape" && (m[2] === "`" || m[2] === "\\")) escape = m[2];
  }
  const out: Instruction[] = [];
  let stage = -1;
  let stageName: string | null = null;
  const skippable = (l: string) => !l.trim() || l.trimStart().startsWith("#");
  while (i < lines.length) {
    if (skippable(lines[i])) {
      i++;
      continue;
    }
    const start = i;
    let logical = "";
    for (;;) {
      const trimmed = lines[i].trimEnd();
      if (!trimmed.endsWith(escape)) {
        logical += lines[i];
        break;
      }
      logical += `${trimmed.slice(0, -1)} `;
      i++;
      while (i < lines.length && skippable(lines[i])) i++;
      if (i >= lines.length) break;
    }
    i++;
    const keyword = (/^\s*(\S+)/.exec(logical)?.[1] ?? "").toUpperCase();
    if (keyword === "RUN" || keyword === "COPY" || keyword === "ADD") {
      for (const m of logical.matchAll(/<<(-?)(["']?)([A-Za-z0-9_]+)\2/g)) {
        while (i < lines.length) {
          const body = m[1] === "-" ? lines[i].replace(/^\t+/, "") : lines[i];
          i++;
          if (body === m[3]) break;
        }
      }
    }
    if (keyword === "FROM") {
      stage++;
      stageName = /\sAS\s+(\S+)/i.exec(logical)?.[1]?.toLowerCase() ?? null;
    }
    out.push({ line: start + 1, keyword, text: squash(logical), stage: Math.max(stage, 0), stageName });
  }
  return out;
}

const KEYWORD = /^(\S+)\s*/;
/** "run npm ci" and "RUN  npm ci" are the same step. */
const comparable = (text: string) => squash(text).replace(KEYWORD, (_, k: string) => `${k.toUpperCase()} `);

/** The stage a step names: `build`, or BuildKit's `stage-1` for one without a name. */
function stageOf(step: BuildStep, ins: Instruction[]): number | null {
  const name = step.stage?.toLowerCase();
  if (!name) return null;
  const named = ins.find((i) => i.keyword === "FROM" && i.stageName === name);
  if (named) return named.stage;
  const n = /^stage-(\d+)$/.exec(name);
  return n ? Number(n[1]) : null;
}

const stepMs = (s: BuildStep) => (s.startedMs != null && s.finishedMs != null ? Math.max(0, s.finishedMs - s.startedMs) : null);

/** "12.4 s", "0.3 s", "1 min 5 s". */
export function formatStepTime(ms: number): string {
  if (ms < 50) return t("dockerfileInsights.time.instant", "<0.1 s");
  if (ms < 60_000) return t("dockerfileInsights.time.seconds", "{{seconds}} s", { seconds: Math.round(ms / 100) / 10 });
  const minutes = Math.floor(ms / 60_000);
  return t("dockerfileInsights.time.minutes", "{{minutes}} min {{seconds}} s", { minutes, seconds: Math.round((ms % 60_000) / 1000) });
}

/** A step of the last build with the line it ran, when the text still has it. */
export interface MappedStep {
  step: BuildStep;
  line: number | null;
  ms: number | null;
}

/**
 * Matches each step of a build to the instruction that made it, by its text. A FROM step names the
 * resolved image (`docker.io/library/node:22@sha256:…`), so it matches its stage's FROM instead. A step
 * whose line changed since the build matches nothing.
 */
export function mapSteps(text: string, build: Pick<BuildRecord, "progress">): MappedStep[] {
  const ins = instructionsOf(text);
  const taken = new Set<number>();
  let fromCount = 0;
  return build.progress.steps.map((step) => {
    const stage = stageOf(step, ins);
    const keyword = (KEYWORD.exec(step.instruction.trim())?.[1] ?? "").toUpperCase();
    let found: Instruction | undefined;
    if (keyword === "FROM") {
      const at = stage ?? fromCount;
      found = ins.find((i) => i.keyword === "FROM" && i.stage === at && !taken.has(i.line));
      fromCount++;
    } else {
      const want = comparable(step.instruction);
      const candidates = ins.filter((i) => i.keyword === keyword && !taken.has(i.line) && (stage == null || i.stage === stage));
      // A heredoc's step can name more than its first line; anything else has to read the same.
      found = candidates.find((i) => comparable(i.text) === want) ?? candidates.find((i) => i.text.includes("<<") && want.startsWith(comparable(i.text)));
    }
    if (found) taken.add(found.line);
    return { step, line: found?.line ?? null, ms: stepMs(step) };
  });
}

/** A step slow enough to call out: at least 2 seconds and a quarter of the time the steps took. */
export function slowSteps(steps: readonly MappedStep[]): Set<BuildStep> {
  const total = steps.reduce((sum, s) => sum + (s.step.status === "done" ? (s.ms ?? 0) : 0), 0);
  return new Set(steps.filter((s) => s.step.status === "done" && (s.ms ?? 0) >= 2000 && (s.ms ?? 0) >= total / 4).map((s) => s.step));
}

/** The notes the editor shows at the end of each line the last build ran. */
export function lineNotes(text: string, build: Pick<BuildRecord, "progress" | "finishedMs" | "startedMs">, now = Date.now()): LineNote[] {
  const mapped = mapSteps(text, build);
  const slow = slowSteps(mapped);
  const when = formatRelative((build.finishedMs ?? build.startedMs) / 1000, now);
  const notes: LineNote[] = [];
  for (const { step, line, ms } of mapped) {
    if (line == null) continue;
    if (step.status === "cached") {
      notes.push({ line, text: t("dockerfileInsights.note.cached", "cached"), tone: "good", title: t("dockerfileInsights.note.cachedTitle", "This step came from the build cache in the last build, {{when}}.", { when }) });
    } else if (step.status === "done" && ms != null) {
      const time = formatStepTime(ms);
      notes.push({ line, text: time, tone: slow.has(step) ? "warn" : "neutral", title: t("dockerfileInsights.note.tookTitle", "This step took {{time}} in the last build, {{when}}.", { time, when }) });
    } else if (step.status === "failed") {
      notes.push({ line, text: t("dockerfileInsights.note.failed", "failed"), tone: "warn", title: t("dockerfileInsights.note.failedTitle", "This step failed in the last build, {{when}}.", { when }) });
    }
  }
  return notes.sort((a, b) => a.line - b.line);
}

const NONE: LineNote[] = [];

/** Notes for the lines of a Dockerfile, from its last build. Empty while there's none. */
export function useLineNotes(path: string | null, text: string): LineNote[] {
  const { build } = useLastBuild(path);
  // Typing stays ahead of the mapping, which waits for a pause.
  const settled = useDeferredValue(text);
  // The notes' words follow the language, so a change of language writes them again.
  const language = useT();
  return useMemo(() => (build ? lineNotes(settled, build) : NONE), [build, settled, language]); // eslint-disable-line react-hooks/exhaustive-deps
}

// ───────────── BuildKit and Quayside ─────────────

/** Quayside's finding that mirrors a BuildKit warning: the same Docker check on an overlapping line. */
export function agreeing(warning: BuildCheck, findings: readonly DockerfileFinding[]): DockerfileFinding | null {
  const rule = warning.rule.toLowerCase();
  const from = warning.line ?? 0;
  const to = warning.endLine ?? from;
  return findings.find((f) => f.dockerCheck?.toLowerCase() === rule && (warning.line == null || (f.line <= to && f.endLine >= from))) ?? null;
}
