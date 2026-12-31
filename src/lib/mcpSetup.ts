import { useQuery } from "@tanstack/react-query";
import { api, engineNames, type EngineInfo, type McpPolicy, type McpPolicyLevel, type McpPolicyTarget, type McpStatus } from "./api";
import { t } from "./i18n";

/**
 * What the MCP settings, the Sandboxes page and Hand Off use: each agent's configuration and what
 * agents may change. Apart from mcp.ts, which the status bar and the MCP confirmation load at
 * startup, so these load with the pages.
 */

/** Connected agents grouped by name, most connections first, and how many haven't said who they are yet. */
export function mcpAgents(clients: McpStatus["clients"]): { agents: { name: string; count: number }[]; connecting: number } {
  const counts = new Map<string, number>();
  let connecting = 0;
  for (const c of clients) {
    const name = c.name.trim();
    if (!name) connecting++;
    else counts.set(name, (counts.get(name) ?? 0) + 1);
  }
  const agents = [...counts].map(([name, count]) => ({ name, count })).sort((a, b) => b.count - a.count || a.name.localeCompare(b.name));
  return { agents, connecting };
}

/** The agents the AI page shows a configuration for, and where each keeps it. */
export type McpAgent = "vscode" | "cli" | "claude";

export const MCP_AGENTS: { id: McpAgent; label: string; where: string }[] = [
  {
    id: "vscode",
    label: "VS Code",
    get where() {
      return t("mcp.agents.vscode.where", "Add to {{file}} in a workspace, or run {{command}} for every workspace.", {
        file: ".vscode/mcp.json",
        // i18n-ignore: VS Code's command, typed in its Command Palette as it is.
        command: "MCP: Open User Configuration",
      });
    },
  },
  {
    id: "cli",
    label: "Copilot CLI",
    get where() {
      return t("mcp.agents.cli.where", "Add to {{file}} (in {{folder}} on Windows), or use {{command}} in the CLI.", { file: "~/.copilot/mcp-config.json", folder: "%USERPROFILE%\\.copilot", command: "/mcp add" });
    },
  },
  {
    id: "claude",
    // i18n-ignore: a product's name.
    label: "Claude Desktop",
    get where() {
      return t("mcp.agents.claude.where", "Add to {{file}} (Settings › Developer › Edit Config), then restart Claude.", { file: "claude_desktop_config.json" });
    },
  },
];

/** The configuration each agent expects, running this copy of Quayside with `mcp` (and `--gateway` while the MCP gateway is on). */
export function mcpSnippet(agent: McpAgent, command: string, args: string[] = ["mcp"]): string {
  const server = { command, args };
  const config =
    agent === "vscode"
      ? { servers: { quayside: { type: "stdio", ...server } } }
      : agent === "cli"
        ? { mcpServers: { quayside: { type: "local", ...server, tools: ["*"] } } }
        : { mcpServers: { quayside: server } };
  return JSON.stringify(config, null, 2);
}

/** VS Code's install link: it opens the server in VS Code for the user to review and install. */
export function vscodeInstallLink(command: string, insiders = false, args: string[] = ["mcp"]): string {
  const server = { name: "quayside", type: "stdio", command, args };
  return `${insiders ? "vscode-insiders" : "vscode"}:mcp/install?${encodeURIComponent(JSON.stringify(server))}`;
}

export const MCP_AGENT_SETUPS_KEY = ["mcp-agent-setups"];

/** Whether each agent has Quayside in its configuration, checked again when the window regains focus. */
export function useMcpAgentSetups() {
  return useQuery({ queryKey: MCP_AGENT_SETUPS_KEY, queryFn: api.mcpAgentSetups, refetchOnWindowFocus: true });
}

export const MCP_SKILL_SETUPS_KEY = ["mcp-skill-setups"];

/** Whether Quayside's agent skill is in each agent's skills folder, checked again when the window regains focus. */
export function useMcpSkillSetups() {
  return useQuery({ queryKey: MCP_SKILL_SETUPS_KEY, queryFn: api.mcpSkillSetups, refetchOnWindowFocus: true });
}

export const MCP_POLICIES_KEY = ["mcp-policies"];

export function useMcpPolicies() {
  return useQuery({ queryKey: MCP_POLICIES_KEY, queryFn: api.mcpPolicies });
}

export const MCP_POLICY_LEVELS: { id: McpPolicyLevel; label: string }[] = [
  { id: "ask", get label() { return t("mcp.policy.ask", "Ask First"); } },
  { id: "allowChanges", get label() { return t("mcp.policy.allowChanges", "Allow Changes"); } },
  { id: "readOnly", get label() { return t("mcp.policy.readOnly", "Read Only"); } },
];

const sameTarget = (a: McpPolicyTarget, b: McpPolicyTarget) =>
  a.kind === "engine"
    ? b.kind === "engine" && a.engine === b.engine
    : a.kind === "kube"
      ? b.kind === "kube" && a.context === b.context
      : b.kind === "sandbox" && a.id === b.id;

/** The saved level for a target, or `fallback` (Ask First, or the organization's default) when there isn't one. */
export function mcpPolicyLevel(policies: McpPolicy[], target: McpPolicyTarget, fallback: McpPolicyLevel = "ask"): McpPolicyLevel {
  return policies.find((p) => sameTarget(p.target, target))?.level ?? fallback;
}

/** The saved policies after setting one; Ask First isn't stored. */
export function withMcpPolicy(policies: McpPolicy[], target: McpPolicyTarget, level: McpPolicyLevel): McpPolicy[] {
  const rest = policies.filter((p) => !sameTarget(p.target, target));
  return level === "ask" ? rest : [...rest, { target, level }];
}

/** What the AI page offers a policy for: the engines found here, the Kubernetes context the Apps page
 * shows, sandboxes, and anything that already has a policy, so a saved one can always be set back. */
export function mcpPolicyTargets(
  engines: Pick<EngineInfo, "kind" | "state">[],
  kubeContext: string | null,
  policies: McpPolicy[],
  sandboxes: { id: string; name: string }[] = [],
): { target: McpPolicyTarget; label: string }[] {
  const found = new Set(engines.filter((e) => e.state.kind !== "missing").map((e) => e.kind));
  for (const p of policies) if (p.target.kind === "engine") found.add(p.target.engine);
  const rows: { target: McpPolicyTarget; label: string }[] = (Object.keys(engineNames) as (keyof typeof engineNames)[])
    .filter((kind) => found.has(kind))
    .map((engine) => ({ target: { kind: "engine", engine }, label: engineNames[engine] }));
  const contexts = new Set(kubeContext ? [kubeContext] : []);
  for (const p of policies) if (p.target.kind === "kube") contexts.add(p.target.context);
  for (const context of [...contexts].sort()) rows.push({ target: { kind: "kube", context }, label: t("mcp.policyTarget.kube", "Kubernetes: {{context}}", { context }) });
  const names = new Map(sandboxes.map((s) => [s.id, s.name]));
  for (const p of policies) if (p.target.kind === "sandbox" && !names.has(p.target.id)) names.set(p.target.id, p.target.id);
  for (const [id, name] of [...names].sort((a, b) => a[1].localeCompare(b[1]))) rows.push({ target: { kind: "sandbox", id }, label: t("mcp.policyTarget.sandbox", "Sandbox: {{name}}", { name }) });
  return rows;
}
