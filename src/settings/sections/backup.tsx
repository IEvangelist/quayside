import { ClipboardPaste, Copy } from "lucide-react";
import { Button } from "../../components/ui";
import { useActivity } from "../../lib/activity";
import { useT, type Translate } from "../../lib/i18n";
import { usePreferences, type Preferences } from "../../lib/preferences";
import type { SettingsSection, SettingsGroupId } from "../types";

export const id = "backup";
export const order = 140;
export const group: SettingsGroupId = "general";
export const heading = (t: Translate) => t("settings.backup.title", "Backup");

export function useSection(): SettingsSection {
  const t = useT();
  const { preferences, replace } = usePreferences();
  const { notify } = useActivity();
  return {
    id,
    title: heading(t),
    rows: [
      {
        id: "export",
        label: t("settings.backup.export.label", "Copy or import settings"),
        hint: t("settings.backup.export.hint", "Settings are copied as JSON you can save or share. Importing replaces your current appearance, notification and log settings."),
        keywords: t("settings.backup.export.keywords", "export import backup restore json"),
        render: () => (
          <span style={{ display: "inline-flex", gap: "var(--s2)", flexWrap: "wrap" }}>
            <Button
              size="sm"
              icon={Copy}
              onPress={async () => {
                await navigator.clipboard.writeText(JSON.stringify(preferences, null, 2));
                notify({ tone: "ok", title: t("settings.backup.export.copied", "Copied settings as JSON") }, "info");
              }}
            >
              {t("settings.backup.export.copy", "Copy Settings")}
            </Button>
            <Button
              size="sm"
              icon={ClipboardPaste}
              onPress={async () => {
                try {
                  const parsed = JSON.parse(await navigator.clipboard.readText()) as Partial<Preferences>;
                  // i18n-ignore: an error that's caught below and never shown
                  if (typeof parsed !== "object" || parsed === null || Array.isArray(parsed)) throw new Error("not an object");
                  replace(parsed);
                  notify({ tone: "ok", title: t("settings.backup.export.imported", "Imported settings") }, "info");
                } catch {
                  notify(
                    {
                      tone: "danger",
                      title: t("settings.backup.export.importFailed.title", "Couldn't import settings"),
                      description: t("settings.backup.export.importFailed.description", "Copy settings JSON from Quayside first, then try again."),
                    },
                    "failure",
                  );
                }
              }}
            >
              {t("settings.backup.export.import", "Import from Clipboard")}
            </Button>
          </span>
        ),
      },
    ],
  };
}
