/** The agents Settings shows a configuration for, and where each keeps it. */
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
