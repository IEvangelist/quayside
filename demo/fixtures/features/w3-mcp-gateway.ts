/**
 * An MCP gateway with approvals (docs/specs/w3-mcp-gateway.md): MCP servers from the MCP Registry,
 * each in a sandbox of its own or reached remotely, their tools Off, Ask First or Allow, and Add
 * Server's catalog and review, in the shapes src-tauri/src/gateway sends them.
 *
 * With `?flags=mcp-gateway` four servers are added: GitHub running in a gVisor sandbox on Docker
 * Engine, Playwright stopped after a call that failed, Brave Search waiting for its API key, and
 * Notion, a remote server, waiting for a sign-in. The scenarios below change one thing each.
 */
import type { EngineKind, McpPrompt, Sandbox } from "../../../src/lib/api";
import type {
  CatalogEntry,
  CatalogView,
  FlightEvent,
  FlightView,
  GatewayServer,
  GatewayTool,
  GatewayView,
  Isolating,
  LastError,
  Preview,
  SandboxBrief,
  ServerDetail,
  ServerSource,
  Setting,
  ToolLevel,
  Way,
} from "../../../src/lib/gateway";
import { demoEngine, flagOn } from "../params";
import { internals, type Handler } from "../plumbing";
import { allSandboxes, setSandboxes, type Saved } from "../sandboxes";
import { msAgo } from "../util";
import { onLinux, onMac, scenario } from "../world";
import type { DemoFlag } from "./w0-flags-policy";

const ID = "w3-mcp-gateway";

export const flags: DemoFlag[] = [
  {
    id: "mcp-gateway",
    title: "MCP gateway",
    summary: "Runs MCP servers from the MCP Registry in sandboxes and offers their tools to agents through Quayside, each tool off, asking first or allowed.",
    effects: [
      { kind: "downloads", text: "Pulls an image for each server you add, and its package the first time it starts" },
      { kind: "background", text: "Runs a server in its sandbox while agents use it, and stops it when it sits idle" },
      { kind: "sends", text: "Searches the MCP Registry when you look for a server" },
    ],
    docs: "mcp-gateway",
  },
];

export const scenarios = {
  [`${ID}-empty`]: "MCP gateway on, with no servers added yet",
  [`${ID}-registry-down`]: "Add Server can't reach the MCP Registry, and says so with Try Again",
  [`${ID}-failed`]: "GitHub didn't start: its image wasn't found, and Quayside shows what the engine said",
  [`${ID}-ask`]: "An agent asks to run github.create_issue, and the approval shows the server and the arguments it would get",
  [`${ID}-remote-engine`]: "The engine in use is on another computer, so a server that runs in a sandbox can't be added here",
  [`${ID}-plain`]: "WSL Containers in use: a new server's sandbox would share the engine's kernel, and the review says why",
};
const is = (name: string) => scenario === `${ID}-${name}`;
const on = flagOn("mcp-gateway");
const COMMAND = onMac ? "/Applications/Quayside.app/Contents/MacOS/quayside" : onLinux ? "/usr/bin/quayside" : "C:\\Program Files\\Quayside\\quayside.exe";

function changed() {
  void internals().invoke("plugin:event|emit", { event: "gateway://changed", payload: null });
}

const fail = (message: string, code = "invalidInput"): never => {
  throw { code, message, detail: null };
};

// ───────────── Tools ─────────────

type ToolSeed = [name: string, title: string, description: string, hints?: { readOnly?: boolean; destructive?: boolean; level?: ToolLevel; calls?: number; errors?: number; ms?: number; schema?: number }];

function tools(server: string, seeds: ToolSeed[]): GatewayTool[] {
  return seeds.map(([name, title, description, h = {}]) => ({
    name,
    fullName: `${server}.${name}`,
    title,
    description,
    level: h.level ?? "ask",
    readOnly: h.readOnly ?? false,
    destructive: h.destructive ?? false,
    calls: h.calls ?? 0,
    errors: h.errors ?? 0,
    lastMs: h.calls ? msAgo(((name.length * 37) % 50) * 60 + 90) : null,
    averageMs: h.calls ? (h.ms ?? 180 + ((name.length * 53) % 400)) : null,
    schemaBytes: h.schema ?? 180 + ((name.length * 97) % 700),
  }));
}

const GITHUB_TOOLS: ToolSeed[] = [
  ["get_me", "Get my user profile", "Get details of the authenticated GitHub user.", { readOnly: true, level: "allow", calls: 6 }],
  ["search_repositories", "Search repositories", "Find GitHub repositories by name, description, readme, topics or other metadata.", { readOnly: true, level: "allow", calls: 9 }],
  ["get_file_contents", "Get file or directory contents", "Get the contents of a file or directory from a GitHub repository.", { readOnly: true, level: "allow", calls: 41 }],
  ["search_code", "Search code", "Fast and precise code search across all GitHub repositories using GitHub's native search engine.", { readOnly: true, level: "allow", calls: 12 }],
  ["list_commits", "List commits", "Get the list of commits of a branch in a GitHub repository.", { readOnly: true, calls: 4 }],
  ["list_issues", "List issues", "List issues in a GitHub repository, with filters for state, labels and when they changed.", { readOnly: true, level: "allow", calls: 14 }],
  ["issue_read", "Get issue details", "Get information about a specific issue in a GitHub repository: its body, comments and labels.", { readOnly: true, level: "allow", calls: 11 }],
  ["create_issue", "Open new issue", "Create a new issue in a GitHub repository.", { calls: 3 }],
  ["add_issue_comment", "Add comment to issue", "Add a comment to a specific issue in a GitHub repository.", { calls: 5, errors: 1 }],
  ["list_pull_requests", "List pull requests", "List pull requests in a GitHub repository. Use search_pull_requests to search by author or text.", { readOnly: true, level: "allow", calls: 8 }],
  ["pull_request_read", "Get details for a single pull request", "Get information on a specific pull request: its diff, status, files, reviews and review comments.", { readOnly: true, level: "allow", calls: 10 }],
  ["create_branch", "Create branch", "Create a new branch in a GitHub repository.", { calls: 2 }],
  ["create_or_update_file", "Create or update file", "Create or update a single file in a GitHub repository.", { calls: 1 }],
  ["create_pull_request", "Open new pull request", "Create a new pull request in a GitHub repository.", { calls: 2 }],
  ["merge_pull_request", "Merge pull request", "Merge a pull request in a GitHub repository.", {}],
  ["delete_file", "Delete file", "Delete a file from a GitHub repository.", { destructive: true, level: "off" }],
];

