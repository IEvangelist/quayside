import { useQuery } from "@tanstack/react-query";
import { Channel } from "@tauri-apps/api/core";
import { call, type EngineKind } from "./api";

/** Docker Desktop extensions (docs/extensions.md): what's installed, the Marketplace, and the calls an extension's UI makes. */

export interface ExtensionUi {
  title: string;
  src: string;
  /** Served by the extension's backend (a URL), not from its files. */
  external: boolean;
}

export interface ExtensionBackend {
  compose: string;
  services: string[];
  socket: string | null;
  bridgePort: number | null;
}

export interface Extension {
  id: string;
  image: string;
  title: string;
  description: string | null;
  vendor: string | null;
  publisherUrl: string | null;
  apiVersion: string | null;
  icon: string | null;
  ui: ExtensionUi | null;
  backend: ExtensionBackend | null;
  hostBinaries: string[];
  installedMs: number;
}

export interface ExtensionPermissions {
  images: string[];
  dockerSocket: boolean;
  privileged: boolean;
  ports: string[];
  /** Host namespaces, capabilities, devices and host folders the backend gets, one per line. */
  hostAccess: string[];
  hostBinaries: string[];
  needsDockerCli: boolean;
}

export interface PreparedExtension {
  extension: Extension;
  permissions: ExtensionPermissions;
  /** The image it replaces, when updating. */
  replaces: string | null;
}

export interface CatalogEntry {
  image: string;
  title: string;
  publisher: string;
  description: string;
  logo: string | null;
  pulls: number | null;
  reviewed: boolean;
  categories: string[];
}

export type ExecTarget = "docker" | "vm" | "host";
export interface ExecCall {
  target: ExecTarget;
  cmd: string;
  args: string[];
}
export interface ExecResult {
  stdout: string;
  stderr: string;
  code: number;
}
export type ExecEvent = { event: "stdout" | "stderr"; data: string } | { event: "close"; data: number };

export interface ServiceRequest {
  method: string;
  url: string;
  data?: unknown;
  headers?: Record<string, string>;
}

function lines(onOutput: (line: string) => void) {
  const channel = new Channel<string>();
  channel.onmessage = onOutput;
  return channel;
}

export const extApi = {
  list: () => call<Extension[]>("extensions_list"),
  catalog: () => call<CatalogEntry[]>("extensions_catalog"),
  prepare: (engine: EngineKind, image: string, jobId: string, onOutput: (line: string) => void) => call<PreparedExtension>("extension_prepare", { engine, image, jobId, onOutput: lines(onOutput) }),
  install: (id: string, jobId: string, onOutput: (line: string) => void) => call<Extension>("extension_install", { id, jobId, onOutput: lines(onOutput) }),
  discard: (id: string) => call<void>("extension_discard", { id }),
  remove: (engine: EngineKind, id: string, jobId: string, onOutput: (line: string) => void) => call<void>("extension_remove", { engine, id, jobId, onOutput: lines(onOutput) }),
  restart: (id: string, jobId: string, onOutput: (line: string) => void) => call<void>("extension_restart", { id, jobId, onOutput: lines(onOutput) }),
  ui: (id: string) => call<string | null>("extension_ui", { id }),
  iconUrl: (id: string) => call<string | null>("extension_icon_url", { id }),
  openWindow: (id: string) => call<void>("extension_window", { id }),
  exec: (id: string, request: ExecCall) => call<ExecResult>("extension_exec", { id, call: request }),
  execStream: (id: string, request: ExecCall, jobId: string, onEvent: (event: ExecEvent) => void) => {
    const channel = new Channel<ExecEvent>();
    channel.onmessage = onEvent;
    return call<void>("extension_exec_stream", { id, call: request, jobId, onEvent: channel });
  },
  listObjects: (id: string, what: "containers" | "images", options: unknown) => call<unknown>("extension_list", { id, what, options }),
  service: (id: string, request: ServiceRequest) => call<unknown>("extension_service", { id, request }),
};

export const EXTENSIONS_KEY = ["extensions"] as const;

export function useExtensions() {
  return useQuery({ queryKey: EXTENSIONS_KEY, queryFn: extApi.list, staleTime: 60_000 });
}

export function useExtensionCatalog(enabled = true) {
  return useQuery({ queryKey: ["extensions", "catalog"], queryFn: extApi.catalog, enabled, staleTime: 30 * 60_000, retry: false });
}

export function useExtensionIcon(id: string, has: boolean) {
  return useQuery({ queryKey: ["extensions", "icon", id], queryFn: () => extApi.iconUrl(id), enabled: has, staleTime: Infinity });
}

/** What installing gives an extension, in words, for the confirmation. */
export function permissionLines(p: ExtensionPermissions, ext: Extension): string[] {
  const out: string[] = [];
  if (ext.ui) out.push(ext.ui.external ? `Its UI comes from ${ext.ui.src}.` : "Its UI runs in Quayside, on an origin of its own.");
  out.push("It can run docker commands and list containers and images on the engine.");
  if (ext.backend) out.push(`Its backend runs ${ext.backend.services.length === 1 ? "a container" : `${ext.backend.services.length} containers`} with Docker Compose${p.images.length ? ` from ${p.images.join(", ")}` : ""}.`);
  if (p.dockerSocket) out.push("Its backend mounts the engine's Docker socket, so it can control every container.");
  if (p.privileged) out.push("Its backend runs privileged.");
  for (const access of p.hostAccess) out.push(`Its backend reaches the host: ${access}.`);
  if (p.ports.length) out.push(`Its backend publishes ${p.ports.join(", ")}.`);
  if (p.hostBinaries.length) out.push(`It can run ${p.hostBinaries.join(", ")} on this PC, as you.`);
  return out;
}

/** Where an extension's `desktopUI.navigate` call goes in Quayside. */
export function navigateTarget(route: string, params: { id?: string; tag?: string; tab?: string }): string | null {
  const id = params.id ? encodeURIComponent(params.id) : "";
  switch (route) {
    case "containers":
      return "/containers";
    case "container":
      return id ? `/containers/${id}${params.tab ? `?tab=${params.tab}` : ""}` : null;
    case "images":
      return "/images";
    case "image":
      return id ? `/images/${encodeURIComponent(params.tag ? `${params.id}:${params.tag}` : params.id!)}` : null;
    case "volumes":
      return "/volumes";
    case "volume":
      return id ? `/volumes/${id}` : null;
    default:
      return null;
  }
}

/** Electron's `showOpenDialog` options, which extensions pass, as Tauri's dialog takes them. */
export function dialogOptions(o: { title?: string; defaultPath?: string; properties?: string[]; filters?: { name: string; extensions: string[] }[] }) {
  const props = o.properties ?? [];
  return {
    title: o.title,
    defaultPath: o.defaultPath,
    directory: props.includes("openDirectory"),
    multiple: props.includes("multiSelections"),
    filters: o.filters?.filter((f) => f.extensions.length > 0 && !f.extensions.includes("*")),
  };
}
