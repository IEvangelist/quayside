import { useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef } from "react";
import { engineNames } from "./api";
import { useActivity } from "./activity";
import { useEngine } from "./engine";
import { formatBytes } from "./format";
import { useContainers } from "./queries";
import { BREAKDOWN_KEY, dueNow, onWindows, unschedule, useSchedule, wsl, type Scheduled } from "./wsldoctor";

/**
 * Compact When Idle (docs/specs/w2-wsl-doctor.md): starts a disk's compaction the next time its
 * engine is the one in use and runs no container of yours. It reads only the container list the
 * window already keeps, so it asks nothing of the engine, and with nothing scheduled it isn't
 * there at all. Mounted once beside the routes, loaded after startup.
 */
function Watch({ schedule }: { schedule: Record<string, Scheduled> }) {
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
      notify({ tone: "info", title: `${engineNames[s.engine]} is idle`, description: `Compacting ${s.name} now. Windows asks for administrator approval first.` }, "info");
      runTask(
        s.engine,
        `Compact ${s.name}`,
        async (jobId, onOutput) => {
          try {
            const done = await wsl.compact(id, jobId, onOutput);
            const freed = done.beforeBytes - done.afterBytes;
            notify({ tone: "ok", title: freed >= 100_000_000 ? `Freed ${formatBytes(freed)}` : `Compacted ${s.name}`, description: `${s.name} takes ${formatBytes(done.afterBytes)} on the drive now.` }, "success");
            return done;
          } finally {
            void queryClient.invalidateQueries({ queryKey: BREAKDOWN_KEY });
          }
        },
        { title: `Compact ${s.name}`, invalidate: [], quiet: () => true },
      );
    }
  }, [schedule, active?.kind, containers, runTask, notify, queryClient]);

  return null;
}

export default function WslCompactWatcher() {
  const schedule = useSchedule();
  if (!onWindows || Object.keys(schedule).length === 0) return null;
  return <Watch schedule={schedule} />;
}
