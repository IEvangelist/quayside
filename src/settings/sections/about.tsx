import { AboutPanel } from "../../components/About";
import type { SettingsSection } from "../types";

export const id = "about";
export const order = 10;

export function useSection(): SettingsSection {
  return {
    id,
    title: "About",
    rows: [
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
