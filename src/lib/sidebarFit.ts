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

/** How tall the groups stand with `shown[i]` pages of group i in view. */
function heightOf(groups: FitGroup[], shown: number[], sizes: FitSizes) {
  let height = 0;
  let drawn = 0;
  shown.forEach((count, i) => {
    // A group whose pages all moved into More leaves with them; a folded group keeps its heading.
    if (count === 0 && groups[i].pages.length > 0) return;
    height += sizes.heading + sizes.headingGap + count * sizes.page;
    drawn++;
  });
  return height + Math.max(0, drawn - 1) * sizes.groupGap;
}

/**
 * The pages that move into More when `room` pixels can't hold them all. Every group keeps its
 * heading and first two pages in view (one, when two each don't fit), so a short window still shows
 * what each group holds; the room left goes to the rest in sidebar order. Returns them in order.
 */
export function overflowPages(groups: FitGroup[], sizes: FitSizes, room: number): string[] {
  const all = groups.map((g) => g.pages.length);
  if (heightOf(groups, all, sizes) <= room) return [];
  for (const keep of [2, 1, 0]) {
    const shown = groups.map((g) => Math.min(keep, g.pages.length));
    if (keep > 0 && heightOf(groups, shown, sizes) > room) continue;
    fill: for (let i = 0; i < groups.length; i++) {
      while (shown[i] < groups[i].pages.length) {
        shown[i]++;
        if (heightOf(groups, shown, sizes) > room) {
          shown[i]--;
          break fill;
        }
      }
    }
    return groups.flatMap((g, i) => g.pages.slice(shown[i]));
  }
  return [];
}