const PLAYWRIGHT_TOOLS: ToolSeed[] = [
  ["browser_navigate", "Navigate to a URL", "Navigate to a URL.", { level: "allow", calls: 9, errors: 3, ms: 2400 }],
  ["browser_snapshot", "Page snapshot", "Capture an accessibility snapshot of the current page, better than a screenshot for acting on it.", { readOnly: true, level: "allow", calls: 7 }],
  ["browser_click", "Click", "Perform a click on a web page.", { calls: 4 }],
  ["browser_type", "Type text", "Type text into an editable element.", { calls: 2 }],
  ["browser_take_screenshot", "Take a screenshot", "Take a screenshot of the current page. You can't perform actions based on the screenshot; use browser_snapshot for actions.", { readOnly: true, level: "allow", calls: 1 }],
  ["browser_evaluate", "Evaluate JavaScript", "Evaluate a JavaScript expression on the page or an element.", { destructive: true, level: "off" }],
  ["browser_wait_for", "Wait for", "Wait for text to appear or disappear, or for a specified time to pass.", { readOnly: true }],
  ["browser_close", "Close browser", "Close the page.", { readOnly: true }],
];

// ───────────── Servers ─────────────

interface DemoServer {
  id: string;
  name: string;
  registry: string;
  title: string;
  description: string;
  publisher: string;
  version: string;
  repository: string | null;
  source: ServerSource;
  settings: Setting[];
  values: Record<string, string>;
  saved: Set<string>;
  ignored: string[];
  engine: EngineKind | null;
  sandbox: SandboxBrief | null;
  enabled: boolean;
  idleMinutes: number;
  running: boolean;
  phase: "starting" | "signIn" | { failed: string } | null;
  signedIn: boolean;
  tools: GatewayTool[] | null;
  skipped: { name: string; reason: string }[];
  fetchedMs: number | null;
  lastError: LastError | null;
  lastUsedMs: number | null;
  startedMs: number | null;
  lastStartMs: number | null;
  record: FlightEvent[];
}

const proxyLine = (hosts: string[]) =>
  `Reaches only ${hosts.join(", ")} on ports 80 and 443, through Quayside's egress gateway. Programs have to use the HTTP_PROXY and HTTPS_PROXY settings Quayside gives them; everything else is blocked.`;
const SERVES = "Its first process is an MCP server. Agents reach it only through Quayside's MCP gateway, one tool call at a time, as you allow each tool.";
const KEY_STORE = onMac ? "your Keychain" : onLinux ? "your keyring" : "Windows Credential Manager";

function brief(id: string, name: string, hosts: string[], keys: string[]): SandboxBrief {
  return {
    id,
    name: `mcp ${name}`,
    engine: "docker",
    isolation: "gvisor",
    runtime: "runsc",
    plain: null,
    hosts,
    folders: [],
    reach: [
      "Runs on its own kernel through gVisor (runsc), not on Docker Engine's.",
      proxyLine(hosts),
      "No folders from this computer.",
      ...(keys.length ? [`Gets ${keys.join(" and ")} from ${KEY_STORE} in its environment, for programs in it to use.`] : []),
      SERVES,
    ],
  };
}

const note = (minutes: number, by: string, text: string): FlightEvent => ({ kind: "note", atMs: msAgo(minutes * 60), by, text });
const call = (minutes: number, tool: string, ok: boolean, consent: string, by = "Visual Studio Code"): FlightEvent => ({ kind: "tool", atMs: msAgo(minutes * 60), by, tool, ok, consent });

