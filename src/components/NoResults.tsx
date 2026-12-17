import { useMemo, type ReactNode } from "react";
import { Button } from "./ui";

/** Friendly lines from the shipping yard. The plain fact always follows; these never replace it. */
const LINES = [
  "Not even a stray layer here.",
  "The yard's quiet on that one.",
  "Nothing's docked under that name.",
  "We checked every berth. Empty.",
  "No cargo matches that manifest.",
  "The crane came up empty.",
  "Not a single crate. We looked.",
  "Clean as a fresh pull.",
  "All quiet on the quay.",
];

/** The same query always gets the same line, so the text doesn't jump while results settle. */
export function quipFor(seed: string) {
  let h = 0;
  for (const c of seed) h = (Math.imul(h, 31) + c.charCodeAt(0)) | 0;
  return LINES[Math.abs(h) % LINES.length];
}

/** An empty shipping container with its doors open and a magnifier having a look. */
function EmptyCrate() {
  return (
    <svg className="no-results-art" viewBox="0 0 96 64" width="96" height="64" aria-hidden="true" focusable="false">
      <g fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinejoin="round" strokeLinecap="round">
        <path className="crate" d="M10 22h50v30H10z" />
        <path className="crate" d="M18 22v30M26 22v30M34 22v30M42 22v30M50 22v30" opacity="0.45" />
        <path className="crate-door" d="M60 22l10 4v30l-10-4" />
        <path className="crate-floor" d="M6 56h60" opacity="0.35" />
        <g className="magnifier">
          <circle cx="72" cy="28" r="8.5" />
          <path d="M78 34l9 9" strokeWidth="2.5" />
          <path className="glint" d="M68 25a4.5 4.5 0 0 1 4-2" opacity="0.7" />
        </g>
      </g>
    </svg>
  );
}

/**
 * The shared "nothing matched" state: a dashed box where results would be, a friendly line, the
 * plain fact, and what to do next. In narrow panes it folds to a single line.
 */
export function NoResults({
  query,
  what,
  onClear,
  clearLabel = "Clear Filter",
  actions,
  compact = false,
  children,
}: {
  /** What was searched for, if anything. */
  query?: string;
  /** What wasn't found, plural: "containers", "lines", "packages". */
  what: string;
  onClear?: () => void;
  clearLabel?: string;
  actions?: ReactNode;
  /** Always one line, for menus and small panels. */
  compact?: boolean;
  /** Extra guidance under the fact. */
  children?: ReactNode;
}) {
  const q = query?.trim() ?? "";
  const quip = useMemo(() => quipFor(`${what}:${q}`), [what, q]);
  return (
    <div className="no-results" data-compact={compact || undefined} role="status">
      <div className="no-results-box">
      <EmptyCrate />
      <div className="no-results-copy">
        <p className="no-results-quip">{quip}</p>
        <p className="no-results-fact">
          {q ? (
            <>
              No {what} match “<span className="no-results-query">{q}</span>”.
            </>
          ) : (
            <>No {what} match these filters.</>
          )}
        </p>
        {children && <p className="no-results-hint">{children}</p>}
      </div>
      {(onClear || actions) && (
        <div className="no-results-actions">
          {onClear && (
            <Button size="sm" onPress={onClear}>
              {clearLabel}
            </Button>
          )}
          {actions}
        </div>
      )}
      </div>
    </div>
  );
}
