import { getCurrentWindow } from "@tauri-apps/api/window";
import { useEffect, useRef, useSyncExternalStore } from "react";
import type { DiffLine } from "./ai";
import { call } from "./api";
import type { DockerfileCheck } from "./craft";
import { useT } from "./i18n";
import { usePreference } from "./preferences";
import { useUi } from "./ui";

/**
 * The Dockerfile editor's text while it isn't saved, kept for the session (docs/specs/dockerfile-editor.md,
 * "Save"), and the calls the editor makes. Recent Dockerfiles reads it to mark files Unsaved, and
 * closing the window asks first while any is. Nothing here loads CodeMirror: startup imports this.
 */

// ───────────── Line breaks ─────────────

/** How a file writes its lines, so saving writes them back the same way. */
export interface FileFormat {
  crlf: boolean;
  bom: boolean;
  /** Whether the file ends with a line break. */
  finalNewline: boolean;
}

/** A file's text as the editor holds it: LF line breaks and no byte order mark, plus how the file wrote them. */
export function fromFile(raw: string): { text: string; format: FileFormat } {
  const bom = raw.startsWith("\uFEFF");
  const body = bom ? raw.slice(1) : raw;
  const text = body.replace(/\r\n?/g, "\n");
  return { text, format: { crlf: body.includes("\r\n"), bom, finalNewline: text.endsWith("\n") } };
}

/** The editor's text as the file writes it: its line breaks, its byte order mark, and its final line break. */
export function toFile(text: string, format: FileFormat): string {
  let out = format.finalNewline && text !== "" && !text.endsWith("\n") ? `${text}\n` : text;
  if (format.crlf) out = out.replace(/\n/g, "\r\n");
  return format.bom ? `\uFEFF${out}` : out;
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

// ───────────── Checks as you type ─────────────

export interface TextChecker {
  /** The text changed: check it once typing pauses. */
  changed(): void;
  /** Checks the text now. */
  now(): void;
  dispose(): void;
}

/**
 * Checks the editor's text `delay` ms after the last change, one check at a time, and drops a
 * result whose text changed while it ran. `text` reads the text now.
 */
export function textChecker<R>({
  text,
  run,
  apply,
  fail,
  delay = 300,
}: {
  text: () => string;
  run: (text: string) => Promise<R>;
  apply: (result: R, text: string) => void;
  fail?: (error: unknown, text: string) => void;
  delay?: number;
}): TextChecker {
  let timer: ReturnType<typeof setTimeout> | null = null;
  let running = false;
  let again = false;
  let disposed = false;
  const go = () => {
    timer = null;
    if (disposed) return;
    if (running) {
      again = true;
      return;
    }
    running = true;
    const checked = text();
    run(checked)
      .then((result) => !disposed && text() === checked && apply(result, checked))
      .catch((error: unknown) => !disposed && text() === checked && fail?.(error, checked))
      .finally(() => {
        running = false;
        if (again && !disposed) {
          again = false;
          go();
        }
      });
  };
  return {
    changed() {
      if (timer) clearTimeout(timer);
      timer = setTimeout(go, delay);
    },
    now() {
      if (timer) clearTimeout(timer);
      go();
    },
    dispose() {
      disposed = true;
      if (timer) clearTimeout(timer);
    },
  };
}

// ───────────── Calls ─────────────

/** Fixes made to the editor's text (`craft_dockerfile_fix_text`). */
export interface TextFix {
  text: string;
  /** The changes as diffs: the Dockerfile's text, then its .dockerignore when a fix changes that. */
  files: { path: string; created: boolean; diff: DiffLine[] }[];
  applied: string[];
  skipped: string[];
  /** Whether Quayside wrote the .dockerignore, which it does only when asked to. */
  wroteIgnore: boolean;
}

/** What saving did: saved, or found the file changed on disk and wrote nothing. */
export type SaveResult = { kind: "saved"; check: DockerfileCheck } | { kind: "conflict"; text: string | null; fingerprint: string | null };

export const editorApi = {
  checkText: (text: string, path: string, context: string | null) => call<DockerfileCheck>("craft_dockerfile_check_text", { text, path, context: context || null }),
  fixText: (text: string, path: string, context: string | null, fixes: string[], writeIgnore: boolean) =>
    call<TextFix>("craft_dockerfile_fix_text", { text, path, context: context || null, fixes, writeIgnore }),
  save: (path: string, context: string | null, text: string, expected: string, overwrite: boolean) =>
    call<SaveResult>("craft_dockerfile_save", { path, context: context || null, text, expected, overwrite }),
};
