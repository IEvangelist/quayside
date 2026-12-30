import { useT, type Translate } from "../../lib/i18n";
import { osName } from "../../lib/platform";
import { switchRow } from "../controls";
import type { SettingsSection, SettingsGroupId } from "../types";

export const id = "notifications";
export const order = 100;
export const group: SettingsGroupId = "general";
export const heading = (t: Translate) => t("settings.notifications.title", "Notifications");

export function useSection(): SettingsSection {
  const t = useT();
  return {
    id,
    title: heading(t),
    resetKeys: ["desktopNotifications", "notifyOnSuccess", "notifyOnFailure", "notifyOnDisconnect"],
    rows: [
      switchRow(
        "desktopNotifications",
        t("settings.notifications.desktopNotifications.label", "{{os}} notifications", { os: osName }),
        t("settings.notifications.desktopNotifications.hint", "Show a {{os}} notification when Quayside is in the background. In-app notifications always appear.", { os: osName }),
      ),
      switchRow("notifyOnSuccess", t("settings.notifications.notifyOnSuccess.label", "When a job finishes"), t("settings.notifications.notifyOnSuccess.hint", "Pulls and engine setup that complete successfully.")),
      switchRow("notifyOnFailure", t("settings.notifications.notifyOnFailure.label", "When a job fails"), t("settings.notifications.notifyOnFailure.hint", "Pulls, setup and actions that end in an error.")),
      switchRow(
        "notifyOnDisconnect",
        t("settings.notifications.notifyOnDisconnect.label", "When the engine stops responding"),
        t("settings.notifications.notifyOnDisconnect.hint", "Quayside keeps retrying and tells you when it's back."),
      ),
    ],
  };
}
