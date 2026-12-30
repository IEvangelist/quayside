/**
 * The MCP gateway (Labs flag `mcp-gateway`, docs: mcp-gateway): MCP servers from the MCP Registry,
 * each run in a sandbox of its own or reached remotely, offered to agents through
 * `quayside mcp --gateway` as `<server>.<tool>`, each tool Off, Ask First or Allow. From
 * src-tauri/src/gateway. Nothing polls: the backend says when something changed.
 */
import { listen } from "@tauri-apps/api/event";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { CircleAlert, CircleCheck, CircleDashed, CirclePause, KeyRound, LoaderCircle, LogIn, Power } from "lucide-react";
import { useEffect } from "react";
import type { LampSpec } from "../components/status";
import { call, engineNames, type EngineKind, type IsolationKind, type SandboxShare } from "./api";
import { useFeature } from "./features";
import { formatBytes } from "./format";
import { t } from "./i18n";
import { runtimeLabel } from "./isolation";
import { bindListener } from "./listen";

export type ToolLevel = "off" | "ask" | "allow";

export type ServerSource =
  | { kind: "npm"; package: string; version: string; registry?: string }
  | { kind: "pypi"; package: string; version: string }
  | { kind: "oci"; image: string }
  | { kind: "remote"; url: string }
  | { kind: "other"; what: string };

export type SettingTarget =
  | { kind: "env"; name: string; template?: string }
  | { kind: "header"; name: string; template?: string }
  | { kind: "var"; of: string; name: string }
  | { kind: "arg"; flag?: string; repeated: boolean; template?: string }
  | { kind: "url"; name: string };

export interface Setting {
  /** `env:NAME`, `header:Name`, `var:<of>:<name>`, `arg:<n>` or `url:<name>`. */
  key: string;
  label: string;
  description?: string;
  required: boolean;
  secret: boolean;
  folder: boolean;
  fixed: boolean;
  default?: string;
  choices?: string[];
  target: SettingTarget;
}

export interface SettingView extends Setting {
  value: string | null;
  /** A secret setting has a value in the credential store. */
  saved: boolean;
}

export type ServerState = "running" | "starting" | "stopped" | "needsSecret" | "signIn" | "failed" | "off";

export interface LastError {
  atMs: number;
  tool?: string;
  message: string;
}

export interface SandboxBrief {
  id: string;
  name: string;
  engine: EngineKind;
  isolation: IsolationKind;
  runtime: string | null;
  /** Why it runs on the engine's own kernel, when it does. */
  plain: string | null;
  hosts: string[];
  folders: SandboxShare[];
  reach: string[];
}

export interface GatewayServer {
  id: string;
  /** Its toolset name: agents call `<name>.<tool>`. */
  name: string;
  registry: string;
  title: string;
  description: string;
  publisher: string;
  version: string;
  repository: string | null;
  source: ServerSource;
  sourceLabel: string;
  remote: boolean;
  enabled: boolean;
  state: ServerState;
  detail: string | null;
  missing: string[];
  tools: number;
  toolsOn: number;
  toolsKnown: boolean;
  calls: number;
  lastError: LastError | null;
  lastUsedMs: number | null;
  startedMs: number | null;
  lastStartMs: number | null;
  idleMinutes: number;
  engine: EngineKind | null;
  sandbox: SandboxBrief | null;
  signedIn: boolean;
  settings: SettingView[];
  ignored: string[];
  /** Bytes of tool definitions an agent gets when it loads this server's toolset. */
  catalogBytes: number;
}

export interface GatewayTool {
  name: string;
  /** As agents see it: `<server>.<tool>`. */
  fullName: string;
  title: string | null;
  description: string;
  level: ToolLevel;
  /** The server's own hints: they never change whether Quayside asks. */
  readOnly: boolean;
  destructive: boolean;
  calls: number;
  errors: number;
  lastMs: number | null;
  averageMs: number | null;
  schemaBytes: number;
}

export interface ServerDetail extends GatewayServer {
  toolsList: GatewayTool[];
  skipped: { name: string; reason: string }[];
  fetchedMs: number | null;
}

export interface GatewayView {
  on: boolean;
  servers: GatewayServer[];
  /** The command agents run to reach Quayside, without `mcp --gateway`. */
  command: string | null;
}

export interface Way {
  /** Its index among the entry's packages then remotes. */
  index: number;
  source: ServerSource;
  settings: Setting[];
  hosts: string[];
  ignored: string[];
  unsupported: string | null;
}

