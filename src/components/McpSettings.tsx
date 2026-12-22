import { useQueryClient } from "@tanstack/react-query";
import { openUrl } from "@tauri-apps/plugin-opener";
import { Check, Plus, RefreshCw } from "lucide-react";
import { useState } from "react";
import { api, type McpAgentSetup, type McpStatus } from "../lib/api";
import { MCP_AGENT_SETUPS_KEY, MCP_AGENTS, MCP_STATUS_KEY as KEY, mcpSnippet, useMcpAgentSetups, useMcpStatus, vscodeInstallLink, type McpAgent } from "../lib/mcp";
import { useActivity } from "../lib/activity";
import { Snippet } from "./Snippet";
import { Button, Segmented, SwitchControl } from "./ui";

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
      {data?.command && <McpAddButton agent={agent} label={chosen.label} command={data.command} />}
      <p className="setting-hint">Or copy the configuration yourself. {chosen.where}</p>
      <Snippet text={text} lang="json" label={`Copy ${chosen.label} Configuration`} ariaLabel={`Configuration for ${chosen.label}`} />
    </div>
  );
}

/** What adding Quayside to an agent tells the user afterwards. */
const AFTER_ADDING: Record<"cli" | "claude", string> = {
  cli: "Start a new Copilot CLI session to connect.",
  claude: "Restart Claude Desktop to connect.",
};

/** One click to put Quayside in the agent's configuration: VS Code through its install link, the others by editing their file. */
function McpAddButton({ agent, label, command }: { agent: McpAgent; label: string; command: string }) {
  const client = useQueryClient();
  const { notify } = useActivity();
  const { data } = useMcpAgentSetups();
  const [busy, setBusy] = useState(false);
  const setup = data?.find((s) => s.agent === agent);
  const added = setup?.added ?? "no";

  if (agent === "vscode") {
    const open = (insiders: boolean) =>
      void openUrl(vscodeInstallLink(command, insiders)).catch((e: unknown) =>
        notify({ tone: "danger", title: `Couldn't open VS Code${insiders ? " Insiders" : ""}`, description: String((e as { message?: string })?.message ?? e) }, "failure"),
      );
    return (
      <div className="mcp-add">
        <Button variant={added === "yes" ? "default" : "primary"} icon={added === "yes" ? Check : Plus} onPress={() => open(false)}>
          {added === "outdated" ? "Update in VS Code" : "Add to VS Code"}
        </Button>
        {setup?.insiders && (
          <Button icon={Plus} onPress={() => open(true)}>
            Add to VS Code Insiders
          </Button>
        )}
        <span className="setting-hint" data-tone={added === "yes" ? "ok" : undefined}>
          {added === "yes"
            ? "Already in your VS Code user configuration."
            : added === "outdated"
              ? "VS Code runs Quayside from a different place. Update points it at this copy."
              : "VS Code opens the server for you to review and install."}
        </span>
      </div>
    );
  }

  const add = async () => {
    setBusy(true);
    try {
      const next = await api.mcpAddToAgent(agent);
      client.setQueryData<McpAgentSetup[]>(MCP_AGENT_SETUPS_KEY, (list) => list?.map((s) => (s.agent === agent ? next : s)));
      notify({ tone: "ok", title: `${added === "outdated" ? "Updated Quayside in" : "Added Quayside to"} ${label}`, description: AFTER_ADDING[agent] }, "success");
    } catch (e) {
      notify({ tone: "danger", title: `Couldn't add Quayside to ${label}`, description: (e as { message: string }).message }, "failure");
    } finally {
      setBusy(false);
      void client.invalidateQueries({ queryKey: MCP_AGENT_SETUPS_KEY });
    }
  };
  const where = setup?.path ?? "its configuration file";
  return (
    <div className="mcp-add">
      <Button
        variant={added === "yes" ? "default" : "primary"}
        icon={added === "yes" ? Check : added === "outdated" ? RefreshCw : Plus}
        isDisabled={busy || added === "yes" || added === "unreadable"}
        onPress={() => void add()}
      >
        {added === "yes" ? `Added to ${label}` : added === "outdated" ? `Update ${label}` : `Add to ${label}`}
      </Button>
      <span className="setting-hint" data-tone={added === "yes" ? "ok" : added === "unreadable" ? "danger" : undefined}>
        {added === "yes"
          ? `Quayside is in ${where}.`
          : added === "outdated"
            ? `${label} runs Quayside from a different place. Update points it at this copy.`
            : added === "unreadable"
              ? `${where} isn't valid JSON, so Quayside won't change it. Fix the file, or copy the configuration below.`
              : setup && !setup.installed
                ? `${label} doesn't look installed. Adding creates ${where}.`
                : `Adds Quayside to ${where} and keeps everything else in it.`}
      </span>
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
