import { useNavigate } from "react-router";
import { Button } from "../../components/ui";
import { useT, type Translate } from "../../lib/i18n";
import { LOG_LINE_LIMITS, LOG_LINE_PRESETS, usePreferences } from "../../lib/preferences";
import { NumberChoice, switchRow } from "../controls";
import type { SettingsSection, SettingsGroupId } from "../types";

export const id = "logs";
export const order = 110;
export const group: SettingsGroupId = "developer";
export const heading = (t: Translate) => t("settings.logs.title", "Logs");

export function useSection(): SettingsSection {
  const t = useT();
  const { preferences, update } = usePreferences();
  const navigate = useNavigate();
  return {
    id,
    title: heading(t),
    resetKeys: ["logTimestamps", "logWrap", "logMaxLines", "diagnosticsDays", "diagnosticsMaxMb"],
    rows: [
      switchRow("logTimestamps", t("settings.logs.timestamps.label", "Show timestamps"), t("settings.logs.timestamps.hint", "Prefix each log line with the time it was written.")),
      switchRow("logWrap", t("settings.logs.wrap.label", "Wrap long lines"), t("settings.logs.wrap.hint", "Turn off to scroll long lines horizontally.")),
      {
        id: "log-max-lines",
        keys: ["logMaxLines"],
        label: t("settings.logs.maxLines.label", "Container log history"),
        hint: t(
          "settings.logs.maxLines.hint",
          "Quayside keeps the newest lines and trims older ones as new lines arrive, so long-running containers stay fast. The engine still has the full log.",
        ),
        keywords: t("settings.logs.maxLines.keywords", "log logs cap limit lines history window trim buffer"),
        wide: true,
        render: () => (
          <NumberChoice
            label={t("settings.logs.maxLines.kept", "Lines kept")}
            value={preferences.logMaxLines}
            presets={LOG_LINE_PRESETS.map((n) => ({ value: n, label: t("settings.logs.maxLines.preset", { one: "{{count}} line", other: "{{count}} lines" }, { count: n }) }))}
            min={LOG_LINE_LIMITS.min}
            max={LOG_LINE_LIMITS.max}
            unit={t("settings.logs.maxLines.unit", "lines")}
            onChange={(v) => update({ logMaxLines: v })}
          />
        ),
      },
      {
        id: "diagnostics-retention",
        keys: ["diagnosticsDays", "diagnosticsMaxMb"],
        label: t("settings.logs.diagnostics.label", "Quayside's own logs"),
        hint: t("settings.logs.diagnostics.hint", "The Diagnostics call log on disk. Older days are removed first, and today's log is always kept."),
        keywords: t("settings.logs.diagnostics.keywords", "diagnostics logs retention days size disk cap"),
        wide: true,
        render: () => (
          <div className="number-choices">
            <NumberChoice
              label={t("settings.logs.diagnostics.days.label", "Days kept")}
              value={preferences.diagnosticsDays}
              presets={[3, 7, 14, 30].map((d) => ({ value: d, label: t("settings.logs.diagnostics.days.preset", { one: "{{count}} day", other: "{{count}} days" }, { count: d }) }))}
              min={1}
              max={365}
              unit={t("settings.logs.diagnostics.days.unit", "days")}
              onChange={(v) => update({ diagnosticsDays: v })}
            />
            <NumberChoice
              label={t("settings.logs.diagnostics.size.label", "Up to")}
              value={preferences.diagnosticsMaxMb}
              presets={[50, 100, 250, 500].map((m) => ({ value: m, label: t("settings.logs.diagnostics.size.preset", "{{count}} MB", { count: m }) }))}
              min={10}
              max={10_240}
              unit={t("settings.logs.diagnostics.size.unit", "MB")}
              onChange={(v) => update({ diagnosticsMaxMb: v })}
            />
          </div>
        ),
      },
      {
        id: "opentelemetry",
        label: "OpenTelemetry",
        hint: t(
          "settings.logs.openTelemetry.hint",
          "Send the Diagnostics call log to a collector such as the Aspire dashboard as traces, metrics and logs. Turn it on and pick what to send on the Diagnostics page.",
        ),
        keywords: t("settings.logs.openTelemetry.keywords", "opentelemetry otel otlp telemetry traces spans metrics logs collector aspire dashboard jaeger observability export"),
        render: () => (
          <Button size="sm" onPress={() => navigate("/diagnostics?tab=opentelemetry")}>
            {t("settings.logs.openTelemetry.open", "Open Diagnostics")}
          </Button>
        ),
      },
    ],
  };
}
