import { t } from "./i18n";
import { isMac } from "./platform";

/**
 * The shortcuts that apply where you are, for the shortcuts sheet and the docs site. Apart from
 * shortcuts.ts, whose global shortcuts startup listens for, so they load with the sheet.
 */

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
  if (section === "builds" && id === "dockerfile")
    groups.push({
      id: "dockerfileEditor",
      title: t("shortcuts.context.dockerfileEditor.title", "Dockerfile editor"),
      items: [
        { label: t("shortcuts.context.dockerfileEditor.save", "Save"), keys: ["Ctrl", "S"] },
        { label: t("shortcuts.context.dockerfileEditor.suggest", "Show suggestions"), keys: isMac ? ["Alt", "`"] : ["Ctrl", "Space"] },
        { label: t("shortcuts.context.dockerfileEditor.help", "What the instruction does"), keys: ["Ctrl", "Shift", "Space"] },
        { label: t("shortcuts.context.dockerfileEditor.nextProblem", "Next problem"), keys: ["F8"] },
        { label: t("shortcuts.context.dockerfileEditor.previousProblem", "Previous problem"), keys: ["Shift", "F8"] },
        { label: t("shortcuts.context.dockerfileEditor.problemActions", "Fix, explain or skip the problem on the line"), keys: ["Ctrl", "."] },
        { label: t("shortcuts.context.dockerfileEditor.panel", "Show or hide the panel under the editor"), keys: ["Ctrl", "Shift", "M"] },
        { label: t("shortcuts.context.dockerfileEditor.find", "Find"), keys: ["Ctrl", "F"] },
        { label: t("shortcuts.context.dockerfileEditor.replace", "Find and replace"), keys: isMac ? ["Ctrl", "Alt", "F"] : ["Ctrl", "H"] },
        { label: t("shortcuts.context.dockerfileEditor.goToLine", "Go to a line"), keys: isMac ? ["⌃", "G"] : ["Ctrl", "G"] },
        { label: t("shortcuts.context.dockerfileEditor.comment", "Comment or uncomment lines"), keys: ["Ctrl", "/"] },
        { label: t("shortcuts.context.dockerfileEditor.format", "Format the Dockerfile"), keys: ["Shift", "Alt", "F"] },
        { label: t("shortcuts.context.dockerfileEditor.selectNext", "Select the next match too"), keys: ["Ctrl", "D"] },
        { label: t("shortcuts.context.dockerfileEditor.cursorBelow", "Add a cursor on the line below"), keys: ["Ctrl", "Alt", "↓"] },
        { label: t("shortcuts.context.dockerfileEditor.moveLines", "Move lines up or down"), keys: ["Alt", "↑", "↓"] },
        { label: t("shortcuts.context.dockerfileEditor.fold", "Fold"), keys: isMac ? ["Ctrl", "Alt", "["] : ["Ctrl", "Shift", "["] },
        { label: t("shortcuts.context.dockerfileEditor.unfold", "Unfold"), keys: isMac ? ["Ctrl", "Alt", "]"] : ["Ctrl", "Shift", "]"] },
        { label: t("shortcuts.context.dockerfileEditor.indent", "Indent"), keys: ["Tab"] },
        { label: t("shortcuts.context.dockerfileEditor.leave", "Leave the editor"), keys: ["Esc", "Tab"] },
        { label: t("shortcuts.context.dockerfileEditor.tabMode", "Make Tab move focus, or indent again"), keys: isMac ? ["Shift", "Alt", "M"] : ["Ctrl", "M"] },
      ],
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
