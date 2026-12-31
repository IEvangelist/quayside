import type { ReactNode } from "react";
import type { EngineKind } from "../lib/api";
import type { DockerfileCheck } from "../lib/craft";

/**
 * The Dockerfile editor's Optimize, Security and Validate panels (docs/specs/dockerfile-editor.md,
 * "Validate, optimize, secure"). The workbench shows each as a tab beside the editor.
 */
export interface InsightProps {
  /** The latest check of the editor's text. */
  check: DockerfileCheck;
  /** The editor's text now. */
  text: string;
  engine: EngineKind | null;
  /** Moves the editor's cursor to a line and focuses the editor. */
  onJump: (line: number) => void;
  /** Applies fixes (finding ids or `base:` ids) to the editor's text. */
  onFix: (fixes: string[]) => void;
}

export function OptimizePanel(_props: InsightProps): ReactNode {
  return null;
}

export function SecurityPanel(_props: InsightProps): ReactNode {
  return null;
}

export function ValidatePanel(_props: InsightProps): ReactNode {
  return null;
}

/** The counts the tabs show. */
export function insightCounts(check: DockerfileCheck): { optimize: number; security: number } {
  let optimize = 0;
  let security = 0;
  for (const f of check.findings) {
    if (f.category === "security") security++;
    else if (f.category === "cache" || f.category === "size") optimize++;
  }
  return { optimize, security };
}
