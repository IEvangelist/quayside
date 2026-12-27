import { useNavigate } from "react-router";
import { Button } from "../../components/ui";
import { formatCount } from "../../lib/format";
import { LOG_LINE_LIMITS, LOG_LINE_PRESETS, usePreferences } from "../../lib/preferences";
import { NumberChoice, switchRow } from "../controls";
import type { SettingsSection } from "../types";

export const id = "logs";
export const order = 110;

export function useSection(): SettingsSection {
  const { preferences, update } = usePreferences();
  const navigate = useNavigate();
  return {
    id,
    title: "Logs",
    resetKeys: ["logTimestamps", "logWrap", "logMaxLines", "diagnosticsDays", "diagnosticsMaxMb"],
    rows: [
      switchRow("logTimestamps", "Show timestamps", "Prefix each log line with the time it was written."),
      switchRow("logWrap", "Wrap long lines", "Turn off to scroll long lines horizontally."),
      {
        id: "log-max-lines",
        keys: ["logMaxLines"],
        label: "Container log history",
        hint: "Quayside keeps the newest lines and trims older ones as new lines arrive, so long-running containers stay fast. The engine still has the full log.",
        keywords: "log logs cap limit lines history window trim buffer",
        wide: true,
        render: () => (
          <NumberChoice
            label="Lines kept"
            value={preferences.logMaxLines}
            presets={LOG_LINE_PRESETS.map((n) => ({ value: n, label: `${formatCount(n)} lines` }))}
            min={LOG_LINE_LIMITS.min}
            max={LOG_LINE_LIMITS.max}
            unit="lines"
            onChange={(v) => update({ logMaxLines: v })}
          />
        ),
      },
      {
        id: "diagnostics-retention",
        keys: ["diagnosticsDays", "diagnosticsMaxMb"],
        label: "Quayside's own logs",
        hint: "The Diagnostics call log on disk. Older days are removed first, and today's log is always kept.",
        keywords: "diagnostics logs retention days size disk cap",
        wide: true,
        render: () => (
          <div className="number-choices">
            <NumberChoice
              label="Days kept"
              value={preferences.diagnosticsDays}
              presets={[3, 7, 14, 30].map((d) => ({ value: d, label: `${d} days` }))}
              min={1}
              max={365}
              unit="days"
              onChange={(v) => update({ diagnosticsDays: v })}
            />
            <NumberChoice
              label="Up to"
              value={preferences.diagnosticsMaxMb}
              presets={[50, 100, 250, 500].map((m) => ({ value: m, label: `${m} MB` }))}
              min={10}
              max={10_240}
              unit="MB"
              onChange={(v) => update({ diagnosticsMaxMb: v })}
            />
          </div>
        ),
      },
      {
        id: "opentelemetry",
        label: "OpenTelemetry",
        hint: "Send the Diagnostics call log to a collector such as the Aspire dashboard as traces, metrics and logs. Turn it on and pick what to send on the Diagnostics page.",
        keywords: "opentelemetry otel otlp telemetry traces spans metrics logs collector aspire dashboard jaeger observability export",
        render: () => (
          <Button size="sm" onPress={() => navigate("/diagnostics?tab=opentelemetry")}>
            Open Diagnostics
          </Button>
        ),
      },
    ],
  };
}
