import { useQuery } from "@tanstack/react-query";
import { useEffect } from "react";
import { api, type EngineKind } from "./api";
import { setUiExport, type OtelStatus } from "./diagnostics";
import { useActiveKindOrNull } from "./engine";

export const OTEL_QUERY_KEY = ["otel", "status"] as const;

/** The OpenTelemetry exporter's settings and counters, refreshed while someone is looking. */
export function useOtelStatus(refetchInterval: number | false = false) {
  return useQuery({ queryKey: OTEL_QUERY_KEY, queryFn: api.otelStatus, staleTime: 5_000, refetchInterval });
}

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

/** Hands the UI's own calls to the exporter while it's on and wants them. */
export function useOtelBridge() {
  const { data } = useOtelStatus();
  const wanted = !!data?.active && data.settings.sources.includes("ui");
  useEffect(() => setUiExport(wanted), [wanted]);
}
