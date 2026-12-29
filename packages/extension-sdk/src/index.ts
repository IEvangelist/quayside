/**
 * The Quayside extension SDK. Quayside injects `window.quayside` into every extension page before
 * the page's own scripts; `createClient()` returns it, typed. Outside Quayside, `createMockClient()`
 * stands in for it, with the same permission checks, for tests and previews.
 */
import type { Permission } from "./manifest.js";

export * from "./manifest.js";

/** The version of the API this SDK describes. */
export const API_VERSION = 1;

/** Every method the client sends to Quayside, with the permission it needs. */
export const METHOD_PERMISSIONS = {
  "containers.list": "containers:read",
  "containers.inspect": "containers:read",
  "containers.start": "containers:act",
  "containers.stop": "containers:act",
  "containers.restart": "containers:act",
  "images.list": "images:read",
  "images.inspect": "images:read",
  "logs.read": "logs:read",
  "net.fetch": "network:fetch",
  notify: "notifications",
  navigate: null,
  openExternal: null,
  "backend.request": null,
  "tools.result": "mcp:tools",
} as const satisfies Record<string, string | null>;

export type Method = keyof typeof METHOD_PERMISSIONS;
export const METHODS = Object.keys(METHOD_PERMISSIONS) as Method[];

export type ContainerState = "created" | "running" | "paused" | "restarting" | "removing" | "exited" | "dead" | "unknown";

export interface PortBinding {
  hostIp: string | null;
  hostPort: number | null;
  containerPort: number;
  protocol: string;
}

/** A container, as Quayside lists it. */
export interface Container {
  id: string;
  name: string;
  image: string;
  command: string | null;
  state: ContainerState;
  health: "starting" | "healthy" | "unhealthy" | null;
  status: string;
  /** Unix seconds. */
  createdAt: number | null;
  ports: PortBinding[];
  composeProject: string | null;
  composeService: string | null;
  networks: string[];
}

export interface Image {
  id: string;
  repository: string | null;
  tag: string | null;
  sizeBytes: number | null;
  createdAt: number | null;
  containers: number | null;
}

export interface LogLine {
  /** RFC 3339, when the engine stamped it. */
  at: string;
  stream: "stdout" | "stderr";
  /** With secrets masked. */
  text: string;
}

export interface FetchInit {
  method?: "GET" | "HEAD" | "POST" | "PUT" | "PATCH" | "DELETE" | "OPTIONS";
  headers?: Record<string, string>;
  body?: string;
  /** 30 seconds when left out; at most 120. */
  timeoutMs?: number;
}

export interface FetchResponse {
  /** Where the request ended up, after redirects. */
  url: string;
  status: number;
  statusText: string;
  headers: Record<string, string>;
  body: string;
  /** `base64` when the body isn't UTF-8 text. */
  encoding: "text" | "base64";
}

export interface Notice {
  title: string;
  body?: string;
  tone?: "info" | "ok" | "warn" | "danger";
}

export type ContainerTab = "logs" | "terminal" | "files" | "network" | "storage" | "stats" | "inspect";

export type NavigateTarget =
  | { to: "containers" | "images" | "apps" }
  | { to: "container"; id: string; tab?: ContainerTab }
  | { to: "image"; ref: string }
  | { to: "app"; name: string }
  | { to: "page"; page: string };

/** Where the page is showing. */
export type Context =
  | { kind: "page"; page: string | null }
  | { kind: "tab"; tab: string; target: "container"; id: string; name: string }
  | { kind: "tab"; tab: string; target: "image"; ref: string }
  | { kind: "tab"; tab: string; target: "app"; name: string }
  /** Hidden, to run tools and commands. */
  | { kind: "service" };

/** Quayside's theme. Its colors are also on the page as `--quayside-<name>` CSS variables. */
export interface Theme {
  mode: "light" | "dark";
  colors: Record<string, string>;
}

export interface BackendRequest {
  method?: string;
  /** A path on the backend's socket, like `/hello`. */
  url: string;
  data?: unknown;
  headers?: Record<string, string>;
}

export type ErrorCode = "off" | "unknown" | "disabled" | "origin" | "method" | "permission" | "busy" | "invalid" | "failed";

/** What a refused or failed call rejects with. */
export interface QuaysideError extends Error {
  code: ErrorCode;
}

export function isQuaysideError(e: unknown): e is QuaysideError {
  return e instanceof Error && typeof (e as { code?: unknown }).code === "string";
}

export type ToolHandler = (args: Record<string, unknown>, call: { client: string }) => unknown;
export type CommandHandler = () => unknown;

