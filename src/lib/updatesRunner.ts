import { useQueryClient } from "@tanstack/react-query";
import { useEffect } from "react";
import { useActivity, type ToastContent } from "./activity";
import { useActiveKind, useEngine } from "./engine";
import { t } from "./i18n";
import { whenIdle } from "./idle";
import { imageUpdatesApi, runCheck, updatesKey, type ImageUpdates } from "./imageUpdates";
import { liveUpdatesPaused, onLiveUpdatesResume } from "./liveUpdates";
import { usePreferences, type ImageUpdateChecks } from "./preferences";

/**
 * Automatic image update checks (Settings > Images): once a day or a week, when the window is idle,
 * as an Activity job. App.tsx mounts this only while the setting is on, so Off makes no calls.
 * While live updates are paused it reads nothing; a check that came due meanwhile runs once they resume.
 */
export const EVERY: Record<Exclude<ImageUpdateChecks, "off">, number> = { daily: 24 * 3_600_000, weekly: 7 * 24 * 3_600_000 };
/** Startup settles before the first look. */
const FIRST_LOOK_MS = 30_000;
/** How often the runner reads when the last check was: a file Quayside keeps, not the network. */
const LOOK_EVERY_MS = 15 * 60_000;

/** Whether a check last finished at `checkedMs` is due again. */
export function due(checkedMs: number | null | undefined, every: number, now = Date.now()): boolean {
  return !checkedMs || now - checkedMs >= every;
}

/** Tags with an update now that didn't have that update before, for the toast. */
export function freshUpdates(before: ImageUpdates | undefined, after: ImageUpdates | undefined): string[] {
  const known = new Set(before?.checks.filter((c) => c.status === "updateAvailable").map((c) => `${c.reference}@${c.latest}`));
  return (after?.checks ?? []).filter((c) => c.status === "updateAvailable" && !known.has(`${c.reference}@${c.latest}`)).map((c) => c.reference);
}

/** A background check only speaks up when it finds something new. */
export function freshToast(fresh: string[]): ToastContent | null {
  if (fresh.length === 0) return null;
  return {
    tone: "info",
    title: t("updatesRunner.freshToast.title", { "=1": "{{image}} can be updated", other: "{{count}} images can be updated" }, { count: fresh.length, image: fresh[0] }),
    action:
      fresh.length === 1
        ? { label: t("updatesRunner.freshToast.review", "Review"), href: `/images/${encodeURIComponent(fresh[0])}?tab=updates` }
        : { label: t("updatesRunner.freshToast.viewUpdates", "View Updates"), href: "/images?show=updates" },
  };
}

export function useUpdatesRunner() {
  const { preferences } = usePreferences();
  const choice = preferences.imageUpdateChecks;
  const every = choice === "off" ? 0 : EVERY[choice];
  const engine = useActiveKind();
  const { phase, connected, active } = useEngine();
  const queryClient = useQueryClient();
  const { transferTask } = useActivity();
  const ready = phase === "ready" && connected && !!active;

  useEffect(() => {
    if (!every || !ready) return;
    let stopped = false;
    let cancelIdle = () => {};
    /** A look came while live updates were paused, so Resume looks again. */
    let held = false;
    const look = () => {
      cancelIdle();
      if (liveUpdatesPaused()) {
        held = true;
        return;
      }
      cancelIdle = whenIdle(() => {
        if (liveUpdatesPaused()) {
          held = true;
          return;
        }
        void (async () => {
          const before = await queryClient.fetchQuery({ queryKey: updatesKey(engine), queryFn: () => imageUpdatesApi.cached(engine), staleTime: 60_000 }).catch(() => null);
          if (stopped || !before || !due(before.checkedMs, every)) return;
          await transferTask(
            engine,
            t("updatesRunner.task.check", "Check images for updates"),
            (jobId, _progress, onOutput) => runCheck(engine, queryClient, null, false, jobId, onOutput),
            () => freshToast(freshUpdates(before, queryClient.getQueryData<ImageUpdates>(updatesKey(engine)))),
            "task",
          );
        })();
      }, 10_000);
    };
    const first = window.setTimeout(look, FIRST_LOOK_MS);
    const timer = window.setInterval(look, LOOK_EVERY_MS);
    const stopResume = onLiveUpdatesResume(() => {
      if (!held) return;
      held = false;
      look();
    });
    return () => {
      stopped = true;
      cancelIdle();
      stopResume();
      window.clearTimeout(first);
      window.clearInterval(timer);
    };
  }, [every, ready, engine, queryClient, transferTask]);
}

/** Runs the schedule; renders nothing. */
export default function UpdatesRunner(): null {
  useUpdatesRunner();
  return null;
}
