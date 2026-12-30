/**
 * Which components render, counted as React DevTools counts them: React hands each commit to
 * DevTools' global hook, and a component rendered in that commit when React did work on it (its
 * PerformedWork flag), as opposed to reusing it. React looks for the hook as it loads, so install
 * it before anything imports react-dom:
 *
 *   const renders = await vi.hoisted(async () => (await import("./renderCount")).countRenders());
 */

interface Fiber {
  tag: number;
  type: unknown;
  flags: number;
  alternate: Fiber | null;
  child: Fiber | null;
  sibling: Fiber | null;
  return: Fiber | null;
}

/** Function, class, forwardRef and simple memo components; a memo with a compare function renders through its inner one. */
const COMPONENT_TAGS = new Set([0, 1, 11, 15]);
const PERFORMED_WORK = 1;

function nameOf(fiber: Fiber): string {
  const type = fiber.type as { displayName?: string; name?: string; render?: { displayName?: string; name?: string } } | null;
  return type?.displayName || type?.name || type?.render?.displayName || type?.render?.name || "Anonymous";
}

/** The fibers React worked on in a commit: it walks only into children it made again, as DevTools does. */
function renderedIn(fiber: Fiber, out: Fiber[]) {
  if (fiber.alternate && fiber.child === fiber.alternate.child) return;
  for (let child = fiber.child; child; child = child.sibling) {
    if (COMPONENT_TAGS.has(child.tag) && (child.alternate === null || (child.flags & PERFORMED_WORK) !== 0)) out.push(child);
    renderedIn(child, out);
  }
}

export interface Render {
  /** The component's name. */
  name: string;
  /** The innermost of the zones it rendered inside (itself included), or null outside them all. */
  zone: string | null;
}

export function countRenders() {
  let zones: Set<string> | null = null;
  let made: Render[] = [];
  const zoneOf = (fiber: Fiber) => {
    for (let f: Fiber | null = fiber; f; f = f.return) {
      if (COMPONENT_TAGS.has(f.tag) && zones?.has(nameOf(f))) return nameOf(f);
    }
    return null;
  };
  (globalThis as { __REACT_DEVTOOLS_GLOBAL_HOOK__?: unknown }).__REACT_DEVTOOLS_GLOBAL_HOOK__ = {
    supportsFiber: true,
    renderers: new Map(),
    inject: () => 1,
    onCommitFiberRoot(_renderer: number, root: { current: Fiber }) {
      if (!zones) return;
      const fibers: Fiber[] = [];
      renderedIn(root.current, fibers);
      for (const fiber of fibers) made.push({ name: nameOf(fiber), zone: zoneOf(fiber) });
    },
    onCommitFiberUnmount() {},
    onPostCommitFiberRoot() {},
  };
  return {
    /** Counts from now, noting which of `zones` (component names) each render is inside. */
    start(names: string[]) {
      zones = new Set(names);
      made = [];
    },
    /** Stops counting, and returns every render since `start`. */
    stop(): Render[] {
      zones = null;
      return made;
    },
  };
}

/** How many times each component rendered, most first: `{ Sidebar: 50, NavItem: 1000 }`. */
export function tally(renders: Render[]): Record<string, number> {
  const counts = new Map<string, number>();
  for (const r of renders) counts.set(r.name, (counts.get(r.name) ?? 0) + 1);
  return Object.fromEntries([...counts].sort((a, b) => b[1] - a[1]));
}
