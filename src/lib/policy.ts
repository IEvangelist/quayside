/**
 * Managed settings: the policy an organization deploys, as the backend read it (src-tauri/src/policy.rs).
 * It's read once at startup and kept here, so every setting can check its lock without asking again.
 */
import { listen } from "@tauri-apps/api/event";
import { createContext, useSyncExternalStore } from "react";
import { call } from "./api";
import { t } from "./i18n";
import { bindListener } from "./listen";

/** Who a place's policy applies to: every user of this computer, your account, or a test file. */
export type PolicyScope = "machine" | "user" | "test";

export interface PolicySource {
  /** A registry key or a file path. */
  location: string;
  scope: PolicyScope;
  /** How many of the keys in effect came from here. */
  keys: number;
}

export interface PolicyEntry {
  /** Such as `features.energy` or `updates.channel`. */
  key: string;
  /** Secrets are already masked. */
  value: unknown;
  source: string;
  secret: boolean;
}

/** A setting the policy sets: locked, or the value a new install starts with and Reset goes back to. */
export interface PolicySetting {
  key: string;
  value: unknown;
  locked: boolean;
  source: string;
}

export interface PolicyIssue {
  /** Empty when the whole place couldn't be read. */
  key: string;
  source: string;
  problem: string;
}

export interface PolicyView {
  managed: boolean;
  sources: PolicySource[];
  entries: PolicyEntry[];
  settings: PolicySetting[];
  unknown: PolicyIssue[];
  issues: PolicyIssue[];
  readMs: number;
}

/** Sent when View Policy's Read Again finds a different policy. */
export const POLICY_EVENT = "policy-changed";

export const policyApi = {
  /** The policy in effect. `reload` reads every place again first. */
  get: (reload = false) => call<PolicyView>("policy_get", { reload }),
};

let current: PolicyView | null = null;
let pending: Promise<PolicyView | null> | null = null;
let listening = false;
const subscribers = new Set<() => void>();

function publish(view: PolicyView) {
  current = view;
  for (const notify of subscribers) notify();
}

/** Reads the policy, once unless `reload` asks every place again. Resolves to null if it can't be read. */
export function loadPolicy(reload = false): Promise<PolicyView | null> {
  if (pending && !reload) return pending;
  pending = policyApi.get(reload).then(
    (view) => (publish(view), view),
    () => null,
  );
  return pending;
}

function subscribe(notify: () => void) {
  subscribers.add(notify);
  if (!pending) void loadPolicy();
  if (!listening) {
    listening = true;
    bindListener(listen(POLICY_EVENT, () => void policyApi.get().then(publish, () => undefined)), POLICY_EVENT);
  }
  return () => {
    subscribers.delete(notify);
  };
}

/** The policy in effect, or null until it's read. Read once for the whole app. */
export function usePolicy(): PolicyView | null {
  return useSyncExternalStore(subscribe, () => current, () => null);
}

/** For tests: forgets the policy read so far. */
export function forgetPolicy() {
  current = null;
  pending = null;
}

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
