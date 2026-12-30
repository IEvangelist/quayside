import { FlaskConical, Wrench } from "lucide-react";
import { Link } from "react-aria-components";
import { Lamp } from "../../components/status";
import { useFeature } from "../../lib/features";
import { useT } from "../../lib/i18n";
import { platform } from "../../lib/platform";
import { useWindowsStatus, verdictLamp, verdictSentence, WINDOWS_ROUTE } from "../../lib/windowsContainers";
import type { SettingsSection, SettingsGroupId } from "../types";

export const id = "windows-containers";
export const order = 52;
export const group: SettingsGroupId = "engines";

/** Windows containers' state and their page, or the way to turn them on. On macOS and Linux, a note that they run on Windows. */
export function useSection(): SettingsSection | null {
  const t = useT();
  const on = useFeature("windows-containers");
  const status = useWindowsStatus(platform === "windows" && on);
  const title = t("settings.windowsContainers.title", "Windows containers");
  const keywords = t("settings.windowsContainers.keywords", "windows containers windows server nanoserver servercore iis hyper-v isolation process dockerd service engine labs");
  if (platform !== "windows") {
    return {
      id,
      title,
      rows: [
        {
          id: "windows-elsewhere",
          label: t("settings.windowsContainers.windowsElsewhere.label", "Windows containers run on Windows"),
          hint: t("settings.windowsContainers.windowsElsewhere.hint", "Quayside runs them with Docker's Windows engine, which needs Windows 10 or 11 Pro, Enterprise or Education, or Windows Server."),
          keywords,
          note: true,
          render: () => null,
        },
      ],
    };
  }
  if (!on) {
    return {
      id,
      title,
      rows: [
        {
          id: "windows-off",
          label: t("settings.windowsContainers.windowsOff.label", "Windows containers are off"),
          hint: t(
            "settings.windowsContainers.windowsOff.hint",
            "Turned on, Quayside sets up Docker's Windows engine as a service of its own, so Windows containers run beside your Linux engine. It's in Labs.",
          ),
          keywords,
          render: () => (
            <Link className="btn btn-sm" href="/settings?section=labs&confirm=windows-containers">
              <FlaskConical size={14} aria-hidden="true" />
              <span className="btn-label">{t("settings.windowsContainers.windowsOff.turnOn", "Turn On in Labs")}</span>
            </Link>
          ),
        },
      ],
    };
  }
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