const TOKEN_KEY = "var:env:GITHUB_PERSONAL_ACCESS_TOKEN:token";
const github: DemoServer = {
  id: "5c1d9e02",
  name: "github",
  registry: "io.github.github/github-mcp-server",
  title: "GitHub",
  description: "Connect AI assistants to GitHub - manage repos, issues, PRs, and workflows through natural language.",
  publisher: "github.com/github",
  version: "2.4.2",
  repository: "https://github.com/github/github-mcp-server",
  source: { kind: "oci", image: "ghcr.io/github/github-mcp-server:2.4.2" },
  settings: [
    { key: "env:GITHUB_OAUTH_CALLBACK_PORT", label: "GITHUB_OAUTH_CALLBACK_PORT", description: "Fixed OAuth callback port", required: false, secret: false, folder: false, fixed: true, default: "8085", target: { kind: "env", name: "GITHUB_OAUTH_CALLBACK_PORT" } },
    { key: "env:GITHUB_PERSONAL_ACCESS_TOKEN", label: "GITHUB_PERSONAL_ACCESS_TOKEN", description: "Optional GitHub Personal Access Token.", required: false, secret: true, folder: false, fixed: false, target: { kind: "env", name: "GITHUB_PERSONAL_ACCESS_TOKEN", template: "{token}" } },
    { key: TOKEN_KEY, label: "token for GITHUB_PERSONAL_ACCESS_TOKEN", description: "Optional GitHub Personal Access Token. Omit to log in with OAuth on first use.", required: false, secret: true, folder: false, fixed: false, target: { kind: "var", of: "env:GITHUB_PERSONAL_ACCESS_TOKEN", name: "token" } },
  ],
  values: {},
  saved: new Set([TOKEN_KEY]),
  ignored: ["-p 127.0.0.1:8085:8085: Quayside doesn't publish a server's ports. It talks to the server over its standard input and output."],
  engine: "docker",
  sandbox: brief("9e3d71c4", "github", ["api.github.com", "github.com", "uploads.github.com"], ["GITHUB_PERSONAL_ACCESS_TOKEN"]),
  enabled: true,
  idleMinutes: 10,
  running: !is("failed"),
  phase: is("failed")
    ? {
        failed:
          "Quayside couldn't start GitHub.\nUnable to find image 'ghcr.io/github/github-mcp-server:2.4.2' locally\nError response from daemon: Get \"https://ghcr.io/v2/\": dial tcp: lookup ghcr.io: no such host",
      }
    : null,
  signedIn: false,
  tools: tools("github", GITHUB_TOOLS),
  skipped: [],
  fetchedMs: msAgo(52 * 60),
  lastError: { atMs: msAgo(34 * 60), tool: "add_issue_comment", message: "422 Unprocessable Entity: the issue is locked, so only collaborators can comment." },
  lastUsedMs: msAgo(90),
  startedMs: msAgo(52 * 60),
  lastStartMs: 3_400,
  record: [
    note(52, "Visual Studio Code", "Started it in 3.4 s"),
    call(51, "github.get_me", true, "Allowed by your policy"),
    call(49, "github.search_code", true, "Allowed by your policy"),
    call(47, "github.get_file_contents", true, "Allowed by your policy"),
    call(41, "github.create_issue", false, "Denied by you"),
    call(38, "github.create_issue", true, "Allowed by you"),
    call(34, "github.add_issue_comment", false, "Allowed for this session"),
    call(3, "github.list_issues", true, "Allowed by your policy"),
    call(2, "github.issue_read", true, "Allowed by your policy"),
  ],
};

const playwright: DemoServer = {
  id: "b47e9d10",
  name: "playwright",
  registry: "io.github.microsoft/playwright-mcp",
  title: "Playwright",
  description: "Automate web browsers using accessibility trees for testing and data extraction.",
  publisher: "github.com/microsoft",
  version: "0.0.75",
  repository: "https://github.com/microsoft/playwright-mcp",
  source: { kind: "npm", package: "@playwright/mcp", version: "0.0.75" },
  settings: [],
  values: {},
  saved: new Set(),
  ignored: [],
  engine: "docker",
  sandbox: brief("4b8f02d6", "playwright", ["registry.npmjs.org"], []),
  enabled: true,
  idleMinutes: 10,
  running: false,
  phase: null,
  signedIn: false,
  tools: tools("playwright", PLAYWRIGHT_TOOLS),
  skipped: [{ name: "browser_install", reason: "Its input schema is larger than 32 KB." }],
  fetchedMs: msAgo(3 * 3600),
  lastError: {
    atMs: msAgo(2 * 3600 + 400),
    tool: "browser_navigate",
    message: "Executable doesn't exist at /root/.cache/ms-playwright/chromium-1200/chrome-linux/chrome. Run npx playwright install chromium.",
  },
  lastUsedMs: null,
  startedMs: null,
  lastStartMs: 21_800,
  record: [
    note(185, "GitHub Copilot CLI", "Started it in 21.8 s"),
    call(184, "playwright.browser_navigate", false, "Allowed by your policy", "GitHub Copilot CLI"),
    call(183, "playwright.browser_navigate", false, "Allowed by your policy", "GitHub Copilot CLI"),
    note(173, "Quayside's MCP gateway", "Stopped it after 10 minutes without a call"),
  ],
};

const BRAVE_KEY = "env:BRAVE_API_KEY";
const brave: DemoServer = {
  id: "d2c95e17",
  name: "brave-search",
  registry: "io.github.brave/brave-search-mcp-server",
  title: "Brave Search",
  description: "Search the web, local businesses, images, videos and news with Brave Search.",
  publisher: "github.com/brave",
  version: "2.0.58",
  repository: "https://github.com/brave/brave-search-mcp-server",
  source: { kind: "npm", package: "@brave/brave-search-mcp-server", version: "2.0.58" },
  settings: [{ key: BRAVE_KEY, label: "BRAVE_API_KEY", description: "Your API key for Brave Search, from brave.com/search/api.", required: true, secret: true, folder: false, fixed: false, target: { kind: "env", name: "BRAVE_API_KEY" } }],
  values: {},
  saved: new Set(),
  ignored: [],
  engine: "docker",
  sandbox: brief("2f6a0b93", "brave-search", ["registry.npmjs.org", "api.search.brave.com"], ["BRAVE_API_KEY"]),
  enabled: true,
  idleMinutes: 10,
  running: false,
  phase: null,
  signedIn: false,
  tools: null,
  skipped: [],
  fetchedMs: null,
  lastError: null,
  lastUsedMs: null,
  startedMs: null,
  lastStartMs: null,
  record: [],
};

