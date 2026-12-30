import { useMemo, type ReactNode } from "react";
import { T, useT } from "../lib/i18n";
import { afterStartup } from "./afterStartup";
import { Button } from "./ui";

/** The empty container and the friendly lines (NoResultsArt.tsx) load once Quayside is idle, or the first time a list comes up empty. */
const art = afterStartup(() => import("./NoResultsArt"));

/** Starts loading the picture and the lines, for the idle preload. */
export const preloadNoResults = art.start;

/**
 * The shared "nothing matched" state: a dashed yard where results would be, a friendly line, the
 * plain fact, and what to do next. In narrow panes it folds to a single line.
 */
export function NoResults({
  query,
  what,
  fact,
  onClear,
  clearLabel,
  actions,
  compact = false,
  children,
}: {
  /** What was searched for, if anything. */
  query?: string;
  /** What wasn't found, plural: "containers", "lines", "packages". It picks the quip, and builds the fact when there's no `fact`. */
  what: string;
  /**
   * The fact as a whole sentence in the window's language, such as "No images match “redis”.". A
   * sentence built around `what` can't make its words agree with the noun in other languages.
   */
  fact?: ReactNode;
  onClear?: () => void;
  clearLabel?: string;
  actions?: ReactNode;
  /** Always one line, for menus and small panels. */
  compact?: boolean;
  /** Extra guidance under the fact. */
  children?: ReactNode;
}) {
  const t = useT();
  const q = query?.trim() ?? "";
  const loaded = art.useLoaded(true);
  const quip = useMemo(() => loaded?.quipFor(`${what}:${q}`), [loaded, what, q, t]);
  // Until the picture and the line arrive, nothing: never the fact without them.
  if (!loaded) return null;
  return (
    <div className="no-results" data-compact={compact || undefined} role="status">
      <div className="no-results-box">
      <loaded.EmptyContainer />
      <div className="no-results-copy">
        <p className="no-results-quip">{quip}</p>
        <p className="no-results-fact">
          {fact ??
            (q ? (
              <T id="noResults.fact.query" message="No {{what}} match “{{query}}”." values={{ what, query: <span className="no-results-query">{q}</span> }} />
            ) : (
              t("noResults.fact.filters", "No {{what}} match these filters.", { what })
            ))}
        </p>
        {children && <p className="no-results-hint">{children}</p>}
      </div>
      {(onClear || actions) && (
        <div className="no-results-actions">
          {onClear && (
            <Button size="sm" onPress={onClear}>
              {clearLabel ?? t("noResults.clear", "Clear Filter")}
            </Button>
          )}
          {actions}
        </div>
      )}
      </div>
    </div>
  );
}
