import { listen } from "@tauri-apps/api/event";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect } from "react";
import { api, type McpStatus } from "./api";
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
