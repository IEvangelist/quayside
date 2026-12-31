import { useQuery, useQueryClient } from "@tanstack/react-query";
import { openUrl } from "@tauri-apps/plugin-opener";
import { Ban, Check, CircleHelp, Plus, RefreshCw } from "lucide-react";
import { useState } from "react";
import { api, type McpAgentSetup, type McpPolicy, type McpPolicyLevel, type McpPolicyTarget, type McpSkillSetup, type McpStatus } from "../lib/api";
import {
  MCP_AGENT_SETUPS_KEY,
  MCP_AGENTS,
  MCP_POLICIES_KEY,
  MCP_POLICY_LEVELS,
  MCP_SKILL_SETUPS_KEY,
  mcpAgents,
  mcpPolicyLevel,
  mcpPolicyTargets,
  mcpSnippet,
  useMcpAgentSetups,
  useMcpPolicies,
  useMcpSkillSetups,
  vscodeInstallLink,
  withMcpPolicy,
  type McpAgent,
} from "../lib/mcpSetup";
import { MCP_STATUS_KEY as KEY, useMcpStatus } from "../lib/mcp";
import { useActivity } from "../lib/activity";
import { useEngine } from "../lib/engine";
import { useFeature } from "../lib/features";
import { t, useT } from "../lib/i18n";
import { useKubeStatus } from "../lib/kube";
import { sandboxesKey } from "../lib/sandboxes";
import { Snippet } from "./Snippet";
import { LockTag } from "./LockTag";
import { usePolicy } from "../lib/policy";
import { mcpDefault } from "../lib/policyView";
import { Button, Segmented } from "./ui";
import { SwitchControl } from "./pageControls";

export function McpSwitch() {
  const t = useT();
  const client = useQueryClient();
  const { notify } = useActivity();
  const { data } = useMcpStatus();
  return (
    <SwitchControl
      label={t("mcpSettings.switch.label", "MCP server")}
      isSelected={data?.enabled ?? false}
      isDisabled={!!data?.managed}
      onChange={async (enabled) => {
        client.setQueryData<McpStatus>(KEY, (s) => (s ? { ...s, enabled } : s));
        try {
          client.setQueryData(KEY, await api.mcpSetEnabled(enabled));
        } catch (e) {
          void client.invalidateQueries({ queryKey: KEY });
          notify({ tone: "danger", title: t("mcpSettings.switch.failed", "Couldn't change the MCP server"), description: (e as { message: string }).message }, "failure");
        }
      }}
    />
  );
}

/** Off, listening, or which agents are connected, under the label. */
export function McpStatusLine() {
  const t = useT();
  const { data } = useMcpStatus();
  if (!data) return null;
  const { agents, connecting } = mcpAgents(data.clients);
  const on = data.enabled && data.listening && !data.error;
  const line = data.error
    ? data.error
    : !data.enabled
      ? t("mcpSettings.status.off", "Off. Agents that try to connect are told to turn it on here.")
      : !data.listening
        ? t("mcpSettings.status.starting", "Starting…")
        : agents.length === 0 && connecting === 0
          ? t("mcpSettings.status.noAgents", "Listening. No agents connected.")
          : agents.length === 0
            ? t("mcpSettings.status.connecting", { one: "Listening. An agent is connecting…", other: "Listening. {{count}} agents are connecting…" }, { count: connecting })
            : t("mcpSettings.status.listening", "Listening.");
  return (
    <span className="setting-hint mcp-status" data-tone={data.error ? "danger" : on ? "ok" : undefined} aria-live="polite">
      {data.managed && <LockTag source={data.managed} />}
      <span>{line}</span>
      {on && agents.length > 0 && (
        <span className="mcp-clients">
          <span className="visually-hidden">{t("mcpSettings.status.connected", "Connected:")} </span>
          {agents.map((a) => (
            <span key={a.name} className="mcp-client" translate="no">
              {a.name}
              {a.count > 1 && (
                <span className="mcp-client-count num" aria-label={t("mcpSettings.status.connections", { one: ", {{count}} connection", other: ", {{count}} connections" }, { count: a.count })}>
                  ×{a.count}
                </span>
              )}
            </span>
          ))}
          {connecting > 0 && (
            <span className="mcp-client-pending">{t("mcpSettings.status.moreConnecting", { one: "{{count}} more connecting…", other: "{{count}} more connecting…" }, { count: connecting })}</span>
          )}
        </span>
      )}
    </span>
  );
}

