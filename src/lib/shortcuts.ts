import { useEffect, useRef } from "react";
import { t } from "./i18n";
import { usePreference } from "./preferences";

export interface Shortcut {
  id: string;
  label: string;
  keys: string[];
  /** For a shortcut of one key without Ctrl or Alt: the keys that still work while those are off. */
  withModifier?: string[];
}

/** A shortcut whose label is read in the window's language each time. */
const shortcut = (id: string, keys: string[], label: () => string, withModifier?: string[]): Shortcut => ({ id, keys, withModifier, get label() { return label(); } });

// i18n-ignore-start: key names, which platform.ts shows in the window's language
export const shortcutList: Shortcut[] = [
  shortcut("palette", ["Ctrl", "K"], () => t("shortcuts.global.palette", "Open the command palette")),
  shortcut("back", ["Alt", "←"], () => t("shortcuts.global.back", "Go back")),
  shortcut("forward", ["Alt", "→"], () => t("shortcuts.global.forward", "Go forward")),
  shortcut("containers", ["Ctrl", "1"], () => t("shortcuts.global.containers", "Go to Containers")),
  shortcut("images", ["Ctrl", "2"], () => t("shortcuts.global.images", "Go to Images")),
  shortcut("volumes", ["Ctrl", "3"], () => t("shortcuts.global.volumes", "Go to Volumes")),
  shortcut("networks", ["Ctrl", "4"], () => t("shortcuts.global.networks", "Go to Networks")),
  shortcut("storage", ["Ctrl", "5"], () => t("shortcuts.global.storage", "Go to Storage")),
  shortcut("ai", ["Ctrl", "I"], () => t("shortcuts.global.ai", "Go to AI")),
  shortcut("ask", ["Ctrl", "J"], () => t("shortcuts.global.ask", "Ask Quayside (open or close)")),
  shortcut("settings", ["Ctrl", ","], () => t("shortcuts.global.settings", "Open Settings")),
  shortcut("sidebar", ["Ctrl", "B"], () => t("shortcuts.global.sidebar", "Collapse or expand the sidebar")),
  shortcut("expand", ["Ctrl", "Shift", "F"], () => t("shortcuts.global.expand", "Focus on the current detail panel")),
  shortcut("pull", ["Ctrl", "Shift", "D"], () => t("shortcuts.global.pull", "Pull an image")),
  shortcut("activity", ["Ctrl", "Shift", "A"], () => t("shortcuts.global.activity", "Show activity")),
  shortcut("search", ["Ctrl", "F"], () => t("shortcuts.global.search", "Filter the current list")),
  shortcut("refresh", ["F5"], () => t("shortcuts.global.refresh", "Refresh")),
  shortcut("help", ["?"], () => t("shortcuts.global.help", "Show keyboard shortcuts"), ["Ctrl", "/"]),
];
// i18n-ignore-end

/** Whether shortcuts of one key without Ctrl or Alt work (Settings > Keyboard; WCAG 2.1.4). */
export function useSingleKeys(): boolean {
  return usePreference("singleKeyShortcuts");
}

/** The keys that do `s` now: a one-key shortcut's other keys while one-key shortcuts are off. */
export function shortcutKeys(s: Shortcut, singleKeys: boolean): string[] {
  return !singleKeys && s.withModifier ? s.withModifier : s.keys;
}

/** The keys that show the shortcuts sheet now: ?, or Ctrl+/ while one-key shortcuts are off. */
export function helpKeys(singleKeys: boolean): string[] {
  const help = shortcutList.find((s) => s.id === "help");
  return help ? shortcutKeys(help, singleKeys) : [];
}

export interface ShortcutGroup {
  /** What the group is in words no language changes, to key it on. */
  id: string;
  title: string;
  items: { label: string; keys: string[] }[];
}

/**
 * Shortcuts that only apply where you are, for the shortcuts sheet. Global ones come from
 * `shortcutList`. One-key shortcuts drop out while they're off.
 */
