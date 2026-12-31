import { isPermissionGranted, requestPermission, sendNotification } from "@tauri-apps/plugin-notification";
import { useEffect, useRef, useState } from "react";
import { useActivity } from "./activity";
import { aiApi, useAi, type AiView, type AssistInput } from "./ai";
import { visibleAnswer } from "./aiAssist";
import { backgroundTitle, recordExplanation } from "./aiHistory";
import type { EngineKind } from "./api";
import { useActiveKind } from "./engine";
import { t } from "./i18n";
import { insightHref, isHidden, useDismissed, useInsights, type Dismissal, type Insight } from "./insights";
import { insightFacts } from "./insightActions";
import { usePreferences } from "./preferences";
import { isRecord, readJson, writeJson } from "./storage";

/**
 * Background diagnosis (docs/ai.md): when Quayside's insights find a new problem and the AI page's
 * "Diagnose new problems in the background" is on, the assistant looks into it with read-only
 * tools and the answer waits in Recent sessions. It runs off the insights the app already has, so
 * it adds no polling and no engine command beyond what the assist itself gathers.
 */

export const DIAGNOSIS_KEY = "quayside.ai.background.v1";
export const MAX_PER_HOUR = 5;
const HOUR_MS = 3_600_000;
/** The same problem is never diagnosed twice within this long. */
export const RERUN_MS = 24 * HOUR_MS;
/** A problem gone this long counts as new when it comes back. */
export const FORGET_MS = 7 * 24 * HOUR_MS;

export interface DiagnosisHistory {
  /** When each problem (`engine:id`) was last seen. */
  seen: Record<string, number>;
  /** When each problem was last diagnosed in the background. */
  runs: Record<string, number>;
  /** New problems waiting their turn: one runs at a time, and at most five an hour. */
  pending: string[];
}

export const emptyHistory = (): DiagnosisHistory => ({ seen: {}, runs: {}, pending: [] });

function times(value: unknown): Record<string, number> {
  return isRecord(value) ? Object.fromEntries(Object.entries(value).filter((e): e is [string, number] => typeof e[1] === "number")) : {};
}

export function loadHistory(): DiagnosisHistory {
  const raw = readJson<unknown>(DIAGNOSIS_KEY, {});
  if (!isRecord(raw)) return emptyHistory();
  return { seen: times(raw.seen), runs: times(raw.runs), pending: Array.isArray(raw.pending) ? raw.pending.filter((k): k is string => typeof k === "string") : [] };
}

export interface DiagnosisPlan {
  next: DiagnosisHistory;
  /** The problem to diagnose now, if any. */
  run: Insight | null;
  /** When the hourly cap lets the next waiting problem run. */
  retryAt: number | null;
}

/**
 * Decides what to diagnose. Problems not seen before (by engine and id) and showing (not
 * dismissed or snoozed) wait their turn; one runs when nothing else is, fewer than five ran in the
 * last hour, and it wasn't diagnosed in the last day. Problems are marked seen even while it's
 * off, so turning it on looks only at problems that appear after.
 */
export function planDiagnosis(args: {
  engine: EngineKind;
  insights: readonly Insight[];
  dismissed: Record<string, Dismissal> | null | undefined;
  history: DiagnosisHistory;
  now: number;
  enabled: boolean;
  busy: boolean;
}): DiagnosisPlan {
  const { engine, insights, dismissed, history, now, enabled, busy } = args;
  const key = (i: Insight) => `${engine}:${i.id}`;
  const problems = insights.filter((i) => i.severity === "problem");
  const shown = new Map(problems.filter((i) => !isHidden(i, dismissed, now)).map((i) => [key(i), i]));

  const seen = Object.fromEntries(Object.entries(history.seen).filter(([, at]) => now - at < FORGET_MS));
  const runs = Object.fromEntries(Object.entries(history.runs).filter(([, at]) => now - at < RERUN_MS));
  const fresh = [...shown.keys()].filter((k) => !(k in seen));
  for (const p of problems) seen[key(p)] = now;

  const pending = enabled ? [...new Set([...history.pending, ...fresh])].filter((k) => shown.has(k) && !(k in runs)) : [];
  const next: DiagnosisHistory = { seen, runs, pending };
  if (!enabled || busy || pending.length === 0) return { next, run: null, retryAt: null };

  const lastHour = Object.values(runs)
    .filter((at) => now - at < HOUR_MS)
    .sort((a, b) => a - b);
  if (lastHour.length >= MAX_PER_HOUR) return { next, run: null, retryAt: lastHour[lastHour.length - MAX_PER_HOUR] + HOUR_MS };

  const [first, ...rest] = pending;
  return { next: { seen, runs: { ...runs, [first]: now }, pending: rest }, run: shown.get(first) ?? null, retryAt: null };
}

