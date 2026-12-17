import { useEffect, useRef } from "react";

export interface Shortcut {
  id: string;
  label: string;
  keys: string[];
}

export const shortcutList: Shortcut[] = [
  { id: "palette", label: "Open the command palette", keys: ["Ctrl", "K"] },
  { id: "containers", label: "Go to Containers", keys: ["Ctrl", "1"] },
  { id: "images", label: "Go to Images", keys: ["Ctrl", "2"] },
  { id: "volumes", label: "Go to Volumes", keys: ["Ctrl", "3"] },
  { id: "networks", label: "Go to Networks", keys: ["Ctrl", "4"] },
  { id: "storage", label: "Go to Storage", keys: ["Ctrl", "5"] },
  { id: "settings", label: "Open Settings", keys: ["Ctrl", ","] },
  { id: "sidebar", label: "Collapse or expand the sidebar", keys: ["Ctrl", "B"] },
  { id: "expand", label: "Focus on the current detail panel", keys: ["Ctrl", "Shift", "F"] },
  { id: "pull", label: "Pull an image", keys: ["Ctrl", "Shift", "D"] },
  { id: "activity", label: "Show activity", keys: ["Ctrl", "Shift", "A"] },
  { id: "search", label: "Filter the current list", keys: ["Ctrl", "F"] },
  { id: "refresh", label: "Refresh", keys: ["F5"] },
];

export type ShortcutId = (typeof shortcutList)[number]["id"];

function matchShortcut(event: KeyboardEvent): ShortcutId | null {
  const ctrl = event.ctrlKey || event.metaKey;
  const key = event.key.toLowerCase();
  if (event.key === "F5" && !ctrl) return "refresh";
  if (!ctrl || event.altKey) return null;
  if (event.shiftKey) {
    if (key === "d") return "pull";
    if (key === "a") return "activity";
    if (key === "f") return "expand";
    return null;
  }
  switch (key) {
    case "k":
      return "palette";
    case "1":
      return "containers";
    case "2":
      return "images";
    case "3":
      return "volumes";
    case "4":
      return "networks";
    case "5":
      return "storage";
    case ",":
      return "settings";
    case "f":
      return "search";
    case "b":
      return "sidebar";
    default:
      return null;
  }
}

/** Global keyboard shortcuts. Also blocks the WebView's reload and find shortcuts, which would discard app state. */
export function useShortcuts(handlers: Partial<Record<ShortcutId, () => void>>) {
  const ref = useRef(handlers);
  ref.current = handlers;
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      const id = matchShortcut(event);
      const blockReload = (event.ctrlKey && event.key.toLowerCase() === "r") || event.key === "F5";
      if (!id) {
        if (blockReload) event.preventDefault();
        return;
      }
      const handler = ref.current[id];
      if (handler || blockReload) event.preventDefault();
      handler?.();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, []);
}
