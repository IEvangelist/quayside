import type { DefaultOptions } from "@tanstack/react-query";

// Imports nothing at run time, so the lists in sandboxes.ts and podman.ts, and the demo fixtures
// that import those, don't load queries.ts and the activity and engine contexts it brings.

/**
 * Every query's defaults (src/main.tsx). Coming back to the window reads nothing by itself: lists
 * keep current through engine events and their own polls, and reading every list on each focus
 * doubled the engine calls of someone switching windows once a minute. A page's main list opts in
 * with MAIN_LIST.
 */
export const queryDefaults: DefaultOptions["queries"] = {
  retry: (failures, error) => failures < 1 && error.code !== "engineChanged",
  refetchOnWindowFocus: false,
};

/** How old a page's main list must be before coming back to the window reads it again. */
export const FOCUS_EVERY = 30_000;

/** A page's main list reads again when the window comes back to the front, so what changed in a terminal shows (#98), at most once in FOCUS_EVERY. */
export const MAIN_LIST = { refetchOnWindowFocus: (query: { state: { dataUpdatedAt: number } }) => Date.now() - query.state.dataUpdatedAt >= FOCUS_EVERY };

/** The containers list's poll while nothing is settling. */
export const LIST_POLL = 15_000;