const notion: DemoServer = {
  id: "7a0c3f58",
  name: "notion",
  registry: "com.notion/mcp",
  title: "Notion",
  description: "Official Notion MCP server: search, read and update the pages and databases you share with it.",
  publisher: "notion.com",
  version: "1.0.1",
  repository: "https://github.com/makenotion/notion-mcp-server",
  source: { kind: "remote", url: "https://mcp.notion.com/mcp" },
  settings: [],
  values: {},
  saved: new Set(),
  ignored: [],
  engine: null,
  sandbox: null,
  enabled: true,
  idleMinutes: 10,
  running: false,
  phase: "signIn",
  signedIn: false,
  tools: null,
  skipped: [],
  fetchedMs: null,
  lastError: null,
  lastUsedMs: null,
  startedMs: null,
  lastStartMs: null,
  record: [call(6, "notion.search", false, "Allowed by you", "Claude Desktop"), note(6, "Claude Desktop", "Didn't start: Sign in needed: Notion needs you to sign in.")],
};

let servers: DemoServer[] = on && !is("empty") ? [github, playwright, brave, notion] : [];

// The servers' sandboxes are on the Sandboxes page too, run by the gateway.
const SANDBOXES: Saved[] = servers.flatMap((s) =>
  s.sandbox
    ? [
        {
          id: s.sandbox.id,
          name: s.sandbox.name,
          engine: "docker" as const,
          image: s.source.kind === "oci" ? s.source.image : "docker.io/library/node:24-alpine",
          runtime: "runsc",
          isolation: "gvisor" as const,
          network: { mode: "allow" as const, hosts: s.sandbox.hosts },
          shares: [],
          createdMs: msAgo(3 * 86_400),
          status: s.running ? ("running" as const) : ("stopped" as const),
          needsReview: false,
          agent: null,
          keys: s.settings.filter((x) => x.secret && x.target.kind === "env").map((x) => (x.target as { name: string }).name),
        },
      ]
    : [],
);
if (SANDBOXES.length) setSandboxes([...allSandboxes(), ...SANDBOXES]);
const serverOfSandbox = (id: string) => servers.find((s) => s.sandbox?.id === id);

// ───────────── Views, as commands.rs builds them ─────────────

/** `Setting::asked`: not fixed, and not a template filled from its variables. */
const asked = (s: Setting) => !s.fixed && !((s.target.kind === "env" || s.target.kind === "header" || s.target.kind === "arg") && s.target.template);

function missing(s: DemoServer): string[] {
  return s.settings.filter((x) => asked(x) && x.required && (x.secret ? !s.saved.has(x.key) : !(s.values[x.key] ?? x.default))).map((x) => x.label);
}

function listedBytes(s: DemoServer): number {
  const listed = (s.tools ?? []).filter((t) => t.level !== "off");
  return listed.reduce((n, t) => n + t.fullName.length + t.description.length + (t.title?.length ?? 0) + t.schemaBytes + 96, 2);
}

function viewOf(s: DemoServer): GatewayServer {
  const need = missing(s);
  const state: GatewayServer["state"] = !s.enabled && !s.running
    ? "off"
    : s.running
      ? "running"
      : s.phase === "starting"
        ? "starting"
        : s.phase === "signIn"
          ? "signIn"
          : need.length
            ? "needsSecret"
            : s.phase && typeof s.phase === "object"
              ? "failed"
              : "stopped";
  const detail =
    state === "failed" && s.phase && typeof s.phase === "object"
      ? s.phase.failed
      : state === "needsSecret"
        ? `Needs ${need.join(", ")} before it can start.`
        : state === "signIn"
          ? "Sign in to let agents use it."
          : null;
  const known = s.tools !== null;
  return {
    id: s.id,
    name: s.name,
    registry: s.registry,
    title: s.title,
    description: s.description,
    publisher: s.publisher,
    version: s.version,
    repository: s.repository,
    source: s.source,
    sourceLabel:
      s.source.kind === "npm" ? `npm ${s.source.package} ${s.source.version}` : s.source.kind === "oci" ? `image ${s.source.image}` : s.source.kind === "remote" ? s.source.url : s.source.kind,
    remote: s.source.kind === "remote",
    enabled: s.enabled,
    state,
    detail,
    missing: need,
    tools: s.tools?.length ?? 0,
    toolsOn: s.tools?.filter((t) => t.level !== "off").length ?? 0,
    toolsKnown: known,
    calls: s.tools?.reduce((n, t) => n + t.calls, 0) ?? 0,
    lastError: s.lastError,
    lastUsedMs: s.running ? s.lastUsedMs : null,
    startedMs: s.running ? s.startedMs : null,
    lastStartMs: s.lastStartMs,
    idleMinutes: s.idleMinutes,
    engine: s.engine,
    sandbox: s.sandbox,
    signedIn: s.signedIn,
    settings: s.settings.map((x) => ({ ...x, value: x.secret ? null : (s.values[x.key] ?? null), saved: x.secret && s.saved.has(x.key) })),
    ignored: s.ignored,
    catalogBytes: known ? listedBytes(s) : 0,
  };
}

function detailOf(s: DemoServer): ServerDetail {
  return { ...viewOf(s), toolsList: s.tools ?? [], skipped: s.skipped, fetchedMs: s.fetchedMs };
}