export function McpSetup() {
  const t = useT();
  const { data } = useMcpStatus();
  const gateway = useFeature("mcp-gateway");
  const [agent, setAgent] = useState<McpAgent>("vscode");
  const command = data?.command ?? "quayside";
  const chosen = MCP_AGENTS.find((a) => a.id === agent) ?? MCP_AGENTS[0];
  const args = gateway ? ["mcp", "--gateway"] : ["mcp"];
  const text = mcpSnippet(agent, command, args);
  return (
    <div className="mcp-setup">
      <Segmented<McpAgent> label={t("mcpSettings.setup.agent", "Agent")} value={agent} options={MCP_AGENTS.map(({ id, label }) => ({ id, label }))} onChange={setAgent} />
      {data?.command && <McpAddButton agent={agent} label={chosen.label} command={data.command} args={args} />}
      {(agent === "vscode" || agent === "cli") && <McpSkillButton agent={agent} label={chosen.label} />}
      <details className="ai-disclosure">
        <summary>{t("mcpSettings.setup.copyYourself", "Copy the configuration yourself")}</summary>
        <p className="ai-disclosure-lead">{chosen.where}</p>
        <Snippet
          text={text}
          lang="json"
          label={t("mcpSettings.setup.copy", "Copy {{agent}} Configuration", { agent: chosen.label })}
          ariaLabel={t("mcpSettings.setup.snippet", "Configuration for {{agent}}", { agent: chosen.label })}
        />
      </details>
    </div>
  );
}

/** What adding Quayside to an agent tells the user afterwards. */
const AFTER_ADDING: Record<"cli" | "claude", string> = {
  get cli() {
    return t("mcpSettings.add.after.cli", "Start a new Copilot CLI session to connect.");
  },
  get claude() {
    return t("mcpSettings.add.after.claude", "Restart Claude Desktop to connect.");
  },
};

