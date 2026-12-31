import { listen } from "@tauri-apps/api/event";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect } from "react";
import { api, type McpPrompt, type McpStatus } from "./api";
import { t } from "./i18n";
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
  if (status.error) return t("mcp.state.error", "MCP server stopped with an error");
  if (!status.enabled) return t("mcp.state.off", "MCP server off");
  return t(
    "mcp.state.on",
    { "=0": "MCP server on, no agents connected", one: "MCP server on, {{count}} agent connected", other: "MCP server on, {{count}} agents connected" },
    { count: status.clients.length },
  );
}

/** The desktop notification for a request waiting in Quayside: who wants to do what. The decision stays in the window. */
export function mcpPromptNotice(prompt: Pick<McpPrompt, "client" | "title">): { title: string; body: string } {
  const action = prompt.title.replace(/\?\s*$/, "").trim();
  const what = action.length > 80 ? `${action.slice(0, 79).trimEnd()}…` : action;
  // The action is the request's title, which Quayside's MCP server writes in English.
  return {
    title: t("mcp.notice.title", "{{agent}} wants to {{action}}", { agent: prompt.client, action: `${what.charAt(0).toLowerCase()}${what.slice(1)}` }),
    body: t("mcp.notice.body", "Open Quayside to allow or deny it."),
  };
}
