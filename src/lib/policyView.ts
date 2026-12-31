import { createContext } from "react";
import { t } from "./i18n";
import type { PolicyEntry, PolicyScope, PolicyView } from "./policy";

/**
 * What Settings, View Policy and the MCP settings show of the policy: locked rows, where a policy
 * applies, and its values. Apart from policy.ts, which reads the policy at startup, so they load
 * with those.
 */

/** Set by a Settings row whose setting the policy locks; the row's controls read it and stay disabled. */
export const SettingLocked = createContext(false);

/** "for every user of this computer" and the like, after a place's location. */
export function scopeText(scope: PolicyScope): string {
  return t("policy.scope.text", { machine: "Every user of this computer", user: "Your account", other: "{{variable}}, for testing" }, { select: scope, variable: "QUAYSIDE_POLICY_FILE" });
}

/** The level the organization gives agents on engines, Kubernetes contexts or sandboxes nobody set a level for here. */
export function mcpDefault(view: PolicyView | null, kind: "engine" | "kube" | "sandbox"): "ask" | "allowChanges" | "readOnly" | null {
  const value = view?.entries.find((e) => e.key === `mcp.defaultPolicy.${kind}`)?.value;
  return value === "ask" || value === "allowChanges" || value === "readOnly" ? value : null;
}

/** A value as View Policy shows it: text as is, lists joined, names with their values, the rest as compact JSON. */
export function policyValue(value: unknown): string {
  if (typeof value === "string") return value;
  if (Array.isArray(value) && value.every((v) => typeof v === "string")) return value.join(", ");
  if (value && typeof value === "object" && "value" in value && "locked" in value) {
    const { value: inner, locked } = value as { value: unknown; locked: unknown };
    return t("policy.value.setting", { locked: "{{value}}, locked", other: "{{value}}, as a starting value" }, { select: locked ? "locked" : "starting", value: policyValue(inner) });
  }
  if (value && typeof value === "object" && !Array.isArray(value)) {
    return Object.entries(value)
      .map(([k, v]) => `${k}: ${policyValue(v)}`)
      .join("; ");
  }
  return JSON.stringify(value);
}

/** The policy's keys grouped by their first part (`features`, `settings`, `updates`), in schema order. */
export function policyGroups(entries: PolicyEntry[]): { group: string; title: string; entries: PolicyEntry[] }[] {
  const order: [string, string][] = [
    ["features", t("policy.group.features", "Labs features")],
    ["settings", t("policy.group.settings", "Settings")],
    ["updates", t("policy.group.updates", "Updates")],
    ["network", t("policy.group.network", "Network")],
    ["registries", t("policy.group.registries", "Registries")],
    ["ai", t("policy.group.ai", "AI")],
    ["mcp", t("policy.group.mcp", "MCP server")],
    ["tools", t("policy.group.tools", "Tools")],
    ["reporting", t("policy.group.reporting", "Reporting")],
  ];
  return order
    .map(([group, title]) => ({ group, title, entries: entries.filter((e) => e.key.split(".")[0] === group) }))
    .filter((g) => g.entries.length > 0);
}
