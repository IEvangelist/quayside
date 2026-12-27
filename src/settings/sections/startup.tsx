import { disable as disableAutostart, enable as enableAutostart, isEnabled as isAutostartEnabled } from "@tauri-apps/plugin-autostart";
import { useEffect, useState } from "react";
import { SwitchControl } from "../../components/ui";
import { useActivity } from "../../lib/activity";
import { trayArea } from "../../lib/platform";
import { useUpdates } from "../../lib/updates";
import { switchRow } from "../controls";
import type { SettingsSection } from "../types";

export const id = "startup";
export const order = 90;

/** Reflects and changes whether the OS starts Quayside at sign-in; the OS owns this setting. */
function StartAtLogin({ unavailable }: { unavailable: boolean }) {
  const { notify } = useActivity();
  const [enabled, setEnabled] = useState<boolean | null>(null);
  useEffect(() => {
    if (unavailable) return;
    void isAutostartEnabled().then(setEnabled, () => setEnabled(false));
  }, [unavailable]);
  return (
    <SwitchControl
      label="Start Quayside when you sign in"
      isSelected={!unavailable && (enabled ?? false)}
      isDisabled={unavailable}
      onChange={async (next) => {
        setEnabled(next);
        try {
          await (next ? enableAutostart() : disableAutostart());
        } catch (e) {
          setEnabled(!next);
          notify({ tone: "danger", title: "Couldn't change startup", description: (e as Error).message }, "failure");
        }
      }}
    />
  );
}

export function useSection(): SettingsSection {
  const { source } = useUpdates();
  // A sign-in entry would name Quayside's path inside the sandbox, which the desktop can't start.
  const flatpak = source?.kind === "flatpak" || source?.kind === "flatpak-bundle";
  return {
    id,
    title: "Startup",
    resetKeys: ["closeToTray"],
    rows: [
      {
        id: "start-at-login",
        label: "Start Quayside when you sign in",
        hint: flatpak
          ? "Not available in the Flatpak. Add Quayside to your desktop's startup applications instead, such as Autostart in KDE's System Settings or Startup Applications in GNOME Tweaks."
          : `Quayside opens in ${trayArea}, so your engine and containers are ready without a window in the way.`,
        keywords: "startup login sign in autostart boot launch windows flatpak",
        render: () => <StartAtLogin unavailable={flatpak} />,
      },
      switchRow("closeToTray", "Keep running when the window closes", `Closing the window leaves Quayside in ${trayArea}, watching your containers. Quit from its menu there.`),
    ],
  };
}
