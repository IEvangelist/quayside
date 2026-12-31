import type { Image } from "./api";
import { formatRelative } from "./format";
import type { ImageUpdates, UpdateCheck } from "./imageUpdateResults";

/**
 * What the image pages and the update dialog say about one image's update. Apart from
 * imageUpdateResults.ts, whose results the Containers list reads at startup, so they load with those.
 */

const bareId = (id: string) => id.replace(/^sha256:/, "");
/** IDs match when one starts the other, as engines shorten them differently. */
export const sameId = (a: string, b: string) => {
  const [x, y] = [bareId(a), bareId(b)];
  return x === y || (Math.min(x.length, y.length) >= 12 && (x.startsWith(y) || y.startsWith(x)));
};

/** The result for one image row, when it's still about that image: a pull since then makes it stale. */
export function checkFor(updates: ImageUpdates | undefined, image: Pick<Image, "id" | "repository" | "tag">): UpdateCheck | null {
  if (!updates || !image.repository || !image.tag) return null;
  const reference = `${image.repository}:${image.tag}`;
  return updates.checks.find((c) => c.reference === reference && sameId(c.imageId, image.id)) ?? null;
}

/** The update of `reference` that can still be rolled back, if there's one. */
export const undoableFor = (updates: ImageUpdates | undefined, reference: string | null, now = Date.now()) =>
  (reference && updates?.undoable.find((a) => a.reference === reference && a.untilMs > now)) || null;

/** Unix seconds for an RFC 3339 time, or null. */
export function seconds(iso: string | null | undefined): number | null {
  const ms = iso ? Date.parse(iso) : NaN;
  return Number.isNaN(ms) ? null : ms / 1000;
}

/** "published 3 days ago", or nothing when the registry didn't say. */
export function publishedText(iso: string | null | undefined, now = Date.now()): string | null {
  const s = seconds(iso);
  return s == null ? null : `published ${formatRelative(s, now)}`;
}