export function contextShortcuts(pathname: string, search: string, singleKeys = true): ShortcutGroup[] {
  const tab = new URLSearchParams(search).get("tab");
  const [section, id] = pathname.split("/").filter(Boolean);
  // i18n-ignore-start: key names, which platform.ts shows in the window's language
  const contextMenu = { label: t("shortcuts.context.contextMenu", "Open the context menu"), keys: ["Shift", "F10"] };
  const list: ShortcutGroup = {
    id: "lists",
    title: t("shortcuts.context.lists.title", "Lists"),
    items: [
      { label: t("shortcuts.context.lists.filter", "Filter the list"), keys: ["Ctrl", "F"] },
      { label: t("shortcuts.context.lists.moveRows", "Move between rows"), keys: ["↑", "↓"] },
      { label: t("shortcuts.context.lists.open", "Open the focused row"), keys: ["Enter"] },
      { label: t("shortcuts.context.lists.select", "Select the focused row"), keys: ["Space"] },
      { label: t("shortcuts.context.lists.clear", "Clear the selection"), keys: ["Esc"] },
      contextMenu,
    ],
  };
  const detail: ShortcutGroup = {
    id: "details",
    title: t("shortcuts.context.details.title", "Details"),
    items: [
      { label: t("shortcuts.context.details.focus", "Focus on the tab content"), keys: ["Ctrl", "Shift", "F"] },
      { label: t("shortcuts.context.details.leave", "Leave focus mode"), keys: ["Esc"] },
      { label: t("shortcuts.context.details.tabs", "Switch tabs (with a tab focused)"), keys: ["←", "→"] },
      contextMenu,
    ],
  };
  const groups: ShortcutGroup[] = [];
  if (["containers", "images", "volumes", "networks"].includes(section ?? "")) groups.push(id ? detail : list);
  if ((section === "containers" || section === "apps") && id && tab === "logs")
    groups.push({
      id: "logs",
      title: t("shortcuts.context.logs.title", "Logs"),
      items: [
        { label: t("shortcuts.context.logs.search", "Search the logs"), keys: ["Ctrl", "F"] },
        { label: t("shortcuts.context.logs.moveLines", "Move between lines"), keys: ["↑", "↓"] },
        { label: t("shortcuts.context.logs.nextError", "Next error"), keys: ["F8"] },
        { label: t("shortcuts.context.logs.previousError", "Previous error"), keys: ["Shift", "F8"] },
        { label: t("shortcuts.context.logs.details", "Show or hide a line's details"), keys: ["Enter"] },
        { label: t("shortcuts.context.logs.copy", "Copy a line or the logs"), keys: ["Shift", "F10"] },
      ],
    });
  if (section === "containers" && id && tab === "terminal")
    groups.push({
      id: "terminal",
      title: t("shortcuts.context.terminal.title", "Terminal"),
      items: [
        { label: t("shortcuts.context.terminal.copy", "Copy the selection"), keys: ["Ctrl", "Shift", "C"] },
        { label: t("shortcuts.context.terminal.paste", "Paste"), keys: ["Ctrl", "Shift", "V"] },
        { label: t("shortcuts.context.terminal.leave", "Leave the terminal"), keys: ["F6"] },
      ],
    });
  if ((section === "containers" || section === "volumes") && id && tab === "files")
    groups.push({
      id: "files",
      title: t("shortcuts.context.files.title", "Files"),
      items: [
        { label: t("shortcuts.context.files.open", "Open a folder or file"), keys: ["Enter"] },
        { label: t("shortcuts.context.files.up", "Up one level"), keys: ["Backspace"] },
        { label: t("shortcuts.context.files.back", "Back"), keys: ["Alt", "←"] },
        { label: t("shortcuts.context.files.forward", "Forward"), keys: ["Alt", "→"] },
        { label: t("shortcuts.context.files.typePath", "Type a path"), keys: ["Ctrl", "L"] },
        ...(singleKeys ? [{ label: t("shortcuts.context.files.previousNext", "Previous or next file"), keys: ["[", "]"] }] : []),
        { label: t("shortcuts.context.files.close", "Close the file"), keys: ["Esc"] },
      ],
    });
  if (section === "diagnostics" || section === "settings" || section === "storage")
    groups.push({
      id: section === "settings" ? "settings" : "page",
      title: section === "settings" ? t("shortcuts.context.page.settings", "Settings") : t("shortcuts.context.page.thisPage", "This page"),
      items: [{ label: section === "settings" ? t("shortcuts.context.page.searchSettings", "Search settings") : t("shortcuts.context.page.filter", "Filter"), keys: ["Ctrl", "F"] }, contextMenu],
    });
  groups.push({
    id: "text",
    title: t("shortcuts.context.text.title", "Text and menus"),
    items: [
      { label: t("shortcuts.context.text.editMenu", "Edit menu in a text field"), keys: ["Shift", "F10"] },
      { label: t("shortcuts.context.text.close", "Close a dialog or menu"), keys: ["Esc"] },
    ],
  });
  // i18n-ignore-end
  return groups;
}

function isTyping(target: EventTarget | null) {
  const el = target as HTMLElement | null;
  return !!el?.closest?.("input, textarea, select, [contenteditable=true], .xterm");
}

export type ShortcutId = (typeof shortcutList)[number]["id"];

function matchShortcut(event: KeyboardEvent, singleKeys: boolean): ShortcutId | null {
  const ctrl = event.ctrlKey || event.metaKey;
  const key = event.key.toLowerCase();
  if (event.key === "F5" && !ctrl) return "refresh";
  // In a terminal, Ctrl and Alt chords are the shell's: Ctrl+K kills the line, Ctrl+B is tmux's prefix
  // and Ctrl+I is Tab. F6 leaves the terminal for the app's shortcuts; macOS's Command chords stay the app's.
  if ((event.ctrlKey || event.altKey) && (event.target as Element | null)?.closest?.(".xterm")) return null;
  if (singleKeys && event.key === "?" && !ctrl && !event.altKey && !isTyping(event.target)) return "help";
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
  const singleKeys = useRef(true);
  singleKeys.current = useSingleKeys();
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      const id = matchShortcut(event, singleKeys.current);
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
