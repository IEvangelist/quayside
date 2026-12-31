import { describe, expect, it } from "vitest";
import { outcomeLabel } from "../components/calls";
import type { Call } from "../lib/diagnostics";
import type { EngineInfo, McpPolicy } from "../lib/api";
import { copilotCliCommand, handoffPrompt, LINK_LIMIT, vscodeHandoff, type Handoff } from "../lib/handoff";
import { mcpPromptNotice } from "../lib/mcp";
import { mcpAgents, mcpPolicyLevel, mcpPolicyTargets, mcpSnippet, vscodeInstallLink, withMcpPolicy } from "../lib/mcpSetup";
import { hostProblem, parseHosts, sandboxSnippet } from "../lib/sandboxes";
import { vscodeFileLink } from "../lib/craft";
import capabilityJson from "../../src-tauri/capabilities/default.json";

const capability = capabilityJson as { permissions: (string | { identifier: string; allow: { url: string }[] })[] };

describe("connected agents", () => {
  it("groups agents by name and counts the ones still connecting instead of naming them", () => {
    const at = (id: number, name: string) => ({ id, name, connectedMs: 0 });
    expect(mcpAgents([at(1, ""), at(2, "GitHub Copilot"), at(3, "Claude"), at(4, "GitHub Copilot"), at(5, " ")])).toEqual({
      agents: [
        { name: "GitHub Copilot", count: 2 },
        { name: "Claude", count: 1 },
      ],
      connecting: 2,
    });
    expect(mcpAgents([])).toEqual({ agents: [], connecting: 0 });
  });
});

