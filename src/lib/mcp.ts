import { listen } from "@tauri-apps/api/event";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect } from "react";
import { api, type McpPrompt, type McpStatus } from "./api";
import { pluralize } from "./format";
import { bindListener } from "./listen";

export const MCP_STATUS_KEY = ["mcp-status"];

/** The MCP server's state, refreshed whenever it starts, stops, or an agent connects or leaves. */
export function useMcpStatus() {
  const client = useQueryClient();
  useEffect(() => bindListener(listen("mcp://status", () => void client.invalidateQueries({ queryKey: MCP_STATUS_KEY })), "mcp://status"), [client]);
  return useQuery({ queryKey: MCP_STATUS_KEY, queryFn: api.mcpStatus });
}

/** The MCP server in a few words: off, or on and who's connected. */
export function mcpStateLine(status: McpStatus | undefined): string | null {
  if (!status) return null;
  if (status.error) return "MCP server stopped with an error";
  if (!status.enabled) return "MCP server off";
  const n = status.clients.length;
  return n ? `MCP server on, ${pluralize(n, "agent")} connected` : "MCP server on, no agents connected";
}

/** The agents the AI page shows a configuration for, and where each keeps it. */
export type McpAgent = "vscode" | "cli" | "claude";

export const MCP_AGENTS: { id: McpAgent; label: string; where: string }[] = [
  { id: "vscode", label: "VS Code", where: "Add to .vscode/mcp.json in a workspace, or run MCP: Open User Configuration for every workspace." },
  { id: "cli", label: "Copilot CLI", where: "Add to ~/.copilot/mcp-config.json (in %USERPROFILE%\\.copilot on Windows), or use /mcp add in the CLI." },
  { id: "claude", label: "Claude Desktop", where: "Add to claude_desktop_config.json (Settings › Developer › Edit Config), then restart Claude." },
];

/** The configuration each agent expects, running this copy of Quayside with `mcp`. */
export function mcpSnippet(agent: McpAgent, command: string): string {
  const server = { command, args: ["mcp"] };
  const config =
    agent === "vscode"
      ? { servers: { quayside: { type: "stdio", ...server } } }
      : agent === "cli"
        ? { mcpServers: { quayside: { type: "local", ...server, tools: ["*"] } } }
        : { mcpServers: { quayside: server } };
  return JSON.stringify(config, null, 2);
}

/** VS Code's install link: it opens the server in VS Code for the user to review and install. */
export function vscodeInstallLink(command: string, insiders = false): string {
  const server = { name: "quayside", type: "stdio", command, args: ["mcp"] };
  return `${insiders ? "vscode-insiders" : "vscode"}:mcp/install?${encodeURIComponent(JSON.stringify(server))}`;
}

export const MCP_AGENT_SETUPS_KEY = ["mcp-agent-setups"];

/** Whether each agent has Quayside in its configuration, checked again when the window regains focus. */
export function useMcpAgentSetups() {
  return useQuery({ queryKey: MCP_AGENT_SETUPS_KEY, queryFn: api.mcpAgentSetups, refetchOnWindowFocus: true });
}

/** The desktop notification for a request waiting in Quayside: who wants to do what. The decision stays in the window. */
export function mcpPromptNotice(prompt: Pick<McpPrompt, "client" | "title">): { title: string; body: string } {
  const action = prompt.title.replace(/\?\s*$/, "").trim();
  const what = action.length > 80 ? `${action.slice(0, 79).trimEnd()}…` : action;
  return { title: `${prompt.client} wants to ${what.charAt(0).toLowerCase()}${what.slice(1)}`, body: "Open Quayside to allow or deny it." };
}
