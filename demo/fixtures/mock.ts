/** Installs Tauri's IPC mocks so the real app runs in a browser against the fixtures. */
import { mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { dispatch } from "./handlers";
import { ipcLog } from "./params";
import { heard, internals } from "./plumbing";

/** One IPC call the UI made: `seq` orders them, `t` is milliseconds since the page loaded. */
export interface IpcCall {
  seq: number;
  t: number;
  cmd: string;
  args: Record<string, unknown>;
}

declare global {
  interface Window {
    /** With `?ipclog=1`, every IPC call since the page loaded, oldest first. Flows read it. */
    __quaysideIpc?: IpcCall[];
  }
}

const MAX_CALLS = 20_000;
const MAX_TEXT = 2_000;
const MAX_ITEMS = 200;

/** A JSON-safe copy of a call's arguments: a Channel becomes `__CHANNEL__:<id>`, and long text, lists and bytes are cut short. */
export function loggable(args: Record<string, unknown>): Record<string, unknown> {
  try {
    const text = JSON.stringify(args, (_key, value: unknown) => {
      if (typeof value === "string" && value.length > MAX_TEXT) return `${value.slice(0, MAX_TEXT)}… (${value.length} characters)`;
      if (Array.isArray(value) && value.length > MAX_ITEMS) return [...value.slice(0, MAX_ITEMS), `… (${value.length} items)`];
      if (value instanceof ArrayBuffer || ArrayBuffer.isView(value)) return `(${value.byteLength} bytes)`;
      return value;
    });
    return text ? (JSON.parse(text) as Record<string, unknown>) : {};
  } catch {
    return { unloggable: Object.keys(args) };
  }
}

/**
 * A result as it comes out of Tauri's IPC: a copy made for this call. Fixtures keep their lists and
 * change them in place, but the app's tables keep their rows until the data's identity changes
 * (docs/performance.md), so handing out the fixture's own objects would show a stale list.
 */
export function acrossIpc<T>(value: T): T {
  if (value === null || typeof value !== "object") return value;
  try {
    return structuredClone(value);
  } catch {
    return value;
  }
}

/** `log` keeps every call on `window.__quaysideIpc`; it defaults to `?ipclog=1`. */
export function installMocks({ log = ipcLog }: { log?: boolean } = {}) {
  mockWindows("main");
  const calls: IpcCall[] = [];
  if (log) window.__quaysideIpc = calls;
  let seq = 0;
  mockIPC(
    (cmd, args) => {
      const plain = (args ?? {}) as Record<string, unknown>;
      if (log) {
        calls.push({ seq: ++seq, t: Math.round(performance.now()), cmd, args: loggable(plain) });
        if (calls.length > MAX_CALLS) calls.splice(0, calls.length - MAX_CALLS);
      }
      return Promise.resolve(dispatch(cmd, plain)).then(acrossIpc);
    },
    { shouldMockEvents: true },
  );
  // The mock answers `listen` itself; note each one, so fixtures can send an event once it's heard.
  const mocked = internals();
  const invoke = mocked.invoke;
  mocked.invoke = (cmd, args, options) => {
    const result = invoke(cmd, args, options);
    const event = (args as { event?: unknown } | undefined)?.event;
    if (cmd === "plugin:event|listen" && typeof event === "string") heard(event);
    return result;
  };
}
