import { useQuery, useQueryClient } from "@tanstack/react-query";
import { openUrl } from "@tauri-apps/plugin-opener";
import { Check, Plus, RefreshCw } from "lucide-react";
import { useState } from "react";
import { api, type McpAgentSetup, type McpPolicy, type McpPolicyLevel, type McpPolicyTarget, type McpSkillSetup, type McpStatus } from "../lib/api";
import {
  MCP_AGENT_SETUPS_KEY,
  MCP_AGENTS,
  MCP_POLICIES_KEY,
  MCP_POLICY_LEVELS,
  MCP_SKILL_SETUPS_KEY,
  MCP_STATUS_KEY as KEY,
  mcpAgents,
  mcpPolicyLevel,
  mcpPolicyTargets,
  mcpSnippet,
  useMcpAgentSetups,
  useMcpPolicies,
  useMcpSkillSetups,
  useMcpStatus,
  vscodeInstallLink,
  withMcpPolicy,
  type McpAgent,
} from "../lib/mcp";
import { useActivity } from "../lib/activity";
import { useEngine } from "../lib/engine";
import { useKubeStatus } from "../lib/kube";
import { sandboxesKey } from "../lib/sandboxes";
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

/** Off, listening, or which agents are connected, under the label. */
export function McpStatusLine() {
  const { data } = useMcpStatus();
  if (!data) return null;
  const { agents, connecting } = mcpAgents(data.clients);
  const on = data.enabled && data.listening && !data.error;
  const line = data.error
    ? data.error
    : !data.enabled
      ? "Off. Agents that try to connect are told to turn it on here."
      : !data.listening
        ? "Starting…"
        : agents.length === 0 && connecting === 0
          ? "Listening. No agents connected."
          : agents.length === 0
            ? `Listening. ${connecting === 1 ? "An agent is" : `${connecting} agents are`} connecting…`
            : "Listening.";
  return (
    <span className="setting-hint mcp-status" data-tone={data.error ? "danger" : on ? "ok" : undefined} aria-live="polite">
      <span>{line}</span>
      {on && agents.length > 0 && (
        <span className="mcp-clients">
          <span className="visually-hidden">Connected: </span>
          {agents.map((a) => (
            <span key={a.name} className="mcp-client" translate="no">
              {a.name}
              {a.count > 1 && <span className="mcp-client-count num" aria-label={`, ${a.count} connections`}>×{a.count}</span>}
            </span>
          ))}
          {connecting > 0 && <span className="mcp-client-pending">{connecting} more connecting…</span>}
        </span>
      )}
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
      {(agent === "vscode" || agent === "cli") && <McpSkillButton agent={agent} label={chosen.label} />}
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

/** Quayside's agent skill, which tells the agent how to use Quayside's tools: added, updated, or left alone when the user changed it until they press Update. */
function McpSkillButton({ agent, label }: { agent: McpSkillSetup["agent"]; label: string }) {
  const client = useQueryClient();
  const { notify } = useActivity();
  const { data } = useMcpSkillSetups();
  const [busy, setBusy] = useState(false);
  const setup = data?.find((s) => s.agent === agent);
  if (!setup?.path) return null;
  const installed = setup.installed;
  const add = async () => {
    setBusy(true);
    try {
      const next = await api.mcpAddSkill(agent, installed === "modified");
      client.setQueryData<McpSkillSetup[]>(MCP_SKILL_SETUPS_KEY, (list) => list?.map((s) => (s.path === next.path ? { ...s, installed: next.installed } : s)));
      notify({ tone: "ok", title: `${installed === "no" ? "Added" : "Updated"} Quayside's skill for ${label}`, description: "Start a new chat to use it." }, "success");
    } catch (e) {
      notify({ tone: "danger", title: `Couldn't add Quayside's skill for ${label}`, description: (e as { message: string }).message }, "failure");
    } finally {
      setBusy(false);
      void client.invalidateQueries({ queryKey: MCP_SKILL_SETUPS_KEY });
    }
  };
  return (
    <div className="mcp-add">
      <Button icon={installed === "yes" ? Check : installed === "no" ? Plus : RefreshCw} isDisabled={busy || installed === "yes"} onPress={() => void add()}>
        {installed === "yes" ? "Skill Added" : installed === "no" ? "Add Skill" : "Update Skill"}
      </Button>
      <span className="setting-hint" data-tone={installed === "yes" ? "ok" : undefined}>
        {installed === "yes"
          ? `Quayside's skill is in ${setup.path}.`
          : installed === "outdated"
            ? "This version of Quayside has a newer skill."
            : installed === "modified"
              ? `${setup.path} changed since Quayside wrote it. Update replaces it and keeps your copy as SKILL.md.quayside.bak.`
              : `Tells ${label} how to use Quayside's tools: start with insights, read before changing, and leave masked secrets alone. Adds ${setup.path}.`}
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
      {groups.map((g) => {
        const tools = data.tools.filter((t) => t.effect === g.effect);
        return (
          <div key={g.effect} className="mcp-tools-group" data-effect={g.effect}>
            <dt className="mcp-tools-title">
              {g.title} <span className="mcp-tools-count num">{tools.length}</span>
            </dt>
            <dd className="mcp-tools-list">
              <ul aria-label={g.title}>
                {tools.map((t) => (
                  <li key={t.name} className="mcp-tool">
                    {t.title}
                  </li>
                ))}
              </ul>
            </dd>
          </div>
        );
      })}
    </dl>
  );
}

/** Per engine, Kubernetes context or sandbox: whether agents' changes ask first, run without asking, or are refused. */
export function McpPolicies() {
  const client = useQueryClient();
  const { notify } = useActivity();
  const { engines, active } = useEngine();
  const kube = useKubeStatus();
  const { data: policies } = useMcpPolicies();
  const sandboxes = useQuery({ queryKey: sandboxesKey(active?.kind ?? "wslc"), queryFn: () => api.sandboxes(active!.kind), enabled: !!active });
  if (!policies) return null;
  const rows = mcpPolicyTargets(engines, kube.data?.kubectl ? (kube.data.context ?? kube.data.current) : null, policies, sandboxes.data ?? []);
  if (!rows.length) return null;
  const set = async (target: McpPolicyTarget, level: McpPolicyLevel, label: string) => {
    client.setQueryData<McpPolicy[]>(MCP_POLICIES_KEY, (list) => withMcpPolicy(list ?? [], target, level));
    try {
      client.setQueryData(MCP_POLICIES_KEY, await api.mcpSetPolicy(target, level));
    } catch (e) {
      void client.invalidateQueries({ queryKey: MCP_POLICIES_KEY });
      notify({ tone: "danger", title: `Couldn't change the policy for ${label}`, description: (e as { message: string }).message }, "failure");
    }
  };
  return (
    <>
      <ul className="mcp-policies" aria-label="Agent policies">
        {rows.map((r) => (
          <li key={r.target.kind === "engine" ? r.target.engine : r.target.kind === "kube" ? `kube:${r.target.context}` : `sandbox:${r.target.id}`} className="mcp-policy">
            <span className="mcp-policy-name">{r.label}</span>
            <Segmented<McpPolicyLevel>
              label={`Agents on ${r.label}`}
              value={mcpPolicyLevel(policies, r.target)}
              options={MCP_POLICY_LEVELS}
              onChange={(level) => void set(r.target, level, r.label)}
            />
          </li>
        ))}
      </ul>
      <p className="setting-hint">Allow Changes runs changes without asking, but deleting always asks. Read Only refuses both. Quayside's own assistant always asks.</p>
    </>
  );
}
