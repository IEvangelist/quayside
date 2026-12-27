import { osName } from "../../lib/platform";
import { switchRow } from "../controls";
import type { SettingsSection } from "../types";

export const id = "notifications";
export const order = 100;

export function useSection(): SettingsSection {
  return {
    id,
    title: "Notifications",
    resetKeys: ["desktopNotifications", "notifyOnSuccess", "notifyOnFailure", "notifyOnDisconnect"],
    rows: [
      switchRow("desktopNotifications", `${osName} notifications`, `Show a ${osName} notification when Quayside is in the background. In-app notifications always appear.`),
      switchRow("notifyOnSuccess", "When a job finishes", "Pulls and engine setup that complete successfully."),
      switchRow("notifyOnFailure", "When a job fails", "Pulls, setup and actions that end in an error."),
      switchRow("notifyOnDisconnect", "When the engine stops responding", "Quayside keeps retrying and tells you when it's back."),
    ],
  };
}
