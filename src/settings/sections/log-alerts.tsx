import { useQueryClient } from "@tanstack/react-query";
import { BellRing, CircleDashed, Eye, FlaskConical, Pause } from "lucide-react";
import { useNavigate } from "react-router";
import { Lamp, type LampSpec } from "../../components/status";
import { Button, SwitchControl } from "../../components/ui";
import { useFeatures } from "../../lib/features";
import { formatRelative } from "../../lib/format";
import { ALERTS_KEY, alertsApi, ruleState, useAlerts, whenWords, type AlertRuleView, type RuleState } from "../../lib/logalerts";
import { osName } from "../../lib/platform";
import type { SettingsSection } from "../types";

export const id = "log-alerts";
export const order = 114;

const LAMPS: Partial<Record<RuleState, LampSpec>> = {
  watching: { tone: "ok", label: "Watching", icon: Eye },
  waiting: { tone: "idle", label: "Waits for it to run", icon: CircleDashed },
  fired: { tone: "danger", label: "Fired", icon: BellRing },
  paused: { tone: "idle", label: "Paused", icon: Pause },
};

function logsHref(rule: AlertRuleView): string {
  const q = encodeURIComponent(rule.query);
  return rule.scope.kind === "app" ? `/apps/${encodeURIComponent(rule.scope.name)}?tab=logs&q=${q}` : `/containers/${encodeURIComponent(rule.scope.name)}?tab=logs&q=${q}`;
}

function RuleList() {
  const alerts = useAlerts(true);
  const client = useQueryClient();
  const navigate = useNavigate();
  const now = Date.now();
  const rules = alerts.data?.rules ?? [];
  if (alerts.isPending) return <p className="subtle">Loading rules…</p>;
  if (rules.length === 0) return <p className="subtle">No rules yet. Add one from a container's or an app's Logs tab with Rules.</p>;
  return (
    <ul className="settings-alert-rules">
      {rules.map((r) => {
        const state = ruleState(r, true, now);
        const last = r.status.fired[0];
        return (
          <li key={r.id} className="settings-alert-rule">
            <span className="settings-alert-rule-text">
              <span className="settings-alert-rule-name">
                <span className="truncate">{r.name}</span>
                <Lamp spec={LAMPS[state] ?? LAMPS.paused!} size={12} />
              </span>
              <span className="subtle">
                {whenWords(r.when).replace(/^./, (c) => c.toUpperCase())} of <code translate="no">{r.query}</code> on {r.scope.kind === "app" ? `the ${r.scope.name} app` : r.scope.name}
                {last && ` · last fired ${formatRelative(last.at / 1000, now)}`}
              </span>
            </span>
            <Button size="sm" variant="quiet" onPress={() => navigate(logsHref(r))}>
              Open Logs
            </Button>
            <SwitchControl
              label={`Run ${r.name}`}
              isSelected={r.enabled}
              onChange={(enabled) => void alertsApi.toggle(r.id, enabled).then((v) => client.setQueryData(ALERTS_KEY, v))}
            />
          </li>
        );
      })}
    </ul>
  );
}

/** Settings > Alert rules: every rule in one place while `log-alerts` is on, and how to turn it on while it's off. */
export function useSection(): SettingsSection | null {
  const { data } = useFeatures();
  const navigate = useNavigate();
  const feature = data?.features.find((f) => f.id === "log-alerts");
  if (feature?.hidden) return null;
  if (!feature?.active) {
    const locked = feature?.lock?.by === "policy" && feature.lock.rule !== "on";
    return {
      id,
      title: "Alert rules",
      rows: [
        {
          id: "log-alerts-off",
          label: "Log alert rules",
          tag: "Off",
          hint: locked
            ? "Your organization's policy keeps alert rules off, so they can't be turned on here."
            : "A rule watches a container's or an app's logs for a query and notifies you when it matches often enough, or stops matching. It's in Labs.",
          keywords: "alert alerts rule rules log logs query threshold webhook notify notification labs",
          render: () =>
            locked ? null : (
              <Button size="sm" icon={FlaskConical} onPress={() => navigate("/settings?section=labs&confirm=log-alerts")}>
                Turn On in Labs
              </Button>
            ),
        },
      ],
    };
  }
  return {
    id,
    title: "Alert rules",
    rows: [
      {
        id: "log-alert-rules",
        label: "Rules",
        hint: "Each rule follows the logs of the containers it names while they run. Turn one off here, or open its Logs tab to edit it.",
        keywords: "alert alerts rule rules log logs query threshold webhook notify notification fired",
        wide: true,
        render: () => <RuleList />,
      },
      {
        id: "log-alert-notifications",
        label: "When a rule fires",
        hint: `Quayside shows it in the app, adds an insight on the AI page, and shows a ${osName} notification while it's in the background when ${osName} notifications are on in Notifications. A rule with a webhook calls it too.`,
        keywords: "alert notification notify desktop webhook insight",
        note: true,
        render: () => null,
      },
    ],
  };
}
