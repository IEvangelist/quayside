/**
 * Exact pull counts in the Marketplace (docs/specs/marketplace-pulls.md). Without a scenario the demo
 * is a visit within a day of the last one: the catalog comes with the exact counts Quayside kept
 * (demo/fixtures/extensions.ts), and only Redis Insight, which Docker Hub has no repository for, is
 * asked about again and answered from what's kept. The scenarios open the Marketplace for the first
 * time, so the catalog's rounded figures show until the exact counts arrive a few at a time, or until
 * Docker Hub limits requests or can't be reached.
 */
import type { CatalogEntry } from "../../../src/lib/extensions";
import type { PullCount, PullsSummary } from "../../../src/lib/marketplacePulls";
import { catalog } from "../extensions";
import { sender, timeline, type Handler } from "../plumbing";
import { pace } from "../params";
import { scenario } from "../world";

const id = "marketplace-pulls";
export const scenarios = {
  [`${id}-first-visit`]: "The Marketplace opens for the first time: the catalog's rounded figures, then exact counts three at a time",
  [`${id}-limited`]: "Docker Hub limits requests after four exact counts, so the rest keep the catalog's rounded figures",
  [`${id}-unreachable`]: "Docker Hub can't be reached for exact counts, so every card keeps its rounded figure",
};
const is = (name: string) => scenario === `${id}-${name}`;
const firstVisit = is("first-visit") || is("limited") || is("unreachable");

/** What Docker Hub's repository API answers, by repository. */
const exact = new Map(catalog.map((e) => [e.image, e.pulls]));

/** The catalog as a first visit gets it: Docker Hub's rounded figures only, ordered by them, as src-tauri/src/extensions/mod.rs orders it. */
function rounded(list: CatalogEntry[]): CatalogEntry[] {
  const figure = (e: CatalogEntry) => e.roundedPulls?.about ?? -1;
  return list.map((e) => ({ ...e, pulls: null })).sort((a, b) => figure(b) - figure(a) || a.title.toLowerCase().localeCompare(b.title.toLowerCase()));
}

export const wraps: Record<string, (base: Handler) => Handler> = {
  extensions_catalog: (base) => (args) => (firstVisit ? rounded(base(args) as CatalogEntry[]) : base(args)),
};

const summary = (s: Partial<PullsSummary>): PullsSummary => ({ read: 0, cached: 0, failed: 0, held: 0, limitedUntilMs: null, elapsedMs: 0, ...s });

export const handlers: Record<string, Handler> = {
  extensions_pull_counts: (a) => {
    const send = sender<PullCount[]>(a.onCounts);
    const images = (a.images as string[] | undefined) ?? [];
    const answer = (image: string): PullCount => ({ image, pulls: exact.get(image) ?? null });
    if (is("unreachable")) return timeline(a.jobId, 1500, [], () => summary({ failed: images.length, elapsedMs: 1500 }));
    if (is("limited")) {
      const read = images.slice(0, 4);
      return timeline(a.jobId, 900, [() => send(read.map(answer))], () => summary({ read: read.length, held: images.length - read.length, limitedUntilMs: Date.now() + 60_000, elapsedMs: 1800 }));
    }
    if (is("first-visit")) {
      // Three at a time, as Docker Hub answers a few requests at once.
      const batches = Array.from({ length: Math.ceil(images.length / 3) }, (_, i) => images.slice(i * 3, i * 3 + 3));
      const gap = 1200 * pace;
      return timeline(a.jobId, gap, [...batches.map((batch) => () => send(batch.map(answer)))], () => summary({ read: images.length, elapsedMs: gap * batches.length }));
    }
    return timeline(a.jobId, 120, [() => send(images.map(answer))], () => summary({ cached: images.length, elapsedMs: 4 }));
  },
};
