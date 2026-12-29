import { FlaskConical, Wrench } from "lucide-react";
import { Link } from "react-aria-components";
import { Lamp } from "../../components/status";
import { useFeature } from "../../lib/features";
import { platform } from "../../lib/platform";
import { useWindowsStatus, verdictLamp, verdictSentence, WINDOWS_ROUTE } from "../../lib/windowsContainers";
import type { SettingsSection } from "../types";

export const id = "windows-containers";
export const order = 52;

const KEYWORDS = "windows containers windows server nanoserver servercore iis hyper-v isolation process dockerd service engine labs";

/** Windows containers' state and their page, or the way to turn them on. On macOS and Linux, a note that they run on Windows. */
export function useSection(): SettingsSection | null {
  const on = useFeature("windows-containers");
  const status = useWindowsStatus(platform === "windows" && on);
  if (platform !== "windows") {
    return {
      id,
      title: "Windows containers",
      rows: [
        {
          id: "windows-elsewhere",
          label: "Windows containers run on Windows",
          hint: "Quayside runs them with Docker's Windows engine, which needs Windows 10 or 11 Pro, Enterprise or Education, or Windows Server.",
          keywords: KEYWORDS,
          note: true,
          render: () => null,
        },
      ],
    };
  }
  if (!on) {
    return {
      id,
      title: "Windows containers",
      rows: [
        {
          id: "windows-off",
          label: "Windows containers are off",
          hint: "Turned on, Quayside sets up Docker's Windows engine as a service of its own, so Windows containers run beside your Linux engine. It's in Labs.",
          keywords: KEYWORDS,
          render: () => (
            <Link className="btn btn-sm" href="/settings?section=labs&confirm=windows-containers">
              <FlaskConical size={14} aria-hidden="true" />
              <span className="btn-label">Turn On in Labs</span>
            </Link>
          ),
        },
      ],
    };
  }
  const verdict = status.data?.verdict;
  return {
    id,
    title: "Windows containers",
    rows: [
      {
        id: "windows-state",
        label: "Docker's Windows engine",
        hint: verdict ? verdictSentence(verdict) : status.error ? "Quayside couldn't check this PC. Open the setup page to try again." : "Checking this PC…",
        keywords: KEYWORDS,
        render: () => (
          <span className="win-settings-row">
            {verdict && <Lamp spec={verdictLamp(verdict)} />}
            <Link className="btn btn-sm" href={WINDOWS_ROUTE}>
              <Wrench size={14} aria-hidden="true" />
              <span className="btn-label">{verdict?.kind === "setup" ? "Set Up…" : "Open Setup"}</span>
            </Link>
          </span>
        ),
      },
    ],
  };
}
