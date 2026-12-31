import { useQuery } from "@tanstack/react-query";
import { useMemo } from "react";
import { t } from "./i18n";
import { formatList } from "./lists";
import { qextApi, QEXT_KEY, running, useQuaysideExtensions, type CallError, type ExtCommand, type Manifest, type QuaysideExtension, type Source, type TabEntry, type TabTarget } from "./quaysideExtensions";

/**
 * What Quayside extensions' pages, tabs, frames, palette commands and services host use, loaded with
 * them. The list of extensions and the sidebar's pages stay in quaysideExtensions.ts, which startup
 * loads.
 */

export const QEXT_RELOAD = "qext://reload";
export const QEXT_TOOL = "qext://tool";

export function useExtensionIconUrl(ext: QuaysideExtension | undefined) {
  return useQuery({
    queryKey: [...QEXT_KEY, "icon", ext?.manifest.id, ext?.updatedMs],
    queryFn: () => qextApi.icon(ext!.manifest.id),
    enabled: !!ext?.manifest.icon && ext.enabled,
    staleTime: Infinity,
  });
}

export function has(ext: QuaysideExtension, permission: string): boolean {
  return ext.granted.includes(permission);
}

export function tabKey(id: string, tab: string): string {
  return `ext-${id}-${tab}`;
}

export function tabsFor(list: QuaysideExtension[] | undefined, target: TabTarget): TabEntry[] {
  return running(list).flatMap((ext) => ext.manifest.contributes.tabs.filter((t) => t.for === target).map((tab) => ({ key: tabKey(ext.manifest.id, tab.id), ext, tab })));
}

/** The tabs extensions add to this kind of page, while the flag is on. */
export function useExtensionTabs(target: TabTarget): TabEntry[] {
  const { data } = useQuaysideExtensions();
  return useMemo(() => tabsFor(data, target), [data, target]);
}

export interface CommandEntry {
  ext: QuaysideExtension;
  command: ExtCommand;
}

/** Palette commands of extensions granted `palette:commands`. */
export function commandsOf(list: QuaysideExtension[] | undefined): CommandEntry[] {
  return running(list)
    .filter((ext) => has(ext, "palette:commands"))
    .flatMap((ext) => ext.manifest.contributes.commands.map((command) => ({ ext, command })));
}

/** What an extension adds, in a few words: "2 pages, a container tab, 1 command and 1 tool". */
export function contributionSummary(m: Manifest): string {
  const c = m.contributes;
  const parts = [
    c.pages.length ? t("quaysideExtensions.summary.pages", { one: "{{count}} page", other: "{{count}} pages" }, { count: c.pages.length }) : null,
    ...(["container", "image", "app"] as const).map((target) => {
      const n = c.tabs.filter((tab) => tab.for === target).length;
      if (!n) return null;
      if (target === "container") return t("quaysideExtensions.summary.containerTabs", { one: "{{count}} container tab", other: "{{count}} container tabs" }, { count: n });
      if (target === "image") return t("quaysideExtensions.summary.imageTabs", { one: "{{count}} image tab", other: "{{count}} image tabs" }, { count: n });
      return t("quaysideExtensions.summary.appTabs", { one: "{{count}} app tab", other: "{{count}} app tabs" }, { count: n });
    }),
    c.commands.length ? t("quaysideExtensions.summary.commands", { one: "{{count}} command", other: "{{count}} commands" }, { count: c.commands.length }) : null,
    c.tools.length ? t("quaysideExtensions.summary.tools", { one: "{{count}} agent tool", other: "{{count}} agent tools" }, { count: c.tools.length }) : null,
  ].filter((p): p is string => !!p);
  if (!parts.length) return t("quaysideExtensions.summary.nothing", "Adds nothing yet");
  return formatList(parts);
}

/** Where it came from, as a person reads it. */
export function sourceText(source: Source): string {
  return source.kind === "folder" ? source.path : source.image;
}

export type ExtensionState = "on" | "off" | "problems" | "review";

/** What its lamp says: a dev folder's problems and an update to review come before on and off. */
export function stateOf(ext: QuaysideExtension): ExtensionState {
  if (ext.problems.length) return "problems";
  if (ext.pending && ext.more.length) return "review";
  return ext.enabled ? "on" : "off";
}

// ───────────── Palette commands ─────────────

type CommandRunner = (id: string, command: string) => void;
let runner: CommandRunner | null = null;
const queued: [string, string][] = [];

/** Runs an extension's palette command in its hidden page, which the services host keeps. */
export function runExtensionCommand(id: string, command: string) {
  if (runner) runner(id, command);
  else queued.push([id, command]);
}

/** The services host takes commands while it's mounted. */
export function serveCommands(run: CommandRunner): () => void {
  runner = run;
  for (const [id, command] of queued.splice(0)) run(id, command);
  return () => {
    if (runner === run) runner = null;
  };
}

// ───────────── Theme ─────────────

/** Quayside's colors an extension's page gets, as `--quayside-<name>`, from these tokens. */
export const THEME_TOKENS: Record<string, string> = {
  bg: "--surface-0",
  surface: "--surface-2",
  "surface-alt": "--surface-1",
  ink: "--ink",
  "ink-2": "--ink-2",
  "ink-3": "--ink-3",
  line: "--line",
  "line-strong": "--line-strong",
  accent: "--accent",
  "accent-ink": "--accent-ink",
  ok: "--ok",
  warn: "--warn",
  danger: "--danger",
  info: "--info",
  focus: "--focus",
};

export interface FrameTheme {
  mode: "light" | "dark";
  colors: Record<string, string>;
}

/** The theme as the window paints it now: tokens resolved to colors, since `light-dark()` means nothing on another page. */
export function currentTheme(root: HTMLElement = document.documentElement): FrameTheme {
  const chosen = root.dataset.theme;
  const dark = chosen === "dark" || (chosen !== "light" && typeof matchMedia === "function" && matchMedia("(prefers-color-scheme: dark)").matches);
  const probe = document.createElement("span");
  probe.hidden = true;
  root.appendChild(probe);
  const colors: Record<string, string> = {};
  try {
    for (const [name, token] of Object.entries(THEME_TOKENS)) {
      probe.style.color = `var(${token})`;
      const value = getComputedStyle(probe).color;
      if (value) colors[name] = value;
    }
  } finally {
    probe.remove();
  }
  const style = getComputedStyle(root);
  const font = style.getPropertyValue("--font-ui").trim();
  const mono = style.getPropertyValue("--font-mono").trim();
  if (font) colors.font = font;
  if (mono) colors.mono = mono;
  return { mode: dark ? "dark" : "light", colors };
}

// ───────────── Messages from a page ─────────────

/** A message an extension's page posts: a call with an id, or `ready`. */
export interface PageMessage {
  quayside: "qx";
  id?: number;
  method: string;
  params?: unknown;
}

export function isPageMessage(data: unknown): data is PageMessage {
  return !!data && typeof data === "object" && (data as { quayside?: unknown }).quayside === "qx" && typeof (data as { method?: unknown }).method === "string";
}

/** A rejected call as the page's promise rejects with it. */
export function callError(e: unknown): CallError {
  const error = e as Partial<CallError> | null;
  const code = typeof error?.code === "string" ? (error.code as CallError["code"]) : "failed";
  return { code, message: typeof error?.message === "string" ? error.message : String(e) };
}
