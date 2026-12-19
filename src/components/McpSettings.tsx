import { listen } from "@tauri-apps/api/event";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useState } from "react";
import { api, type McpStatus } from "../lib/api";
import { MCP_AGENTS, mcpSnippet, type McpAgent } from "../lib/mcp";
import { useActivity } from "../lib/activity";
import { bindListener } from "../lib/listen";
import { Snippet } from "./Snippet";
import { Segmented, SwitchControl } from "./ui";

const KEY = ["mcp-status"];

/** The MCP server's state, refreshed whenever it starts, stops, or an agent connects or leaves. */
function useMcpStatus() {
  const client = useQueryClient();
  useEffect(() => bindListener(listen("mcp://status", () => void client.invalidateQueries({ queryKey: KEY })), "mcp://status"), [client]);
  return useQuery({ queryKey: KEY, queryFn: api.mcpStatus });
}

export function McpSwitch() {
  const client = useQueryClient();
  const { notify } = useActivity();
  const { data } = useMcpStatus();
  return (
    <SwitchControl
      label="MCP server"
      isSelected={data?.enabled ?? false}
      onChange={async (enabled) => {
        client.setQueryData<McpStatus>(KEY, (s) => (s ? { ...s, enabled } : s));
        try {
          client.setQueryData(KEY, await api.mcpSetEnabled(enabled));
        } catch (e) {
          void client.invalidateQueries({ queryKey: KEY });
          notify({ tone: "danger", title: "Couldn't change the MCP server", description: (e as { message: string }).message }, "failure");
        }
      }}
    />
  );
}

/** Off, listening, or how many agents are connected, in one line under the label. */
export function McpStatusLine() {
  const { data } = useMcpStatus();
  if (!data) return null;
  const names = data.clients.map((c) => c.name);
  const line = data.error
    ? data.error
    : !data.enabled
      ? "Off. Agents that try to connect are told to turn it on here."
      : !data.listening
        ? "Starting…"
        : names.length === 0
          ? "Listening. No agents connected."
          : `Listening. ${names.length === 1 ? "1 agent" : `${names.length} agents`} connected: ${names.join(", ")}.`;
  return (
    <span className="setting-hint mcp-status" data-tone={data.error ? "danger" : data.enabled && data.listening ? "ok" : undefined} aria-live="polite">
      {line}
    </span>
  );
}

export function McpSetup() {
  const { data } = useMcpStatus();
  const [agent, setAgent] = useState<McpAgent>("vscode");
  const command = data?.command ?? "quayside";
  const chosen = MCP_AGENTS.find((a) => a.id === agent) ?? MCP_AGENTS[0];
  const text = mcpSnippet(agent, command);
  return (
    <div className="mcp-setup">
      <Segmented<McpAgent> label="Agent" value={agent} options={MCP_AGENTS.map(({ id, label }) => ({ id, label }))} onChange={setAgent} />
      <p className="setting-hint">{chosen.where}</p>
      <Snippet text={text} lang="json" label={`Copy ${chosen.label} Configuration`} ariaLabel={`Configuration for ${chosen.label}`} />
    </div>
  );
}

/** Which tools answer at once, which ask, and which always ask. */
export function McpTools() {
  const { data } = useMcpStatus();
  if (!data) return null;
  const groups: { effect: McpStatus["tools"][number]["effect"]; title: string }[] = [
    { effect: "destroy", title: "Always asks you" },
    { effect: "change", title: "Asks you first (you can allow it for a session)" },
    { effect: "read", title: "Answers right away" },
  ];
  return (
    <dl className="mcp-tools">
      {groups.map((g) => (
        <div key={g.effect} className="mcp-tools-group">
          <dt className="mcp-tools-title">{g.title}</dt>
          <dd className="mcp-tools-list">
            {data.tools
              .filter((t) => t.effect === g.effect)
              .map((t) => t.title)
              .join(", ")}
          </dd>
        </div>
      ))}
    </dl>
  );
}