export interface Quayside {
  apiVersion: number;
  extension: { readonly id: string; readonly name: string; readonly version: string };
  readonly context: Context;
  readonly theme: Theme;
  /** Resolves once Quayside has said where the page shows and the page's own scripts have run. */
  ready(): Promise<void>;
  /** Calls `f` whenever the page moves to another container, image or app. Returns a function that stops it. */
  onContext(f: (context: Context) => void): () => void;
  onTheme(f: (theme: Theme) => void): () => void;
  containers: {
    /** Every container, or only running ones with `{ all: false }`. Needs `containers:read`. */
    list(options?: { all?: boolean }): Promise<Container[]>;
    /** The engine's details for one container, with environment values masked. Needs `containers:read`. */
    inspect(id: string): Promise<Record<string, unknown>>;
    /** Needs `containers:act`. */
    start(id: string): Promise<{ ok: true }>;
    stop(id: string): Promise<{ ok: true }>;
    restart(id: string): Promise<{ ok: true }>;
  };
  images: {
    /** Needs `images:read`. */
    list(): Promise<Image[]>;
    inspect(ref: string): Promise<Record<string, unknown>>;
  };
  logs: {
    /** The last `tail` lines (100 when left out, at most 1000). Needs `logs:read`. */
    read(id: string, options?: { tail?: number }): Promise<{ lines: LogLine[] }>;
  };
  net: {
    /** HTTP to a host `network:fetch` names, through Quayside's proxy and certificate settings. */
    fetch(url: string, init?: FetchInit): Promise<FetchResponse>;
  };
  /** Needs `notifications`. */
  notify(notice: string | Notice): Promise<Notice>;
  /** Opens one of Quayside's pages, or one of the extension's own. */
  navigate(target: NavigateTarget): Promise<{ route: string }>;
  /** Opens an http or https link in the browser. */
  openExternal(url: string): Promise<{ ok: true }>;
  backend: {
    /** An HTTP request to the extension's backend, on the socket its manifest names. */
    request(request: BackendRequest): Promise<unknown>;
  };
  tools: {
    /** Answers agents' calls to one of the tools the manifest lists. Returns a function that stops it. */
    handle(name: string, handler: ToolHandler): () => void;
  };
  commands: {
    /** Runs when someone picks one of the manifest's commands in the command palette. */
    handle(id: string, handler: CommandHandler): () => void;
  };
}

declare global {
  interface Window {
    quayside?: Quayside;
  }
}

/** The page isn't running inside Quayside. */
export class NotInQuaysideError extends Error {
  constructor() {
    super("This page isn't running inside Quayside, so window.quayside isn't there. Use createMockClient() outside Quayside.");
    this.name = "NotInQuaysideError";
  }
}

/** Whether the page runs inside Quayside. */
export function inQuayside(): boolean {
  return typeof window !== "undefined" && !!window.quayside;
}

/** The client Quayside injected into the page. */
export function createClient(): Quayside {
  if (typeof window === "undefined" || !window.quayside) throw new NotInQuaysideError();
  return window.quayside;
}

/** Whether `host` is one a `network:fetch` permission names: exactly, or under a `*.` name. */
export function hostAllowed(host: string, permissions: readonly string[]): boolean {
  const h = host.toLowerCase().replace(/\.$/, "");
  return permissions
    .filter((p) => p.startsWith("network:fetch:"))
    .flatMap((p) => p.slice("network:fetch:".length).split(","))
    .map((a) => a.trim())
    .some((a) => (a.startsWith("*.") ? h.endsWith(a.slice(1)) && h.length > a.length - 1 : h === a));
}

// ───────────── A stand-in for tests and previews ─────────────

export interface MockOptions {
  extension?: Partial<Quayside["extension"]>;
  /** What the extension was granted. Calls that need anything else reject with `permission`. */
  permissions?: readonly Permission[];
  context?: Context;
  theme?: Theme;
  containers?: Container[];
  images?: Image[];
  /** Log lines by container id or name. */
  logs?: Record<string, LogLine[]>;
  /** Answers `net.fetch`; without it, every fetch fails. */
  fetch?: (url: string, init: FetchInit) => FetchResponse | Promise<FetchResponse>;
  /** Answers `backend.request`. */
  backend?: (request: BackendRequest) => unknown;
}

export interface MockClient extends Quayside {
  /** Every call, in order, allowed or not. */
  readonly calls: { method: Method; params: unknown; allowed: boolean }[];
  readonly notices: Notice[];
  /** Runs a tool's handler, as an agent's call would. */
  runTool(name: string, args?: Record<string, unknown>, client?: string): Promise<unknown>;
  runCommand(id: string): Promise<void>;
  setContext(context: Context): void;
  setTheme(theme: Theme): void;
}