/** One click to put Quayside in the agent's configuration: VS Code through its install link, the others by editing their file. */
function McpAddButton({ agent, label, command, args }: { agent: McpAgent; label: string; command: string; args: string[] }) {
  const t = useT();
  const client = useQueryClient();
  const { notify } = useActivity();
  const { data } = useMcpAgentSetups();
  const [busy, setBusy] = useState(false);
  const setup = data?.find((s) => s.agent === agent);
  const added = setup?.added ?? "no";
  const outdated = setup?.gateway
    ? t("mcpSettings.add.outdatedGateway", "{{agent}} runs Quayside from a different place or without the MCP gateway. Update points it at this copy with {{command}}.", { agent: label, command: "mcp --gateway" })
    : t("mcpSettings.add.outdated", "{{agent}} runs Quayside from a different place. Update points it at this copy.", { agent: label });

  if (agent === "vscode") {
    const open = (insiders: boolean) =>
      void openUrl(vscodeInstallLink(command, insiders, args)).catch((e: unknown) =>
        notify(
          {
            tone: "danger",
            title: insiders ? t("mcpSettings.add.openInsidersFailed", "Couldn't open VS Code Insiders") : t("mcpSettings.add.openFailed", "Couldn't open VS Code"),
            description: String((e as { message?: string })?.message ?? e),
          },
          "failure",
        ),
      );
    return (
      <div className="mcp-add">
        <Button variant={added === "yes" ? "default" : "primary"} icon={added === "yes" ? Check : Plus} onPress={() => open(false)}>
          {added === "outdated" ? t("mcpSettings.add.updateVscode", "Update in VS Code") : t("mcpSettings.add.addVscode", "Add to VS Code")}
        </Button>
        {setup?.insiders && (
          <Button icon={Plus} onPress={() => open(true)}>
            {t("mcpSettings.add.addInsiders", "Add to VS Code Insiders")}
          </Button>
        )}
        <span className="setting-hint" data-tone={added === "yes" ? "ok" : undefined}>
          {added === "yes"
            ? t("mcpSettings.add.vscodeAdded", "Already in your VS Code user configuration.")
            : added === "outdated"
              ? outdated
              : t("mcpSettings.add.vscodeHint", "VS Code opens the server for you to review and install.")}
        </span>
      </div>
    );
  }

  const add = async () => {
    setBusy(true);
    try {
      const next = await api.mcpAddToAgent(agent);
      client.setQueryData<McpAgentSetup[]>(MCP_AGENT_SETUPS_KEY, (list) => list?.map((s) => (s.agent === agent ? next : s)));
      notify(
        {
          tone: "ok",
          title: added === "outdated" ? t("mcpSettings.add.updated", "Updated Quayside in {{agent}}", { agent: label }) : t("mcpSettings.add.added", "Added Quayside to {{agent}}", { agent: label }),
          description: AFTER_ADDING[agent],
        },
        "success",
      );
    } catch (e) {
      notify({ tone: "danger", title: t("mcpSettings.add.failed", "Couldn't add Quayside to {{agent}}", { agent: label }), description: (e as { message: string }).message }, "failure");
    } finally {
      setBusy(false);
      void client.invalidateQueries({ queryKey: MCP_AGENT_SETUPS_KEY });
    }
  };
  // Without a path, each sentence names "its configuration file" instead.
  const where = { select: setup?.path ? "path" : "other", file: setup?.path ?? "", agent: label };
  return (
    <div className="mcp-add">
      <Button
        variant={added === "yes" ? "default" : "primary"}
        icon={added === "yes" ? Check : added === "outdated" ? RefreshCw : Plus}
        isDisabled={busy || added === "yes" || added === "unreadable"}
        onPress={() => void add()}
      >
        {added === "yes"
          ? t("mcpSettings.add.addedTo", "Added to {{agent}}", { agent: label })
          : added === "outdated"
            ? t("mcpSettings.add.update", "Update {{agent}}", { agent: label })
            : t("mcpSettings.add.addTo", "Add to {{agent}}", { agent: label })}
      </Button>
      <span className="setting-hint" data-tone={added === "yes" ? "ok" : added === "unreadable" ? "danger" : undefined}>
        {added === "yes"
          ? t("mcpSettings.add.hint.added", { path: "Quayside is in {{file}}.", other: "Quayside is in its configuration file." }, where)
          : added === "outdated"
            ? outdated
            : added === "unreadable"
              ? t(
                  "mcpSettings.add.hint.unreadable",
                  {
                    path: "{{file}} isn't valid JSON, so Quayside won't change it. Fix the file, or copy the configuration below.",
                    other: "Its configuration file isn't valid JSON, so Quayside won't change it. Fix the file, or copy the configuration below.",
                  },
                  where,
                )
              : setup && !setup.installed
                ? t("mcpSettings.add.hint.notInstalled", { path: "{{agent}} doesn't look installed. Adding creates {{file}}.", other: "{{agent}} doesn't look installed. Adding creates its configuration file." }, where)
                : t("mcpSettings.add.hint.adds", { path: "Adds Quayside to {{file}} and keeps everything else in it.", other: "Adds Quayside to its configuration file and keeps everything else in it." }, where)}
      </span>
    </div>
  );
}