function find(id: string): DemoServer {
  return servers.find((s) => s.id === id) ?? fail("That server was removed.");
}

function status(): GatewayView {
  return { on, servers: on ? servers.map(viewOf) : [], command: COMMAND };
}

// ───────────── The catalog ─────────────

const NPM = "registry.npmjs.org";
const PYPI = ["pypi.org", "files.pythonhosted.org"];

function npmWay(pkg: string, version: string, settings: Setting[] = [], extra: string[] = []): Way {
  return { index: 0, source: { kind: "npm", package: pkg, version }, settings, hosts: [NPM, ...extra], ignored: [], unsupported: null };
}
function pypiWay(pkg: string, version: string, settings: Setting[] = []): Way {
  return { index: 0, source: { kind: "pypi", package: pkg, version }, settings, hosts: [...PYPI], ignored: [], unsupported: null };
}
const folderSetting = (label: string, description: string): Setting => ({
  key: "arg:0",
  label,
  description,
  required: true,
  secret: false,
  folder: true,
  fixed: false,
  target: { kind: "arg", repeated: false },
});

function entry(e: Omit<CatalogEntry, "added" | "recommended"> & { recommended?: boolean }): CatalogEntry {
  const ways = e.ways.map((w, index) => ({ ...w, index }));
  return { ...e, ways, recommended: e.recommended ?? false, added: null };
}

const CATALOG: CatalogEntry[] = [
  entry({
    name: "io.github.github/github-mcp-server",
    title: "GitHub",
    description: github.description,
    version: "2.4.2",
    publisher: "github.com/github",
    repository: "https://github.com/github/github-mcp-server",
    recommended: true,
    ways: [
      { index: 0, source: github.source, settings: github.settings, hosts: ["api.github.com", "github.com", "uploads.github.com"], ignored: github.ignored, unsupported: null },
      {
        index: 1,
        source: { kind: "remote", url: "https://api.githubcopilot.com/mcp/" },
        settings: [{ key: "header:Authorization", label: "Authorization", description: "Authorization header with authentication token (PAT or App token)", required: false, secret: true, folder: false, fixed: false, target: { kind: "header", name: "Authorization" } }],
        hosts: [],
        ignored: [],
        unsupported: null,
      },
    ],
  }),
  entry({
    name: "io.github.microsoft/playwright-mcp",
    title: "Playwright",
    description: playwright.description,
    version: "0.0.75",
    publisher: "github.com/microsoft",
    repository: "https://github.com/microsoft/playwright-mcp",
    recommended: true,
    ways: [npmWay("@playwright/mcp", "0.0.75")],
  }),
  entry({
    name: "io.github.modelcontextprotocol/server-filesystem",
    title: "Filesystem",
    description: "Secure file operations with configurable access controls.",
    version: "2026.8.31",
    publisher: "github.com/modelcontextprotocol",
    repository: "https://github.com/modelcontextprotocol/servers",
    recommended: true,
    ways: [npmWay("@modelcontextprotocol/server-filesystem", "2026.8.31", [folderSetting("Allowed directory", "A folder the server may read and change.")])],
  }),
  entry({
    name: "io.github.modelcontextprotocol/server-fetch",
    title: "Fetch",
    description: "Fetches a URL from the internet and extracts its contents as markdown.",
    version: "2026.8.31",
    publisher: "github.com/modelcontextprotocol",
    repository: "https://github.com/modelcontextprotocol/servers",
    recommended: true,
    ways: [pypiWay("mcp-server-fetch", "2026.8.31")],
  }),
  entry({
    name: "io.github.modelcontextprotocol/server-git",
    title: "Git",
    description: "Read, search and change git repositories.",
    version: "2026.8.31",
    publisher: "github.com/modelcontextprotocol",
    repository: "https://github.com/modelcontextprotocol/servers",
    recommended: true,
    ways: [pypiWay("mcp-server-git", "2026.8.31", [{ ...folderSetting("Repository", "The git repository the server works in."), key: "arg:0" }])],
  }),
  entry({
    name: "io.github.modelcontextprotocol/server-memory",
    title: "Memory",
    description: "Knowledge graph-based persistent memory system.",
    version: "2026.8.31",
    publisher: "github.com/modelcontextprotocol",
    repository: "https://github.com/modelcontextprotocol/servers",
    recommended: true,
    ways: [npmWay("@modelcontextprotocol/server-memory", "2026.8.31")],
  }),
  entry({
    name: "io.github.modelcontextprotocol/server-time",
    title: "Time",
    description: "Time and timezone conversion.",
    version: "2026.8.31",
    publisher: "github.com/modelcontextprotocol",
    repository: "https://github.com/modelcontextprotocol/servers",
    recommended: true,
    ways: [pypiWay("mcp-server-time", "2026.8.31")],
  }),
  entry({
    name: "io.github.modelcontextprotocol/server-everything",
    title: "Everything",
    description: "Reference server that exercises every MCP feature: tools, resources, prompts, sampling and more",
    version: "2.5.1",
    publisher: "github.com/modelcontextprotocol",
    repository: "https://github.com/modelcontextprotocol/servers",
    ways: [npmWay("@modelcontextprotocol/server-everything", "2.5.1")],
  }),
  entry({
    name: "io.github.brave/brave-search-mcp-server",
    title: "Brave Search",
    description: brave.description,
    version: "2.0.58",
    publisher: "github.com/brave",
    repository: "https://github.com/brave/brave-search-mcp-server",
    ways: [npmWay("@brave/brave-search-mcp-server", "2.0.58", brave.settings, ["api.search.brave.com"])],
  }),
  entry({
    name: "com.notion/mcp",
    title: "Notion",
    description: notion.description,
    version: "1.0.1",
    publisher: "notion.com",
    repository: "https://github.com/makenotion/notion-mcp-server",
    ways: [{ index: 0, source: { kind: "remote", url: "https://mcp.notion.com/mcp" }, settings: [], hosts: [], ignored: [], unsupported: null }],
  }),
  entry({
    name: "io.github.contoso/postgres-mcp",
    title: "Postgres",
    description: "Read-only access to a PostgreSQL database: list schemas, describe tables and run SELECT queries.",
    version: "1.4.0",
    publisher: "github.com/contoso",
    ways: [
      npmWay("@contoso/postgres-mcp", "1.4.0", [
        { key: "env:DATABASE_URL", label: "DATABASE_URL", description: "A postgres:// connection string.", required: true, secret: true, folder: false, fixed: false, target: { kind: "env", name: "DATABASE_URL" } },
      ]),
    ],
  }),
  entry({
    name: "io.github.contoso/dotnet-tools",
    title: ".NET tools",
    description: "Builds, tests and inspects .NET projects.",
    version: "0.3.2",
    publisher: "github.com/contoso",
    ways: [
      {
        index: 0,
        source: { kind: "other", what: "nuget Contoso.Mcp.DotnetTools" },
        settings: [],
        hosts: [],
        ignored: [],
        unsupported: "This is a NuGet package, which needs .NET's dnx; Quayside runs npm, PyPI and image packages so far.",
      },
    ],
  }),
];

