import { useMemo, useRef, useSyncExternalStore } from "react";
import type { ContainerStats } from "./api";
import { useActiveKind } from "./engine";
import { STATS_INTERVAL, statsHistoryFor, subscribeStats, useStatsQuery, type StatsSample } from "./queries";

/**
 * Polls resource usage only while the window is visible and something needs it, for a container's
 * own page; the Containers list samples with `useStatsSampling` (queries.ts) instead, whose cells
 * follow the readings themselves. Keeps a short rolling history per container so the Stats tab's
 * charts have a trend to draw.
 */
export function useStats(enabled = true) {
  const lastSeen = useRef(new Map<string, { stats: ContainerStats; at: number }>());
  const query = useStatsQuery(enabled);

  // Built once per sample, so the lookups are stable between samples.
  const data = query.data;
  const find = useMemo(() => {
    const byId = new Map<string, ContainerStats>();
    for (const s of data ?? []) byId.set(s.id, s);
    const lookup = (id: string) => byId.get(id) ?? [...byId.values()].find((s) => s.id.startsWith(id) || id.startsWith(s.id));
    // A single sample occasionally omits a running container; hold its last reading briefly rather than flash "—".
    return (id: string) => {
      const fresh = lookup(id);
      if (fresh) {
        lastSeen.current.set(id, { stats: fresh, at: Date.now() });
        return fresh;
      }
      const held = lastSeen.current.get(id);
      return held && Date.now() - held.at < STATS_INTERVAL * 3 ? held.stats : undefined;
    };
  }, [data]);
  // Only what callers use: spreading the query would also re-render them whenever a fetch starts or ends.
  return { data, error: query.error, isError: query.isError, find };
}

/**
 * A container's rolling history, for charts. Shared by every stats reader, and re-renders with each
 * sample whichever reader took it, even when the readings didn't change. Pair it with `useStats`,
 * which does the sampling.
 */
export function useStatsHistory(id: string): StatsSample[] {
  const engine = useActiveKind();
  const read = () => statsHistoryFor(engine, id);
  return useSyncExternalStore(subscribeStats, read, read);
}
