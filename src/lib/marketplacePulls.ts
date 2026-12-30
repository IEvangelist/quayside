import { useQuery, useQueryClient, type QueryClient } from "@tanstack/react-query";
import { Channel } from "@tauri-apps/api/core";
import { useEffect, useMemo, useState } from "react";
import { call } from "./api";
import type { CatalogEntry } from "./extensions";
import { formatLocale } from "./locale";

/**
 * Exact pull counts for the Marketplace (docs/specs/marketplace-pulls.md). Docker Hub's catalog
 * rounds each extension's pulls ("10K+"), so once the catalog has loaded, Quayside reads the exact
 * counts it lacks from Docker Hub (src-tauri/src/extensions/pulls.rs) and they fill in card by card.
 */

export interface PullCount {
  image: string;
  /** Docker Hub's exact count, or null when it has none for this repository. */
  pulls: number | null;
}

export interface PullsSummary {
  /** Counts Docker Hub answered just now. */
  read: number;
  /** Counts answered from the last day's. */
  cached: number;
  /** Counts Docker Hub didn't answer: an error, or no answer in time. */
  failed: number;
  /** Counts left unread because Docker Hub is limiting requests. */
  held: number;
  /** While Docker Hub limits requests, when Quayside may ask again. */
  limitedUntilMs: number | null;
  elapsedMs: number;
}

/** Where reading stands: under way, finished, stopped by Docker Hub's rate limit, or Docker Hub couldn't be reached. */
export type PullsPhase = "idle" | "reading" | "done" | "limited" | "unreachable";

export interface PullsState {
  /** Exact counts by repository; null when Docker Hub has none for it. */
  exact: Readonly<Record<string, number | null>>;
  phase: PullsPhase;
  limitedUntilMs: number | null;
}

export const PULLS_KEY = ["extensions", "pulls"] as const;
const EMPTY: PullsState = { exact: {}, phase: "idle", limitedUntilMs: null };

export const pullsApi = {
  read: (images: string[], jobId: string, onCounts: (counts: PullCount[]) => void) => {
    const channel = new Channel<PullCount[]>();
    channel.onmessage = onCounts;
    return call<PullsSummary>("extensions_pull_counts", { images, jobId, onCounts: channel });
  },
};

/** The exact count Quayside has for an extension, or null. */
export function exactPulls(entry: CatalogEntry, state: PullsState): number | null {
  return state.exact[entry.image] ?? entry.pulls;
}

export type MarketplaceSort = "pulls" | "name";

/** The catalog in a sort's order: most pulled first, by the exact count where Quayside has it and the catalog's figure otherwise, or by name. */
export function orderCatalog(entries: readonly CatalogEntry[], sort: MarketplaceSort, exact: (entry: CatalogEntry) => number | null): CatalogEntry[] {
  const locale = formatLocale();
  const byName = (a: CatalogEntry, b: CatalogEntry) => a.title.localeCompare(b.title, locale, { sensitivity: "base" }) || a.image.localeCompare(b.image);
  if (sort === "name") return [...entries].sort(byName);
  const count = (e: CatalogEntry) => exact(e) ?? e.roundedPulls?.about ?? -1;
  return [...entries].sort((a, b) => count(b) - count(a) || byName(a, b));
}

/**
 * The catalog in `sort`'s order, worked out when the list opens, the sort changes or `sortAgain` is
 * called. Exact counts arriving change what the cards say but not where they are, so nothing moves
 * under the pointer; `outOfOrder` says when they'd put Most Pulled in another order.
 */
export function useMarketplaceOrder(entries: readonly CatalogEntry[] | undefined, sort: MarketplaceSort, pulls: PullsState) {
  const [round, setRound] = useState(0);
  const key = entries ? `${round}\n${sort}\n${entries.map((e) => e.image).join("\n")}` : "";
  const [frozen, setFrozen] = useState<{ key: string; order: string[] } | null>(null);
  const exact = (e: CatalogEntry) => exactPulls(e, pulls);
  let order = frozen?.order;
  if (entries && frozen?.key !== key) {
    order = orderCatalog(entries, sort, exact).map((e) => e.image);
    setFrozen({ key, order });
  }
  const ordered = useMemo(() => {
    const byImage = new Map((entries ?? []).map((e) => [e.image, e]));
    return (order ?? []).flatMap((image) => byImage.get(image) ?? []);
  }, [entries, order]);
  const outOfOrder = useMemo(() => {
    if (!entries || sort !== "pulls" || !order) return false;
    return orderCatalog(entries, sort, (e) => exactPulls(e, pulls)).some((e, i) => e.image !== order[i]);
  }, [entries, sort, order, pulls]);
  return { ordered, outOfOrder, sortAgain: () => setRound((r) => r + 1) };
}

// One read at a time for each query client, whichever page started it.
const reading = new WeakMap<QueryClient, Promise<void>>();

function phaseOf(summary: PullsSummary): PullsPhase {
  if (summary.limitedUntilMs != null) return "limited";
  return summary.failed > 0 && summary.read + summary.cached === 0 ? "unreachable" : "done";
}

/** Reads the exact counts the catalog lacks into the query cache, unless a read is under way. */
export function readMissing(client: QueryClient, catalog: readonly CatalogEntry[]): Promise<void> {
  const running = reading.get(client);
  if (running) return running;
  const known = (client.getQueryData<PullsState>(PULLS_KEY) ?? EMPTY).exact;
  const missing = catalog.filter((e) => e.pulls == null && !(e.image in known)).map((e) => e.image);
  if (!missing.length) return Promise.resolve();
  const change = (f: (s: PullsState) => PullsState) => client.setQueryData<PullsState>(PULLS_KEY, (s) => f(s ?? EMPTY));
  change((s) => ({ ...s, phase: "reading" }));
  const run = pullsApi
    .read(missing, crypto.randomUUID(), (counts) => change((s) => ({ ...s, exact: { ...s.exact, ...Object.fromEntries(counts.map((c) => [c.image, c.pulls])) } })))
    .then(
      (summary) => change((s) => ({ ...s, phase: phaseOf(summary), limitedUntilMs: summary.limitedUntilMs })),
      () => change((s) => ({ ...s, phase: "unreachable" })),
    )
    .then(() => {
      reading.delete(client);
    });
  reading.set(client, run);
  return run;
}

/** The Marketplace's exact counts: once its catalog has loaded, the ones it lacks are read in the background. */
export function useExactPulls(catalog: readonly CatalogEntry[] | undefined): PullsState {
  const client = useQueryClient();
  const { data } = useQuery({ queryKey: PULLS_KEY, queryFn: () => client.getQueryData<PullsState>(PULLS_KEY) ?? EMPTY, initialData: EMPTY, staleTime: Infinity });
  useEffect(() => {
    if (catalog) void readMissing(client, catalog);
  }, [client, catalog]);
  return data;
}