const added = (e: CatalogEntry): CatalogEntry => ({ ...e, added: servers.find((s) => s.registry === e.name)?.name ?? null });
const PAGE = 6;

function catalog(query: string, cursor: string | null): CatalogView {
  if (is("registry-down")) fail("Quayside couldn't reach the MCP Registry: error sending request for url (https://registry.modelcontextprotocol.io/v0/servers?version=latest&limit=30): operation timed out", "io");
  const q = query.trim().toLowerCase();
  if (!q && !cursor) return { servers: CATALOG.filter((e) => e.recommended).map(added), next: null, recommended: true };
  const found = CATALOG.filter((e) => `${e.name} ${e.title ?? ""} ${e.description}`.toLowerCase().includes(q));
  const start = Number(cursor ?? 0);
  const next = start + PAGE < found.length ? String(start + PAGE) : null;
  return { servers: found.slice(start, start + PAGE).map(added), next, recommended: false };
}

/** The engine a new server's sandbox would go on, and how it would be isolated there. */
function isolating(): Isolating {
  const engine: EngineKind = is("plain") ? "wslc" : (demoEngine ?? (onMac ? "apple" : onLinux ? "docker" : "wslc"));
  if (is("remote-engine")) {
    return { engine, isolation: "plain", runtime: null, plain: null, unsupported: "Quayside runs MCP servers on an engine on this computer, which shares its folders and secrets with them." };
  }
  if (engine === "windows") {
    return {
      engine,
      isolation: "plain",
      runtime: null,
      plain: null,
      unsupported: "MCP servers run in Linux sandboxes, and Windows containers run Windows images only. Switch to a Linux engine to add one.",
    };
  }
  if (engine === "apple")
    return {
      engine,
      isolation: "appleVm",
      runtime: null,
      plain: null,
      unsupported: null,
      secrets: "Apple's containers take environment values only as arguments, where other programs can read them, so Quayside doesn't give a server its secrets there.",
    };
  if (engine === "wslc")
    return {
      engine,
      isolation: "plain",
      runtime: null,
      plain: "WSL Containers runs every container on the WSL VM's one kernel and has no runtime that gives a container its own. Use Docker Engine or Podman with gVisor or Kata Containers installed, or Apple containers on a Mac.",
      unsupported: null,
    };
  return { engine, isolation: "gvisor", runtime: "runsc", plain: null, unsupported: null };
}

/** The toolset name `plan::short_name` gives a registry name. */
function shortName(registry: string): string {
  const last = registry.split("/").pop() ?? registry;
  const base = last.replace(/^(server|mcp)-/, "").replace(/-(mcp-server|mcp|server)$/, "") || "server";
  const taken = new Set(servers.map((s) => s.name));
  let name = base;
  for (let n = 2; taken.has(name); n++) name = `${base}-${n}`;
  return name;
}

function preview(registry: string): Preview {
  const e = CATALOG.find((c) => c.name === registry) ?? fail(`The MCP Registry has no server named ${registry}.`);
  return { ...added(e), isolating: isolating(), toolset: shortName(e.name) };
}

const NEW_ID = ["c3e81b27", "e94d0a6f", "1b5f7c88", "8d26e4a1"];

// ───────────── Commands ─────────────