/** Quayside's agent skill, which tells the agent how to use Quayside's tools: added, updated, or left alone when the user changed it until they press Update. */
function McpSkillButton({ agent, label }: { agent: McpSkillSetup["agent"]; label: string }) {
  const t = useT();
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
      notify(
        {
          tone: "ok",
          title: installed === "no" ? t("mcpSettings.skill.added", "Added Quayside's skill for {{agent}}", { agent: label }) : t("mcpSettings.skill.updated", "Updated Quayside's skill for {{agent}}", { agent: label }),
          description: t("mcpSettings.skill.newChat", "Start a new chat to use it."),
        },
        "success",
      );
    } catch (e) {
      notify({ tone: "danger", title: t("mcpSettings.skill.failed", "Couldn't add Quayside's skill for {{agent}}", { agent: label }), description: (e as { message: string }).message }, "failure");
    } finally {
      setBusy(false);
      void client.invalidateQueries({ queryKey: MCP_SKILL_SETUPS_KEY });
    }
  };
  return (
    <div className="mcp-add">
      <Button icon={installed === "yes" ? Check : installed === "no" ? Plus : RefreshCw} isDisabled={busy || installed === "yes"} onPress={() => void add()}>
        {installed === "yes" ? t("mcpSettings.skill.buttonAdded", "Skill Added") : installed === "no" ? t("mcpSettings.skill.add", "Add Skill") : t("mcpSettings.skill.update", "Update Skill")}
      </Button>
      <span className="setting-hint" data-tone={installed === "yes" ? "ok" : undefined}>
        {installed === "yes"
          ? t("mcpSettings.skill.hint.added", "Quayside's skill is in {{file}}.", { file: setup.path })
          : installed === "outdated"
            ? t("mcpSettings.skill.hint.outdated", "This version of Quayside has a newer skill.")
            : installed === "modified"
              ? t("mcpSettings.skill.hint.modified", "{{file}} changed since Quayside wrote it. Update replaces it and keeps your copy as {{backup}}.", { file: setup.path, backup: "SKILL.md.quayside.bak" })
              : t(
                  "mcpSettings.skill.hint.adds",
                  "Tells {{agent}} how to use Quayside's tools: start with insights, read before changing, and leave masked secrets alone. Adds {{file}}.",
                  { agent: label, file: setup.path },
                )}
      </span>
    </div>
  );
}

type Effect = McpStatus["tools"][number]["effect"];
type Verdict = "runs" | "asks" | "refused";

const EFFECTS: { effect: Effect; title: string; hint: string }[] = [
  { effect: "read", get title() { return t("mcpSettings.effects.read.title", "Reads"); }, get hint() { return t("mcpSettings.effects.read.hint", "Lists, logs, inspect"); } },
  { effect: "change", get title() { return t("mcpSettings.effects.change.title", "Changes"); }, get hint() { return t("mcpSettings.effects.change.hint", "Start, stop, pull, build"); } },
  { effect: "destroy", get title() { return t("mcpSettings.effects.destroy.title", "Risky changes"); }, get hint() { return t("mcpSettings.effects.destroy.hint", "Remove, edit files, run commands"); } },
];

/** What each policy does with each kind of tool; mirrors `decide` in src-tauri/src/mcp/policy.rs. */
export const MCP_VERDICTS: Record<Effect, Record<McpPolicyLevel, Verdict>> = {
  read: { ask: "runs", allowChanges: "runs", readOnly: "runs" },
  change: { ask: "asks", allowChanges: "runs", readOnly: "refused" },
  destroy: { ask: "asks", allowChanges: "asks", readOnly: "refused" },
};

const VERDICT: Record<Verdict, { label: string; icon: typeof Check }> = {
  runs: { get label() { return t("mcpSettings.verdict.runs", "Runs"); }, icon: Check },
  asks: { get label() { return t("mcpSettings.verdict.asks", "Asks you"); }, icon: CircleHelp },
  refused: { get label() { return t("mcpSettings.verdict.refused", "Refused"); }, icon: Ban },
};

