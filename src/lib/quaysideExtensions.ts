/**
 * Quayside's own extensions (`quayside-extensions` in Labs, docs/specs/w3-extension-api.md). Each is
 * installed from a folder in dev mode or from an image labeled `dev.quayside.extension`, after the
 * user reviews what it asks for. Its pages run in frames on an origin of their own
 * (`http://<id>.localhost:<port>`), and reach Quayside only through `postMessage` calls that the
 * backend checks against what the extension was granted (src-tauri/src/extensions/quayside).
 *
 * The list is read once and kept fresh by `qext://changed`; nothing polls. With the flag off,
 * nothing here runs and no frame loads.
 */
import { listen } from "@tauri-apps/api/event";
import { Channel } from "@tauri-apps/api/core";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useMemo } from "react";
import { call, type EngineKind } from "./api";
import type { ExtensionPermissions } from "./extensions";
import { useFeature } from "./features";
import { t } from "./i18n";
import type { TrustReport } from "./imageUpdates";
import { bindListener } from "./listen";

// ───────────── What the backend sends ─────────────

export type TabTarget = "container" | "image" | "app";
export type ToolEffect = "read" | "change" | "destroy";
/** What kind of reach a permission is, which picks its icon in the review. */
export type PermissionKind = "read" | "act" | "network" | "local" | "agents" | "palette" | "notify";

export interface ExtPage {
  id: string;
  title: string;
  path?: string;
}

export interface ExtTab {
  id: string;
  title: string;
  for: TabTarget;
  path?: string;
}

export interface ExtCommand {
  id: string;
  title: string;
}

export interface ExtTool {
  name: string;
  title: string;
  description: string;
  effect: ToolEffect;
  input: Record<string, unknown>;
}

export interface Manifest {
  manifestVersion: number;
  id: string;
  name: string;
  version: string;
  publisher: string;
  description?: string;
  icon?: string;
  ui: { entry: string };
  permissions: string[];
  contributes: { pages: ExtPage[]; tabs: ExtTab[]; commands: ExtCommand[]; tools: ExtTool[] };
  backend?: { compose: string; socket?: string };
}

export type Source = { kind: "folder"; path: string } | { kind: "image"; image: string; digest?: string };

export interface Problem {
  /** Where in quayside-extension.json: `contributes.tools[0].name`, or empty for the file itself. */
  path: string;
  message: string;
}

/** An installed extension, as `qext_list` gives it. */
export interface QuaysideExtension {
  manifest: Manifest;
  source: Source;
  /** The permissions the user allowed. */
  granted: string[];
  enabled: boolean;
  installedMs: number;
  updatedMs: number;
  /** A newer manifest from its folder that asks for more than it was granted, waiting for review. */
  pending?: Manifest;
  /** What's wrong with its folder's manifest now, in dev mode. */
  problems: Problem[];
  /** What its pending update asks for beyond what it was granted. */
  more: string[];
}

export interface Asked {
  permission: string;
  kind: PermissionKind;
  text: string;
  /** It wasn't granted to the copy installed now. */
  new: boolean;
}

/** What installing an extension gives it, for the user to review first. */
export interface Review {
  manifest: Manifest;
  source: Source;
  permissions: Asked[];
  /** The version installed now, when this replaces it. */
  replaces: string | null;
  more: string[];
  backend: ExtensionPermissions | null;
  /** Who signed the image, for an image. */
  signature: TrustReport | null;
  /** What its tools add to an agent's context, in bytes. */
  toolBytes: number;
}

export interface Prepared {
  review: Review | null;
  problems: Problem[];
  /** The image is a Docker Desktop extension, which installs as one. */
  dockerExtension: boolean;
}

export interface Frame {
  url: string;
  /** The origin its messages come from. */
  origin: string;
}

/** Why a call from an extension's page didn't run. */
export interface CallError {
  code: "off" | "unknown" | "disabled" | "origin" | "method" | "permission" | "busy" | "invalid" | "failed";
  message: string;
}

/** An agent's call to an extension's tool, which the window runs in the extension's page. */
export interface ToolCallEvent {
  call: string;
  extension: string;
  tool: string;
  args: Record<string, unknown>;
  client: string;
}

/** Where an extension's page shows, as `quayside.context` tells it. */
export type FrameContext =
  | { kind: "page"; page: string | null }
  | { kind: "tab"; tab: string; target: "container"; id: string; name: string }
  | { kind: "tab"; tab: string; target: "image"; ref: string }
  | { kind: "tab"; tab: string; target: "app"; name: string }
  | { kind: "service" };

