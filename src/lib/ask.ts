import { useSyncExternalStore } from "react";

/**
 * Ask Quayside: one open-ended conversation with the assistant, in a dock beside the page
 * (components/ai/AskDock.tsx, loaded on first use). This is its small, always-loaded half: whether
 * the dock is open, the question someone just asked from the title bar, the command palette or the
 * AI page, and what the page in view is about. Its own store, so opening it re-renders only the dock.
 */

export interface AskRequest {
  /** Increases with each request, so the dock acts on each once. */
  id: number;
  question: string;
  /** A request that must not continue the current conversation (New Conversation, Ask Again). */
  fresh?: boolean;
}

export interface AskState {
  open: boolean;
  /** Set once the dock has been opened, so it stays mounted (with its conversation) after closing. */
  mounted: boolean;
  request: AskRequest | null;
}

type Listener = () => void;

let state: AskState = { open: false, mounted: false, request: null };
const listeners = new Set<Listener>();
let nextId = 0;

function set(next: AskState) {
  state = next;
  listeners.forEach((l) => l());
}

export const askNow = () => state;

export function subscribeAsk(listener: Listener) {
  listeners.add(listener);
  return () => void listeners.delete(listener);
}

/** Opens the dock, keeping its conversation. */
export function openAsk() {
  if (!state.open) set({ ...state, open: true, mounted: true });
}

export function closeAsk() {
  if (state.open) set({ ...state, open: false });
}

export function toggleAsk() {
  if (state.open) closeAsk();
  else openAsk();
}

/** Opens the dock and asks: a follow-up in the conversation when one is open and idle, otherwise a new one. */
export function askQuestion(question: string, options: { fresh?: boolean } = {}) {
  const q = question.trim();
  if (!q) return openAsk();
  set({ open: true, mounted: true, request: { id: ++nextId, question: q, fresh: options.fresh } });
}

export function useAsk(): AskState {
  return useSyncExternalStore(subscribeAsk, askNow, askNow);
}

/** Tests start closed. */
export function resetAsk() {
  state = { open: false, mounted: false, request: null };
  listeners.forEach((l) => l());
}