export interface CatalogEntry {
  name: string;
  title?: string;
  description: string;
  version: string;
  publisher: string;
  repository?: string;
  website?: string;
  status?: string;
  updated?: string;
  recommended: boolean;
  ways: Way[];
  /** The toolset it's already added as. */
  added: string | null;
}

export interface CatalogView {
  servers: CatalogEntry[];
  next: string | null;
  recommended: boolean;
}

export interface Isolating {
  engine: EngineKind;
  isolation: IsolationKind;
  runtime: string | null;
  plain: string | null;
  unsupported: string | null;
  /** Why a server's secrets can't reach its sandbox on this engine, when they can't. */
  secrets?: string | null;
}

export interface Preview extends CatalogEntry {
  isolating: Isolating | null;
  /** The toolset name it would get; `name` is the registry's. */
  toolset: string;
}

export interface NewServer {
  registry: string;
  way: number;
  name: string;
  values?: Record<string, string>;
  secrets?: Record<string, string>;
  hosts?: string[];
}

export interface ServerChange {
  name?: string;
  enabled?: boolean;
  idleMinutes?: number;
  values?: Record<string, string>;
  secrets?: Record<string, string>;
  /** The hosts its sandbox may reach, in place of the ones it has; none means no network. */
  hosts?: string[];
}

export type FlightEvent =
  | { kind: "note"; atMs: number; by: string; text: string }
  | { kind: "tool"; atMs: number; by: string; tool: string; ok: boolean; consent?: string | null }
  | { kind: string; atMs: number; [key: string]: unknown };

export interface FlightView {
  events: FlightEvent[];
  summary: unknown;
}

export const gatewayApi = {
  status: () => call<GatewayView>("gateway_status"),
  server: (id: string) => call<ServerDetail>("gateway_server", { id }),
  catalog: (query: string, cursor: string | null = null) => call<CatalogView>("gateway_catalog", { query, cursor }),
  preview: (registry: string) => call<Preview>("gateway_preview", { registry }),
  add: (server: NewServer) => call<GatewayServer>("gateway_add", { server }),
  update: (id: string, change: ServerChange) => call<GatewayServer>("gateway_update", { id, change }),
  /** One tool's level, or every tool's with `tool` empty. */
  setTool: (id: string, tool: string, level: ToolLevel) => call<ServerDetail>("gateway_set_tool", { id, tool, level }),
  start: (id: string) => call<ServerDetail>("gateway_start", { id }),
  stop: (id: string) => call<ServerDetail>("gateway_stop", { id }),
  remove: (id: string) => call<void>("gateway_remove", { id }),
  signIn: (id: string) => call<ServerDetail>("gateway_sign_in", { id }),
  signOut: (id: string) => call<ServerDetail>("gateway_sign_out", { id }),
  flight: (id: string) => call<FlightView>("gateway_flight", { id }),
};

export const GATEWAY_KEY = ["mcp-gateway"] as const;
export const serverKey = (id: string) => ["mcp-gateway", "server", id] as const;
export const flightKey = (id: string) => ["mcp-gateway", "flight", id] as const;
/** The backend's event when servers, their state, tools or counts change. */
export const GATEWAY_EVENT = "gateway://changed";

/** Keeps the gateway's queries current: the backend says when anything changed, so nothing polls. */
export function useGatewayEvents() {
  const client = useQueryClient();
  useEffect(() => bindListener(listen(GATEWAY_EVENT, () => void client.invalidateQueries({ queryKey: GATEWAY_KEY })), GATEWAY_EVENT), [client]);
}

/** Every server, while the flag is on. */
export function useGateway() {
  const on = useFeature("mcp-gateway");
  useGatewayEvents();
  return useQuery({ queryKey: GATEWAY_KEY, queryFn: gatewayApi.status, enabled: on, staleTime: 5_000 });
}

/** One server with its tools. */
export function useGatewayServer(id: string) {
  const on = useFeature("mcp-gateway");
  useGatewayEvents();
  return useQuery({ queryKey: serverKey(id), queryFn: () => gatewayApi.server(id), enabled: on && !!id, staleTime: 5_000, retry: false });
}

export const TOOL_LEVELS: { id: ToolLevel; label: string }[] = [
  { id: "off", get label() { return t("gateway.level.off", "Off"); } },
  { id: "ask", get label() { return t("gateway.level.ask", "Ask First"); } },
  { id: "allow", get label() { return t("gateway.level.allow", "Allow"); } },
];

