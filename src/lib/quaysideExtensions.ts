/**
 * Quayside's own extensions (`quayside-extensions` in Labs, docs/specs/w3-extension-api.md). Each is
 * installed from a folder in dev mode or from an image labeled `dev.quayside.extension`, after the
 * user reviews what it asks for. Its pages run in frames on an origin of their own
 * (`http://<id>.localhost:<port>`), and reach Quayside only through `postMessage` calls that the
 * backend checks against what the extension was granted (src-tauri/src/extensions/quayside).
 *
 * The list is read once and kept fresh by `qext://changed`; nothing polls. With the flag off,
 * nothing here runs and no frame loads. What the extensions' pages, tabs, frames and commands use is
 * in quaysideExtensionsHost.ts, which loads with them.
 */
import { listen } from "@tauri-apps/api/event";
import { Channel } from "@tauri-apps/api/core";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect } from "react";
import { call, type EngineKind } from "./api";
import type { ExtensionPermissions } from "./extensions";
import { useFeature } from "./features";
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

// ───────────── What extensions add ─────────────

const NONE: never[] = [];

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
