import { ClipboardPaste, Copy } from "lucide-react";
import { Button } from "../../components/ui";
import { useActivity } from "../../lib/activity";
import { usePreferences, type Preferences } from "../../lib/preferences";
import type { SettingsSection } from "../types";

export const id = "backup";
export const order = 140;

export function useSection(): SettingsSection {
  const { preferences, replace } = usePreferences();
  const { notify } = useActivity();
  return {
    id,
    title: "Backup",
    rows: [
      {
        id: "export",
        label: "Copy or import settings",
        hint: "Settings are copied as JSON you can save or share. Importing replaces your current appearance, notification and log settings.",
        keywords: "export import backup restore json",
        render: () => (
          <span style={{ display: "inline-flex", gap: "var(--s2)", flexWrap: "wrap" }}>
            <Button
              size="sm"
              icon={Copy}
              onPress={async () => {
                await navigator.clipboard.writeText(JSON.stringify(preferences, null, 2));
                notify({ tone: "ok", title: "Copied settings as JSON" }, "info");
              }}
            >
              Copy Settings
            </Button>
            <Button
              size="sm"
              icon={ClipboardPaste}
              onPress={async () => {
                try {
                  const parsed = JSON.parse(await navigator.clipboard.readText()) as Partial<Preferences>;
                  if (typeof parsed !== "object" || parsed === null || Array.isArray(parsed)) throw new Error("not an object");
                  replace(parsed);
                  notify({ tone: "ok", title: "Imported settings" }, "info");
                } catch {
                  notify({ tone: "danger", title: "Couldn't import settings", description: "Copy settings JSON from Quayside first, then try again." }, "failure");
                }
              }}
            >
              Import from Clipboard
            </Button>
          </span>
        ),
      },
    ],
  };
}
