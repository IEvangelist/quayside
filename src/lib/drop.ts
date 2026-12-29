import { getCurrentWebview } from "@tauri-apps/api/webview";
import { useEffect, useRef, useState } from "react";
import { bindListener } from "./listen";

/**
 * Files dragged onto the window from the desktop. Returns `true` while something hovers, and
 * calls `onDrop` with the first dropped path. Tauri delivers real file paths, unlike HTML drag
 * and drop, so the backend can read what was dropped.
 */
export function useFileDrop(onDrop: (path: string) => void) {
  const [over, setOver] = useState(false);
  const latest = useRef(onDrop);
  latest.current = onDrop;
  useEffect(
    () =>
      bindListener(
        getCurrentWebview().onDragDropEvent(({ payload }) => {
          if (payload.type === "enter" || payload.type === "over") setOver(true);
          else if (payload.type === "leave") setOver(false);
          else {
            setOver(false);
            if (payload.paths[0]) latest.current(payload.paths[0]);
          }
        }),
        // i18n-ignore: names the listener in the App log, like other listeners' event names
        "drag and drop",
      ),
    [],
  );
  return over;
}