/** A server's lamp, by the Lamp Rule: a word beside every color. */
export function serverLamp(s: Pick<GatewayServer, "state" | "remote">): LampSpec {
  switch (s.state) {
    case "running":
      return { tone: "ok", label: t("gateway.lamp.running", "Running"), icon: CircleCheck, filled: true };
    case "starting":
      return { tone: "info", label: t("gateway.lamp.starting", "Starting"), icon: LoaderCircle, spin: true };
    case "needsSecret":
      return { tone: "warn", label: t("gateway.lamp.needsSecret", "Needs a Secret"), icon: KeyRound };
    case "signIn":
      return { tone: "warn", label: t("gateway.lamp.signIn", "Needs Sign In"), icon: LogIn };
    case "failed":
      return { tone: "danger", label: t("gateway.lamp.failed", "Didn't Start"), icon: CircleAlert };
    case "off":
      return { tone: "idle", label: t("gateway.lamp.off", "Off"), icon: Power };
    default:
      return { tone: "idle", label: s.remote ? t("gateway.lamp.notConnected", "Not Connected") : t("gateway.lamp.stopped", "Stopped"), icon: s.remote ? CircleDashed : CirclePause };
  }
}

/** "12 of 41 tools on", or what's known before its first start. */
export function toolsLine(s: Pick<GatewayServer, "tools" | "toolsOn" | "toolsKnown">): string {
  if (!s.toolsKnown) return t("gateway.line.toolsUnknown", "Tools known after its first start");
  if (s.tools === 0) return t("gateway.line.noTools", "No tools");
  return s.toolsOn === s.tools
    ? t("gateway.line.toolsAll", { one: "{{count}} tool, all offered", other: "{{count}} tools, all offered" }, { count: s.tools })
    : t("gateway.line.toolsSome", { one: "{{offered}} of {{count}} tool offered", other: "{{offered}} of {{count}} tools offered" }, { count: s.tools, offered: s.toolsOn });
}

/** What loading its toolset costs an agent: "9.8 kB of tools". */
export function catalogSize(s: Pick<GatewayServer, "catalogBytes" | "toolsKnown">): string | null {
  return s.toolsKnown && s.catalogBytes > 0 ? t("gateway.line.catalogSize", "{{size}} of tools", { size: formatBytes(s.catalogBytes) }) : null;
}

/** The line under a server's name: its facts, joined. */
export function serverFacts(s: GatewayServer): string {
  const calls = s.calls ? t("gateway.line.calls", { one: "{{count}} call", other: "{{count}} calls" }, { count: s.calls }) : null;
  return [toolsLine(s), catalogSize(s), calls].filter(Boolean).join(" · ");
}

/** How a way runs, in a word or two, for the catalog's chips. */
export function sourceKind(source: ServerSource): string {
  switch (source.kind) {
    case "npm":
      return "npm";
    case "pypi":
      return "PyPI";
    case "oci":
      return t("gateway.kind.image", "Image");
    case "remote":
      return t("gateway.kind.remote", "Remote");
    default:
      return t("gateway.kind.otherType", "Other");
  }
}

/** The ways Quayside can run an entry, and the ones it can't. */
export function supportedWays(entry: Pick<CatalogEntry, "ways">): Way[] {
  return entry.ways.filter((w) => !w.unsupported);
}

/** The way an entry starts on: its first that runs on this computer, else its first remote. */
export function defaultWay(entry: Pick<CatalogEntry, "ways">): Way | null {
  const ways = supportedWays(entry);
  return ways.find((w) => w.source.kind !== "remote") ?? ways[0] ?? null;
}

/** Settings you give a value: not fixed, and not a template filled from its variables (`Setting::asked`). */
export function askedSettings(settings: Setting[]): Setting[] {
  return settings.filter((s) => !s.fixed && !((s.target.kind === "env" || s.target.kind === "header" || s.target.kind === "arg") && s.target.template));
}

/** The name rule `plan::name_ok` checks, said before sending: lowercase letters, digits and hyphens. */
export function nameProblem(name: string, taken: string[] = []): string | null {
  const n = name.trim();
  if (!n) return t("gateway.name.empty", "Give it a name agents will see before each tool.");
  if (!/^[a-z][a-z0-9-]{0,31}$/.test(n) || n.endsWith("-")) return t("gateway.name.invalid", "Up to 32 lowercase letters, digits and hyphens, starting with a letter.");
  if (taken.includes(n)) return t("gateway.name.taken", "There's already a server named {{name}}.", { name: n });
  return null;
}

