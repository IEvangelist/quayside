import { useQuery } from "@tanstack/react-query";
import { useEffect } from "react";
import { api } from "./api";
import { setUiExport } from "./diagnostics";

export const OTEL_QUERY_KEY = ["otel", "status"] as const;

/** The OpenTelemetry exporter's settings and counters, refreshed while someone is looking. */
export function useOtelStatus(refetchInterval: number | false = false) {
  return useQuery({ queryKey: OTEL_QUERY_KEY, queryFn: api.otelStatus, staleTime: 5_000, refetchInterval });
}

/** Hands the UI's own calls to the exporter while it's on and wants them. */
export function useOtelBridge() {
  const { data } = useOtelStatus();
  const wanted = !!data?.active && data.settings.sources.includes("ui");
  useEffect(() => setUiExport(wanted), [wanted]);
}
