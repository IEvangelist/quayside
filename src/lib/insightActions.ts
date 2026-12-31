import type { AssistRequest, InsightFacts } from "./ai";
import type { EngineKind } from "./api";
import { t } from "./i18n";
import type { Insight } from "./insights";

/**
 * What the insight rows, the AI page and the detectors use: an insight's facts for Fix with AI, its
 * subject's page, and asking the detectors to run again. Apart from insights.ts, whose count the
 * sidebar shows at startup, so they load with those.
 */

const rerun = new Set<() => void>();

/** Asks the detectors to run again though nothing they're sent changed, as when an alert rule fires. */
export function requestInsights() {
  rerun.forEach((l) => l());
}

export const onInsightsRequest = (l: () => void) => (rerun.add(l), () => void rerun.delete(l));

// ───────────── Fix with AI ─────────────

export function insightFacts(i: Insight): InsightFacts {
  return { id: i.id, kind: i.kind, severity: i.severity, subject: i.subject, title: i.title, detail: i.detail, recommendation: i.recommendation, evidence: i.evidence };
}

export function insightRequest(engine: EngineKind, i: Insight): AssistRequest {
  return { label: t("ai.assist.fixWithAi", "Fix with AI"), subject: i.title, input: () => ({ assist: "insight", engine, insight: insightFacts(i) }) };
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
