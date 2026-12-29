/**
 * The managed policy `?policy=` puts in effect, as the JSON a policy file holds: one of `POLICIES` by
 * name, or spelled out. Every fixture that shows what a policy sets reads it from here, so a named
 * policy reaches each page the way a JSON one does. `features/w0-flags-policy.ts` turns it into View
 * Policy's keys and reports a name no fixture defines.
 */
import { policy as param } from "./params";

export type RawPolicy = Record<string, unknown>;

export const HKLM = "HKLM\\SOFTWARE\\Policies\\Quayside";

/** A typical organization's policy. */
const ORG: RawPolicy = {
  version: 1,
  settings: { closeToTray: { value: true, locked: true }, theme: { value: "system", locked: false } },
  updates: { channel: "stable", mode: "notify" },
  registries: { allow: ["mcr.microsoft.com", "ghcr.io/contoso", "*.azurecr.io"] },
  ai: { allowedProviders: ["copilot", "local"] },
  mcp: { defaultPolicy: { kube: "readOnly" } },
  reporting: { endpoint: "https://collector.contoso.com/v1/quayside", headers: { Authorization: "Bearer demo" }, interval: 60 },
};

export interface NamedPolicy {
  source: string;
  policy: RawPolicy;
  /** Keys Quayside doesn't know, and values it skipped, as View Policy lists them. */
  unknown?: [string, string][];
  issues?: [string, string][];
}

/** Named policies for ?policy=: a typical organization's, the same with Labs features set, and one with mistakes in it. */
export const POLICIES: Record<string, NamedPolicy> = {
  org: { source: HKLM, policy: ORG },
  "org-labs": { source: HKLM, policy: { ...ORG, features: { "local-domains": "off", "mcp-gateway": "hidden" } } },
  // The same, requiring signed images and downloading Quayside's tools from a mirror.
  "org-signed": {
    source: HKLM,
    policy: {
      ...ORG,
      registries: { ...(ORG.registries as RawPolicy), requireSigned: ["https://github.com/contoso/*"] },
      tools: { mirror: "https://tools.contoso.com/quayside" },
    },
  },
  typo: {
    source: HKLM,
    policy: { version: 1, updates: { mode: "notify" } },
    unknown: [["updates.chanel", "Quayside doesn't know this key."]],
    issues: [["features.energy", "Expected \"on\", \"off\" or \"hidden\"."]],
  },
};

/** The policy in effect and where it's set, or null without one. A name only `w0-flags-policy.ts` knows counts as none here. */
export function rawPolicy(): { source: string; policy: RawPolicy } | null {
  if (param.value) return { source: HKLM, policy: param.value };
  const named = param.name && Object.hasOwn(POLICIES, param.name) ? POLICIES[param.name] : null;
  return named ? { source: named.source, policy: named.policy } : null;
}

/** One section of the policy in effect, such as `network`, or null when it sets none. */
export function policySection(name: string): RawPolicy | null {
  const section = rawPolicy()?.policy[name];
  return section && typeof section === "object" && !Array.isArray(section) ? (section as RawPolicy) : null;
}

/** A value and whether it's locked: a policy locks what it sets unless it says `{ "value": …, "locked": false }`. */
export function pinned(value: unknown): { value: unknown; locked: boolean } | null {
  if (value === undefined || value === null) return null;
  if (typeof value === "object" && !Array.isArray(value) && "value" in value) {
    const v = value as { value: unknown; locked?: boolean };
    return { value: v.value, locked: v.locked ?? true };
  }
  return { value, locked: true };
}
