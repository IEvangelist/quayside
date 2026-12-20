import { useEffect, useRef } from "react";

export interface Shortcut {
  id: string;
  label: string;
  keys: string[];
}

export const shortcutList: Shortcut[] = [
  { id: "palette", label: "Open the command palette", keys: ["Ctrl", "K"] },
  { id: "back", label: "Go back", keys: ["Alt", "←"] },
  { id: "forward", label: "Go forward", keys: ["Alt", "→"] },
  { id: "containers", label: "Go to Containers", keys: ["Ctrl", "1"] },
  { id: "images", label: "Go to Images", keys: ["Ctrl", "2"] },
  { id: "volumes", label: "Go to Volumes", keys: ["Ctrl", "3"] },
  { id: "networks", label: "Go to Networks", keys: ["Ctrl", "4"] },
  { id: "storage", label: "Go to Storage", keys: ["Ctrl", "5"] },
  { id: "ai", label: "Go to AI", keys: ["Ctrl", "I"] },
  { id: "ask", label: "Ask Quayside (open or close)", keys: ["Ctrl", "J"] },
  { id: "settings", label: "Open Settings", keys: ["Ctrl", ","] },
  { id: "sidebar", label: "Collapse or expand the sidebar", keys: ["Ctrl", "B"] },
  { id: "expand", label: "Focus on the current detail panel", keys: ["Ctrl", "Shift", "F"] },
  { id: "pull", label: "Pull an image", keys: ["Ctrl", "Shift", "D"] },
  { id: "activity", label: "Show activity", keys: ["Ctrl", "Shift", "A"] },
  { id: "search", label: "Filter the current list", keys: ["Ctrl", "F"] },
  { id: "refresh", label: "Refresh", keys: ["F5"] },
  { id: "help", label: "Show keyboard shortcuts", keys: ["?"] },
];

export interface ShortcutGroup {
  title: string;
  items: { label: string; keys: string[] }[];
}

const contextMenu = { label: "Open the context menu", keys: ["Shift", "F10"] };

/**
 * Shortcuts that only apply where you are, for the shortcuts sheet. Global ones come from
 * `shortcutList`.
 */
export function contextShortcuts(pathname: string, search: string): ShortcutGroup[] {
  const tab = new URLSearchParams(search).get("tab");
  const [section, id] = pathname.split("/").filter(Boolean);
  const list: ShortcutGroup = {
    title: "Lists",
    items: [
      { label: "Filter the list", keys: ["Ctrl", "F"] },
      { label: "Move between rows", keys: ["↑", "↓"] },
      { label: "Open the focused row", keys: ["Enter"] },
      { label: "Select the focused row", keys: ["Space"] },
      { label: "Clear the selection", keys: ["Esc"] },
      contextMenu,
    ],
  };
  const detail: ShortcutGroup = {
    title: "Details",
    items: [
      { label: "Focus on the tab content", keys: ["Ctrl", "Shift", "F"] },
      { label: "Leave focus mode", keys: ["Esc"] },
      { label: "Switch tabs (with a tab focused)", keys: ["←", "→"] },
      contextMenu,
    ],
  };
  const groups: ShortcutGroup[] = [];
  if (["containers", "images", "volumes", "networks"].includes(section ?? "")) groups.push(id ? detail : list);
  if ((section === "containers" || section === "apps") && id && tab === "logs")
    groups.push({
      title: "Logs",
      items: [
        { label: "Search the logs", keys: ["Ctrl", "F"] },
        { label: "Move between lines", keys: ["↑", "↓"] },
        { label: "Next error", keys: ["F8"] },
        { label: "Previous error", keys: ["Shift", "F8"] },
        { label: "Show or hide a line's details", keys: ["Enter"] },
        { label: "Copy a line or the logs", keys: ["Shift", "F10"] },
      ],
    });
  if (section === "containers" && id && tab === "terminal")
    groups.push({
      title: "Terminal",
      items: [
        { label: "Copy the selection", keys: ["Ctrl", "Shift", "C"] },
        { label: "Paste", keys: ["Ctrl", "Shift", "V"] },
        { label: "Leave the terminal", keys: ["F6"] },
      ],
    });
  if ((section === "containers" || section === "volumes") && id && tab === "files")
    groups.push({
      title: "Files",
      items: [
        { label: "Open a folder or file", keys: ["Enter"] },
        { label: "Up one level", keys: ["Backspace"] },
        { label: "Back", keys: ["Alt", "←"] },
        { label: "Forward", keys: ["Alt", "→"] },
        { label: "Type a path", keys: ["Ctrl", "L"] },
        { label: "Previous or next file", keys: ["[", "]"] },
        { label: "Close the file", keys: ["Esc"] },
      ],
    });
  if (section === "diagnostics" || section === "settings" || section === "storage")
    groups.push({ title: section === "settings" ? "Settings" : "This page", items: [{ label: section === "settings" ? "Search settings" : "Filter", keys: ["Ctrl", "F"] }, contextMenu] });
  groups.push({
    title: "Text and menus",
    items: [
      { label: "Edit menu in a text field", keys: ["Shift", "F10"] },
      { label: "Close a dialog or menu", keys: ["Esc"] },
    ],
  });
  return groups;
}

function isTyping(target: EventTarget | null) {
  const el = target as HTMLElement | null;
  return !!el?.closest?.("input, textarea, select, [contenteditable=true], .xterm");
}

export type ShortcutId = (typeof shortcutList)[number]["id"];

function matchShortcut(event: KeyboardEvent): ShortcutId | null {
  const ctrl = event.ctrlKey || event.metaKey;
  const key = event.key.toLowerCase();
  if (event.key === "F5" && !ctrl) return "refresh";
  if (event.key === "?" && !ctrl && !event.altKey && !isTyping(event.target)) return "help";
  if (event.altKey && !ctrl && !event.shiftKey && event.key === "ArrowLeft") return "back";
  if (event.altKey && !ctrl && !event.shiftKey && event.key === "ArrowRight") return "forward";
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
    case "i":
      return "ai";
    case "j":
      return "ask";
    case ",":
      return "settings";
    case "/":
      return "help";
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
      const blockReload = ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "r") || event.key === "F5";
      if (!id) {
        if (blockReload) event.preventDefault();
        return;
      }
      const handler = ref.current[id];
      if (handler || blockReload) event.preventDefault();
      handler?.();
    };
    // Capture: tables and lists handle printable keys for type-to-select and stop them, which
    // would swallow ? (and anything else) before a bubbling listener saw it.
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, []);
}
