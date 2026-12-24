import { useQuery } from "@tanstack/react-query";
import { api, type EngineKind, type SandboxAgent, type SandboxNetwork } from "./api";
export { isolationLabels, isolationOfRuntime, isolatingRuntime, kernelText, runtimeLabel } from "./isolation";
import { useActiveKind } from "./engine";

export const sandboxesKey = (engine: EngineKind) => [engine, "sandboxes"];
export const isolationKey = (engine: EngineKind) => [engine, "sandbox-isolation"];

export function useSandboxes() {
  const engine = useActiveKind();
  return useQuery({ queryKey: sandboxesKey(engine), queryFn: () => api.sandboxes(engine), staleTime: 5_000, refetchInterval: 15_000 });
}

/** The runtimes that give containers their own kernel here, with the boot checks run so far. */
export function useSandboxIsolation(engine: EngineKind | null) {
  return useQuery({ queryKey: isolationKey(engine ?? "wslc"), queryFn: () => api.sandboxIsolation(engine!), enabled: !!engine, staleTime: 60_000 });
}

/** The network policy in a few words. */
export function networkSummary(network: SandboxNetwork): string {
  if (network.mode === "off") return "No network";
  const [first, ...rest] = network.hosts;
  return rest.length ? `${first} and ${rest.length} more` : (first ?? "No hosts");
}

/** Hosts typed one per line, or separated by commas or spaces. */
export function parseHosts(text: string): string[] {
  return [...new Set(text.split(/[\s,]+/).map((h) => h.trim().toLowerCase().replace(/\.$/, "")).filter(Boolean))];
}

const LABEL = /^[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?$/;
const domain = (name: string) => {
  const labels = name.split(".");
  return name.length <= 253 && labels.length >= 2 && labels.every((l) => LABEL.test(l)) && /[a-z]/.test(labels[labels.length - 1]);
};
const ipv4 = /^(25[0-5]|2[0-4]\d|1?\d?\d)(\.(25[0-5]|2[0-4]\d|1?\d?\d)){3}$/;

/** What's wrong with one allowed host, matching what Quayside checks before saving. */
export function hostProblem(entry: string): string | null {
  const [address, prefix] = entry.split("/");
  if (prefix !== undefined) {
    const max = address.includes(":") ? 128 : 32;
    const bits = Number(prefix);
    if (!(ipv4.test(address) || address.includes(":")) || !Number.isInteger(bits) || bits > max) return `${entry} isn't an address range.`;
    if (bits === 0) return `${entry} would allow every address.`;
    return null;
  }
  if (ipv4.test(entry) || (entry.includes(":") && /^[0-9a-f:.]+$/.test(entry))) return null;
  const name = entry.startsWith("*.") ? entry.slice(2) : entry;
  return domain(name) ? null : `${entry} isn't a host name, *.domain or address.`;
}

const slug = (name: string) => name.toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "") || "sandbox";

/** The agent's configuration for one handed-off sandbox: Quayside's relay with `--sandbox`, and the key in its environment. */
export function sandboxSnippet(agent: SandboxAgent, command: string, sandbox: { id: string; name: string }, key: string): string {
  const name = `quayside-sandbox-${slug(sandbox.name)}`;
  const server = { command, args: ["mcp", "--sandbox", sandbox.id], env: { QUAYSIDE_SANDBOX_KEY: key } };
  const config =
    agent === "vscode"
      ? { servers: { [name]: { type: "stdio", ...server } } }
      : agent === "cli"
        ? { mcpServers: { [name]: { type: "local", ...server, tools: ["*"] } } }
        : { mcpServers: { [name]: server } };
  return JSON.stringify(config, null, 2);
}
