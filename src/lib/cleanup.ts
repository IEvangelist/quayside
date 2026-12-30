import { useIsMutating, useQueryClient } from "@tanstack/react-query";
import { useRef, useState } from "react";
import type { PruneTarget } from "./api";
import { useActivity } from "./activity";
import { useActiveKind } from "./engine";
import { useT } from "./i18n";
import { useUi } from "./ui";

/**
 * A cleanup (src-tauri/src/engine/cleanup.rs). `start` reads what it would take and what it would
 * leave, lists both in the confirmation with sizes and a total, removes exactly what it listed, and
 * says what went and what that freed. All of that is in cleanupPlan.ts, which loads the first time a
 * cleanup runs, so the window's startup doesn't carry it. `isPending` holds while it reads, and while
 * a cleanup of the same kind runs on this engine from anywhere in the window.
 */
export function useCleanup(target: PruneTarget) {
  const engine = useActiveKind();
  const queryClient = useQueryClient();
  const { notify } = useActivity();
  const { confirm } = useUi();
  const t = useT();
  const running = useIsMutating({ mutationKey: [engine, "prune", target] }) > 0;
  const [reading, setReading] = useState(false);
  const busy = useRef(false);
  const start = async () => {
    if (busy.current || running) return;
    busy.current = true;
    try {
      await (await import("./cleanupPlan")).cleanUp({ engine, target, queryClient, notify, confirm, t, setReading });
    } finally {
      busy.current = false;
    }
  };
  return { start, isPending: reading || running };
}
