import type { DiffLine } from "./ai";
import { call } from "./api";
import type { DockerfileCheck } from "./craft";
import type { FileFormat } from "./dockerfileEditor";

/**
 * What only the Dockerfile editor uses: its text in and out of the file's form, checks as you type,
 * and its calls. Apart from `dockerfileEditor.ts`, which startup imports for the close guard, so
 * none of this adds to startup's JavaScript.
 */

// ───────────── Line breaks ─────────────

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
