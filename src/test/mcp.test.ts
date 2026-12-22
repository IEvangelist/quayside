import { describe, expect, it } from "vitest";
import { outcomeLabel } from "../components/calls";
import type { Call } from "../lib/diagnostics";
import type { EngineInfo, McpPolicy } from "../lib/api";
import { mcpPolicyLevel, mcpPolicyTargets, mcpPromptNotice, mcpSnippet, vscodeInstallLink, withMcpPolicy } from "../lib/mcp";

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
});