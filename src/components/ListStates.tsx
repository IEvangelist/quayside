import { TriangleExclamationPoint } from "lucide-react";
import type { ReactNode } from "react";
import type { EngineErrorPayload } from "../lib/api";
import { useEngine } from "../lib/engine";
import { Banner, Button, EmptyState, SkeletonRows } from "./ui";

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
  empty: ReactNode;
  children: ReactNode;
}) {
  const { activeInfo } = useEngine();
  if (isPending) return <SkeletonRows label={`Loading ${noun}`} header />;
  if (error) {
    return (
      <Banner
        tone="danger"
        icon={TriangleExclamationPoint}
        title={`Couldn't list ${noun} from ${activeInfo?.displayName ?? "the engine"}`}
        actions={
          <Button size="sm" isPending={isRefetching} onPress={refetch}>
            Try Again
          </Button>
        }
      >
        {error.message}
      </Banner>
    );
  }
  if (total === 0) return <>{empty}</>;
  if (shown === 0) {
    return (
      <EmptyState title={`No ${noun} match`}>
        <p>
          Nothing matches your filter.{" "}
          <Button size="sm" variant="quiet" onPress={onClearFilters}>
            Clear Filters
          </Button>
        </p>
      </EmptyState>
    );
  }
  return <>{children}</>;
}
