/** Debug shells for containers without a shell of their own (src-tauri/src/engine/debug.rs). */
import { Channel } from "@tauri-apps/api/core";
import { call, type EngineKind, type TerminalEvent } from "./api";
import { t } from "./i18n";

/** Toolbox runs BusyBox beside the container; Copy In puts BusyBox inside it while the shell is open. */
export type DebugStrategy = "toolbox" | "copy";

/** The image a toolbox runs. */
export type DebugToolbox = "busybox" | "netshoot";

/** One way in, whether it works for this container, and every engine it works on. */
export type DebugWay = { strategy: DebugStrategy; engines: EngineKind[] } & ({ support: "available" } | { support: "unsupported"; reason: string });

export interface DebugOptions {
  running: boolean;
  /** The image's platform, such as linux/amd64. */
  platform: string | null;
  /** Toolbox, then Copy In. */
  ways: DebugWay[];
  /** Toolbox when it works here, since it leaves the container untouched; otherwise Copy In. */
  recommended: DebugStrategy | null;
  /** What Copy In adds to the container while the shell is open, in bytes. */
  copyBytes: number | null;
  /** Where Copy In puts BusyBox. */
  copyDir: string | null;
}

export interface DebugSession {
  strategy: DebugStrategy;
  toolbox: DebugToolbox | null;
  /** Where the container's own files are: /target in a toolbox, / with Copy In. */
  filesAt: string;
  /** Where BusyBox and its tools are with Copy In, until the shell closes. */
  toolsAt: string | null;
  /** What runs the shell, such as "BusyBox 1.37". */
  tools: string;
  prepareMs: number;
}

/** What a debug shell asks for. */
export interface DebugRequest {
  strategy: DebugStrategy;
  toolbox: DebugToolbox;
}

export const debugApi = {
  options: (engine: EngineKind, id: string) => call<DebugOptions>("container_debug_options", { engine, id }),
  /** Gets the shell ready as job `jobId` (job_cancel stops it), then opens it as terminal `sessionId`. */
  open: (engine: EngineKind, id: string, request: DebugRequest, jobId: string, sessionId: string, cols: number, rows: number, onEvent: (event: TerminalEvent) => void) => {
    const channel = new Channel<TerminalEvent>();
    channel.onmessage = onEvent;
    return call<DebugSession>("container_debug_shell", { engine, id, strategy: request.strategy, toolbox: request.toolbox, jobId, sessionId, cols, rows, onEvent: channel });
  },
};

export const STRATEGY_NAMES: Record<DebugStrategy, string> = {
  get toolbox() { return t("debugShell.strategyNames.toolbox", "Toolbox"); },
  get copy() { return t("debugShell.strategyNames.copy", "Copy In"); },
};

export const TOOLBOXES: Record<DebugToolbox, { name: string; size: string; summary: string }> = {
  busybox: {
    name: "BusyBox",
    get size() { return t("debugShell.toolboxes.busyboxSize", "about 2 MB"); },
    // i18n-ignore: tool names
    get summary() { return t("debugShell.toolboxes.busyboxSummary", "{{tools}} and about 400 more", { tools: "ls, ps, top, netstat, wget, vi" }); },
  },
  netshoot: {
    name: "netshoot",
    get size() { return t("debugShell.toolboxes.netshootSize", "about 160 MB"); },
    // i18n-ignore: tool names
    get summary() { return t("debugShell.toolboxes.netshootSummary", "{{tools}} and other network tools", { tools: "curl, dig, tcpdump, nmap, iperf3" }); },
  },
};

export interface ToolGroup {
  name: string;
  tools: string[];
}

/** BusyBox 1.37's tools that matter most when looking inside a container, all in both pinned builds. */
export const BUSYBOX_TOOLS: ToolGroup[] = [
  { get name() { return t("debugShell.toolGroups.files", "Files"); }, tools: ["ls", "find", "tree", "du", "df", "stat", "cat", "head", "tail", "less", "vi", "cp", "mv", "rm", "tar", "gzip", "sha256sum", "hexdump"] },
  { get name() { return t("debugShell.toolGroups.text", "Text"); }, tools: ["grep", "sed", "awk", "sort", "uniq", "wc", "cut", "diff", "xargs", "strings"] },
  { get name() { return t("debugShell.toolGroups.processes", "Processes"); }, tools: ["ps", "top", "pstree", "kill", "pkill", "lsof", "fuser", "free", "uptime", "nsenter"] },
  { get name() { return t("debugShell.toolGroups.network", "Network"); }, tools: ["netstat", "ip", "ping", "nslookup", "wget", "nc", "traceroute", "telnet"] },
  { get name() { return t("debugShell.toolGroups.system", "System"); }, tools: ["env", "id", "uname", "hostname", "mount", "dmesg", "date"] },
];

/** netshoot's network tools, from its Dockerfile. */
export const NETSHOOT_TOOLS: ToolGroup[] = [
  { name: "HTTP", tools: ["curl", "http", "grpcurl", "websocat"] },
  { get name() { return t("debugShell.toolGroups.names", "Names"); }, tools: ["dig", "drill", "nslookup"] },
  { get name() { return t("debugShell.toolGroups.capture", "Capture"); }, tools: ["tcpdump", "tshark", "termshark", "ngrep"] },
  { get name() { return t("debugShell.toolGroups.paths", "Paths"); }, tools: ["mtr", "traceroute", "iperf3", "iftop", "nmap"] },
  { get name() { return t("debugShell.toolGroups.sockets", "Sockets"); }, tools: ["ss", "ip", "socat", "iptables", "nft"] },
  { get name() { return t("debugShell.toolGroups.more", "More"); }, tools: ["strace", "ltrace", "openssl", "jq", "vim"] },
];

/** The tools a session offers, for the Tools popover. */
export function toolsOf(session: Pick<DebugSession, "toolbox">): ToolGroup[] {
  return session.toolbox === "netshoot" ? NETSHOOT_TOOLS : BUSYBOX_TOOLS;
}

/** Exit codes from `exec` that mean the image has no usable shell rather than the user leaving. */
export const NO_SHELL = new Set([126, 127]);

/** "Docker Engine and Podman", "every Linux engine": BusyBox and the toolboxes are Linux programs, so Windows containers have neither way. */
export function enginesText(engines: EngineKind[], names: Record<EngineKind, string>, all: number): string {
  if (engines.length >= all) return t("debugShell.enginesText.every", "every Linux engine");
  const listed = engines.map((e) => names[e]);
  if (listed.length > 1) return t("debugShell.enginesText.list", "{{engines}} and {{last}}", { engines: listed.slice(0, -1).join(", "), last: listed[listed.length - 1] });
  return listed[0] ?? t("debugShell.enginesText.none", "no engine");
}

/** The way to select first: the one Quayside recommends, else the first that works. */
export function initialWay(options: DebugOptions | undefined, previous: DebugStrategy | null): DebugStrategy | null {
  if (!options) return previous;
  const works = (s: DebugStrategy) => options.ways.some((w) => w.strategy === s && w.support === "available");
  if (previous && works(previous)) return previous;
  return options.recommended ?? options.ways.find((w) => w.support === "available")?.strategy ?? null;
}