class MockError extends Error implements QuaysideError {
  code: ErrorCode;
  constructor(code: ErrorCode, message: string) {
    super(message);
    this.name = "QuaysideError";
    this.code = code;
  }
}

/** A client that answers from what you give it, checking each call against `permissions` as Quayside does. */
export function createMockClient(options: MockOptions = {}): MockClient {
  const extension = { id: "mock", name: "Mock extension", version: "0.0.0", ...options.extension };
  const granted = options.permissions ?? [];
  const calls: MockClient["calls"] = [];
  const notices: Notice[] = [];
  const tools = new Map<string, ToolHandler>();
  const commands = new Map<string, CommandHandler>();
  const listeners = { context: new Set<(c: Context) => void>(), theme: new Set<(t: Theme) => void>() };
  let context: Context = options.context ?? { kind: "page", page: null };
  let theme: Theme = options.theme ?? { mode: "light", colors: {} };
  const containers = options.containers ?? [];

  const allowed = (method: Method, params: Record<string, unknown>) => {
    const needs = METHOD_PERMISSIONS[method];
    if (needs === null) return true;
    if (needs === "network:fetch") {
      try {
        return hostAllowed(new URL(String(params.url)).hostname, granted);
      } catch {
        return false;
      }
    }
    return granted.includes(needs);
  };
  const run = async <T>(method: Method, params: Record<string, unknown>, answer: () => T | Promise<T>): Promise<T> => {
    const ok = allowed(method, params);
    calls.push({ method, params, allowed: ok });
    if (!ok) throw new MockError("permission", `${extension.name} wasn't allowed to call ${method}: it needs ${METHOD_PERMISSIONS[method]}.`);
    return answer();
  };
  const find = (id: string) => {
    const found = containers.find((c) => c.id === id || c.name === id);
    if (!found) throw new MockError("failed", `No container named ${id}.`);
    return found;
  };
  const set = (method: Method, state: ContainerState) => (id: string) =>
    run(method, { id }, () => {
      find(id).state = state;
      return { ok: true as const };
    });

  const client: MockClient = {
    apiVersion: API_VERSION,
    extension,
    get context() {
      return context;
    },
    get theme() {
      return theme;
    },
    calls,
    notices,
    ready: () => Promise.resolve(),
    onContext: (f) => (listeners.context.add(f), () => void listeners.context.delete(f)),
    onTheme: (f) => (listeners.theme.add(f), () => void listeners.theme.delete(f)),
    containers: {
      list: (o = {}) => run("containers.list", o, () => (o.all === false ? containers.filter((c) => c.state === "running") : containers)),
      inspect: (id) => run("containers.inspect", { id }, () => ({ Id: find(id).id, Name: `/${find(id).name}` })),
      start: set("containers.start", "running"),
      stop: set("containers.stop", "exited"),
      restart: set("containers.restart", "running"),
    },
    images: {
      list: () => run("images.list", {}, () => options.images ?? []),
      inspect: (ref) => run("images.inspect", { ref }, () => ({ RepoTags: [ref] })),
    },
    logs: {
      read: (id, o = {}) => run("logs.read", { id, ...o }, () => ({ lines: (options.logs?.[id] ?? []).slice(-(o.tail ?? 100)) })),
    },
    net: {
      fetch: (url, init = {}) =>
        run("net.fetch", { url, ...init }, () => {
          if (!options.fetch) throw new MockError("failed", "The mock client has no fetch answer.");
          return options.fetch(url, init);
        }),
    },
    notify: (notice) => {
      const n: Notice = typeof notice === "string" ? { title: notice } : notice;
      return run("notify", { ...n }, () => (notices.push(n), n));
    },
    navigate: (target) => run("navigate", { ...target }, () => ({ route: `/${target.to}` })),
    openExternal: (url) => run("openExternal", { url }, () => ({ ok: true as const })),
    backend: {
      request: (request) => run("backend.request", { ...request }, () => (options.backend ? options.backend(request) : null)),
    },
    tools: {
      handle: (name, handler) => (tools.set(name, handler), () => void tools.delete(name)),
    },
    commands: {
      handle: (id, handler) => (commands.set(id, handler), () => void commands.delete(id)),
    },
    runTool: async (name, args = {}, agent = "An MCP client") => {
      const handler = tools.get(name);
      if (!handler) throw new MockError("failed", `${extension.name} has no handler for its ${name} tool.`);
      return handler(args, { client: agent });
    },
    runCommand: async (id) => {
      await commands.get(id)?.();
    },
    setContext: (c) => {
      context = c;
      listeners.context.forEach((f) => f(c));
    },
    setTheme: (t) => {
      theme = t;
      listeners.theme.forEach((f) => f(t));
    },
  };
  return client;
}
