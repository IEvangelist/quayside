import type { EngineKind } from "./api";
import matrix from "../../docs/compatibility.md?raw";

export type CompatStatus = "yes" | "built" | "unverified" | "no" | "planned";

export interface CompatCell {
  status: CompatStatus;
  /** "Verified", "Not supported", "Planned", or the cell's own words, like "Yes (recreate)". */
  label: string;
  /** The cell's parenthesized note, like "recreate". */
  note: string;
}

export interface CompatRow {
  workflow: string;
  cells: Record<EngineKind, CompatCell>;
  /** Markdown-lite: backticks, **bold** and [links](url). */
  evidence: string;
}

export const ENGINE_ORDER: EngineKind[] = ["wslc", "docker", "podman", "apple", "windows"];

export const COMPAT_DOC_URL = "https://ievangelist.github.io/quayside/docs/compatibility";
const SOURCE_URL = "https://github.com/IEvangelist/quayside/blob/main/docs/compatibility.md";

/** Same reading as `classify` in website/scripts/sync.mjs, so the app and the site agree. */
export function classify(text: string): CompatCell {
  const t = text.trim().replace(/`/g, "");
  const m = /^([^(]+?)\s*(?:\((.*)\))?$/.exec(t);
  const word = (m?.[1] ?? t).trim();
  const note = m?.[2]?.trim() ?? "";
  const w = word.toLowerCase();
  const status: CompatStatus =
    w.startsWith("yes") || w.startsWith("not needed") || w.startsWith("polled")
      ? "yes"
      : w.startsWith("unverified") || w.startsWith("not run")
        ? "unverified"
        : w.startsWith("not yet")
          ? "planned"
          : w.startsWith("no")
            ? "no"
            : "built";
  const label = status === "yes" && /^yes$/i.test(word) ? "Verified" : /^no$/i.test(word) ? "Not supported" : /^not yet$/i.test(word) ? "Planned" : word;
  return { status, label, note };
}

export function parseMatrix(md: string): CompatRow[] {
  const lines = md.split(/\r?\n/);
  const start = lines.findIndex((l) => l.startsWith("| Workflow |"));
  if (start < 0) return [];
  const rows: CompatRow[] = [];
  for (const line of lines.slice(start + 2)) {
    if (!line.startsWith("|")) break;
    const [workflow, wslc, docker, podman, apple, windows, evidence = ""] = line
      .split(/(?<!\\)\|/)
      .slice(1, -1)
      .map((c) => c.trim());
    rows.push({
      workflow: workflow.replace(/`/g, ""),
      cells: { wslc: classify(wslc), docker: classify(docker), podman: classify(podman), apple: classify(apple), windows: classify(windows) },
      evidence: evidence.replace(/\]\(#/g, `](${SOURCE_URL}#`),
    });
  }
  return rows;
}

export const compatibility = parseMatrix(matrix);