describe("MCP server setup", () => {
  const exe = String.raw`C:\Users\Ana\AppData\Local\Quayside\quayside.exe`;

  it("gives each agent its own configuration shape with the exact path", () => {
    const vscode = JSON.parse(mcpSnippet("vscode", exe));
    expect(vscode).toEqual({ servers: { quayside: { type: "stdio", command: exe, args: ["mcp"] } } });
    expect(JSON.parse(mcpSnippet("cli", exe)).mcpServers.quayside).toEqual({ type: "local", command: exe, args: ["mcp"], tools: ["*"] });
    expect(JSON.parse(mcpSnippet("claude", exe))).toEqual({ mcpServers: { quayside: { command: exe, args: ["mcp"] } } });
    expect(mcpSnippet("vscode", exe)).toContain(String.raw`C:\\Users\\Ana`);
  });

  it("links VS Code and Insiders to the same server, encoded as VS Code expects", () => {
    const link = vscodeInstallLink(exe);
    expect(link.startsWith("vscode:mcp/install?")).toBe(true);
    expect(JSON.parse(decodeURIComponent(link.slice("vscode:mcp/install?".length)))).toEqual({ name: "quayside", type: "stdio", command: exe, args: ["mcp"] });
    expect(link).not.toMatch(/[\s"\\{}]/);
    expect(vscodeInstallLink(exe, true)).toBe(link.replace(/^vscode:/, "vscode-insiders:"));
  });

  it("names the agent and the action in the desktop notification, and nothing to click", () => {
    expect(mcpPromptNotice({ client: "Visual Studio Code", title: "Restart shop-api-1?" })).toEqual({
      title: "Visual Studio Code wants to restart shop-api-1",
      body: "Open Quayside to allow or deny it.",
    });
    const long = mcpPromptNotice({ client: "Claude", title: `Remove ${"x".repeat(200)}?` }).title;
    expect(long.length).toBeLessThan(100);
    expect(long.endsWith("…")).toBe(true);
  });

  it("shows agents' answers in the call log as the user gave them", () => {
    const call = (outcome: Call["outcome"], status: string | null): Call => ({ id: 1, at: 0, kind: "mcp", operation: "MCP · pull_image", detail: "", durationMs: 1, outcome, status, error: null });
    expect(outcomeLabel(call("ok", "Allowed for this session")).text).toBe("Allowed for this session");
    expect(outcomeLabel(call("ok", null)).text).toBe("OK");
    expect(outcomeLabel(call("rejected", "Denied by you")).text).toBe("Denied by you");
  });

  it("offers a policy for each engine found, the Apps page's cluster, and anything already saved", () => {
    const engines = [
      { kind: "wslc", state: { kind: "ready", version: "2" } },
      { kind: "docker", state: { kind: "missing", installUrl: "" } },
      { kind: "podman", state: { kind: "stopped", version: "5", machine: "m" } },
    ] as Pick<EngineInfo, "kind" | "state">[];
    const saved: McpPolicy[] = [
      { target: { kind: "engine", engine: "docker" }, level: "readOnly" },
      { target: { kind: "kube", context: "prod" }, level: "readOnly" },
    ];
    expect(mcpPolicyTargets(engines, "kind-dev", saved).map((r) => r.label)).toEqual(["WSL Containers", "Docker Engine", "Podman", "Kubernetes: kind-dev", "Kubernetes: prod"]);
    expect(mcpPolicyTargets(engines, null, []).map((r) => r.label)).toEqual(["WSL Containers", "Podman"]);

    const wslc = { kind: "engine", engine: "wslc" } as const;
    expect(mcpPolicyLevel(saved, wslc)).toBe("ask");
    const allowed = withMcpPolicy(saved, wslc, "allowChanges");
    expect(mcpPolicyLevel(allowed, wslc)).toBe("allowChanges");
    expect(mcpPolicyLevel(allowed, { kind: "kube", context: "wslc" })).toBe("ask");
    expect(withMcpPolicy(allowed, wslc, "ask")).toEqual(saved);
  });

  it("gives each sandbox a policy of its own, named even when it's gone", () => {
    const saved: McpPolicy[] = [
      { target: { kind: "sandbox", id: "1a2b3c4d" }, level: "allowChanges" },
      { target: { kind: "sandbox", id: "deadbeef" }, level: "readOnly" },
    ];
    const rows = mcpPolicyTargets([], null, saved, [
      { id: "1a2b3c4d", name: "web-dev" },
      { id: "5e6f7a8b", name: "api" },
    ]);
    expect(rows.map((r) => r.label)).toEqual(["Sandbox: api", "Sandbox: deadbeef", "Sandbox: web-dev"]);
    expect(mcpPolicyLevel(saved, { kind: "sandbox", id: "1a2b3c4d" })).toBe("allowChanges");
    expect(mcpPolicyLevel(saved, { kind: "sandbox", id: "5e6f7a8b" })).toBe("ask");
    expect(mcpPolicyLevel(saved, { kind: "kube", context: "1a2b3c4d" })).toBe("ask");
  });

  it("hands a sandbox to an agent with its relay and key, and nothing else", () => {
    const sandbox = { id: "1a2b3c4d", name: "Web Dev!" };
    const cli = JSON.parse(sandboxSnippet("cli", "C:\\Quayside\\quayside.exe", sandbox, "k3y"));
    expect(cli.mcpServers["quayside-sandbox-web-dev"]).toEqual({
      type: "local",
      command: "C:\\Quayside\\quayside.exe",
      args: ["mcp", "--sandbox", "1a2b3c4d"],
      env: { QUAYSIDE_SANDBOX_KEY: "k3y" },
      tools: ["*"],
    });
    expect(JSON.parse(sandboxSnippet("vscode", "q", sandbox, "k")).servers["quayside-sandbox-web-dev"].type).toBe("stdio");
    expect(Object.keys(JSON.parse(sandboxSnippet("claude", "q", sandbox, "k")).mcpServers["quayside-sandbox-web-dev"])).toEqual(["command", "args", "env"]);
  });

  it("checks allowed hosts the way Quayside does before saving", () => {
    expect(parseHosts("GitHub.com, *.npmjs.org\n\n1.1.1.1 github.com")).toEqual(["github.com", "*.npmjs.org", "1.1.1.1"]);
    for (const ok of ["github.com", "*.npmjs.org", "140.82.112.0/20", "1.1.1.1", "2606:4700::1111"]) expect(hostProblem(ok)).toBeNull();
    for (const bad of ["localhost", "*", "http://a.com", "a.com:443", "10.0.0.0/33", "-a.com"]) expect(hostProblem(bad)).not.toBeNull();
    expect(hostProblem("0.0.0.0/0")).toContain("every address");
  });
});
describe("Handing an answer to another agent", () => {
  const base: Handoff = { title: "Diagnose", subject: "shop-worker", engine: "docker", answer: "DATABASE_URL is [redacted]; fix it & restart (100% sure + quick).\n\nThen run \"docker ps\"." };

  /** VS Code decodes the URI, then reads the query as form parameters. */
  const asVscodeReads = (link: string) => new URLSearchParams(decodeURIComponent(link.slice(link.indexOf("?") + 1)));

  it("builds a chat link VS Code reads back to the exact prompt", () => {
    const { link: opened, full } = vscodeHandoff(base);
    const link = opened ?? "";
    expect(full).toBeNull();
    expect(link.startsWith("vscode://GitHub.Copilot-Chat/chat?agent=agent%26prompt=")).toBe(true);
    const params = asVscodeReads(link);
    expect(params.get("agent")).toBe("agent");
    expect(params.get("prompt")).toBe(handoffPrompt(base));
    expect(params.get("prompt")).toContain("[redacted]; fix it & restart (100% sure + quick)");
    expect(vscodeHandoff(base, true).link?.startsWith("vscode-insiders://")).toBe(true);
  });

  it("opens only links the app's opener scope allows", () => {
    const globs: string[] = capability.permissions
      .filter((p) => typeof p === "object" && p.identifier === "opener:allow-open-url")
      .flatMap((p) => (typeof p === "object" ? p.allow.map((a) => a.url) : []));
    // The opener plugin matches with `glob::Pattern`, where * and ? also match "/".
    const allowed = (url: string) => globs.some((g) => new RegExp(`^${g.replace(/[.+^${}()|[\]\\]/g, "\\$&").replace(/\*/g, ".*").replace(/\?/g, ".")}$`).test(url));
    const exe = String.raw`C:\Quayside\quayside.exe`;
    for (const link of [vscodeHandoff(base).link, vscodeHandoff(base, true).link, vscodeInstallLink(exe), vscodeInstallLink(exe, true), vscodeFileLink("C:\\src\\api\\Dockerfile", 4)]) expect(allowed(link ?? "")).toBe(true);
    expect(allowed("vscode://some.other-extension/run?x")).toBe(false);
  });

  it("shortens a long question too, and gives up on the link rather than open one that's too long", () => {
    const asked = { ...base, question: "为什么我的容器一直重启？".repeat(20), answer: "x ".repeat(750) };
    const { link, full } = vscodeHandoff(asked);
    expect(full).toBe(handoffPrompt(asked));
    expect(link === null || link.length <= LINK_LIMIT).toBe(true);
    if (link) expect(asVscodeReads(link).get("prompt")).toContain("Shortened.");
  });

  it("shortens a long answer to fit the link and keeps the whole prompt for the clipboard", () => {
    const long = { ...base, answer: Array.from({ length: 80 }, (_, i) => `Step ${i}: check the logs & restart.`).join("\n") };
    const { link: opened, full } = vscodeHandoff(long);
    const link = opened ?? "";
    expect(opened).not.toBeNull();
    expect(link.length).toBeLessThanOrEqual(LINK_LIMIT);
    expect(full).toBe(handoffPrompt(long));
    const prompt = asVscodeReads(link).get("prompt") ?? "";
    expect(prompt).toContain("Step 0: check the logs & restart.");
    expect(prompt).toContain("Shortened. The whole answer is on the clipboard.");
  });

  it("quotes the Copilot CLI command for PowerShell on Windows and a POSIX shell elsewhere", () => {
    const h = { ...base, question: "why's it down?", answer: "It\u2019s the db's port." };
    const windows = copilotCliCommand(h, true);
    expect(windows.startsWith("copilot -i '")).toBe(true);
    expect(windows).not.toContain('"');
    expect(windows).toContain("It\u2019\u2019s the db''s port.");
    const posix = copilotCliCommand(h, false);
    expect(posix).toContain(`the db'\\''s port.`);
    expect(posix).toContain(`"why'\\''s it down?"`);
  });
});
