/** Small, dependency-free layouts for Quayside's graphs. */

/**
 * Columns by dependency depth: a node sits one column right of the deepest thing it depends on.
 * Unknown dependencies are ignored, and cycles (which Compose rejects) fall back to column 0.
 */
export function depthColumns(nodes: { id: string; deps: string[] }[]): Map<string, number> {
  const byId = new Map(nodes.map((n) => [n.id, n]));
  const depth = new Map<string, number>();
  const visiting = new Set<string>();
  const visit = (id: string): number => {
    if (depth.has(id)) return depth.get(id)!;
    if (visiting.has(id)) return 0;
    visiting.add(id);
    const deps = (byId.get(id)?.deps ?? []).filter((d) => byId.has(d));
    const d = deps.length ? Math.max(...deps.map(visit)) + 1 : 0;
    visiting.delete(id);
    depth.set(id, d);
    return d;
  };
  for (const n of nodes) visit(n.id);
  return depth;
}

/**
 * Orders the right column of a two-column graph by the average position of what each item links
 * to on the left (the barycenter heuristic), which removes most crossings.
 */
export function barycenterOrder<T>(items: T[], links: (item: T) => number[], tiebreak: (a: T, b: T) => number): T[] {
  const score = (item: T) => {
    const l = links(item);
    return l.length ? l.reduce((s, v) => s + v, 0) / l.length : Number.MAX_SAFE_INTEGER;
  };
  return [...items].sort((a, b) => score(a) - score(b) || tiebreak(a, b));
}

/** A smooth left-to-right connector between two points. */
export function curve(x1: number, y1: number, x2: number, y2: number) {
  const dx = Math.max(24, (x2 - x1) / 2);
  return `M ${x1} ${y1} C ${x1 + dx} ${y1}, ${x2 - dx} ${y2}, ${x2} ${y2}`;
}

/**
 * One letter for each network, so its dots read without their color: the first letter of each word
 * in its name that no network before it took (`default` is D, `backend` B, then `bridge` R), else a
 * digit.
 */
export function networkMarks(names: readonly string[]): string[] {
  const taken = new Set<string>();
  return names.map((name) => {
    const letters = name.toUpperCase().replace(/[^A-Z0-9]/g, "");
    const starts = name.split(/[^A-Za-z0-9]+/).flatMap((word) => (word ? [word[0].toUpperCase()] : []));
    const mark = [...starts, ...letters, ..."123456789"].find((c) => !taken.has(c)) ?? "#";
    taken.add(mark);
    return mark;
  });
}
