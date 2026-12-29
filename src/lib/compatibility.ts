import type { EngineKind } from "./api";
import { t } from "./i18n";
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
  const cell = text.trim().replace(/`/g, "");
  const m = /^([^(]+?)\s*(?:\((.*)\))?$/.exec(cell);
  const word = (m?.[1] ?? cell).trim();
  const note = m?.[2]?.trim() ?? "";
  const w = word.toLowerCase();
  // i18n-ignore-start: the matrix's own English words, matched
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
  // i18n-ignore-end
  return {
    status,
    // In the window's language when it's read: the matrix itself is read once, at import.
    get label() {
      if (status === "yes" && /^yes$/i.test(word)) return t("compatibility.cellLabel.verified", "Verified");
      if (/^no$/i.test(word)) return t("compatibility.cellLabel.notSupported", "Not supported");
      return /^not yet$/i.test(word) ? t("compatibility.cellLabel.planned", "Planned") : word;
    },
    note,
  };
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
