import { useMemo, useSyncExternalStore } from "react";
import type { AssistRequest, InsightFacts } from "./ai";
import type { EngineKind } from "./api";
import { useActiveKind } from "./engine";
import { t } from "./i18n";
import { isRecord, readJson, writeJson } from "./storage";

/**
 * Insights: patterns Quayside notices on its own, with what to do about them (docs/ai.md). The
 * detectors live in the backend (src-tauri/src/insights) and only see what the app already has:
 * the lists every page keeps, disk use and app checks once they've been read, and stats sampled
 * while the window shows. Nothing is polled for insights and nothing leaves this PC.
 */

export type InsightSeverity = "info" | "warning" | "problem";
export type InsightKind =
  | "restartLoop"
  | "crashed"
  | "oomKilled"
  | "unhealthy"
  | "memoryNearLimit"
  | "memoryGrowing"
  | "cpuPegged"
  | "danglingImages"
  | "buildCache"
  | "stoppedContainers"
  | "unusedVolumes"
  | "unusedImages"
  | "fixableVulnerabilities"
  | "appChecks"
  | "unpinnedImage"
  | "portConflict"
  | "imagePull"
  | "unschedulable"
  | "lowDisk"
  | "dataDiskFull"
  | "pullNetwork"
  | "logAlert"
  | "imageUpdates"
  | "updateFixesCritical"
  | "unsignedUpdate"
  | "wslDiskBloat"
  | "wslMemoryHeld"
  | "dockerPipeTaken"
  | "engineIdleCpu";

export type InsightAction =
  | { kind: "prune"; target: "containers" | "danglingImages" | "buildCache" }
  | { kind: "restart"; id: string; name: string }
  | { kind: "open"; href: string; label: string };

export interface Insight {
  /** Stable across refreshes: kind and subject. */
  id: string;
  kind: InsightKind;
  severity: InsightSeverity;
  subject: InsightFacts["subject"];
  title: string;
  detail: string;
  recommendation: string;
  evidence: string[];
  action: InsightAction | null;
}

/** A short name for each kind, for row badges. */
export const INSIGHT_WORD: Record<InsightKind, string> = {
  get restartLoop() { return t("insights.kindWord.restartLoop", "Restart loop"); },
  get crashed() { return t("insights.kindWord.crashed", "Crashed"); },
  get oomKilled() { return t("insights.kindWord.oomKilled", "Out of memory"); },
  get unhealthy() { return t("insights.kindWord.unhealthy", "Unhealthy"); },
  get memoryNearLimit() { return t("insights.kindWord.memoryNearLimit", "Memory near limit"); },
  get memoryGrowing() { return t("insights.kindWord.memoryGrowing", "Memory growing"); },
  get cpuPegged() { return t("insights.kindWord.cpuPegged", "CPU maxed out"); },
  get danglingImages() { return t("insights.kindWord.danglingImages", "Unnamed images"); },
  get buildCache() { return t("insights.kindWord.buildCache", "Build cache"); },
  get stoppedContainers() { return t("insights.kindWord.stoppedContainers", "Stopped containers"); },
  get unusedVolumes() { return t("insights.kindWord.unusedVolumes", "Unused volumes"); },
  get unusedImages() { return t("insights.kindWord.unusedImages", "Unused images"); },
  get fixableVulnerabilities() { return t("insights.kindWord.fixableVulnerabilities", "Fixable vulnerabilities"); },
  get appChecks() { return t("insights.kindWord.appChecks", "Checks failing"); },
  get unpinnedImage() { return t("insights.kindWord.unpinnedImage", "Unpinned image"); },
  get portConflict() { return t("insights.kindWord.portConflict", "Port conflict"); },
  get imagePull() { return t("insights.kindWord.imagePull", "Image pull failing"); },
  get unschedulable() { return t("insights.kindWord.unschedulable", "Can't be scheduled"); },
  get lowDisk() { return t("insights.kindWord.lowDisk", "Drive almost full"); },
  get dataDiskFull() { return t("insights.kindWord.dataDiskFull", "Data disk almost full"); },
  get pullNetwork() { return t("insights.kindWord.pullNetwork", "Pulls failing"); },
  get logAlert() { return t("insights.kindWord.logAlert", "Alert rule fired"); },
  get imageUpdates() { return t("insights.kindWord.imageUpdates", "Updates available"); },
  get updateFixesCritical() { return t("insights.kindWord.updateFixesCritical", "Update fixes criticals"); },
  get unsignedUpdate() { return t("insights.kindWord.unsignedUpdate", "Update not signed"); },
  get wslDiskBloat() { return t("insights.kindWord.wslDiskBloat", "WSL disk can shrink"); },
  get wslMemoryHeld() { return t("insights.kindWord.wslMemoryHeld", "WSL holding memory"); },
  get dockerPipeTaken() { return t("insights.kindWord.dockerPipeTaken", "Docker pipe taken"); },
  get engineIdleCpu() { return t("insights.kindWord.engineIdleCpu", "Busy while idle"); },
};

