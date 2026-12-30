import type { QueryClient } from "@tanstack/react-query";
import { useSyncExternalStore } from "react";
import { toastQueue } from "./activity";
import type { EngineKind } from "./api";
import { t } from "./i18n";

/** A reload that answers at once still shows it happened (#98). */
export const MIN_REFRESH_MS = 600;
/** How long "Refreshed" stays after a reload you asked for. */
export const REFRESHED_MS = 3000;

export interface RefreshState {
  busy: boolean;
  /** When the last reload you asked for finished, in ms; 0 before the first. */
  doneAt: number;
}

let state: RefreshState = { busy: false, doneAt: 0 };
const listeners = new Set<() => void>();
/** The Refresh buttons on screen, each holding what else its page reads again. */
const buttons = new Set<{ current?: () => Promise<unknown> }>();

function set(next: RefreshState) {
  state = next;
  for (const l of listeners) l();
}

/**
 * Reads everything the engine shows again, for F5 and the Refresh button, along with what the page
 * on screen reads from elsewhere (Ports checks its ports again). A page with the button says
 * "Refreshed" beside it; anywhere else a short toast does, so a reload that changed nothing still
 * shows it happened.
 */
export async function refreshEngine(queryClient: QueryClient, engine: EngineKind | null) {
  if (state.busy) return;
  const started = Date.now();
  set({ ...state, busy: true });
  await Promise.all([engine && queryClient.invalidateQueries({ queryKey: [engine] }), ...[...buttons].map((b) => b.current?.())].map((p) => Promise.resolve(p).catch(() => undefined)));
  const left = MIN_REFRESH_MS - (Date.now() - started);
  if (left > 0) await new Promise((done) => setTimeout(done, left));
  set({ busy: false, doneAt: Date.now() });
  if (buttons.size === 0) toastQueue.add({ tone: "ok", title: t("refresh.done", "Refreshed") }, { timeout: REFRESHED_MS });
}

const subscribe = (listener: () => void) => {
  listeners.add(listener);
  return () => void listeners.delete(listener);
};

export function useRefreshState(): RefreshState {
  return useSyncExternalStore(subscribe, () => state);
}

/**
 * Marks a Refresh button as on screen, so a reload says so there instead of in a toast, and F5 also
 * runs what its page reads besides the engine's lists. Returns the cleanup.
 */
export function showingRefreshButton(also: { current?: () => Promise<unknown> } = {}) {
  buttons.add(also);
  return () => void buttons.delete(also);
}
