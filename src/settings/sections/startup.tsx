import { disable as disableAutostart, enable as enableAutostart, isEnabled as isAutostartEnabled } from "@tauri-apps/plugin-autostart";
import { useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useState } from "react";
import { SwitchControl } from "../../components/pageControls";
import { useActivity } from "../../lib/activity";
import { toEngineError } from "../../lib/api";
import { FLATPAK_STARTUP_KEY, flatpakStartupApi, useFlatpakStartup, type FlatpakStartup } from "../../lib/flatpakStartup";
import { useT, type Translate } from "../../lib/i18n";
import { platform } from "../../lib/platform";
import { STORE_STARTUP_KEY, storeStartupApi, useStoreStartup, type StoreSignIn } from "../../lib/storeStartup";
import { useUpdates } from "../../lib/updates";
import { switchRow } from "../controls";
import type { SettingsSection, SettingsGroupId } from "../types";

export const id = "startup";
export const order = 90;
export const group: SettingsGroupId = "general";
export const heading = (t: Translate) => t("settings.startup.title", "Startup");

/** Reflects and changes whether the OS starts Quayside at sign-in; the OS owns this setting. */
function StartAtLogin() {
  const t = useT();
  const { notify } = useActivity();
  const [enabled, setEnabled] = useState<boolean | null>(null);
  useEffect(() => {
    void isAutostartEnabled().then(setEnabled, () => setEnabled(false));
  }, []);
  return (
    <SwitchControl
      label={t("settings.startup.startAtLogin.label", "Start Quayside when you sign in")}
      isSelected={enabled ?? false}
      onChange={async (next) => {
        setEnabled(next);
        try {
          await (next ? enableAutostart() : disableAutostart());
        } catch (e) {
          setEnabled(!next);
          notify({ tone: "danger", title: t("settings.startup.startAtLogin.failed", "Couldn't change startup"), description: (e as Error).message }, "failure");
        }
      }}
    />
  );
}

/**
 * The same switch in a Flatpak, which can't write the desktop's autostart entry itself and asks the
 * desktop's Background portal instead. The desktop may ask you first; the switch shows what it last
 * answered, since the portal can't be asked again.
 */
function PortalStartAtLogin({ state }: { state: FlatpakStartup | undefined }) {
  const t = useT();
  const { notify } = useActivity();
  const client = useQueryClient();
  // What the switch asked for, shown until the desktop answers. The switch stays focusable
  // meanwhile, and asks nothing more.
  const [asking, setAsking] = useState<boolean | null>(null);
  const busy = useRef(false);
  return (
    <SwitchControl
      label={t("settings.startup.startAtLogin.label", "Start Quayside when you sign in")}
      isSelected={asking ?? state?.signIn === "on"}
      isDisabled={!state?.available}
      onChange={async (next) => {
        if (busy.current || !state?.available) return;
        busy.current = true;
        setAsking(next);
        try {
          const answer = await flatpakStartupApi.set(next);
          client.setQueryData(FLATPAK_STARTUP_KEY, answer);
          if (answer.signIn === "refused") {
            notify({ tone: "warn", title: t("settings.startup.startAtLogin.refusedTitle", "Quayside won't start when you sign in"), description: t("settings.startup.startAtLogin.refusedToast", "Your desktop didn't allow it.") }, "info");
          }
        } catch (e) {
          notify({ tone: "danger", title: t("settings.startup.startAtLogin.failed", "Couldn't change startup"), description: toEngineError(e).message }, "failure");
          void client.invalidateQueries({ queryKey: FLATPAK_STARTUP_KEY });
        } finally {
          busy.current = false;
          setAsking(null);
        }
      }}
    />
  );
}

/**
 * The same switch in the Microsoft Store's package, which Windows starts through the manifest's
 * startup task. Task Manager and policy can change it too, so the switch shows what Windows says.
 */
