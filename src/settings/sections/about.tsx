import { AboutPanel } from "../../components/About";
import { ViewPolicy } from "../../components/PolicyDialog";
import { usePolicy } from "../../lib/policy";
import type { SettingRow, SettingsSection } from "../types";

export const id = "about";
export const order = 10;

export function useSection(): SettingsSection {
  const policy = usePolicy();
  const keys = policy?.entries.length ?? 0;
  const managed: SettingRow[] = policy?.managed
    ? [
        {
          id: "about-managed",
          label: "Managed by your organization",
          hint: `Your organization sets ${keys === 1 ? "1 key" : `${keys} keys`} in Quayside's policy. Settings it locks show a lock.`,
          keywords: "about managed organization policy group policy intune mdm configuration profile locked it administrator",
          render: () => <ViewPolicy />,
        },
      ]
    : [];
  return {
    id,
    title: "About",
    rows: [
      ...managed,
      {
        id: "about-quayside",
        label: "About Quayside",
        keywords: "about version release notes report bug github tauri webview platform",
        bare: true,
        render: () => <AboutPanel />,
      },
    ],
  };
}