const RANK: Record<InsightSeverity, number> = { info: 0, warning: 1, problem: 2 };

// ───────────── The current insights ─────────────

type Listener = () => void;

let current: { engine: EngineKind | null; list: Insight[]; ready: boolean } = { engine: null, list: [], ready: false };
const listeners = new Set<Listener>();

const SUBJECTS = new Set(["container", "app", "image", "volume", "engine", "pod"]);

/** Whether a value has the shape the UI relies on; anything else (an older backend, a mock) is dropped. */
export function isInsight(v: unknown): v is Insight {
  if (!isRecord(v) || !isRecord(v.subject)) return false;
  const strings = [v.id, v.kind, v.title, v.detail, v.recommendation, v.subject.id, v.subject.name];
  return (
    strings.every((s) => typeof s === "string") &&
    typeof v.severity === "string" &&
    v.severity in RANK &&
    typeof v.subject.kind === "string" &&
    SUBJECTS.has(v.subject.kind) &&
    Array.isArray(v.evidence) &&
    (v.action == null || isRecord(v.action))
  );
}

export function setInsights(engine: EngineKind, list: unknown) {
  const valid = Array.isArray(list) ? list.filter(isInsight).map((i) => ({ ...i, evidence: i.evidence.filter((e) => typeof e === "string"), action: i.action ?? null })) : [];
  current = { engine, list: valid, ready: true };
  listeners.forEach((l) => l());
}

const subscribe = (l: Listener) => (listeners.add(l), () => void listeners.delete(l));
const snapshot = () => current;
export const insightsNow = snapshot;

const rerun = new Set<Listener>();

/** Asks the detectors to run again though nothing they're sent changed, as when an alert rule fires. */
export function requestInsights() {
  rerun.forEach((l) => l());
}

export const onInsightsRequest = (l: Listener) => (rerun.add(l), () => void rerun.delete(l));

// ───────────── Dismissed and snoozed ─────────────

export const DISMISSED_KEY = "quayside.insights.dismissed.v1";
export const SNOOZE_MS = 24 * 3_600_000;
const MAX_DISMISSED = 200;

/** `until` null is dismissed for good; a time is a snooze. A worse severity brings it back either way. */
export interface Dismissal {
  until: number | null;
  severity: InsightSeverity;
  at: number;
}

let dismissed: Record<string, Dismissal> | null = null;
const dismissListeners = new Set<Listener>();

function isDismissal(v: unknown): v is Dismissal {
  return isRecord(v) && (v.until === null || typeof v.until === "number") && typeof v.severity === "string" && v.severity in RANK && typeof v.at === "number";
}

function loadDismissed(): Record<string, Dismissal> {
  dismissed ??= Object.fromEntries(Object.entries(readJson<Record<string, unknown>>(DISMISSED_KEY, {})).filter((e): e is [string, Dismissal] => isDismissal(e[1])));
  return dismissed;
}

function commitDismissed(next: Record<string, Dismissal>) {
  const kept = Object.entries(next)
    .sort((a, b) => b[1].at - a[1].at)
    .slice(0, MAX_DISMISSED);
  dismissed = Object.fromEntries(kept);
  writeJson(DISMISSED_KEY, dismissed);
  dismissListeners.forEach((l) => l());
}

export function dismissInsight(insight: Insight, now = Date.now()) {
  commitDismissed({ ...loadDismissed(), [insight.id]: { until: null, severity: insight.severity, at: now } });
}

export function snoozeInsight(insight: Insight, now = Date.now(), ms = SNOOZE_MS) {
  commitDismissed({ ...loadDismissed(), [insight.id]: { until: now + ms, severity: insight.severity, at: now } });
}

