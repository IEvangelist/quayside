import { useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef } from "react";
import { engineNames } from "./api";
import { useActivity } from "./activity";
import { useEngine } from "./engine";
import { formatBytes } from "./format";
import { useT } from "./i18n";
import { useContainers } from "./queries";
import { BREAKDOWN_KEY, dueNow, onWindows, unschedule, useSchedule, wsl, type Scheduled } from "./wsldoctor";

/**
 * Compact When Idle (docs/specs/w2-wsl-doctor.md): starts a disk's compaction the next time its
 * engine is the one in use and runs no container of yours. It reads only the container list the
 * window already keeps, so it asks nothing of the engine, and with nothing scheduled it isn't
 * there at all. Mounted once beside the routes, loaded after startup.
 */
function Watch({ schedule }: { schedule: Record<string, Scheduled> }) {
  const t = useT();
  const { active } = useEngine();
  const containers = useContainers().data;
  const { runTask, notify } = useActivity();
  const queryClient = useQueryClient();
  const started = useRef(new Set<string>());

  useEffect(() => {
    for (const id of dueNow(schedule, active?.kind, containers)) {
      const s = schedule[id];
      if (!s || started.current.has(id)) continue;
      started.current.add(id);
      unschedule(id);
      notify(
        {
          tone: "info",
          title: t("wslCompactWatcher.idleToast.title", "{{engine}} is idle", { engine: engineNames[s.engine] }),
          description: t("wslCompactWatcher.idleToast.description", "Compacting {{disk}} now. Windows asks for administrator approval first.", { disk: s.name }),
        },
        "info",
      );
      const title = t("wslCompactWatcher.task.compact", "Compact {{disk}}", { disk: s.name });
      runTask(
        s.engine,
        title,
        async (jobId, onOutput) => {
          try {
            const done = await wsl.compact(id, jobId, onOutput);
            const freed = done.beforeBytes - done.afterBytes;
            notify(
              {
                tone: "ok",
                title: freed >= 100_000_000 ? t("wslCompactWatcher.doneToast.freed", "Freed {{size}}", { size: formatBytes(freed) }) : t("wslCompactWatcher.doneToast.compacted", "Compacted {{disk}}", { disk: s.name }),
                description: t("wslCompactWatcher.doneToast.size", "{{disk}} takes {{size}} on the drive now.", { disk: s.name, size: formatBytes(done.afterBytes) }),
              },
              "success",
            );
            return done;
          } finally {
            void queryClient.invalidateQueries({ queryKey: BREAKDOWN_KEY });
          }
        },
        { title, invalidate: [], quiet: () => true },
      );
    }
  }, [schedule, active?.kind, containers, runTask, notify, queryClient, t]);

  return null;
}

export default function WslCompactWatcher() {
  const schedule = useSchedule();
  if (!onWindows || Object.keys(schedule).length === 0) return null;
  return <Watch schedule={schedule} />;
}
