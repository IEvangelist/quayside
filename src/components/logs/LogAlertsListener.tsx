import { listen } from "@tauri-apps/api/event";
import { isPermissionGranted, requestPermission, sendNotification } from "@tauri-apps/plugin-notification";
import { useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef } from "react";
import { useActivity } from "../../lib/activity";
import { requestInsights } from "../../lib/insightActions";
import { t } from "../../lib/i18n";
import { bindListener } from "../../lib/listen";
import { ALERTS_FIRED, ALERTS_KEY, firingHref, firingPlace, firingSentence, type AlertFiring } from "../../lib/logalerts";
import { usePreferences } from "../../lib/preferences";

/** What a firing says in a toast and a notification. */
export function firingNotice(f: AlertFiring): { title: string; body: string } {
  return { title: t("logs.alerts.notice.title", "{{rule}} fired on {{on}}", { rule: f.ruleName, on: firingPlace(f) }), body: firingSentence(f, false) };
}

/**
 * Tells you when an alert rule fires (Labs flag `log-alerts`): a toast with View Logs, a desktop
 * notification while Quayside is in the background and desktop notifications are on, and an
 * insight. Mounted only while the flag is on; renders nothing.
 */
export default function LogAlertsListener(): null {
  const { notify } = useActivity();
  const client = useQueryClient();
  const { preferences } = usePreferences();
  const prefs = useRef(preferences);
  prefs.current = preferences;

  useEffect(
    () =>
      bindListener(
        listen<AlertFiring>(ALERTS_FIRED, ({ payload: f }) => {
          const notice = firingNotice(f);
          notify({ tone: "warn", title: notice.title, description: notice.body, action: { label: t("logs.alerts.notice.viewLogs", "View Logs"), href: firingHref(f) } }, "info");
          void client.invalidateQueries({ queryKey: ALERTS_KEY });
          requestInsights();
          if (!prefs.current.desktopNotifications || document.hasFocus()) return;
          void (async () => {
            let granted = await isPermissionGranted();
            if (!granted) granted = (await requestPermission()) === "granted";
            if (granted) sendNotification(notice);
          })();
        }),
        ALERTS_FIRED,
      ),
    [notify, client],
  );
  return null;
}