/** Whether background diagnosis can run: switched on, the provider set up and the runtime downloaded. */
export function canDiagnose(view: AiView | undefined): boolean {
  return !!view && view.settings.provider !== "off" && view.settings.backgroundDiagnosis === true && !!view.ready && view.runtime.installed;
}

export function backgroundNotice(insight: Insight) {
  return { title: t("backgroundDiagnosis.notice.title", "Quayside looked into: {{insight}}", { insight: insight.title }), body: t("backgroundDiagnosis.notice.body", "Open Quayside to read why.") };
}

/** Runs the insight assist with read-only tools and keeps the answer in Recent sessions. */
async function diagnose(engine: EngineKind, insight: Insight) {
  const input: AssistInput = { assist: "insight", engine, insight: insightFacts(insight) };
  const preview = await aiApi.prepare(input);
  const answer = await aiApi.run(preview.id, crypto.randomUUID(), () => undefined, true);
  return recordExplanation({
    title: backgroundTitle(),
    subject: insight.title,
    provider: preview.provider,
    model: preview.model,
    text: visibleAnswer(answer.text, "insight").text,
    input,
    background: true,
    usage: answer.usage,
  });
}

/** Watches insights for new problems and diagnoses them in the background while it's on. */
export function useBackgroundDiagnosis() {
  const { data: view } = useAi();
  const engine = useActiveKind();
  const { all, ready } = useInsights();
  const dismissed = useDismissed();
  const { notify } = useActivity();
  const { preferences } = usePreferences();
  const prefs = useRef(preferences);
  prefs.current = preferences;
  const busy = useRef(false);
  const [tick, setTick] = useState(0);
  const enabled = canDiagnose(view);

  useEffect(() => {
    if (!ready) return;
    const now = Date.now();
    const history = loadHistory();
    const { next, run, retryAt } = planDiagnosis({ engine, insights: all, dismissed, history, now, enabled, busy: busy.current });
    if (JSON.stringify(next) !== JSON.stringify(history)) writeJson(DIAGNOSIS_KEY, next);
    if (run) {
      busy.current = true;
      diagnose(engine, run)
        .then((entry) => {
          if (!entry) return;
          const notice = backgroundNotice(run);
          notify(
            {
              tone: "info",
              title: notice.title,
              description: t("backgroundDiagnosis.notice.toast", "Read the answer on the AI page."),
              action: { label: t("backgroundDiagnosis.notice.read", "Read Answer"), href: insightHref(run) },
            },
            "info",
          );
          if (prefs.current.desktopNotifications && !document.hasFocus()) {
            void (async () => {
              let granted = await isPermissionGranted();
              if (!granted) granted = (await requestPermission()) === "granted";
              if (granted) sendNotification(notice);
            })();
          }
        })
        // A failed run is in Diagnostics like any other turn; the problem isn't tried again today.
        .catch(() => undefined)
        .finally(() => {
          busy.current = false;
          setTick((t) => t + 1);
        });
    }
    if (retryAt == null) return;
    const timer = window.setTimeout(() => setTick((t) => t + 1), Math.max(0, retryAt - now) + 1_000);
    return () => window.clearTimeout(timer);
  }, [ready, engine, all, dismissed, enabled, tick, notify]);
}

/** Runs background diagnoses; renders nothing. */
export default function BackgroundDiagnosis(): null {
  useBackgroundDiagnosis();
  return null;
}
