/**
 * What the Dockerfile editor shows from outside the file (docs/specs/dockerfile-editor.md,
 * "Optimize"): notes on lines, such as how long each step took in the last build.
 */

export interface LineNote {
  line: number;
  /** A few words at the end of the line: "12.4 s", "cached". */
  text: string;
  tone: "neutral" | "good" | "warn";
  /** The longer form, for the tooltip and screen readers. */
  title: string;
}

const NONE: LineNote[] = [];

/** Notes for the lines of a Dockerfile, from its last build. Empty while there's none. */
export function useLineNotes(_path: string | null, _text: string): LineNote[] {
  return NONE;
}