/** What each policy lets agents do, by kind of tool, with every tool's name a click away. */
export function McpTools() {
  const t = useT();
  const { data } = useMcpStatus();
  if (!data) return null;
  const count = (effect: Effect) => data.tools.filter((tool) => tool.effect === effect).length;
  return (
    <div className="mcp-tools">
      <table className="mcp-matrix">
        <caption className="mcp-tools-title">{t("mcpSettings.tools.caption", "What each choice does")}</caption>
        <thead>
          <tr>
            <td />
            {MCP_POLICY_LEVELS.map((l) => (
              <th key={l.id} scope="col">
                {l.label}
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {EFFECTS.map((e) => (
            <tr key={e.effect}>
              <th scope="row">
                <span className="mcp-matrix-kind">
                  {e.title} <span className="mcp-tools-count num">{count(e.effect)}</span>
                </span>
                <span className="mcp-matrix-hint">{e.hint}</span>
              </th>
              {MCP_POLICY_LEVELS.map((l) => {
                const v = MCP_VERDICTS[e.effect][l.id];
                const { label, icon: Icon } = VERDICT[v];
                return (
                  <td key={l.id} data-verdict={v}>
                    <span className="mcp-verdict">
                      <Icon size={14} aria-hidden="true" />
                      {label}
                    </span>
                  </td>
                );
              })}
            </tr>
          ))}
        </tbody>
      </table>
      <p className="setting-hint">
        {t(
          "mcpSettings.tools.hint",
          "Under Ask First you can allow a change for the rest of the session. Reading or pulling from a registry none of your images come from always asks, and so does Quayside's own assistant.",
        )}
      </p>
      <details className="ai-disclosure">
        <summary>{t("mcpSettings.tools.seeAll", { one: "See all {{count}} tool", other: "See all {{count}} tools" }, { count: data.tools.length })}</summary>
        <div className="mcp-tools-all">
          {EFFECTS.map((e) => {
            const tools = data.tools.filter((tool) => tool.effect === e.effect);
            return (
              <section key={e.effect} className="mcp-tools-group" aria-label={e.title}>
                <h4 className="mcp-tools-title">
                  {e.title} <span className="mcp-tools-count num">{tools.length}</span>
                </h4>
                <ul className="mcp-tools-list">
                  {tools.map((tool) => (
                    <li key={tool.name}>{tool.title}</li>
                  ))}
                </ul>
              </section>
            );
          })}
        </div>
      </details>
    </div>
  );
}

/** Per engine, Kubernetes context or sandbox: whether agents' changes ask first, run without asking, or are refused. */
export function McpPolicies() {
  const t = useT();
  const client = useQueryClient();
  const { notify } = useActivity();
  const { engines, active } = useEngine();
  const kube = useKubeStatus();
  const { data: policies } = useMcpPolicies();
  const managed = usePolicy();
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
      notify({ tone: "danger", title: t("mcpSettings.policies.failed", "Couldn't change the policy for {{target}}", { target: label }), description: (e as { message: string }).message }, "failure");
    }
  };
  return (
    <ul className="mcp-policies" aria-label={t("mcpSettings.policies.label", "Agent policies")}>
      {rows.map((r) => (
        <li key={r.target.kind === "engine" ? r.target.engine : r.target.kind === "kube" ? `kube:${r.target.context}` : `sandbox:${r.target.id}`} className="mcp-policy">
          <span className="mcp-policy-name truncate" title={r.label}>
            {r.label}
          </span>
          <Segmented<McpPolicyLevel>
            label={t("mcpSettings.policies.agentsOn", "Agents on {{target}}", { target: r.label })}
            value={mcpPolicyLevel(policies, r.target, mcpDefault(managed, r.target.kind) ?? "ask")}
            options={MCP_POLICY_LEVELS}
            onChange={(level) => void set(r.target, level, r.label)}
          />
        </li>
      ))}
    </ul>
  );
}
