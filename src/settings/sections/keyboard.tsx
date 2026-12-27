import { Kbd } from "../../components/ui";
import { shortcutList } from "../../lib/shortcuts";
import type { SettingsSection } from "../types";

export const id = "keyboard";
export const order = 130;

export function useSection(): SettingsSection {
  return {
    id,
    title: "Keyboard",
    grid: true,
    rows: shortcutList.map((s) => ({
      id: `kbd-${s.id}`,
      label: s.label,
      keywords: "shortcut hotkey",
      render: () => <Kbd keys={s.keys} />,
    })),
  };
}
