/**
 * Helpers every fixture shares: streaming over a Channel the UI passed in, cancellable jobs and timed
 * sequences. Feature fixtures in ./features import these instead of reaching into handlers.ts.
 */
import type { AppModel, ComposeProject, EngineErrorPayload } from "../../src/lib/api";

export type Args = Record<string, any>; // eslint-disable-line @typescript-eslint/no-explicit-any
export type Handler = (args: Args) => unknown;

// ───────────── Plumbing ─────────────

interface Internals {
  runCallback: (id: number, data: unknown) => void;
  invoke: (cmd: string, args?: unknown, options?: unknown) => Promise<unknown>;
}
/** What a fixture's late timer reaches after a test closed its window: nothing listens any more. */
const gone: Internals = { runCallback: () => undefined, invoke: () => Promise.resolve(undefined) };
export const internals = () => (typeof window === "undefined" ? gone : (window as unknown as { __TAURI_INTERNALS__: Internals }).__TAURI_INTERNALS__);

const sent = new WeakMap<object, number>();
/** Sends one message over a Channel the UI passed in, in order. */
export function sender<T>(channel: unknown) {
  return (message: T) => {
    const ch = channel as { id: number };
    if (!ch || typeof ch.id !== "number") return;
    const index = sent.get(ch) ?? 0;
    sent.set(ch, index + 1);
    internals().runCallback(ch.id, { index, message });
  };
}

export const cancelled: EngineErrorPayload = { code: "cancelled", message: "Cancelled", detail: null };
export const jobs = new Map<string, () => void>();

const listening = new Set<string>();
const waiting = new Map<string, (() => void)[]>();
/** Called by the IPC mock for each `listen` the window makes. */
export function heard(event: string) {
  listening.add(event);
  for (const resolve of waiting.get(event) ?? []) resolve();
  waiting.delete(event);
}
/** Resolves once something in the window listens for `event`, so an event the demo sends isn't lost. */
export function whenListening(event: string): Promise<void> {
  if (listening.has(event)) return Promise.resolve();
  return new Promise((resolve) => waiting.set(event, [...(waiting.get(event) ?? []), resolve]));
}

/** A cancellable job: `body` starts work and returns its cleanup. */
export function job<T>(jobId: string | undefined, body: (resolve: (value: T) => void, reject: (error: EngineErrorPayload) => void) => () => void): Promise<T> {
  return new Promise<T>((resolve, reject) => {
    let cleanup: () => void = () => undefined;
    let over = false;
    const finish = () => {
      over = true;
      if (jobId) jobs.delete(jobId);
      cleanup();
    };
    if (jobId) jobs.set(jobId, () => !over && (finish(), reject(cancelled)));
    cleanup = body(
      (v) => !over && (finish(), resolve(v)),
      (e) => !over && (finish(), reject(e)),
    );
  });
}

/** Runs `steps` one after another, `gap` ms apart, then resolves with `result()`. */
export function timeline<T>(jobId: string | undefined, gap: number, steps: (() => void)[], result: () => T): Promise<T> {
  return job<T>(jobId, (resolve) => {
    let i = 0;
    const timer = window.setInterval(() => {
      // A test can end while a job runs; once its window is gone, nothing is left to tell.
      if (typeof window === "undefined") return;
      if (i < steps.length) steps[i++]();
      else {
        window.clearInterval(timer);
        resolve(result());
      }
    }, gap);
    return () => window.clearInterval(timer);
  });
}

/**
 * Answers for the native save dialog (`plugin:dialog|save`, called with its `options`). A feature
 * pushes one that returns a path for the dialogs it opens; the first path wins, and with none the
 * dialog counts as cancelled, as it did before features could answer it.
 */
export const saveAnswers: ((options: Args) => string | null | undefined)[] = [];

/**
 * An app a feature adds to the Apps list (export `apps` from its fixture), with the compose file it
 * opens from. `app` returns null while the feature's switch is off, so the list stays as it was.
 */
export interface FeatureApp {
  file: string;
  app: () => AppModel | null;
  project: () => ComposeProject;
}