// ───────────── Commands ─────────────

function lines(onOutput: (line: string) => void) {
  const channel = new Channel<string>();
  channel.onmessage = onOutput;
  return channel;
}

export const qextApi = {
  list: () => call<QuaysideExtension[]>("qext_list"),
  prepareFolder: (path: string) => call<Prepared>("qext_prepare_folder", { path }),
  prepareImage: (engine: EngineKind, image: string, jobId: string, onOutput: (line: string) => void) => call<Prepared>("qext_prepare_image", { engine, image, jobId, onOutput: lines(onOutput) }),
  install: (id: string, jobId: string, onOutput: (line: string) => void) => call<QuaysideExtension>("qext_install", { id, jobId, onOutput: lines(onOutput) }),
  discard: (id: string) => call<void>("qext_discard", { id }),
  remove: (engine: EngineKind | null, id: string, jobId: string, onOutput: (line: string) => void) => call<void>("qext_remove", { engine, id, jobId, onOutput: lines(onOutput) }),
  setEnabled: (id: string, enabled: boolean) => call<QuaysideExtension>("qext_set_enabled", { id, enabled }),
  review: (id: string) => call<Review>("qext_review", { id }),
  accept: (id: string) => call<QuaysideExtension>("qext_accept", { id }),
  reload: (id: string) => call<QuaysideExtension>("qext_reload", { id }),
  frame: (id: string, page: string | null, tab: string | null) => call<Frame>("qext_frame", { id, page, tab }),
  icon: (id: string) => call<string | null>("qext_icon", { id }),
  /** A call an extension's page made, with the origin it came from: the backend checks both. */
  call: (engine: EngineKind | null, id: string, origin: string, method: string, params: unknown) => call<unknown>("qext_call", { engine, id, origin, method, params }),
};

export const QEXT_CHANGED = "qext://changed";
export const QEXT_RELOAD = "qext://reload";
export const QEXT_TOOL = "qext://tool";
export const QEXT_KEY = ["quayside-extensions"] as const;

/** Installed Quayside extensions while the flag is on: read once, then kept fresh by the backend's event. */
export function useQuaysideExtensions() {
  const on = useFeature("quayside-extensions");
  const client = useQueryClient();
  useEffect(() => {
    if (!on) return;
    return bindListener(
      listen(QEXT_CHANGED, () => void client.invalidateQueries({ queryKey: QEXT_KEY })),
      QEXT_CHANGED,
    );
  }, [client, on]);
  const query = useQuery({ queryKey: QEXT_KEY, queryFn: qextApi.list, enabled: on, staleTime: Infinity, refetchOnWindowFocus: false });
  return { on, ...query, data: on ? query.data : undefined };
}

export function useExtensionIconUrl(ext: QuaysideExtension | undefined) {
  return useQuery({
    queryKey: [...QEXT_KEY, "icon", ext?.manifest.id, ext?.updatedMs],
    queryFn: () => qextApi.icon(ext!.manifest.id),
    enabled: !!ext?.manifest.icon && ext.enabled,
    staleTime: Infinity,
  });
}

// ───────────── What extensions add ─────────────

const NONE: never[] = [];

export function has(ext: QuaysideExtension, permission: string): boolean {
  return ext.granted.includes(permission);
}

/** Extensions whose pages, tabs, commands and tools show: installed and on. */
export function running(list: QuaysideExtension[] | undefined): QuaysideExtension[] {
  return list?.filter((e) => e.enabled) ?? NONE;
}

/** A tab an extension adds to a container's, image's or app's page, keyed as the page's `?tab=` names it. */
export interface TabEntry {
  key: string;
  ext: QuaysideExtension;
  tab: ExtTab;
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

export interface PageEntry {
  ext: QuaysideExtension;
  page: ExtPage;
  href: string;
}

export function pageHref(id: string, page?: string | null): string {
  return page ? `/ext/${encodeURIComponent(id)}/${encodeURIComponent(page)}` : `/ext/${encodeURIComponent(id)}`;
}

export function pagesOf(list: QuaysideExtension[] | undefined): PageEntry[] {
  return running(list).flatMap((ext) => ext.manifest.contributes.pages.map((page) => ({ ext, page, href: pageHref(ext.manifest.id, page.id) })));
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
  return parts.length === 1 ? parts[0] : t("quaysideExtensions.summary.list", "{{parts}} and {{last}}", { parts: parts.slice(0, -1).join(", "), last: parts[parts.length - 1] });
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
