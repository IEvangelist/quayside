import { NoResults } from "./NoResults";
import { TriangleExclamationPoint } from "lucide-react";
import type { ReactNode } from "react";
import type { EngineErrorPayload } from "../lib/api";
import { useEngine } from "../lib/engine";
import { useT } from "../lib/i18n";
import { Banner, Button, SkeletonRows } from "./ui";

/** Renders the loading, error, empty and no-match states every list view shares. */
export function ListStates({
  noun,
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
  noun: string;
  isPending: boolean;
  error: EngineErrorPayload | null;
  refetch: () => void;
  isRefetching: boolean;
  total: number;
  shown: number;
  onClearFilters: () => void;
  /** The filter text, so the empty state can say what didn't match. */
  query?: string;
  /** What didn't match, as a whole sentence: NoResults' `fact`. */
  fact?: ReactNode;
  empty: ReactNode;
  children: ReactNode;
}) {
  const t = useT();
  const { activeInfo } = useEngine();
  const engine = activeInfo?.displayName;
  if (isPending) return <SkeletonRows label={t("listStates.loading", "Loading {{noun}}", { noun })} header />;
  if (error) {
    return (
      <Banner
        tone="danger"
        icon={TriangleExclamationPoint}
        title={
          engine != null
            ? t("listStates.error.title", "Couldn't list {{noun}} from {{engine}}", { noun, engine })
            : t("listStates.error.titleNoEngine", "Couldn't list {{noun}} from the engine", { noun })
        }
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
  if (shown === 0) return <NoResults what={noun} fact={fact} query={query} onClear={onClearFilters} clearLabel={t("listStates.clearFilters", "Clear Filters")} />;
  return <>{children}</>;
}
