import { NoResults } from "./NoResults";
import { TriangleExclamationPoint } from "lucide-react";
import type { ReactNode } from "react";
import type { EngineErrorPayload } from "../lib/api";
import { useEngine } from "../lib/engine";
import { useT } from "../lib/i18n";
import { Banner, Button, SkeletonRows } from "./ui";

/**
 * Renders the loading, error, empty and no-match states every list view shares. Each list gives its
 * own whole messages, since a sentence built around a noun can't make its words agree with it in
 * other languages.
 */
export function ListStates({
  what,
  loading,
  failed,
  isPending,
  error,
  refetch,
  isRefetching,
  total,
  shown,
  onClearFilters,
  query,
  fact,
  empty,
  children,
}: {
  /** What the list holds, in English, such as "images". It picks NoResults' quip and isn't shown. */
  what: string;
  /** The skeleton's label: "Loading images". */
  loading: string;
  /**
   * The error banner's title for the engine's name, or null when there isn't one: "Couldn't list
   * images from Podman", "Couldn't list images from the engine". Null for a list that shows its own errors.
   */
  failed: ((engine: string | null) => string) | null;
  isPending: boolean;
  error: EngineErrorPayload | null;
  refetch: () => void;
  isRefetching: boolean;
  total: number;
  shown: number;
  onClearFilters: () => void;
  /** The filter text, for NoResults' quip. */
  query?: string;
  /** What didn't match, as a whole sentence: NoResults' `fact`. Null for a list nothing filters. */
  fact: ReactNode;
  empty: ReactNode;
  children: ReactNode;
}) {
  const t = useT();
  const { activeInfo } = useEngine();
  const engine = activeInfo?.displayName ?? null;
  if (isPending) return <SkeletonRows label={loading} header />;
  if (error) {
    return (
      <Banner
        tone="danger"
        icon={TriangleExclamationPoint}
        title={failed?.(engine) ?? error.message}
        actions={
          <Button size="sm" isPending={isRefetching} onPress={refetch}>
            {t("listStates.retry", "Try Again")}
          </Button>
        }
      >
        {error.message}
      </Banner>
    );
  }
  if (total === 0) return <>{empty}</>;
  if (shown === 0) return <NoResults what={what} fact={fact} query={query} onClear={onClearFilters} clearLabel={t("listStates.clearFilters", "Clear Filters")} />;
  return <>{children}</>;
}
