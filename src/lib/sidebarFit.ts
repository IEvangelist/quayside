/** A sidebar group as it's drawn: the pages laid out under its heading, in order. */
export interface FitGroup {
  /** Its open pages, or only the current page while the group is folded. */
  pages: string[];
}

/** Heights in pixels, read from the sidebar as drawn. */
export interface FitSizes {
  /** A group's heading. */
  heading: number;
  /** Between a heading and its first page. */
  headingGap: number;
  /** One page's row. */
  page: number;
  /** Between two groups. */
  groupGap: number;
}

/**
 * The pages that move into More when `room` pixels can't hold them all. Every group keeps its
 * heading and first two pages in view (one, when two each don't fit), so a short window still shows
 * what each group holds; the room left goes to the rest in sidebar order. Returns them in order.
 */
export function overflowPages(groups: FitGroup[], sizes: FitSizes, room: number): string[] {
  const all = groups.map((g) => g.pages.length);
  // A group whose pages all moved into More leaves with them; a folded group keeps its heading.
  const fits = (shown: number[]) =>
    shown.reduce((height, count, i) => (count || !all[i] ? height + sizes.heading + sizes.headingGap + count * sizes.page + sizes.groupGap : height), -sizes.groupGap) <= room;
  if (fits(all)) return [];
  for (const keep of [2, 1, 0]) {
    const shown = all.map((n) => Math.min(keep, n));
    if (keep && !fits(shown)) continue;
    for (let i = 0; i < shown.length; i++) {
      while (shown[i] < all[i] && fits(shown.map((n, j) => (j === i ? n + 1 : n)))) shown[i]++;
      if (shown[i] < all[i]) break;
    }
    return groups.flatMap((g, i) => g.pages.slice(shown[i]));
  }
  return [];
}
