import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { isPermissionGranted, sendNotification } from "@tauri-apps/plugin-notification";
import { useEffect } from "react";
import { useNavigate } from "react-router";
import { engineLamp } from "../components/status";
import { useEngine } from "./engine";
import { useT } from "./i18n";
import { bindListener } from "./listen";
import { isLinkRoute } from "./links";
import { setWindowAway } from "./liveUpdates";
import { usePreferences } from "./preferences";
import { readString, writeString } from "./storage";
import { useUi } from "./ui";

const HIDDEN_NOTICE_KEY = "quayside.trayNotice.v1";

/**
 * Keeps the tray in step with the app: close-to-tray preference, engine status text, and menu
 * actions that open a page or the Pull dialog.
 */
export function useTrayBridge() {
  const t = useT();
  const navigate = useNavigate();
  const { openPull } = useUi();
  const { preferences } = usePreferences();
  const { activeInfo, connected, restarting } = useEngine();

  useEffect(() => {
    void invoke("tray_set_close_to_tray", { enabled: preferences.closeToTray });
  }, [preferences.closeToTray]);

  useEffect(() => {
    void invoke("diagnostics_set_retention", { days: preferences.diagnosticsDays, maxMb: preferences.diagnosticsMaxMb });
  }, [preferences.diagnosticsDays, preferences.diagnosticsMaxMb]);

  useEffect(() => {
    void invoke("sandbox_flight_set_limit", { maxMb: preferences.flightRecordMb });
  }, [preferences.flightRecordMb]);

  useEffect(() => {
    const text = !activeInfo
      ? t("tray.status.noEngine", "No engine selected")
      : `${activeInfo.displayName} · ${restarting ? t("tray.status.restarting", "Restarting…") : engineLamp(activeInfo.state, connected).label}`;
    void invoke("tray_set_status", { text });
  }, [activeInfo, connected, restarting, t]);

  useEffect(() => {
    // Started at sign-in straight into the tray: nothing to keep fresh until the window opens.
    void invoke<boolean>("launched_minimized").then((minimized) => minimized && setWindowAway(true));
    // While the window is in the tray or minimized nobody is looking, so polling pauses; WebView2
    // still reports the page as visible then. Showing it again refreshes what's on screen, unless
    // live updates are paused.
    return bindListener(
      listen<string>("quayside://window", ({ payload }) => setWindowAway(payload === "hidden" || payload === "minimized")),
      "quayside://window",
    );
  }, []);

  useEffect(
    () =>
      bindListener(
        listen<string>("quayside://tray", async ({ payload }) => {
          if (payload === "containers" || payload === "images" || payload === "settings") navigate(`/${payload}`);
          else if (payload === "pull") openPull();
          else if (payload === "hidden" && !readString(HIDDEN_NOTICE_KEY)) {
            // The window is gone, so a toast wouldn't be seen; say it once where people will notice.
            writeString(HIDDEN_NOTICE_KEY, "1");
            if (await isPermissionGranted()) {
              sendNotification({
                title: t("tray.hidden.title", "Quayside is still running"),
                body: t("tray.hidden.body", "It's in the notification area, keeping an eye on your containers. Choose Quit Quayside there to exit, or turn this off in Settings."),
              });
            }
          }
        }),
        "quayside://tray",
      ),
    [navigate, openPull, t],
  );

  // An agent's show_in_quayside: the backend builds the route, so only a page path gets through.
  useEffect(
    () =>
      bindListener(
        listen<string>("mcp://show", ({ payload }) => {
          if (isShowRoute(payload)) navigate(payload);
        }),
        "mcp://show",
      ),
    [navigate],
  );

  // A quayside://open/… link, from the docs site or anywhere else, or a page `quayside open` asked
  // for: the backend keeps the page until it's taken, so one that launched Quayside opens once the
  // window is ready.
  useEffect(() => {
    const take = () =>
      void invoke<string | null>("link_take").then((route) => {
        if (route && (isLinkRoute(route) || isShowRoute(route))) navigate(route);
      });
    take();
    return bindListener(
      listen("quayside://link", take),
      "quayside://link",
    );
  }, [navigate]);
}

const SHOW_ROUTE = /^\/(containers|apps|images|builds|volumes|networks|storage|security|ai|diagnostics)(\/[A-Za-z0-9\-._~%]+)*$/;

/** A route an agent may open: one of the pages show_in_quayside names, with encoded segments. */
export function isShowRoute(route: string): boolean {
  return SHOW_ROUTE.test(route) && !route.includes("/../") && !route.endsWith("/..");
}
