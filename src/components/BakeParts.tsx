import { CircleCheck, CircleDashed, CircleSlash, CircleX, LoaderCircle, TriangleExclamationPoint, Zap } from "lucide-react";
import type { CSSProperties } from "react";
import type { BuildProgress, BuildStatus } from "../lib/api";
import type { TargetRun } from "../lib/buildkit";
import { t, useT } from "../lib/i18n";
import type { LampSpec } from "./status";

const everyStepCached = (p: BuildProgress) => p.steps.length > 0 && p.steps.every((s) => s.status === "cached");

/** A target's state in a run: waiting, its step, or how it ended. Null when it isn't in one. */
export function targetLamp(run: TargetRun | undefined): LampSpec | null {
  if (!run) return null;
  switch (run.status) {
    case "running": {
      const step = run.progress.steps.findLast((s) => s.status === "running");
      if (run.progress.exporting) return { tone: "info", label: t("bakeParts.lamp.saving", "Saving the image"), icon: LoaderCircle, spin: true };
      if (!step) return run.progress.steps.length ? { tone: "info", label: t("bakeParts.lamp.building", "Building"), icon: LoaderCircle, spin: true } : { tone: "idle", label: t("bakeParts.lamp.waiting", "Waiting"), icon: CircleDashed };
      return { tone: "info", label: t("bakeParts.lamp.step", "Step {{step}} of {{total}}", { step: String(step.index), total: String(step.total) }), icon: LoaderCircle, spin: true };
    }
    case "succeeded":
      return everyStepCached(run.progress) ? { tone: "ok", label: t("bakeParts.lamp.cached", "Cached"), icon: Zap } : { tone: "ok", label: t("bakeParts.lamp.built", "Built"), icon: CircleCheck };
    case "failed":
      return { tone: "danger", label: t("bakeParts.lamp.failed", "Failed"), icon: CircleX };
    case "cancelled":
      return { tone: "idle", label: t("bakeParts.lamp.stopped", "Stopped"), icon: CircleSlash };
    case "interrupted":
      return { tone: "warn", label: t("bakeParts.lamp.cutShort", "Cut short"), icon: TriangleExclamationPoint };
  }
}

/** What a step track says to a screen reader: "3 of 5 steps, 2 cached". */
export function trackWords(progress: BuildProgress) {
  const total = Math.max(progress.steps.length, ...progress.steps.map((s) => s.total));
  const finished = progress.steps.filter((s) => s.status === "done" || s.status === "cached").length;
  const cached = progress.steps.filter((s) => s.status === "cached").length;
  const text = !total
    ? t("bakeParts.track.none", "No steps yet")
    : cached
      ? t("bakeParts.track.cached", { one: "{{finished}} of {{count}} step, {{cached}} cached", other: "{{finished}} of {{count}} steps, {{cached}} cached" }, { count: total, finished, cached })
      : t("bakeParts.track.steps", { one: "{{finished}} of {{count}} step", other: "{{finished}} of {{count}} steps" }, { count: total, finished });
  return { total, finished, cached, text };
}

/**
 * A target's steps as one 6px track, a segment per step: the build signature from Activity.
 * Waiting segments are empty, running ones fill in a soft accent, done ones are solid, cached ones
 * faded, and a failed one turns red.
 */
export function StepTrack({ progress, status }: { progress: BuildProgress; status: BuildStatus }) {
  const t = useT();
  const words = trackWords(progress);
  const percent = words.total ? Math.round((words.finished / words.total) * 100) : status === "succeeded" ? 100 : 0;
  // Steps the engine hasn't reached yet, from the totals it reported, wait at the end.
  const states: string[] = [...progress.steps.map((s) => s.status), ...Array.from({ length: Math.max(0, words.total - progress.steps.length) }, () => "queued")];
  if (states.length === 0) states.push(status === "succeeded" ? "done" : "queued");
  return (
    <span className="xfer-track bake-track" role="progressbar" aria-label={t("bakeParts.track.label", "Steps")} aria-valuemin={0} aria-valuemax={100} aria-valuenow={percent} aria-valuetext={words.text}>
      {states.map((state, i) => (
        <span key={i} className="xfer-seg" data-state={state} style={{ flexGrow: 1, "--fill": state === "queued" ? 0 : state === "running" ? 0.5 : 1 } as CSSProperties} />
      ))}
    </span>
  );
}
