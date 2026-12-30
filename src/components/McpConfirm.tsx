import { listen } from "@tauri-apps/api/event";
import { isPermissionGranted, requestPermission, sendNotification } from "@tauri-apps/plugin-notification";
import { useEffect, useRef, useState } from "react";
import { api, type McpPrompt } from "../lib/api";
import { bindListener } from "../lib/listen";
import { mcpPromptNotice } from "../lib/mcp";
import { usePreferences } from "../lib/preferences";
import { afterStartup } from "./afterStartup";

/** The dialog that asks (McpConfirmDialog.tsx) loads once Quayside is idle, or as soon as a request arrives before then. */
const dialog = afterStartup(() => import("./McpConfirmDialog").then((m) => m.McpConfirmDialog));

/**
 * Asks before an agent changes anything through Quayside's MCP server. Mounted once for the whole
 * app, it listens from the first moment and keeps each request until it's answered, withdrawn or
 * past its deadline, so a request that arrives before the dialog has loaded waits for it.
 */
export function McpConfirm() {
  const { preferences } = usePreferences();
  const notifyRef = useRef(preferences.desktopNotifications);
  notifyRef.current = preferences.desktopNotifications;
  const [queue, setQueue] = useState<McpPrompt[]>([]);
  const Dialog = dialog.useLoaded(queue.length > 0);
  const current = queue[0];
  useEffect(() => {
    const add = (prompt: McpPrompt) => setQueue((q) => (q.some((p) => p.id === prompt.id) ? q : [...q, prompt]));
    const remove = (id: number) => setQueue((q) => q.filter((p) => p.id !== id));
    void api.mcpPrompts().then((list) => list.forEach(add), () => undefined);
    const offs = [
      bindListener(
        listen<McpPrompt>("mcp://confirm", ({ payload }) => {
          add(payload);
          // The window may be behind the editor that asked; the decision itself stays in this window.
          if (notifyRef.current && !document.hasFocus()) {
            void (async () => {
              let granted = await isPermissionGranted();
              if (!granted) granted = (await requestPermission()) === "granted";
              if (granted) sendNotification(mcpPromptNotice(payload));
            })();
          }
        }),
        "mcp://confirm",
      ),
      bindListener(
        listen<number>("mcp://confirm-closed", ({ payload }) => remove(payload)),
        "mcp://confirm-closed",
      ),
    ];
    return () => offs.forEach((off) => off());
  }, []);

  const id = current?.id;
  useEffect(() => {
    if (id === undefined) return;
    // Past the deadline the agent has already been told no; the prompt goes away on its own.
    const expire = window.setTimeout(() => setQueue((q) => q.filter((p) => p.id !== id)), Math.max(0, (current?.expiresMs ?? 0) - Date.now()));
    return () => window.clearTimeout(expire);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [id]);

  return Dialog ? <Dialog queue={queue} onDone={(done) => setQueue((q) => q.filter((p) => p.id !== done))} /> : null;
}