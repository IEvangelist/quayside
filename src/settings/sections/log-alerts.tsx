import { useQueryClient } from "@tanstack/react-query";
import { FlaskConical } from "lucide-react";
import { useNavigate } from "react-router";
import { Lamp } from "../../components/status";
import { Button, SwitchControl } from "../../components/ui";
import { useFeatures } from "../../lib/features";
import { formatRelative } from "../../lib/format";
import { T, useT, type Translate } from "../../lib/i18n";
import { ALERTS_KEY, alertsApi, kubeApp, logsHref, ruleLamp, ruleState, useAlerts, whenWords } from "../../lib/logalerts";
import type { QueryScope } from "../../lib/logquery";
import { osName } from "../../lib/platform";
import type { SettingsSection, SettingsGroupId } from "../types";

export const id = "log-alerts";
export const order = 114;
export const group: SettingsGroupId = "developer";

/** What a rule watches, its kind in words: "Kubernetes app payments", "Pod ledger". */
function watched(scope: QueryScope, t: Translate): string {
  const kube = scope.kind === "app" ? kubeApp(scope.name) : null;
  if (kube) return t("settings.logAlerts.kind.kube", "Kubernetes app {{name}}", { name: kube.name });
  switch (scope.kind) {
    case "app":
      return t("settings.logAlerts.kind.app", "App {{name}}", { name: scope.name });
    case "container":
      return t("settings.logAlerts.kind.container", "Container {{name}}", { name: scope.name });
    case "pod":
      return t("settings.logAlerts.kind.pod", "Pod {{name}}", { name: scope.name });
    case "devContainer":
      return t("settings.logAlerts.kind.devContainer", "Dev container {{name}}", { name: scope.name });
  }
}

function RuleList() {
  const t = useT();
  const alerts = useAlerts(true);
  const client = useQueryClient();
  const navigate = useNavigate();
  const now = Date.now();
  const rules = alerts.data?.rules ?? [];
  if (alerts.isPending) return <p className="subtle">{t("settings.logAlerts.loading", "Loading rules…")}</p>;
  if (rules.length === 0)
    return <p className="subtle">{t("settings.logAlerts.empty", "No rules yet. Add one with Rules on the Logs tab of a container, an app, a pod, a dev container or a Kubernetes app.")}</p>;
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
                <Lamp spec={ruleLamp(state)} size={12} />
              </span>
              <span className="subtle">
                <span className="settings-alert-rule-kind">{watched(r.scope, t)}</span>
                {" · "}
                <T
                  id="settings.logAlerts.rule.when"
                  message="{{when}} of {{query}}"
                  values={{ when: whenWords(r.when, true), query: <code translate="no">{r.query}</code> }}
                />
                {last && ` · ${t("settings.logAlerts.rule.lastFired", "last fired {{when}}", { when: formatRelative(last.at / 1000, now) })}`}
              </span>
              {state === "problem" && <span className="settings-alert-rule-problem">{r.status.problem}</span>}
            </span>
            <Button size="sm" variant="quiet" onPress={() => navigate(logsHref(r.scope, r.query))}>
              {t("settings.logAlerts.rule.openLogs", "Open Logs")}
            </Button>
            <SwitchControl
              label={t("settings.logAlerts.rule.run", "Run {{name}}", { name: r.name })}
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
  const t = useT();
  const feature = data?.features.find((f) => f.id === "log-alerts");
  if (feature?.hidden) return null;
  const title = t("settings.logAlerts.title", "Alert rules");
  if (!feature?.active) {
    const locked = feature?.lock?.by === "policy" && feature.lock.rule !== "on";
    return {
      id,
      title,
      rows: [
        {
          id: "log-alerts-off",
          label: t("settings.logAlerts.off.label", "Log alert rules"),
          tag: t("settings.logAlerts.off.tag", "Off"),
          hint: locked
            ? t("settings.logAlerts.off.hintLocked", "Your organization's policy keeps alert rules off, so they can't be turned on here.")
            : t(
                "settings.logAlerts.off.hint",
                "A rule watches a container's or an app's logs for a query and notifies you when it matches often enough, or stops matching. It's in Labs.",
              ),
          keywords: t("settings.logAlerts.off.keywords", "alert alerts rule rules log logs query threshold webhook notify notification labs"),
          render: () =>
            locked ? null : (
              <Button size="sm" icon={FlaskConical} onPress={() => navigate("/settings?section=labs&confirm=log-alerts")}>
                {t("settings.logAlerts.off.turnOn", "Turn On in Labs")}
              </Button>
            ),
        },
      ],
    };
  }
  return {
    id,
    title,
    rows: [
      {
        id: "log-alert-rules",
        label: t("settings.logAlerts.rules.label", "Rules"),
        hint: t(
          "settings.logAlerts.rules.hint",
          "Each rule follows the logs of what it watches while that runs: a container, an app, a pod, a dev container or a Kubernetes app. Turn one off here, or open its Logs tab to edit it.",
        ),
        keywords: t("settings.logAlerts.rules.keywords", "alert alerts rule rules log logs query threshold webhook notify notification fired pod kubernetes dev container"),
        wide: true,
        render: () => <RuleList />,
      },
      {
        id: "log-alert-notifications",
        label: t("settings.logAlerts.notifications.label", "When a rule fires"),
        hint: t(
          "settings.logAlerts.notifications.hint",
          "Quayside shows it in the app, adds an insight on the AI page, and shows a {{os}} notification while it's in the background when {{os}} notifications are on in Notifications. A rule with a webhook calls it too.",
          { os: osName },
        ),
        keywords: t("settings.logAlerts.notifications.keywords", "alert notification notify desktop webhook insight"),
        note: true,
        render: () => null,
      },
    ],
  };
}
