/** Where a focus move that had to wait may still take focus from (see `focusIsStill`). */
export interface StillFocus {
  /** Whatever had focus when the wait began. */
  from?: Element | null;
  /** The component's own part: focus anywhere inside it may move. */
  within?: readonly (Element | null | undefined)[];
}

/**
 * Whether a focus move that waited for a frame, a timer or an async result may still happen: focus
 * is on the page's body or on the main pane itself, where it rests after a page opens, still on
 * `from`, or inside `within`. Anywhere else, the person moved it meanwhile and keeps their place,
 * rather than tabbing to Cancel while a debug shell starts and pressing Enter in the shell.
 */
export function focusIsStill({ from, within = [] }: StillFocus = {}): boolean {
  const active = document.activeElement;
  if (!active || active === document.body || active === document.documentElement || active.id === "main") return true;
  return active === from || within.some((el) => !!el && el.contains(active));
}

/** Focuses `target` if `focusIsStill(still)`. Returns whether it did. */
export function focusIfStill(target: HTMLElement | null | undefined, still: StillFocus, options?: FocusOptions): boolean {
  if (!target || !focusIsStill(still)) return false;
  target.focus(options);
  return true;
}
