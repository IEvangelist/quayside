import { useQuery } from "@tanstack/react-query";
import { api, type EngineKind } from "./api";
import type { OtelStatus } from "./diagnostics";
import { useActiveKindOrNull } from "./engine";

export const dashboardQueryKey = (engine: EngineKind | null) => ["otel", "dashboard", engine] as const;

/**
 * Open Trace has somewhere to go: the viewer link from the settings, or Quayside's own Aspire
 * dashboard while its container is running. The setting alone isn't enough; the dashboard may
 * have stopped, or not come back after a restart.
 */
export function useCanOpenTrace(data: OtelStatus | undefined) {
  const engine = useActiveKindOrNull();
  const usesDashboard = !!data?.canOpen && !!data.settings?.dashboard;
  const dashboard = useQuery({
    queryKey: dashboardQueryKey(engine),
    queryFn: () => api.dashboardStatus(engine!),
    enabled: usesDashboard && !!engine,
    staleTime: 10_000,
    refetchInterval: 30_000,
  });
  if (!data?.canOpen) return false;
  return usesDashboard ? dashboard.data?.state === "running" : true;
}
