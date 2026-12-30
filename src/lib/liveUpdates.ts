/**
 * Pause Live Updates (WCAG 2.2.2). While paused, nothing on a timer reads an engine: lists stop
 * refreshing, the Stats tab's charts and the Engines page's glances stop sampling, and what engine
 * events changed waits. What you do in Quayside still refreshes what it changes, and a page you open
 * still loads once. Resume reads what changed meanwhile. It lasts until Resume or a restart.
 *
 * TanStack Query's timers poll only while the window counts as focused, so pausing tells its
 * `focusManager` the window isn't, as hiding it in the tray does (`setWindowAway`). Pollers of our
 * own wait for `usePageVisible()` in `queries.ts`, which is false while paused or away.
 */
import { focusManager } from "@tanstack/react-query";
import { useSyncExternalStore } from "react";

let paused = false;
let pausedAt: number | null = null;
/** The window is in the tray or minimized, where WebView2 still reports the page as visible. */
let away = false;
const listeners = new Set<() => void>();
const resumes = new Set<() => void>();

function applyFocus() {
  focusManager.setFocused(paused || away ? false : undefined);
}

/** Pauses or resumes every live update in the window. */
export function setLiveUpdatesPaused(next: boolean) {
  if (next === paused) return;
  paused = next;
  pausedAt = next ? Date.now() : null;
  // Held engine events go out first, so the refetch Resume sets off reads what they changed once.
  if (!next) resumes.forEach((resume) => resume());
  applyFocus();
  listeners.forEach((listener) => listener());
}

export const pauseLiveUpdates = () => setLiveUpdatesPaused(true);
export const resumeLiveUpdates = () => setLiveUpdatesPaused(false);

/** Whether live updates are paused now, for code outside React. */
export const liveUpdatesPaused = () => paused;

/** Whether the window is in the tray or minimized; nothing polls then either. */
export function setWindowAway(next: boolean) {
  if (next === away) return;
  away = next;
  applyFocus();
  listeners.forEach((listener) => listener());
}

/** Whether the window is in the tray or minimized now, for code outside React. */
export const windowAway = () => away;

/** Calls `resume` each time live updates resume. Returns the unsubscribe. */
export function onLiveUpdatesResume(resume: () => void): () => void {
  resumes.add(resume);
  return () => void resumes.delete(resume);
}

/** Calls `listener` when live updates pause or resume, or the window goes away or comes back. Returns the unsubscribe. */
export const onLiveUpdatesChange = (listener: () => void) => {
  listeners.add(listener);
  return () => void listeners.delete(listener);
};

const subscribe = onLiveUpdatesChange;

/** Whether live updates are paused, re-rendering when that changes. */
export function useLiveUpdatesPaused(): boolean {
  return useSyncExternalStore(subscribe, () => paused, () => paused);
}

/** Whether the window is in the tray or minimized, re-rendering when that changes. */
export function useWindowAway(): boolean {
  return useSyncExternalStore(subscribe, () => away, () => away);
}

/** When live updates were paused, or null while they run. */
export function useLiveUpdatesPausedAt(): number | null {
  return useSyncExternalStore(subscribe, () => pausedAt, () => pausedAt);
}