function TaskStartAtLogin({ state }: { state: StoreSignIn | undefined }) {
  const t = useT();
  const { notify } = useActivity();
  const client = useQueryClient();
  const [asking, setAsking] = useState<boolean | null>(null);
  const busy = useRef(false);
  const locked = state === undefined || state === "off-by-user" || state === "on-by-policy" || state === "off-by-policy";
  return (
    <SwitchControl
      label={t("settings.startup.startAtLogin.label", "Start Quayside when you sign in")}
      isSelected={asking ?? (state === "on" || state === "on-by-policy")}
      isDisabled={locked}
      onChange={async (next) => {
        if (busy.current || locked) return;
        busy.current = true;
        setAsking(next);
        try {
          client.setQueryData(STORE_STARTUP_KEY, await storeStartupApi.set(next));
        } catch (e) {
          notify({ tone: "danger", title: t("settings.startup.startAtLogin.failed", "Couldn't change startup"), description: toEngineError(e).message }, "failure");
          void client.invalidateQueries({ queryKey: STORE_STARTUP_KEY });
        } finally {
          busy.current = false;
          setAsking(null);
        }
      }}
    />
  );
}

export function useSection(): SettingsSection {
  const t = useT();
  const { source } = useUpdates();
  const flatpak = source?.kind === "flatpak" || source?.kind === "flatpak-bundle";
  const store = source?.kind === "store";
  const portal = useFlatpakStartup(flatpak);
  const task = useStoreStartup(store);
  const opensInTray = t(
    "settings.startup.startAtLogin.hint",
    {
      windows: "Quayside opens in the notification area, so your engine and containers are ready without a window in the way.",
      macos: "Quayside opens in the menu bar, so your engine and containers are ready without a window in the way.",
      other: "Quayside opens in the system tray, so your engine and containers are ready without a window in the way.",
    },
    { select: platform },
  );
  const hint = store
    ? task.data === "off-by-user"
      ? t("settings.startup.startAtLogin.offByUser", "Turned off in Task Manager. Turn Quayside on in Task Manager's Startup apps to start it when you sign in.")
      : task.data === "on-by-policy" || task.data === "off-by-policy"
        ? t("settings.startup.startAtLogin.byPolicy", "Your organization sets this.")
        : opensInTray
    : !flatpak
      ? opensInTray
      : portal.isError || portal.data?.available === false
        ? t(
            "settings.startup.startAtLogin.noPortal",
            "Not available in the Flatpak. Add Quayside to your desktop's startup applications instead, such as Autostart in KDE's System Settings or Startup Applications in GNOME Tweaks.",
          )
        : portal.data?.signIn === "refused"
          ? t("settings.startup.startAtLogin.refused", "Your desktop didn't allow it. Let Quayside run in the background in your desktop's app settings, then turn this on again.")
          : t("settings.startup.startAtLogin.portal", "Quayside opens in the system tray, so your engine and containers are ready without a window in the way. Your desktop may ask you first.");
  return {
    id,
    title: heading(t),
    resetKeys: ["closeToTray"],
    rows: [
      {
        id: "start-at-login",
        label: t("settings.startup.startAtLogin.label", "Start Quayside when you sign in"),
        hint,
        keywords: t("settings.startup.startAtLogin.keywords", "startup login sign in autostart boot launch windows flatpak portal background task manager store"),
        render: () => (store ? <TaskStartAtLogin state={task.data} /> : flatpak ? <PortalStartAtLogin state={portal.data} /> : <StartAtLogin />),
      },
      switchRow(
        "closeToTray",
        t("settings.startup.closeToTray.label", "Keep running when the window closes"),
        t(
          "settings.startup.closeToTray.hint",
          {
            windows: "Closing the window leaves Quayside in the notification area, watching your containers. Quit from its menu there.",
            macos: "Closing the window leaves Quayside in the menu bar, watching your containers. Quit from its menu there.",
            other: "Closing the window leaves Quayside in the system tray, watching your containers. Quit from its menu there.",
          },
          { select: platform },
        ),
      ),
    ],
  };
}