export function restoreInsight(id: string) {
  const { [id]: _gone, ...rest } = loadDismissed();
  commitDismissed(rest);
}

export function isHidden(insight: Insight, all: Record<string, Dismissal> | null | undefined, now = Date.now()): boolean {
  const d = isRecord(all) ? all[insight.id] : undefined;
  if (!isDismissal(d) || RANK[insight.severity] > RANK[d.severity]) return false;
  return d.until === null || d.until > now;
}

/** Tests start from what's on disk. */
export function reloadDismissed() {
  dismissed = null;
}

const subscribeDismissed = (l: Listener) => (dismissListeners.add(l), () => void dismissListeners.delete(l));

export function useDismissed(): Record<string, Dismissal> {
  return useSyncExternalStore(subscribeDismissed, loadDismissed, loadDismissed);
}

/** Splits insights into what shows and what's dismissed or snoozed. */
export function partition(list: readonly Insight[] | null | undefined, all: Record<string, Dismissal> | null | undefined, now = Date.now()) {
  const shown: Insight[] = [];
  const hidden: Insight[] = [];
  for (const i of Array.isArray(list) ? list : []) (isHidden(i, all, now) ? hidden : shown).push(i);
  return { shown, hidden };
}

/** This engine's insights, split into shown and hidden. `ready` once the detectors have run. */
export function useInsights() {
  const engine = useActiveKind();
  const state = useSyncExternalStore(subscribe, snapshot, snapshot);
  const all = useDismissed();
  return useMemo(() => {
    const list = state.engine === engine ? state.list : [];
    return { ready: state.ready && state.engine === engine, all: list, ...partition(list, all) };
  }, [state, engine, all]);
}

/** Problems and warnings showing, for the sidebar: info never adds to the count. */
export function attention(shown: Insight[]): { count: number; tone: "danger" | "warn" | null } {
  const urgent = shown.filter((i) => i.severity !== "info");
  return { count: urgent.length, tone: urgent.some((i) => i.severity === "problem") ? "danger" : urgent.length ? "warn" : null };
}

/** The most serious showing insight about a container (by ID) or an app (by name, or any of its containers). */
export function topInsightFor(shown: Insight[], subject: { container?: string; app?: string; containers?: string[] }): Insight | null {
  const ids = subject.containers ?? (subject.container ? [subject.container] : []);
  const matches = shown.filter(
    (i) =>
      i.severity !== "info" &&
      ((i.subject.kind === "container" && ids.some((id) => id === i.subject.id || id.startsWith(i.subject.id) || i.subject.id.startsWith(id))) ||
        (subject.app != null && i.subject.kind === "app" && i.subject.id === subject.app)),
  );
  return matches.sort((a, b) => RANK[b.severity] - RANK[a.severity])[0] ?? null;
}

// ───────────── Fix with AI ─────────────

export function insightFacts(i: Insight): InsightFacts {
  return { id: i.id, kind: i.kind, severity: i.severity, subject: i.subject, title: i.title, detail: i.detail, recommendation: i.recommendation, evidence: i.evidence };
}

export function insightRequest(engine: EngineKind, i: Insight): AssistRequest {
  // i18n-ignore: the title of its answer in the AI history, which components/Insights.tsx matches on later by this English
  return { label: "Fix with AI", subject: i.title, input: () => ({ assist: "insight", engine, insight: insightFacts(i) }) };
}

/** Where an insight's subject lives in Quayside. */
export function subjectHref(i: Insight): string | null {
  const s = i.subject;
  switch (s.kind) {
    case "container":
      return `/containers/${encodeURIComponent(s.id)}`;
    case "app":
      // Kubernetes apps' ids are `k8s/<namespace>/<name>` and dev containers' `devcontainer/<key>`, which are their routes too.
      return s.id.includes("/") ? `/apps/${s.id.split("/").map(encodeURIComponent).join("/")}` : `/apps/${encodeURIComponent(s.id)}`;
    case "pod":
      return `/pods/${encodeURIComponent(s.id)}`;
    case "image":
      return `/images/${encodeURIComponent(s.id)}`;
    case "volume":
      return "/volumes";
    default:
      return "/storage";
  }
}

export const insightHref = (i: Insight) => `/ai?insight=${encodeURIComponent(i.id)}`;
