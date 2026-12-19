import { describe, expect, it } from "vitest";
import { outcomeLabel } from "../components/calls";
import type { Call } from "../lib/diagnostics";
import { mcpSnippet } from "../lib/mcp";

describe("MCP server setup", () => {
  const exe = String.raw`C:\Users\Ana\AppData\Local\Quayside\quayside.exe`;

  it("gives each agent its own configuration shape with the exact path", () => {
    const vscode = JSON.parse(mcpSnippet("vscode", exe));
    expect(vscode).toEqual({ servers: { quayside: { type: "stdio", command: exe, args: ["mcp"] } } });
    expect(JSON.parse(mcpSnippet("cli", exe)).mcpServers.quayside).toEqual({ type: "local", command: exe, args: ["mcp"], tools: ["*"] });
    expect(JSON.parse(mcpSnippet("claude", exe))).toEqual({ mcpServers: { quayside: { command: exe, args: ["mcp"] } } });
    expect(mcpSnippet("vscode", exe)).toContain(String.raw`C:\\Users\\Ana`);
  });

  it("shows agents' answers in the call log as the user gave them", () => {
    const call = (outcome: Call["outcome"], status: string | null): Call => ({ id: 1, at: 0, kind: "mcp", operation: "MCP · pull_image", detail: "", durationMs: 1, outcome, status, error: null });
    expect(outcomeLabel(call("ok", "Allowed for this session")).text).toBe("Allowed for this session");
    expect(outcomeLabel(call("ok", null)).text).toBe("OK");
    expect(outcomeLabel(call("rejected", "Denied by you")).text).toBe("Denied by you");
  });
});