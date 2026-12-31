import { getCurrentWindow } from "@tauri-apps/api/window";
import { useEffect, useRef, useSyncExternalStore } from "react";
import { useT } from "./i18n";
import { usePreference } from "./preferences";
import { useUi } from "./ui";

// A type only, so it costs startup nothing; fixtures and panels written against this module import it here.
export type { TextFix } from "./dockerfileEditorCalls";

/**
 * The Dockerfile editor's text while it isn't saved, kept for the session (docs/specs/dockerfile-editor.md,
 * "Save"). Recent Dockerfiles reads it to mark files Unsaved, and closing the window asks first while
 * any is. Startup imports this for the close guard, so it holds only that: the editor's checks and
 * calls are in `dockerfileEditorCalls.ts`, and nothing here loads CodeMirror.
 */

/** How a file writes its lines, so saving writes them back the same way. */
export interface FileFormat {
  crlf: boolean;
  bom: boolean;
  /** Whether the file ends with a line break. */
  finalNewline: boolean;
}

// ───────────── Unsaved text ─────────────

export interface DockerfileBuffer {
  path: string;
  /** The editor's text now. */
  text: string;
  /** The file as the editor last read or saved it: its text in the editor's form, and its fingerprint. */
  saved: { text: string; fingerprint: string };
  format: FileFormat;
  /** The editor's undo history and selection. Only the editor reads it. */
  snapshot?: unknown;
  /** When it was last used, to keep the most recent. */
  at: number;
}

/** How many files the editor keeps text for. */
export const MAX_BUFFERS = 20;

const buffers = new Map<string, DockerfileBuffer>();
const listeners = new Set<() => void>();
let unsaved: ReadonlySet<string> = new Set();

const isUnsaved = (b: DockerfileBuffer) => b.text !== b.saved.text;

function publish() {
  const next = new Set([...buffers.values()].filter(isUnsaved).map((b) => b.path));
  if (next.size === unsaved.size && [...next].every((p) => unsaved.has(p))) return;
  unsaved = next;
  for (const listener of listeners) listener();
}

/** The text kept for a Dockerfile, if the editor had it open this session. */
export function readBuffer(path: string): DockerfileBuffer | undefined {
  return buffers.get(path);
}

/**
 * Keeps the editor's text for a Dockerfile. Past `MAX_BUFFERS` files, the one used longest ago
 * goes, saved ones before unsaved ones.
 */
export function keepBuffer(buffer: DockerfileBuffer) {
  buffers.delete(buffer.path);
  buffers.set(buffer.path, buffer);
  while (buffers.size > MAX_BUFFERS) {
    const all = [...buffers.values()].filter((b) => b.path !== buffer.path);
    const oldest = (list: DockerfileBuffer[]) => list.reduce((a, b) => (b.at < a.at ? b : a));
    const saved = all.filter((b) => !isUnsaved(b));
    buffers.delete(oldest(saved.length ? saved : all).path);
  }
  publish();
}

/** Forgets the text kept for a Dockerfile. */
export function dropBuffer(path: string) {
  if (buffers.delete(path)) publish();
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => void listeners.delete(listener);
}

/** Paths of Dockerfiles with unsaved changes in the editor. */
export function unsavedDockerfiles(): ReadonlySet<string> {
  return unsaved;
}

/** Paths of Dockerfiles with unsaved changes in the editor. */
export function useUnsavedDockerfiles(): ReadonlySet<string> {
  return useSyncExternalStore(subscribe, unsavedDockerfiles, unsavedDockerfiles);
}

/**
 * Asks before the window closes while a Dockerfile has unsaved changes. Closing to the tray keeps
 * the window and its text, so then nothing asks. Listening only while something is unsaved leaves
 * closing as it was the rest of the time.
 */
export function useUnsavedCloseGuard() {
  const t = useT();
  const { confirm } = useUi();
  const toTray = usePreference("closeToTray");
  const latest = useRef({ t, confirm, toTray });
  latest.current = { t, confirm, toTray };
  const any = useUnsavedDockerfiles().size > 0;
  useEffect(() => {
    if (!any) return;
    let unlisten: (() => void) | null = null;
    let live = true;
    const window = getCurrentWindow();
    void window
      .onCloseRequested(async (event) => {
        event.preventDefault();
        const { t, confirm, toTray } = latest.current;
        if (toTray) return;
        const count = unsavedDockerfiles().size;
        if (count === 0) return void window.destroy();
        const close = await confirm({
          title: t("dockerfileEditor.close.title", { one: "Close Quayside with an unsaved Dockerfile?", other: "Close Quayside with {{count}} unsaved Dockerfiles?" }, { count }),
          body: t("dockerfileEditor.close.body", "Changes you haven't saved are lost when Quayside closes."),
          confirmLabel: t("dockerfileEditor.close.confirm", "Close Without Saving"),
        });
        if (close) await window.destroy();
      })
      .then((stop) => (live ? (unlisten = stop) : stop()));
    return () => {
      live = false;
      unlisten?.();
    };
  }, [any]);
}
