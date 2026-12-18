import { useMemo, type ReactNode } from "react";
import { Button } from "./ui";

/** Friendly lines from the shipping yard. The plain fact always follows; these never replace it. */
const LINES = [
  "Not even a stray layer here.",
  "The yard's quiet on that one.",
  "Nothing's docked under that name.",
  "We checked every quayside. Empty.",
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

/** Corrugation ribs along the container's side, following its top edge back into the yard. */
const RIBS = [78, 84, 90, 96, 102, 108, 114].map((x) => {
  const top = 30 - ((x - 58) * 14) / 60;
  return `M${x} ${top.toFixed(2)}v36`;
}).join("");

/** A shipping container, doors swung wide on nothing at all, and a tumbleweed rolling out of it. */
function EmptyContainer() {
  return (
    <svg className="no-results-art" viewBox="2 10 136 66" width="136" height="66" aria-hidden="true" focusable="false">
      <ellipse className="nr-shadow" cx="70" cy="71" rx="58" ry="4" />
      <g className="nr-box" strokeLinejoin="round" strokeLinecap="round">
        <path className="nr-top" d="M22 30h36l60-14H82z" />
        <path className="nr-side" d="M58 30l60-14v36l-60 14z" />
        <path className="nr-rib" d={RIBS} />
        <path className="nr-door nr-door-back" d="M58 30l14-3.27v36l-14 3.27z" />
        <path className="nr-rod" d="M62 29.07v36M67 27.9v36" />
        <path className="nr-front" d="M22 30h36v36H22z" />
        <path className="nr-wall" d="M24.5 32.5h19v26.5l-19 4.5z" />
        <path className="nr-back" d="M43.5 32.5h12v26.5h-12z" />
        <path className="nr-floor" d="M24.5 63.5l19-4.5h12v4.5z" />
        <path className="nr-door nr-door-open" d="M22 30l-14 3v36l14-3z" />
        <path className="nr-rod" d="M12.5 32.04v36M17.5 30.96v36" />
        <path className="nr-corner" d="M22 30h3v3h-3zM55 30h3v3h-3zM22 63h3v3h-3zM55 63h3v3h-3zM115 16h3v3h-3z" />
      </g>
      <g className="nr-weed">
        <path transform="scale(1.25)" d="M-5.8 1.6c-.9-3.4 1.2-6.6 4.6-7.4M1.2-6.2c3.2.2 5.6 2.8 5.4 6.2M6.2 1.8c-.8 2.8-3.4 4.8-6.4 4.8M-1.6 6.4c-2.2-.4-3.8-1.8-4.6-3.6M-4.2-2.8c2.6-.4 6.2.6 7.8 3.4M-3.6 3.6c1.2-2.4 4-4.6 7.4-4.8M-1-4.4c-.8 2.6.2 6.2 2.6 8M-2.2-1.2c1.6-1.6 4.2-.8 4.4 1.2s-2 3.2-3.6 2.2M4.4-3.6c1 1.4 1.2 3.2.6 4.8" />
      </g>
    </svg>
  );
}

/**
 * The shared "nothing matched" state: a dashed yard where results would be, a friendly line, the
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
      <EmptyContainer />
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
