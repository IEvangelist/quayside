import { Kbd } from "../../components/ui";
import { useT, type Translate } from "../../lib/i18n";
import { shortcutText } from "../../lib/platform";
import { shortcutKeys, shortcutList, useSingleKeys } from "../../lib/shortcuts";
import { switchRow } from "../controls";
import type { SettingsSection, SettingsGroupId } from "../types";

export const id = "keyboard";
export const order = 130;
export const group: SettingsGroupId = "general";
export const heading = (t: Translate) => t("settings.keyboard.title", "Keyboard");

export function useSection(): SettingsSection {
  const t = useT();
  const singleKeys = useSingleKeys();
  const keywords = t("settings.keyboard.shortcut.keywords", "shortcut hotkey");
  return {
    id,
    title: heading(t),
    grid: true,
    resetKeys: ["singleKeyShortcuts"],
    rows: [
      {
        ...switchRow(
          "singleKeyShortcuts",
          t("settings.keyboard.singleKeys.label", "Single-key shortcuts"),
          t(
            "settings.keyboard.singleKeys.hint",
            "Keys that act without Ctrl or Alt: ? shows the shortcuts, [ and ] move between files, H shows a path's history in an image's layers, and +, -, 0 and 1 zoom a graph. Turn them off if you use speech input or press keys by accident. {{help}} still shows the shortcuts, and {{history}} a path's history.",
            { help: shortcutText("Ctrl+/"), history: shortcutText("Alt+H") },
          ),
        ),
        keywords: t("settings.keyboard.singleKeys.keywords", "character speech voice dictation accident"),
        wide: true,
      },
      ...shortcutList.map((s) => ({
        id: `kbd-${s.id}`,
        label: s.label,
        keywords,
        render: () => <Kbd keys={shortcutKeys(s, singleKeys)} />,
      })),
    ],
  };
}