/** Required settings still without a value in the form, by label. */
export function missingValues(settings: Setting[], values: Record<string, string>, secrets: Record<string, string>, saved: (key: string) => boolean = () => false): string[] {
  return askedSettings(settings)
    .filter((s) => s.required)
    .filter((s) => (s.secret ? !(secrets[s.key]?.trim() || saved(s.key)) : !(values[s.key]?.trim() || s.default)))
    .map((s) => s.label);
}

export type AddLineKind = "kernel" | "network" | "starts" | "remote" | "leaves" | "secrets" | "asks";

/**
 * What adding a server does, a sentence a line with what each is about, for the review before Add.
 * `name` is the toolset name, empty while its field is.
 */
export function addSentences(preview: Pick<Preview, "isolating">, way: Way, name: string, hosts: string[]): { kind: AddLineKind; text: string }[] {
  const out: { kind: AddLineKind; text: string }[] = [];
  if (way.source.kind === "remote") {
    const url = way.source.url;
    out.push({
      kind: "remote",
      text: name
        ? t("gateway.review.remote.named", "Quayside connects to {{url}} when an agent first calls one of {{name}}'s tools, and sends it only the headers you set here or your sign-in.", { url, name })
        : t("gateway.review.remote.unnamed", "Quayside connects to {{url}} when an agent first calls one of it's tools, and sends it only the headers you set here or your sign-in.", { url }),
    });
    out.push({ kind: "leaves", text: t("gateway.review.leaves", "Its tools run there, not on this computer, so what an agent sends them leaves this computer.") });
  } else {
    const iso = preview.isolating;
    const kernel = !iso
      ? t("gateway.review.kernel.anyEngine", "Quayside makes a sandbox for it on the engine you use.")
      : iso.plain
        ? t("gateway.review.kernel.shared", "Quayside makes a sandbox for it on {{engine}}, on the engine's own kernel: {{reason}}", { engine: engineNames[iso.engine], reason: iso.plain })
        : iso.isolation === "appleVm"
          ? t("gateway.review.kernel.vm", "Quayside makes a sandbox for it on {{engine}}, in a VM of its own.", { engine: engineNames[iso.engine] })
          : t("gateway.review.kernel.own", "Quayside makes a sandbox for it on {{engine}}, with its own kernel through {{runtime}}.", {
              engine: engineNames[iso.engine],
              runtime: runtimeLabel(iso.isolation, iso.runtime),
            });
    out.push({ kind: "kernel", text: kernel });
    out.push({
      kind: "network",
      text: hosts.length ? t("gateway.review.network.hosts", "It can reach {{hosts}} and nothing else.", { hosts: hosts.join(", ") }) : t("gateway.review.network.none", "It can't reach the network."),
    });
    out.push({
      kind: "starts",
      text: t("gateway.review.starts", "It starts when an agent first calls one of its tools, from {{source}}, and stops after 10 minutes without a call.", { source: sourceLabelOf(way.source) }),
    });
  }
  if (way.settings.some((s) => s.secret)) out.push({ kind: "secrets", text: t("gateway.review.secrets", "Secrets go to the credential store and reach this server only.") });
  out.push({ kind: "asks", text: t("gateway.review.asks", "Every tool starts at Ask First, so nothing runs until you allow it.") });
  return out;
}

/** `npm @scope/name 1.2.3`, as the backend labels a source, with "image" in the language shown. */
export function sourceLabelOf(source: ServerSource): string {
  switch (source.kind) {
    case "npm":
      return `npm ${source.package} ${source.version}`;
    case "pypi":
      return `PyPI ${source.package} ${source.version}`;
    case "oci":
      return t("gateway.source.image", "image {{image}}", { image: source.image });
    case "remote":
      return source.url;
    default:
      return source.what;
  }
}

/** The agent configuration's arguments: `mcp`, plus `--gateway` once the gateway is on. */
export function mcpArgs(gateway: boolean): string[] {
  return gateway ? ["mcp", "--gateway"] : ["mcp"];
}

/** "Stops after 10 minutes without a call", for the server's page. */
export function idleLine(minutes: number): string {
  return t("gateway.line.idle", { one: "Stops after {{count}} minute without a call", other: "Stops after {{count}} minutes without a call" }, { count: minutes });
}
