import { useQueryClient, type QueryKey } from "@tanstack/react-query";
import { useEffect } from "react";
import { useActiveKind } from "./engine";
import { LIST_POLL } from "./queryDefaults";

/**
 * Reads a list the backend builds from the engine's container list (apps, dev containers,
 * sandboxes) when the window's containers poll starts, every `every` milliseconds, rather than on a
 * timer of its own: asked together, both are answered from one `ps`, since `Backend::containers`
 * shares a list (src-tauri/src/engine/shared.rs). On timers of their own they drifted apart and
 * listed again, 7 lists a minute on Apps and 8 on Sandboxes where 4 do.
 *
 * The query keeps a timer of its own at twice `every`, which runs only if the containers poll stops.
 */
export function useWithContainersPoll(queryKey: QueryKey, every: number) {
  const client = useQueryClient();
  const engine = useActiveKind();
  const key = JSON.stringify(queryKey);
  useEffect(() => {
    const cache = client.getQueryCache();
    return cache.subscribe((event) => {
      if (event.type !== "updated" || event.action.type !== "fetch") return;
      const [kind, name, ...rest] = event.query.queryKey;
      if (kind !== engine || name !== "containers" || rest.length) return;
      queueMicrotask(() => {
        const list = cache.find({ queryKey: JSON.parse(key) as QueryKey, exact: true });
        // Due at the poll nearest its time, so a list read every 30 s goes with every second containers poll.
        if (!list?.isActive() || list.state.fetchStatus !== "idle" || Date.now() - list.state.dataUpdatedAt < every - LIST_POLL / 2) return;
        void client.refetchQueries({ queryKey: list.queryKey, exact: true }, { cancelRefetch: false });
      });
    });
  }, [client, engine, key, every]);
}