export const handlers: Record<string, Handler> = {
  gateway_status: () => status(),
  gateway_server: (a) => detailOf(find(String(a.id))),
  gateway_catalog: (a) => new Promise((resolve, reject) => window.setTimeout(() => {
    try {
      resolve(catalog(String(a.query ?? ""), (a.cursor as string | null) ?? null));
    } catch (e) {
      reject(e);
    }
  }, 240)),
  gateway_preview: (a) => preview(String(a.registry)),
  gateway_add: (a) => {
    const n = a.server as { registry: string; way: number; name: string; values?: Record<string, string>; secrets?: Record<string, string>; hosts?: string[] };
    const e = CATALOG.find((c) => c.name === n.registry) ?? fail(`The MCP Registry has no server named ${n.registry}.`);
    const way = e.ways[n.way] ?? fail("Choose one of the ways this server runs.");
    if (way.unsupported) fail(way.unsupported, "unsupported");
    if (!/^[a-z][a-z0-9-]{0,31}$/.test(n.name)) fail("Name it with up to 32 lowercase letters, digits and hyphens, starting with a letter, and not one of Quayside's own toolsets.");
    if (servers.some((s) => s.name === n.name)) fail(`There's already a server named ${n.name}.`);
    const remote = way.source.kind === "remote";
    const iso = isolating();
    if (!remote && iso.unsupported) fail(iso.unsupported, "unsupported");
    if (!remote && iso.secrets && way.settings.some((x) => x.secret && x.target.kind === "env")) fail(iso.secrets, "unsupported");
    const id = NEW_ID[servers.length % NEW_ID.length];
    const hosts = n.hosts?.length ? n.hosts : way.hosts;
    const sandboxId = `${id.slice(4)}${id.slice(0, 4)}`;
    const s: DemoServer = {
      id,
      name: n.name,
      registry: e.name,
      title: e.title ?? e.name,
      description: e.description,
      publisher: e.publisher,
      version: e.version,
      repository: e.repository ?? null,
      source: way.source,
      settings: way.settings,
      values: n.values ?? {},
      saved: new Set(Object.keys(n.secrets ?? {})),
      ignored: way.ignored,
      engine: remote ? null : iso.engine,
      sandbox: remote
        ? null
        : {
            ...brief(sandboxId, n.name, hosts, way.settings.filter((x) => x.secret && x.target.kind === "env").map((x) => (x.target as { name: string }).name)),
            engine: iso.engine,
            isolation: iso.isolation,
            runtime: iso.runtime,
            plain: iso.plain,
          },
      enabled: true,
      idleMinutes: 10,
      running: false,
      phase: null,
      signedIn: false,
      tools: null,
      skipped: [],
      fetchedMs: null,
      lastError: null,
      lastUsedMs: null,
      startedMs: null,
      lastStartMs: null,
      record: [],
    };
    servers = [...servers, s];
    changed();
    return viewOf(s);
  },
  gateway_update: (a) => {
    const s = find(String(a.id));
    const c = (a.change ?? {}) as { name?: string; enabled?: boolean; idleMinutes?: number; values?: Record<string, string>; secrets?: Record<string, string>; hosts?: string[] };
    if (c.name !== undefined && c.name !== s.name) {
      if (!/^[a-z][a-z0-9-]{0,31}$/.test(c.name) || servers.some((x) => x.name === c.name)) fail("Name it with up to 32 lowercase letters, digits and hyphens, starting with a letter, and not a name another server or one of Quayside's toolsets has.");
      s.name = c.name;
      if (s.tools) s.tools = s.tools.map((t) => ({ ...t, fullName: `${c.name}.${t.name}` }));
    }
    if (c.enabled !== undefined) {
      s.enabled = c.enabled;
      if (!c.enabled) s.running = false;
    }
    if (c.idleMinutes !== undefined) {
      if (!(c.idleMinutes >= 1 && c.idleMinutes <= 1440)) fail("Stop it after 1 to 1,440 minutes without a call.");
      s.idleMinutes = c.idleMinutes;
    }
    for (const [k, v] of Object.entries(c.values ?? {})) {
      if (v.trim()) s.values[k] = v.trim();
      else delete s.values[k];
    }
    for (const [k, v] of Object.entries(c.secrets ?? {})) {
      if (v.trim()) s.saved.add(k);
      else s.saved.delete(k);
    }
    if (c.hosts) {
      if (!s.sandbox) fail(`${s.title} runs elsewhere, so it has no sandbox to limit.`);
      const hosts = c.hosts;
      s.sandbox = { ...s.sandbox!, hosts, reach: s.sandbox!.reach.map((line) => (line.startsWith("Reaches only") || line.startsWith("No network") ? (hosts.length ? proxyLine(hosts) : "No network: it can't reach the internet, this computer or other containers.") : line)) };
    }
    if (c.values || c.secrets || c.hosts) {
      s.running = false;
      if (s.phase && typeof s.phase === "object") s.phase = null;
    }
    changed();
    return viewOf(s);
  },
  gateway_set_tool: (a) => {
    const s = find(String(a.id));
    const tool = String(a.tool ?? "");
    const level = a.level as ToolLevel;
    if (!s.tools) fail("Quayside doesn't know this server's tools yet. Start it first.");
    if (tool && !s.tools!.some((t) => t.name === tool)) fail(`This server has no tool named ${tool}.`);
    s.tools = s.tools!.map((t) => (!tool || t.name === tool ? { ...t, level } : t));
    changed();
    return detailOf(s);
  },
  gateway_start: (a) => {
    const s = find(String(a.id));
    if (!s.enabled) fail(`${s.title} is off. Turn it on first.`);
    const need = missing(s);
    if (need.length) fail(`${s.title} needs ${need.join(", ")} before it can start. The user can set it in MCP servers on Quayside's AI page.`);
    if (s.source.kind === "remote" && !s.signedIn) fail(`Sign in needed: ${s.title} needs you to sign in. Open MCP servers on Quayside's AI page and choose Sign In, then try again.`, "unsupported");
    s.phase = "starting";
    changed();
    return new Promise((resolve) =>
      window.setTimeout(() => {
        s.phase = null;
        s.running = true;
        s.startedMs = Date.now();
        s.lastUsedMs = Date.now();
        s.lastStartMs = 1_800;
        if (!s.tools) {
          s.tools = tools(s.name, [
            ["list_tables", "List tables", "List the tables in a schema.", { readOnly: true }],
            ["describe_table", "Describe table", "Show a table's columns, types and keys.", { readOnly: true }],
            ["query", "Run a query", "Run a read-only SQL query and return its rows."],
          ]);
          s.fetchedMs = Date.now();
        }
        s.record = [...s.record, note(0, "You", "Started it in 1.8 s")];
        changed();
        resolve(detailOf(s));
      }, 900),
    );
  },
  gateway_stop: (a) => {
    const s = find(String(a.id));
    if (s.running) s.record = [...s.record, note(0, "You", "Stopped it")];
    s.running = false;
    s.phase = null;
    changed();
    return detailOf(s);
  },
  gateway_remove: (a) => {
    const s = find(String(a.id));
    servers = servers.filter((x) => x.id !== s.id);
    if (s.sandbox) setSandboxes(allSandboxes().filter((x) => x.id !== s.sandbox!.id));
    changed();
    return null;
  },
  gateway_sign_in: (a) => {
    const s = find(String(a.id));
    if (s.source.kind !== "remote") fail(`${s.title} runs on this computer; it takes its secrets in its settings.`);
    return new Promise((resolve) =>
      window.setTimeout(() => {
        s.signedIn = true;
        s.phase = null;
        s.running = true;
        s.startedMs = Date.now();
        s.lastUsedMs = Date.now();
        s.lastStartMs = 640;
        s.tools = tools(s.name, [
          ["search", "Search", "Search the pages and databases you shared with Notion's integration.", { readOnly: true }],
          ["fetch", "Fetch", "Read a page or database by its URL or ID.", { readOnly: true }],
          ["create-pages", "Create pages", "Create pages in a database or under a page."],
          ["update-page", "Update page", "Change a page's properties or content."],
        ]);
        s.fetchedMs = Date.now();
        s.record = [...s.record, note(0, "You", "Signed in and started it in 0.6 s")];
        changed();
        resolve(detailOf(s));
      }, 700),
    );
  },
  gateway_sign_out: (a) => {
    const s = find(String(a.id));
    s.signedIn = false;
    s.running = false;
    s.phase = "signIn";
    changed();
    return detailOf(s);
  },
  gateway_flight: (a): FlightView => {
    const s = find(String(a.id));
    const events = s.record;
    const tool = events.filter((e) => e.kind === "tool");
    return { events, summary: { commands: 0, failedCommands: 0, toolCalls: tool.length, requests: 0, denied: 0, bytes: 0, hosts: [], filesChanged: 0, peakCpuPct: null, peakMemoryBytes: null, firstMs: events[0]?.atMs ?? null, lastMs: events.at(-1)?.atMs ?? null } };
  },
};

