import { Kbd } from "../../components/ui";
import { useT } from "../../lib/i18n";
import { shortcutList } from "../../lib/shortcuts";
import type { SettingsSection } from "../types";

export const id = "keyboard";
export const order = 130;

export function useSection(): SettingsSection {
  const t = useT();
  const keywords = t("settings.keyboard.shortcut.keywords", "shortcut hotkey");
  return {
    id,
    title: t("settings.keyboard.title", "Keyboard"),
    grid: true,
    rows: shortcutList.map((s) => ({
      id: `kbd-${s.id}`,
      label: s.label,
      keywords,
      render: () => <Kbd keys={s.keys} />,
    })),
  };
}
