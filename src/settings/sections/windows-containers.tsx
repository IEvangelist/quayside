import { Wrench } from "lucide-react";
import { Link } from "react-aria-components";
import { Lamp } from "../../components/status";
import { useFeature, type FeatureId } from "../../lib/features";
import { useT, type Translate } from "../../lib/i18n";
import { platform } from "../../lib/platform";
import { useWindowsStatus, verdictLamp, verdictSentence, WINDOWS_ROUTE } from "../../lib/windowsContainers";
import type { SettingsSection, SettingsGroupId } from "../types";

export const id = "windows-containers";
export const order = 52;
export const group: SettingsGroupId = "engines";
export const heading = (t: Translate) => t("settings.windowsContainers.title", "Windows containers");
export const flag: FeatureId = "windows-containers";

/** Windows containers' state and their page, while the flag is on. Off, which it always is on macOS and Linux, Labs lists it instead. */
export function useSection(): SettingsSection | null {
  const t = useT();
  const on = useFeature(flag);
  const status = useWindowsStatus(platform === "windows" && on);
  if (!on) return null;
  const title = heading(t);
  const keywords = t("settings.windowsContainers.keywords", "windows containers windows server nanoserver servercore iis hyper-v isolation process dockerd service engine labs");
  const verdict = status.data?.verdict;
  return {
    id,
    title,
    rows: [
      {
        id: "windows-state",
        label: t("settings.windowsContainers.windowsState.label", "Docker's Windows engine"),
        hint: verdict
          ? verdictSentence(verdict)
          : status.error
            ? t("settings.windowsContainers.windowsState.error", "Quayside couldn't check this PC. Open the setup page to try again.")
            : t("settings.windowsContainers.windowsState.checking", "Checking this PC…"),
        keywords,
        render: () => (
          <span className="win-settings-row">
            {verdict && <Lamp spec={verdictLamp(verdict)} />}
            <Link className="btn btn-sm" href={WINDOWS_ROUTE}>
              <Wrench size={14} aria-hidden="true" />
              <span className="btn-label">
                {verdict?.kind === "setup" ? t("settings.windowsContainers.windowsState.setUp", "Set Up…") : t("settings.windowsContainers.windowsState.open", "Open Setup")}
              </span>
            </Link>
          </span>
        ),
      },
    ],
  };
}
