import { AboutPanel } from "../../components/About";
import { ViewPolicy } from "../../components/PolicyDialog";
import { useT, type Translate } from "../../lib/i18n";
import { usePolicy } from "../../lib/policy";
import type { SettingRow, SettingsSection, SettingsGroupId } from "../types";

export const id = "about";
export const order = 10;
export const group: SettingsGroupId = "about";
export const heading = (t: Translate) => t("settings.about.title", "About");

export function useSection(): SettingsSection {
  const t = useT();
  const policy = usePolicy();
  const keys = policy?.entries.length ?? 0;
  const managed: SettingRow[] = policy?.managed
    ? [
        {
          id: "about-managed",
          label: t("settings.about.managed.label", "Managed by your organization"),
          hint: t(
            "settings.about.managed.hint",
            {
              one: "Your organization sets {{count}} key in Quayside's policy. Settings it locks show a lock.",
              other: "Your organization sets {{count}} keys in Quayside's policy. Settings it locks show a lock.",
            },
            { count: keys },
          ),
          keywords: t("settings.about.managed.keywords", "about managed organization policy group policy intune mdm configuration profile locked it administrator"),
          render: () => <ViewPolicy />,
        },
      ]
    : [];
  return {
    id,
    title: heading(t),
    rows: [
      ...managed,
      {
        id: "about-quayside",
        label: t("settings.about.quayside.label", "About Quayside"),
        keywords: t("settings.about.quayside.keywords", "about version release notes report bug github tauri webview platform"),
        bare: true,
        render: () => <AboutPanel />,
      },
    ],
  };
}