/** An approval for a gateway tool, for `?scenario=w3-mcp-gateway-ask` and its screenshot. */
const ASK: McpPrompt = {
  id: 41,
  client: "Visual Studio Code",
  tool: "github.create_issue",
  title: "Run create_issue on GitHub?",
  detail: "GitHub (github.com/github) gets the arguments below and does what its tool does. It runs in its sandbox on Docker Engine.",
  destructive: false,
  engine: "docker",
  expiresMs: Date.now() + 60 * 60_000,
  server: {
    name: "github",
    title: "GitHub",
    publisher: "github.com/github",
    arguments: JSON.stringify(
      { owner: "contoso", repo: "shop", title: "Checkout fails when the cart is empty", body: "Steps:\n1. Open the cart with nothing in it\n2. Press Checkout\n\nThe API answers 500 instead of 400.", labels: ["bug"] },
      null,
      2,
    ),
    local: true,
  },
};

export const wraps: Record<string, (base: Handler) => Handler> = {
  mcp_prompts: (base) => (a) => (is("ask") ? [ASK] : base(a)),
  mcp_agent_setups: (base) => async (a) => ((await base(a)) as { agent: string }[]).map((s) => ({ ...s, gateway: on })),
  // A server's sandbox, as the Sandboxes page lists it, says which server it runs, and what it reaches.
  sandboxes_list: (base) => async (a) =>
    ((await base(a)) as Sandbox[]).map((s) => {
      const server = serverOfSandbox(s.id);
      if (!server) return s;
      // Its keys are the server's secrets, kept in the server's own place in the credential store.
      const keys = s.keys.map((k) => ({ ...k, saved: [...server.saved].some((key) => key.includes(k.name)) }));
      const hosts = server.sandbox?.hosts;
      const network = hosts ? (hosts.length ? { mode: "allow" as const, hosts } : { mode: "off" as const }) : s.network;
      return { ...s, server: server.id, reach: server.sandbox?.reach ?? s.reach, keys, network };
    }),
  sandbox_flight: (base) => (a) => {
    const server = serverOfSandbox(String(a.id));
    if (!server) return base(a);
    const events = server.record;
    return {
      events,
      summary: { commands: 0, failedCommands: 0, toolCalls: events.filter((e) => e.kind === "tool").length, requests: 0, denied: 0, bytes: 0, hosts: [], filesChanged: 0, peakCpuPct: null, peakMemoryBytes: null, firstMs: events[0]?.atMs ?? null, lastMs: events.at(-1)?.atMs ?? null },
      recording: server.running,
      truncated: false,
    };
  },
};
