import { focusManager } from "@tanstack/react-query";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { bindListener } from "./listen";

type OnFocusChanged = (handler: (event: { payload: boolean }) => void) => Promise<() => void>;

/**
 * Tells TanStack Query when Quayside's window comes back to the front, so a page's main list
 * (MAIN_LIST in queries.ts) reads again. TanStack Query only watches `visibilitychange`, which a
 * desktop window fires when it's minimized or restored, not when you switch to a terminal and back,
 * so a list changed from the terminal stayed stale (#98). Losing focus doesn't count as hidden:
 * polling that pauses in the background keeps running while the window is still on screen.
 */
export function followWindowFocus(onFocusChanged: OnFocusChanged = (handler) => getCurrentWindow().onFocusChanged(handler)) {
  focusManager.setEventListener((check) => {
    const onVisibility = () => check();
    window.addEventListener("visibilitychange", onVisibility, false);
    const unlisten = bindListener(
      onFocusChanged(({ payload }) => {
        if (payload) check();
      }),
      "window focus", // i18n-ignore: a listener's name in the call log, like the event names beside it
    );
    return () => {
      window.removeEventListener("visibilitychange", onVisibility);
      unlisten();
    };
  });
}
